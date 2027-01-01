//! Big files that take the place of an older one at Google Drive.
//!
//! Google never compares versions. Whatever somebody else saves during an upload would be replaced in silence. So
//! Mountli looks again right before the last piece, which is a small one: nobody sees anything of the new file before
//! that.

use bytes::Bytes;
use http::{Request, StatusCode, header};
use opendal::Buffer;
use serde_json::Value;

use crate::{
    Entry, Error, Expect, Mark, Progress, Result, Source,
    dal::name,
    drive::{Drive, address, interrupted, nonsense, number, time},
    http::Extra,
};

const UPLOAD: &str = "https://www.googleapis.com/upload/drive/v3/files";
/// Every piece but the last one has to be a multiple of this.
const STEP: usize = 256 << 10;
const PIECE: usize = 128 * STEP;

impl Drive {
    pub async fn save_over(&self, file: &str, expect: &Expect, source: &Source, progress: &Progress) -> Result<()> {
        let now = self.google_file(file).await?;
        expect.check(Ok(entry(file, &now)))?;
        let id = now["id"].as_str().ok_or_else(nonsense)?;
        let url = address(UPLOAD, &[id], &[("uploadType", "resumable"), ("supportsAllDrives", "true")])?;
        let request = Request::patch(url.as_str())
            .header(header::CONTENT_LENGTH, 0)
            .header("X-Upload-Content-Type", "application/octet-stream")
            .header("X-Upload-Content-Length", source.size());
        let begun = self.send(request, Buffer::new()).await?;
        let session = begun.headers().get(header::LOCATION).and_then(|place| place.to_str().ok());
        let session = session.ok_or_else(nonsense)?;
        let way = self.with(Extra { progress: progress.clone(), ..Extra::default() });
        let sent = way.fill_google(session, file, &now, source.content(), progress).await;
        if sent.is_err() {
            // Otherwise Google keeps the pieces for a week. If this fails as well, it does.
            let _ = self.send(Request::delete(session).header(header::CONTENT_LENGTH, 0), Buffer::new()).await;
        }
        sent
    }

    async fn fill_google(
        &self,
        session: &str,
        file: &str,
        before: &Value,
        all: &Bytes,
        progress: &Progress,
    ) -> Result<()> {
        // The rest, or a whole step if nothing would be left.
        let last = (all.len() - 1) / STEP * STEP;
        let mut at = 0;
        while at < last {
            let end = last.min(at + PIECE);
            let arrived = self.google_piece(session, all, at, end).await?;
            // Google may keep less than it was given, and wants the rest again.
            at = arrived.filter(|arrived| (at + 1..=end).contains(arrived)).ok_or_else(interrupted)?;
            progress.take_back((end - at) as u64);
        }
        let now = self.google_file(file).await?;
        if ["id", "headRevisionId", "size", "modifiedTime"].iter().any(|name| now[name] != before[name]) {
            return Err(Error::Changed);
        }
        match self.google_piece(session, all, last, all.len()).await? {
            None => Ok(()),
            Some(_) => Err(interrupted()),
        }
    }

    /// Answers with how much has arrived by now, or with nothing if the file is complete.
    async fn google_piece(&self, session: &str, all: &Bytes, from: usize, to: usize) -> Result<Option<usize>> {
        let request = Request::put(session)
            .header(header::CONTENT_LENGTH, to - from)
            .header(header::CONTENT_RANGE, format!("bytes {from}-{}/{}", to - 1, all.len()));
        let answer = self.send(request, all.slice(from..to).into()).await.map_err(|error| match error {
            // This is about the session, and not about the file.
            Error::Absent => interrupted(),
            error => error,
        })?;
        if answer.status() != StatusCode::PERMANENT_REDIRECT {
            return Ok(None);
        }
        let range = answer.headers().get(header::RANGE).and_then(|range| range.to_str().ok()?.strip_prefix("bytes=0-"));
        Ok(Some(range.and_then(|end| end.parse::<usize>().ok()).map_or(0, |end| end + 1)))
    }
}

fn entry(file: &str, about: &Value) -> Entry {
    let (size, modified) = (number(&about["size"]).unwrap_or_default(), time(&about["modifiedTime"]));
    let mark = Some(Mark::time(size, modified));
    Entry { name: name(file).to_owned(), folder: false, size, modified, mark }
}
