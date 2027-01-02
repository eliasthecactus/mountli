//! Folders of a Nextcloud that knows locks.
//!
//! There, a file gets a new mark whenever somebody locks it or gives it back, although its content stays the same. For
//! Mountli, that would look like a new version: everybody who opens a document would be in conflict with themselves. So
//! the marks from here also say something about the content, see [`Mark::with_content`].

use std::time::{Duration, UNIX_EPOCH};

use http::StatusCode;
use quick_xml::{Reader, events::Event};
use sha1::{Digest, Sha1};

use crate::{Entry, Error, Mark, Result, http as way, properties::Properties};

const WANTED: &str =
    "<d:resourcetype/><d:getcontentlength/><d:getlastmodified/><d:getetag/><nc:upload_time/><oc:checksums/>";
/// About a hundred thousand files in one folder.
const LONGEST: usize = 128 << 20;
/// A server needs a while to put together the list of a big folder.
const LONG: Duration = Duration::from_secs(120);

pub async fn list(server: &Properties, folder: &str) -> Result<Vec<Entry>> {
    let mut found = ask(server, &format!("{}/", folder.trim_end_matches('/')), "1").await?;
    // The folder itself is in the list as well. Its address is the start of all others.
    let own = found.iter().enumerate().min_by_key(|(_, (path, _))| path.len()).map(|(at, _)| at);
    let (_, own) = found.swap_remove(own.ok_or_else(unclear)?);
    if !own.folder {
        return Err(Error::Absent);
    }
    Ok(found.into_iter().map(|(_, entry)| entry).collect())
}

pub async fn look(server: &Properties, path: &str) -> Result<Entry> {
    let (_, entry) = ask(server, path, "0").await?.pop().ok_or_else(unclear)?;
    Ok(entry)
}

fn unclear() -> Error {
    Error::Unreachable("the answer cannot be understood".to_owned())
}

async fn ask(server: &Properties, path: &str, depth: &str) -> Result<Vec<(String, Entry)>> {
    let answer = server.question(path, WANTED, depth)?.timeout(LONG).send().await.map_err(way::lost)?;
    match answer.status() {
        StatusCode::MULTI_STATUS => entries(&way::read_up_to(answer, LONGEST).await?),
        StatusCode::NOT_FOUND => Err(Error::Absent),
        StatusCode::UNAUTHORIZED => Err(Error::Login),
        StatusCode::FORBIDDEN => Err(Error::Refused("no permission".to_owned())),
        // For example while somebody updates it.
        status => Err(Error::Unreachable(format!("the server answered with {}", status.as_u16()))),
    }
}

#[derive(Default)]
struct About {
    path: String,
    folder: bool,
    size: u64,
    modified: Option<u64>,
    mark: String,
    /// When somebody has uploaded it. Neither a lock nor another name changes this.
    uploaded: String,
    /// What a program has said about the content that it uploaded.
    sums: String,
}

impl About {
    fn entry(self) -> (String, Entry) {
        let path = self.path.trim_end_matches('/').to_owned();
        let name = path.rsplit('/').next().unwrap_or_default();
        let content = (!self.uploaded.is_empty()).then(|| {
            let about = (self.size, self.modified, &self.uploaded, &self.sums);
            Sha1::digest(format!("{about:?}"))[..8].iter().map(|byte| format!("{byte:02x}")).collect::<String>()
        });
        let modified = self.modified.map(|seconds| UNIX_EPOCH + Duration::from_secs(seconds));
        let mark = match content {
            Some(content) => Mark::server(&self.mark).map(|mark| mark.with_content(&content)),
            None => Mark::server(&self.mark),
        };
        let entry = Entry {
            name: percent_encoding::percent_decode_str(name).decode_utf8_lossy().into_owned(),
            folder: self.folder,
            size: if self.folder { 0 } else { self.size },
            modified,
            mark: if self.folder { None } else { Some(mark.unwrap_or_else(|| Mark::time(self.size, modified))) },
        };
        (path, entry)
    }
}

/// Every file with its path, as the server writes it. An answer that ends too early is an error: what is missing in a
/// list would look deleted.
fn entries(answer: &[u8]) -> Result<Vec<(String, Entry)>> {
    let answer = std::str::from_utf8(answer).map_err(|_| unclear())?;
    let mut reader = Reader::from_str(answer);
    let (mut all, mut path, mut text) = (Vec::new(), Vec::<String>::new(), String::new());
    let (mut now, mut complete) = (About::default(), false);
    loop {
        match reader.read_event().map_err(|_| unclear())? {
            Event::Start(start) => {
                path.push(start.local_name().as_ref().to_owned());
                text.clear();
            }
            Event::Empty(empty) => now.folder |= empty.local_name().as_ref() == "collection",
            Event::Text(piece) => text.push_str(&piece),
            Event::GeneralRef(name) => match &*name {
                "amp" => text.push('&'),
                "lt" => text.push('<'),
                "gt" => text.push('>'),
                "quot" => text.push('"'),
                "apos" => text.push('\''),
                _ => text.extend(name.resolve_char_ref().ok().flatten()),
            },
            Event::End(_) => {
                let name = path.pop().unwrap_or_default();
                let said = text.trim();
                match (path.last().map(String::as_str).unwrap_or_default(), name.as_str()) {
                    ("response", "href") => now.path = said.to_owned(),
                    ("resourcetype", "collection") => now.folder = true,
                    ("prop", "getcontentlength") => now.size = said.parse().unwrap_or(now.size),
                    ("prop", "getetag") if !said.is_empty() => now.mark = said.to_owned(),
                    ("prop", "getlastmodified") if !said.is_empty() => {
                        let time = httpdate::parse_http_date(said).ok();
                        now.modified = time.and_then(|time| Some(time.duration_since(UNIX_EPOCH).ok()?.as_secs()));
                    }
                    ("prop", "upload_time") if !said.is_empty() => now.uploaded = said.to_owned(),
                    ("checksums", "checksum") => now.sums.push_str(said),
                    ("multistatus", "response") => all.push(std::mem::take(&mut now).entry()),
                    ("", "multistatus") => complete = true,
                    _ => {}
                }
                text.clear();
            }
            Event::Eof if complete => return Ok(all),
            Event::Eof => return Err(unclear()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(mark: &str, size: u64, uploaded: &str) -> String {
        format!(
            r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns" xmlns:nc="http://nextcloud.org/ns">
<d:response><d:href>/nc/remote.php/dav/files/anna/Work/</d:href><d:propstat><d:prop>
<d:resourcetype><d:collection/></d:resourcetype><d:getlastmodified>Sat, 02 Jan 2027 10:00:00 GMT</d:getlastmodified>
<d:getetag>&quot;65f&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
<d:propstat><d:prop><d:getcontentlength/><oc:checksums/></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>
</d:response><d:response><d:href>/nc/remote.php/dav/files/anna/Work/Gr%c3%bcsse%20%26%20Co.docx</d:href><d:propstat>
<d:prop><d:resourcetype/><d:getcontentlength>{size}</d:getcontentlength>
<d:getlastmodified>Sat, 02 Jan 2027 10:00:00 GMT</d:getlastmodified><d:getetag>&quot;{mark}&quot;</d:getetag>
<nc:upload_time>{uploaded}</nc:upload_time><oc:checksums><oc:checksum>SHA1:ab</oc:checksum></oc:checksums></d:prop>
<d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#
        )
    }

    fn file(answer: &str) -> Entry {
        entries(answer.as_bytes()).unwrap().remove(1).1
    }

    #[test]
    fn a_folder_is_understood() {
        let found = entries(answer("abc", 12, "1798900000").as_bytes()).unwrap();
        let (path, folder) = &found[0];
        assert_eq!((path.as_str(), folder.folder), ("/nc/remote.php/dav/files/anna/Work", true));
        let file = &found[1].1;
        assert_eq!((file.name.as_str(), file.folder, file.size), ("Grüsse & Co.docx", false, 12));
        assert_eq!(file.modified, Some(UNIX_EPOCH + Duration::from_secs(1_798_884_000)));
        assert_eq!(file.mark.as_ref().unwrap().quoted(), "\"abc\"");
    }

    #[test]
    fn a_lock_is_no_new_version() {
        let mark = |mark, size, uploaded| file(&answer(mark, size, uploaded)).mark.unwrap();
        let first = mark("abc", 12, "1798900000");
        assert!(mark("def", 12, "1798900000").same(&first), "only locked");
        assert!(!mark("def", 12, "1798900001").same(&first), "the same size and time, and uploaded again");
        assert!(!mark("def", 13, "1798900000").same(&first));
        // An older server does not say when that was. Then only its own mark counts.
        assert!(!mark("def", 12, "").same(&mark("abc", 12, "")));
        assert!(mark("abc", 12, "").same(&first) && first.same(&Mark::server("\"abc\"").unwrap()));
    }

    #[test]
    fn half_an_answer_is_not_a_list() {
        let whole = answer("abc", 12, "1");
        for end in [0, 10, whole.len() / 2, whole.len() - 20] {
            assert!(entries(&whole.as_bytes()[..end]).is_err(), "{end}");
        }
        assert!(entries(b"<html><body>Maintenance</body></html>").is_err());
    }
}
