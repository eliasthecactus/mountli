//! Files on their way into the browser and back.
//!
//! What comes out of a storage was written by somebody else, and could be a web page with a script in it. So it is never
//! shown as a page: a few kinds that cannot contain a script are shown, and everything else is a download. On top of
//! that, the browser is told to treat each of them as a stranger.

use std::{
    io::Write,
    path::{Path as FilePath, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json,
    body::Body,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use futures_util::{StreamExt, stream};
use mountli_engine::Error;
use mountli_files::{Files, Handle, Item};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use serde_json::json;

use crate::{App, problem, random};

const PIECE: u64 = 256 << 10;
/// Strangers get no script, no cookie and no way to anywhere.
const STRANGER: &str = "default-src 'none'; style-src 'unsafe-inline'; sandbox";
/// Everything else is written as `%20` in the name of a download.
const PLAIN: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_');
const UNFINISHED: &str = "from-browser-";
/// Nobody waits for an upload this long.
const ABANDONED: Duration = Duration::from_secs(24 * 60 * 60);
const TIME: &str = "x-modified";

/// What a browser may show. A page, an SVG or a PDF can contain a script, so they are not in the list.
fn kind(name: &str) -> Option<&'static str> {
    let end = name.rsplit_once('.')?.1.to_lowercase();
    Some(match end.as_str() {
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "jpeg" | "jpg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "m4v" | "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        "mp3" => "audio/mpeg",
        "oga" | "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "c" | "conf" | "cpp" | "css" | "csv" | "go" | "h" | "htm" | "html" | "ini" | "java" | "js" | "json" | "kt"
        | "log" | "md" | "php" | "ps1" | "py" | "rb" | "rs" | "sh" | "sql" | "svg" | "swift" | "toml" | "ts"
        | "tsx" | "txt" | "xml" | "yaml" | "yml" => "text/plain; charset=utf-8",
        _ => return None,
    })
}

#[derive(Deserialize)]
pub struct Way {
    /// Shows it instead of saving it.
    #[serde(default)]
    show: bool,
}

pub async fn download(
    State(app): State<App>,
    Path((location, file)): Path<(String, u64)>,
    Query(way): Query<Way>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    if !app.leads_to(&location) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let opened = async {
        let files = app.engine.files(&location)?;
        let item = files.there(file)?;
        let handle = files.open_file(file, false)?;
        Ok::<_, Error>((files, item, handle))
    };
    let (files, item, handle) = match opened.await {
        Ok(opened) => opened,
        Err(error) => return problem(&error),
    };
    let shown = kind(&item.name).filter(|_| way.show);
    if way.show && shown.is_none() {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    let mark = format!("\"{}-{}-{}\"", item.id, item.edition, item.size);
    // Somebody who continues a download gets the rest only if it is still the same file.
    let wanted = headers.get(header::IF_RANGE).is_none_or(|given| given.as_bytes() == mark.as_bytes());
    let part = headers.get(header::RANGE).filter(|_| wanted).and_then(|range| range.to_str().ok());
    let (status, range) = match part.and_then(|range| parse(range, item.size)) {
        None => (StatusCode::OK, 0..item.size),
        Some(Some(range)) => (StatusCode::PARTIAL_CONTENT, range),
        Some(None) => {
            let size = format!("bytes */{}", item.size);
            return (StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, size)]).into_response();
        }
    };
    let way = if shown.is_some() { "inline" } else { "attachment" };
    let name = utf8_percent_encode(&item.name, PLAIN);
    let mut answer = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, shown.unwrap_or("application/octet-stream"))
        .header(header::CONTENT_LENGTH, range.end - range.start)
        .header(header::CONTENT_DISPOSITION, format!("{way}; filename*=UTF-8''{name}"))
        .header(header::CONTENT_SECURITY_POLICY, STRANGER)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, mark);
    if status == StatusCode::PARTIAL_CONTENT {
        let place = format!("bytes {}-{}/{}", range.start, range.end.saturating_sub(1), item.size);
        answer = answer.header(header::CONTENT_RANGE, place);
    }
    let body = if method == Method::HEAD { Body::empty() } else { body(files, handle, range) };
    answer.body(body).unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// Piece by piece, as fast as the browser takes it.
fn body(files: Files, handle: Handle, range: std::ops::Range<u64>) -> Body {
    Body::from_stream(stream::try_unfold((files, handle, range), |(files, handle, rest)| async move {
        if rest.is_empty() {
            return Ok(None);
        }
        let end = rest.end.min(rest.start + PIECE);
        let piece = files.read(&handle, rest.start..end).await?;
        if piece.is_empty() {
            // Less than was promised. The browser has to notice that, so this is no normal end.
            return Err(mountli_storage::Error::Changed);
        }
        let start = rest.start + piece.len() as u64;
        Ok(Some((piece, (files, handle, start..rest.end))))
    }))
}

/// One part, as browsers ask for it. The outer `None` means that the whole file is a good answer.
fn parse(range: &str, size: u64) -> Option<Option<std::ops::Range<u64>>> {
    let (start, end) = range.strip_prefix("bytes=")?.split_once('-')?;
    let number = |text: &str| text.trim().parse::<u64>().ok();
    let found = match (start.trim(), end.trim()) {
        ("", last) => size.saturating_sub(number(last)?)..size,
        (start, "") => number(start)?..size,
        (start, end) => number(start)?..number(end)?.saturating_add(1).min(size),
    };
    Some((found.start < found.end).then_some(found))
}

#[derive(Deserialize)]
pub struct New {
    name: String,
    /// What happens if there is a file with this name: nothing, a new version of it, or a second file.
    #[serde(default)]
    there: There,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum There {
    #[default]
    Ask,
    Replace,
    Both,
}

pub async fn upload(
    State(app): State<App>,
    Path((location, folder)): Path<(String, u64)>,
    Query(new): Query<New>,
    request: Request,
) -> Response {
    if !app.leads_to(&location) {
        return StatusCode::NOT_FOUND.into_response();
    }
    if app.read_only {
        return crate::only_looking();
    }
    let modified = request.headers().get(TIME).and_then(|time| time.to_str().ok()?.parse().ok());
    let modified = modified.map_or_else(SystemTime::now, |time| UNIX_EPOCH + Duration::from_secs(time));
    let files = match app.engine.files(&location) {
        Ok(files) => files,
        Err(error) => return problem(&error),
    };
    match take(&files, folder, &new, modified, request.into_body()).await {
        Ok(Some(item)) => Json(json!({ "id": item.id, "name": item.name })).into_response(),
        Ok(None) => {
            let message = "There is a file with this name.";
            (StatusCode::CONFLICT, Json(json!({ "code": "exists", "message": message }))).into_response()
        }
        Err(error) => problem(&Error::from(error)),
    }
}

/// A connection can break in the middle. So everything arrives next to the files first, and only a complete file becomes
/// one of them.
async fn take(
    files: &Files,
    folder: u64,
    new: &New,
    modified: SystemTime,
    body: Body,
) -> mountli_storage::Result<Option<Item>> {
    let there = match files.find(folder, &new.name).await {
        Ok(item) if item.folder => return Err(mountli_storage::Error::Exists),
        Ok(item) => Some(item),
        Err(mountli_storage::Error::Absent) => None,
        Err(error) => return Err(error),
    };
    if there.is_some() && new.there == There::Ask {
        return Ok(None);
    }
    let here = |error: &dyn std::fmt::Display| mountli_storage::Error::Here(error.to_string());
    let name = random().map_err(|error| here(&error))?;
    sweep(files.dir());
    let arriving = Arriving(files.dir().join(format!("{UNFINISHED}{name}")));
    receive(body, &arriving.0).await?;
    match there.filter(|_| new.there == There::Replace) {
        Some(item) => files.take(item.id, item.edition, &arriving.0, modified).await.map(Some),
        None => {
            let name = files.spare_name(folder, &new.name)?;
            files.add(folder, &name, &arriving.0, modified).await.map(Some)
        }
    }
}

/// What a crash in the middle has left behind.
fn sweep(dir: &FilePath) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten().filter(|entry| entry.file_name().to_string_lossy().starts_with(UNFINISHED)) {
        let age = entry.metadata().and_then(|about| about.modified()).ok().and_then(|time| time.elapsed().ok());
        if age.is_some_and(|age| age > ABANDONED) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

async fn receive(body: Body, to: &FilePath) -> mountli_storage::Result<()> {
    let here = |error: std::io::Error| match error.kind() {
        std::io::ErrorKind::StorageFull => mountli_storage::Error::Full,
        _ => mountli_storage::Error::Here(error.to_string()),
    };
    let mut file = std::fs::File::create(to).map_err(here)?;
    let mut pieces = body.into_data_stream();
    while let Some(piece) = pieces.next().await {
        let piece = piece.map_err(|_| mountli_storage::Error::Unreachable("the browser is gone".to_owned()))?;
        file.write_all(&piece).map_err(here)?;
    }
    Ok(())
}

struct Arriving(PathBuf);

impl Drop for Arriving {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_is_what_was_asked_for() {
        assert_eq!(parse("bytes=0-9", 100), Some(Some(0..10)));
        assert_eq!(parse("bytes=90-", 100), Some(Some(90..100)));
        assert_eq!(parse("bytes=-5", 100), Some(Some(95..100)));
        assert_eq!(parse("bytes=-500", 100), Some(Some(0..100)));
        assert_eq!(parse("bytes=50-5000", 100), Some(Some(50..100)));
        assert_eq!(parse("bytes=100-", 100), Some(None));
        assert_eq!(parse("bytes=9-3", 100), Some(None));
        assert_eq!(parse("bytes=0-0", 0), Some(None));
        for odd in ["bytes=0-1,5-6", "lines=1-2", "bytes=a-b", "bytes", ""] {
            assert_eq!(parse(odd, 100), None, "{odd}");
        }
    }

    #[test]
    fn nothing_with_a_script_is_shown_as_what_it_is() {
        for name in ["page.html", "PICTURE.SVG", "code.js", "feed.xml"] {
            assert_eq!(kind(name), Some("text/plain; charset=utf-8"), "{name}");
        }
        for name in ["paper.pdf", "page.xhtml", "letter.docx", "no end", ".hidden"] {
            assert_eq!(kind(name), None, "{name}");
        }
    }
}
