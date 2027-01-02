//! Big files for OneDrive.
//!
//! They go there in a session, and Microsoft only compares the version when it begins. Whatever somebody else saves
//! during the upload would be replaced in silence. So Mountli looks again right before the last piece, which is a small
//! one: nobody sees anything of the new file before that.

use bytes::Bytes;
use http::{Request, header};
use opendal::Buffer;
use serde_json::{Value, json};
use url::Url;

use crate::{
    Error, Expect, Mark, Progress, Result, Source,
    drive::{Drive, ONEDRIVE, interrupted, nonsense},
    http::{Extra, LATER},
    properties::extend,
};

/// Anything smaller is sent in one request, and Microsoft compares the version then.
pub const AT_ONCE: u64 = 4 << 20;
/// Every piece but the last one has to be a multiple of this.
const STEP: usize = 320 << 10;
/// Microsoft takes less than 60 MB at once.
const PIECE: usize = 96 * STEP;

impl Drive {
    /// `question` is what stands behind the name, for example `:/content`.
    pub fn onedrive_address(&self, file: &str, question: &str) -> Result<Url> {
        let mut url = Url::parse(&format!("{ONEDRIVE}/root:")).map_err(|_| nonsense())?;
        extend(&mut url, &self.names(file).join("/"))?;
        Url::parse(&format!("{url}{question}")).map_err(|_| nonsense())
    }

    /// OpenDAL could do this as well, but at work, Microsoft writes something into every document of Office while it
    /// stores it. OpenDAL sees another size in the answer then, and takes the whole upload for broken.
    ///
    /// Answers with the mark of the new version, if Microsoft says it.
    pub async fn save_small(
        &self,
        file: &str,
        expect: &Expect,
        source: &Source,
        progress: &Progress,
    ) -> Result<Option<Mark>> {
        let conflict = if *expect == Expect::Absent { "fail" } else { "replace" };
        let question = format!(":/content?@microsoft.graph.conflictBehavior={conflict}");
        let mut request = Request::put(self.onedrive_address(file, &question)?.as_str())
            .header(header::AUTHORIZATION, format!("Bearer {LATER}"))
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::CONTENT_LENGTH, source.size());
        if let Expect::Same(mark) = expect {
            request = request.header(header::IF_MATCH, mark.quoted());
        }
        let way = self.with(Extra { progress: progress.clone(), ..Extra::default() });
        let item = way.ask_with(request.body(source.content().clone().into())).await;
        let item = item.map_err(|error| expect.meant(error))?;
        Ok(item["eTag"].as_str().and_then(Mark::server))
    }

    /// Answers with the mark of the new version, if Microsoft says it.
    pub async fn save_big(
        &self,
        file: &str,
        expect: &Expect,
        source: &Source,
        progress: &Progress,
    ) -> Result<Option<Mark>> {
        let way = self.with(Extra { progress: progress.clone(), ..Extra::default() });
        let conflict = if *expect == Expect::Absent { "fail" } else { "replace" };
        let question = json!({ "item": { "@microsoft.graph.conflictBehavior": conflict } }).to_string();
        let mut request = Request::post(self.onedrive_address(file, ":/createUploadSession")?.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::CONTENT_LENGTH, question.len());
        if let Expect::Same(mark) = expect {
            request = request.header(header::IF_MATCH, mark.quoted());
        }
        // Not with `way`, because this is no part of the file.
        let begun = self.ask(request, question.into()).await.map_err(|error| expect.meant(error))?;
        let session = begun["uploadUrl"].as_str().ok_or_else(nonsense)?;
        let sent = way.fill(session, file, expect, source.content()).await;
        if sent.is_err() {
            // Otherwise the pieces stay there until the session is over. If this fails as well, they do.
            let _ = self.fetch(Request::delete(session).body(Buffer::new())).await;
        }
        let item = sent.map_err(|error| expect.meant(error))?;
        Ok(item["eTag"].as_str().and_then(Mark::server))
    }

    async fn fill(&self, session: &str, file: &str, expect: &Expect, all: &Bytes) -> Result<Value> {
        // The rest, or a whole step if nothing would be left.
        let last = (all.len() - 1) / STEP * STEP;
        let mut at = 0;
        while at < last {
            let end = last.min(at + PIECE);
            self.hand_in(session, all, at, end).await?;
            at = end;
        }
        if let Expect::Same(mark) = expect {
            let url = self.onedrive_address(file, "?$select=id,eTag")?;
            let now = self.ask(Request::get(url.as_str()), Buffer::new()).await?;
            let now = now["eTag"].as_str().and_then(Mark::server);
            if !now.is_some_and(|now| now.same(mark)) {
                return Err(Error::Changed);
            }
        }
        self.hand_in(session, all, last, all.len()).await
    }

    /// The address carries its permission in itself, and a key would be wrong there.
    async fn hand_in(&self, session: &str, all: &Bytes, from: usize, to: usize) -> Result<Value> {
        let request = Request::put(session)
            .header(header::CONTENT_LENGTH, to - from)
            .header(header::CONTENT_RANGE, format!("bytes {from}-{}/{}", to - 1, all.len()))
            .body(all.slice(from..to).into());
        let answer = self.fetch(request).await.map_err(|error| match error {
            Error::Absent => interrupted(),
            error => error,
        })?;
        let answer = answer.into_body().to_buffer().await?;
        serde_json::from_slice(&answer.to_bytes()).map_err(|_| nonsense())
    }
}
