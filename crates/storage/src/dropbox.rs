//! The content of files at Dropbox.
//!
//! OpenDAL writes the name of a file into a header as it is, which fails for every name with an "ü", and sends every
//! file at once, which Dropbox refuses above 150 MB. Asked directly, Dropbox also refuses by itself to replace a version
//! that nobody has seen.

use std::{ops::Range, time::Duration};

use bytes::Bytes;
use futures_util::{StreamExt, stream};
use http::{Request, StatusCode, header, request::Builder};
use opendal::Buffer;
use serde_json::{Value, json};

use crate::{
    Entry, Error, Expect, Mark, Pieces, Progress, Result, Source,
    dal::{WORTH_ASKING, name},
    drive::{Drive, interrupted, nonsense, pieces, time},
    http::Extra,
    watch::{Heard, folders},
};

pub const LONGPOLL: &str = "https://notify.dropboxapi.com/2/files/list_folder/longpoll";

/// Dropbox wants multiples of 4 MB. Every piece costs a moment for the answer.
const PIECE: usize = 32 << 20;

/// A question for the part of Dropbox that also takes or gives content. It is in a header then.
pub fn content(call: &str, question: &Value) -> Builder {
    Request::post(format!("https://content.dropboxapi.com/2/files/{call}"))
        .header("Dropbox-API-Arg", plain(&question.to_string()))
}

/// Dropbox only understands plain letters there.
fn plain(text: &str) -> String {
    let plain = |unit| match u8::try_from(unit) {
        Ok(byte) if byte.is_ascii() && !byte.is_ascii_control() => char::from(byte).to_string(),
        _ => format!("\\u{unit:04x}"),
    };
    text.encode_utf16().map(plain).collect()
}

impl Drive {
    pub fn dropbox_path(&self, file: &str) -> String {
        format!("/{}", self.names(file).join("/"))
    }

    pub async fn ask_dropbox(&self, call: &str, question: &Value) -> Result<Value> {
        let question = question.to_string();
        let request = Request::post(format!("https://api.dropboxapi.com/2/files/{call}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::CONTENT_LENGTH, question.len());
        self.ask(request, question.into()).await
    }

    pub async fn dropbox_cursor(&self) -> Result<String> {
        let path = self.dropbox_path("");
        let question = json!({ "path": if path == "/" { "" } else { &path }, "recursive": true });
        let answer = self.ask_dropbox("list_folder/get_latest_cursor", &question).await?;
        answer["cursor"].as_str().map(str::to_owned).ok_or_else(nonsense)
    }

    /// Dropbox answers as soon as something happens, or after half a minute.
    pub async fn dropbox_news(&self, cursor: &mut String) -> Result<Option<Heard>> {
        let question = json!({ "cursor": cursor, "timeout": 30 }).to_string();
        // Dropbox does not want a key here. The cursor is a secret itself.
        let request = Request::post(LONGPOLL)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::CONTENT_LENGTH, question.len())
            .body(question.into());
        let answer = self.fetch(request).await?.into_body().to_buffer().await?;
        let answer: Value = serde_json::from_slice(&answer.to_bytes()).map_err(|_| nonsense())?;
        if let Some(pause) = answer["backoff"].as_u64() {
            tokio::time::sleep(Duration::from_secs(pause)).await;
        }
        if answer["changes"] != true {
            return Ok(None);
        }
        let above = self.names("").len();
        let mut paths = Vec::new();
        loop {
            let answer = self.ask_dropbox("list_folder/continue", &json!({ "cursor": cursor })).await?;
            for entry in answer["entries"].as_array().into_iter().flatten() {
                let names =
                    entry["path_display"].as_str().unwrap_or_default().split('/').filter(|name| !name.is_empty());
                paths.push(names.skip(above).collect::<Vec<_>>().join("/"));
            }
            *cursor = answer["cursor"].as_str().ok_or_else(nonsense)?.to_owned();
            if answer["has_more"] != true {
                break;
            }
        }
        let found = folders(paths.iter().map(String::as_str).filter(|path| !path.is_empty()));
        Ok((!found.is_empty()).then_some(Heard::Folders(found)))
    }

    /// All of it without a range.
    pub async fn read(&self, file: &str, range: Option<Range<u64>>) -> Result<Pieces> {
        let size = range.as_ref().map(|range| range.end.saturating_sub(range.start));
        if size == Some(0) {
            return Ok(stream::empty().boxed());
        }
        let question = json!({ "path": self.dropbox_path(file) });
        let mut request = content("download", &question).header(header::CONTENT_LENGTH, 0);
        if let Some(range) = &range {
            request = request.header(header::RANGE, format!("bytes={}-{}", range.start, range.end - 1));
        }
        let (about, content) = self.send(request, Buffer::new()).await?.into_parts();
        // Without the right start, the wrong bytes would end up in the file.
        if range.is_some_and(|range| range.start > 0) && about.status != StatusCode::PARTIAL_CONTENT {
            return Err(nonsense());
        }
        Ok(pieces(content, size))
    }

    /// The file as it is now, and the name of its version.
    async fn now(&self, file: &str) -> Result<(Entry, String)> {
        let about = self.ask_dropbox("get_metadata", &json!({ "path": self.dropbox_path(file) })).await?;
        let (Some(size), Some(version)) = (about["size"].as_u64(), about["rev"].as_str()) else {
            return Err(Error::Absent);
        };
        let modified = time(&about["client_modified"]);
        let mark = Some(Mark::time(size, modified));
        Ok((Entry { name: name(file).to_owned(), folder: false, size, modified, mark }, version.to_owned()))
    }

    pub async fn save(&self, file: &str, expect: &Expect, source: &Source, progress: &Progress) -> Result<()> {
        let found = if *expect == Expect::Absent && source.size() <= WORTH_ASKING {
            Err(Error::Absent)
        } else {
            self.now(file).await
        };
        let version = found.as_ref().ok().map(|(_, version)| version.clone());
        expect.check(found.map(|(entry, _)| entry))?;
        let mode = version.map_or_else(|| json!("add"), |version| json!({ ".tag": "update", "update": version }));
        let commit = json!({
            "path": self.dropbox_path(file), "mode": mode, "autorename": false, "strict_conflict": true, "mute": true,
        });
        let sent = self.with(Extra { progress: progress.clone(), ..Extra::default() }).upload(&commit, source).await;
        sent.map_err(|error| expect.meant(error))
    }

    /// Nobody sees anything of a big file before its last piece is there.
    async fn upload(&self, commit: &Value, source: &Source) -> Result<()> {
        let all = source.content();
        if all.len() <= PIECE {
            return self.hand_over("upload", commit, all.clone()).await.map(|_| ());
        }
        let begun = self.hand_over("upload_session/start", &json!({}), all.slice(..PIECE)).await?;
        let session = begun["session_id"].as_str().ok_or_else(nonsense)?;
        let mut at = PIECE;
        while all.len() - at > PIECE {
            let question = json!({ "cursor": { "session_id": session, "offset": at } });
            self.hand_over("upload_session/append_v2", &question, all.slice(at..at + PIECE)).await?;
            at += PIECE;
        }
        let question = json!({ "cursor": { "session_id": session, "offset": at }, "commit": commit });
        self.hand_over("upload_session/finish", &question, all.slice(at..)).await.map(|_| ())
    }

    async fn hand_over(&self, call: &str, question: &Value, piece: Bytes) -> Result<Value> {
        let request = content(call, question)
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::CONTENT_LENGTH, piece.len());
        self.ask(request, piece.into()).await
    }
}

/// Dropbox has one status for everything that is wrong with a file, and says in the answer what it is.
pub fn problem(answer: &[u8]) -> Error {
    let answer: Value = serde_json::from_slice(answer).unwrap_or_default();
    let why = answer["error_summary"].as_str().unwrap_or_default();
    let is = |name: &str| why.split('/').any(|part| part.trim_matches('.').ends_with(name));
    // Everything about the pieces of a big file has another beginning.
    if (is("not_found") || is("not_file")) && why.starts_with("path") {
        Error::Absent
    } else if ["not_found", "incorrect_offset", "closed"].into_iter().any(is) {
        interrupted()
    } else if is("conflict") {
        Error::Changed
    } else if is("insufficient_space") {
        Error::Full
    } else if is("disallowed_name") || is("malformed_path") {
        Error::Refused("this name is not allowed there".to_owned())
    } else if is("too_many_write_operations") || is("in_progress") {
        Error::Unreachable("the service is busy".to_owned())
    } else {
        Error::Refused("the service does not allow this".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_is_plain_in_a_header() {
        let question = json!({ "path": "/Grüsse 🎄 \"1\"\u{7f}.txt" }).to_string();
        let header = plain(&question);
        assert_eq!(header, r#"{"path":"/Gr\u00fcsse \ud83c\udf84 \"1\"\u007f.txt"}"#);
        assert_eq!(serde_json::from_str::<Value>(&header).unwrap(), serde_json::from_str::<Value>(&question).unwrap());
    }

    #[test]
    fn what_dropbox_says_is_understood() {
        let problem = |why: &str| problem(json!({ "error_summary": why }).to_string().as_bytes());
        for absent in ["path/not_found/..", "path/not_file/", "path_lookup/not_found/."] {
            assert_eq!(problem(absent), Error::Absent, "{absent}");
        }
        assert_eq!(problem("path/conflict/file/..."), Error::Changed);
        assert_eq!(problem("path/team_folder_insufficient_space/"), Error::Full);
        for later in [
            "path/too_many_write_operations/.",
            "in_progress/",
            "not_found/..",
            "lookup_failed/not_found/",
            "lookup_failed/closed/",
        ] {
            assert!(matches!(problem(later), Error::Unreachable(_)), "{later}");
        }
        for other in ["path/disallowed_name/", "path/no_write_permission/", ""] {
            assert!(matches!(problem(other), Error::Refused(_)), "{other}");
        }
    }
}
