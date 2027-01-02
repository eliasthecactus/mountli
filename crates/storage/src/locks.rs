//! Locks of a WebDAV server. They tell everybody else that somebody has a document open.
//!
//! A lock ends by itself when nobody renews it. So a device that is switched off in the middle of a document keeps
//! nobody out for long.

use std::{
    collections::{HashMap, HashSet},
    fmt,
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use http::{HeaderMap, Method, StatusCode, header};
use quick_xml::{Reader, events::Event};

use crate::{
    Error, PATIENCE, Result, http as way,
    properties::{Properties, method},
};

/// A lock has to be renewed before this time is over.
pub const LASTS: Duration = Duration::from_secs(300);
/// A longer answer is not read. Then the folder is shown without this knowledge.
const LONGEST: usize = 8 << 20;
const WANTED: &str = "<d:lockdiscovery/><nc:lock/><nc:lock-owner/><nc:lock-owner-displayname/><nc:lock-owner-type/>";

pub struct Locks {
    server: Properties,
    /// Whether the server knows locks, once it has said so.
    offered: Mutex<Option<bool>>,
    /// The locks of this device: the path and the secret that belongs to it.
    mine: Mutex<HashMap<String, String>>,
    /// Those that came with an empty file, which has to go again.
    fresh: Mutex<HashSet<String>>,
}

impl fmt::Debug for Locks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Locks")
    }
}

/// A server with a problem of its own says nothing about the file.
async fn answered(request: reqwest::RequestBuilder) -> Result<(StatusCode, Vec<u8>)> {
    match way::small(request).await? {
        (status, _) if status.is_server_error() => {
            Err(Error::Unreachable(format!("the server answered with {}", status.as_u16())))
        }
        answer => Ok(answer),
    }
}

impl Locks {
    pub fn new(server: Properties) -> Self {
        Self { server, offered: Mutex::default(), mine: Mutex::default(), fresh: Mutex::default() }
    }

    pub async fn offered(&self) -> Result<bool> {
        if let Some(known) = *self.offered.lock().unwrap_or_else(PoisonError::into_inner) {
            return Ok(known);
        }
        let request = self.server.request(Method::OPTIONS, "")?.timeout(PATIENCE);
        let answer = request.send().await.map_err(way::lost)?;
        if answer.status() == StatusCode::UNAUTHORIZED {
            return Err(Error::Login);
        }
        let known = answer.status().is_success() && has_class_two(answer.headers());
        *self.offered.lock().unwrap_or_else(PoisonError::into_inner) = Some(known);
        Ok(known)
    }

    /// What the server wants to see before it changes a locked file.
    pub fn token(&self, file: &str) -> Option<String> {
        self.mine.lock().unwrap_or_else(PoisonError::into_inner).get(file).cloned()
    }

    pub fn remember(&self, file: &str, token: &str) {
        self.mine.lock().unwrap_or_else(PoisonError::into_inner).insert(file.to_owned(), token.to_owned());
    }

    fn fresh(&self) -> MutexGuard<'_, HashSet<String>> {
        self.fresh.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// This device has written into the file, so it is not the empty one any more.
    pub fn filled(&self, file: &str) {
        self.fresh().remove(file);
    }

    fn forget(&self, file: &str) -> Option<String> {
        self.fresh().remove(file);
        self.mine.lock().unwrap_or_else(PoisonError::into_inner).remove(file)
    }

    /// Everything that this device has locked in a folder, or this one file.
    fn below(&self, path: &str) -> Vec<String> {
        let folder = format!("{}/", path.trim_end_matches('/'));
        let mine = self.mine.lock().unwrap_or_else(PoisonError::into_inner);
        mine.keys().filter(|file| *file == path || file.starts_with(&folder)).cloned().collect()
    }

    /// Takes the lock of a file, or renews it. Without an answer in it, the server has no locks.
    pub async fn lock(&self, file: &str) -> Result<Option<String>> {
        if !self.offered().await? {
            return Ok(None);
        }
        if let Some(token) = self.renew(file).await? {
            if !self.fresh().contains(file) {
                return Ok(Some(token));
            }
            self.take_back(file, &token).await?;
            return Err(Error::Absent);
        }
        let owner = escaped(self.server.user());
        let wish = format!(
            r#"<?xml version="1.0"?><d:lockinfo xmlns:d="DAV:"><d:lockscope><d:exclusive/></d:lockscope><d:locktype><d:write/></d:locktype><d:owner>{owner}</d:owner></d:lockinfo>"#
        );
        let request = self.ask_for(file)?.header("Depth", "0").header(header::CONTENT_TYPE, "application/xml");
        let answer = request.body(wish).send().await.map_err(way::lost)?;
        let (status, headers) = (answer.status(), answer.headers().clone());
        let body = way::read(answer).await?;
        match status {
            StatusCode::OK | StatusCode::CREATED => {
                let header = headers.get("lock-token").and_then(|token| token.to_str().ok()).map(bare);
                let token = header.or_else(|| locks(&body).into_iter().find_map(|found| found.token));
                let Some(token) = token.filter(|token| fits(token)) else { return Ok(None) };
                self.remember(file, &token);
                if status == StatusCode::CREATED {
                    // Somebody has just moved or deleted the file, and the server made an empty one for the lock.
                    self.fresh().insert(file.to_owned());
                    self.take_back(file, &token).await?;
                    return Err(Error::Absent);
                }
                Ok(Some(token))
            }
            StatusCode::LOCKED => Err(Error::Locked(self.who(file).await)),
            StatusCode::NOT_FOUND | StatusCode::CONFLICT => Err(Error::Absent),
            StatusCode::UNAUTHORIZED => Err(Error::Login),
            status if status.is_server_error() && status != StatusCode::NOT_IMPLEMENTED => {
                Err(Error::Unreachable(format!("the server answered with {}", status.as_u16())))
            }
            // Some servers say that they know locks and then take none, for example where somebody may only read.
            _ => Ok(None),
        }
    }

    /// Deletes the empty file that came with a lock. Nobody else can have written into it, because the lock is still
    /// there. If it is not empty, the server means something else by its answer, and the file stays. Without an answer,
    /// whoever asks for this lock the next time, or gives it back, tries this again.
    async fn take_back(&self, file: &str, token: &str) -> Result<()> {
        let (_, about) = answered(self.server.question(file, "<d:getcontentlength/>", "0")?).await?;
        if String::from_utf8_lossy(&about).contains("getcontentlength>0<") {
            let request = self.server.request(Method::DELETE, file)?.timeout(PATIENCE);
            if answered(request.header("If", format!("(<{token}>)"))).await?.0.is_success() {
                self.forget(file);
                return Ok(());
            }
        }
        self.give_back(file).await
    }

    async fn renew(&self, file: &str) -> Result<Option<String>> {
        let Some(token) = self.token(file) else { return Ok(None) };
        let request = self.ask_for(file)?.header("If", format!("(<{token}>)"));
        if way::small(request).await?.0.is_success() {
            return Ok(Some(token));
        }
        // It has run out, or it went away when the file was replaced.
        self.forget(file);
        Ok(None)
    }

    /// Whether the lock of this device is still there. Without an answer, it may be.
    pub async fn lasts(&self, file: &str) -> bool {
        !matches!(self.renew(file).await, Ok(None))
    }

    fn ask_for(&self, file: &str) -> Result<reqwest::RequestBuilder> {
        let request = self.server.request(method("LOCK")?, file)?.timeout(PATIENCE);
        Ok(request.header("Timeout", format!("Second-{}", LASTS.as_secs())))
    }

    /// Gives the lock back. If the server does not hear that, it ends by itself a little later.
    pub async fn unlock(&self, file: &str) -> Result<()> {
        match self.token(file).filter(|_| self.fresh().contains(file)) {
            Some(token) => self.take_back(file, &token).await,
            None => self.give_back(file).await,
        }
    }

    async fn give_back(&self, file: &str) -> Result<()> {
        let Some(token) = self.forget(file) else { return Ok(()) };
        let request = self.server.request(method("UNLOCK")?, file)?.timeout(PATIENCE);
        way::small(request.header("Lock-Token", format!("<{token}>"))).await.map(drop)
    }

    /// Something with this path is about to move or to go.
    pub async fn release(&self, path: &str) {
        for file in self.below(path) {
            let _ = self.unlock(&file).await;
        }
    }

    /// Who has locked this file, or nothing if the server does not say it.
    pub async fn who(&self, file: &str) -> String {
        let found = self.ask(file, "0").await.unwrap_or_default();
        found.into_iter().find_map(|found| found.who).unwrap_or_default()
    }

    /// The files in a folder that others have locked, and who that is.
    pub async fn taken(&self, folder: &str) -> Result<HashMap<String, String>> {
        if !self.offered().await? {
            return Ok(HashMap::new());
        }
        let found = self.ask(&format!("{}/", folder.trim_end_matches('/')), "1").await?;
        let mine: Vec<_> = self.mine.lock().unwrap_or_else(PoisonError::into_inner).values().cloned().collect();
        let others = found.into_iter().filter(|found| !found.token.as_ref().is_some_and(|token| mine.contains(token)));
        Ok(others.filter_map(|found| Some((found.name, found.who?))).collect())
    }

    async fn ask(&self, path: &str, depth: &str) -> Result<Vec<Found>> {
        let answer = self.server.question(path, WANTED, depth)?.send().await.map_err(way::lost)?;
        match answer.status() {
            StatusCode::MULTI_STATUS => {
                let mut found = locks(&way::read_up_to(answer, LONGEST).await?);
                // The name of the account, and not of somebody else with the same name to show.
                found.retain(|found| !(found.by_person && found.account.as_deref() == Some(self.server.user())));
                Ok(found)
            }
            StatusCode::NOT_FOUND => Err(Error::Absent),
            StatusCode::UNAUTHORIZED => Err(Error::Login),
            status => Err(Error::Refused(format!("the server answers with {status}"))),
        }
    }
}

/// Class 2 stands for locks.
fn has_class_two(headers: &HeaderMap) -> bool {
    let classes = headers.get_all("dav").iter().filter_map(|value| value.to_str().ok());
    classes.flat_map(|value| value.split(',')).any(|class| class.trim() == "2")
}

fn bare(token: &str) -> String {
    token.trim().trim_start_matches('<').trim_end_matches('>').to_owned()
}

/// It goes into a header, and comes from the server.
fn fits(token: &str) -> bool {
    !token.is_empty() && token.len() < 1_000 && token.bytes().all(|byte| byte.is_ascii_graphic() && byte != b'>')
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// A file with a lock.
#[derive(Debug, Default, PartialEq, Eq)]
struct Found {
    name: String,
    /// Empty if there is a lock, and the server does not say whose.
    who: Option<String>,
    token: Option<String>,
    account: Option<String>,
    /// A person has locked it on the page of a Nextcloud. Then they can still change it from everywhere.
    by_person: bool,
}

/// Reads only what has a lock. Everything else in the answer is passed over.
fn locks(answer: &[u8]) -> Vec<Found> {
    let answer = String::from_utf8_lossy(answer);
    let mut reader = Reader::from_str(&answer);
    let (mut all, mut path, mut text) = (Vec::new(), Vec::<String>::new(), String::new());
    let (mut now, mut locked, mut shown) = (Found::default(), false, None);
    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(start) => {
                path.push(start.local_name().as_ref().to_owned());
                let around = path.len().checked_sub(2).and_then(|at| path.get(at)).map(String::as_str);
                // The name of somebody may be wrapped once more.
                if around != Some("owner") {
                    text.clear();
                }
            }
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
                let around = path.last().map(String::as_str).unwrap_or_default();
                let said = text.trim();
                match (around, name.as_str()) {
                    ("response", "href") => {
                        let last = said.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
                        now.name = percent_encoding::percent_decode_str(last).decode_utf8_lossy().into_owned();
                    }
                    (_, "activelock") => locked = true,
                    ("activelock", "owner") => now.who = Some(said.to_owned()),
                    ("locktoken", "href") => now.token = Some(bare(said)),
                    ("prop", "lock") => locked |= matches!(said, "1" | "true"),
                    ("prop", "lock-owner") => now.account = Some(said.to_owned()).filter(|said| !said.is_empty()),
                    ("prop", "lock-owner-displayname") => {
                        shown = Some(said.to_owned()).filter(|said| !said.is_empty());
                    }
                    ("prop", "lock-owner-type") => now.by_person = said == "0",
                    ("multistatus", "response") | ("", "prop") => {
                        let found = std::mem::take(&mut now);
                        // The name that people know comes first, and then what the program has written.
                        let who = shown.take().or(found.who).or_else(|| found.account.clone()).unwrap_or_default();
                        if std::mem::take(&mut locked) {
                            all.push(Found { who: Some(who), ..found });
                        }
                    }
                    _ => {}
                }
                if around != "owner" {
                    text.clear();
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str, who: &str, token: Option<&str>) -> Found {
        let (who, token) = (Some(who.to_owned()), token.map(str::to_owned));
        Found { name: name.to_owned(), who, token, ..Found::default() }
    }

    #[test]
    fn a_lock_of_apache_is_understood() {
        let answer = br#"<?xml version="1.0" encoding="utf-8"?>
<D:multistatus xmlns:D="DAV:" xmlns:ns0="DAV:">
<D:response><D:href>/Work/</D:href><D:propstat><D:prop><D:lockdiscovery/></D:prop></D:propstat></D:response>
<D:response xmlns:lp1="DAV:"><D:href>/Work/Gr%c3%bcsse%20%26%20Co.docx</D:href><D:propstat><D:prop><D:lockdiscovery>
<D:activelock><D:locktype><D:write/></D:locktype><D:lockscope><D:exclusive/></D:lockscope><D:depth>0</D:depth>
<ns0:owner xmlns:ns0="DAV:"><ns0:href>Anna &amp; Ben</ns0:href></ns0:owner><D:timeout>Second-290</D:timeout>
<D:locktoken><D:href>opaquelocktoken:5f2a</D:href></D:locktoken></D:activelock></D:lockdiscovery></D:prop>
<D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>"#;
        assert_eq!(locks(answer), [found("Grüsse & Co.docx", "Anna & Ben", Some("opaquelocktoken:5f2a"))]);
    }

    #[test]
    fn a_nextcloud_says_who_it_is() {
        let file = |name: &str, lock: &str, account: &str, shown: &str, kind: &str| {
            format!(
                "<d:response><d:href>/remote.php/dav/files/ben/{name}</d:href><d:propstat><d:prop><d:lockdiscovery/>\
                 <nc:lock>{lock}</nc:lock><nc:lock-owner>{account}</nc:lock-owner>\
                 <nc:lock-owner-displayname>{shown}</nc:lock-owner-displayname>\
                 <nc:lock-owner-type>{kind}</nc:lock-owner-type></d:prop></d:propstat></d:response>"
            )
        };
        let (free, by_hand, editor) = (
            file("a.txt", "", "", "", ""),
            file("b.txt", "1", "anna", "Anna Muster", "0"),
            file("c.md", "1", "", "Text", "1"),
        );
        let answer = format!("<d:multistatus xmlns:d='DAV:' xmlns:nc='x'>{free}{by_hand}{editor}</d:multistatus>");
        let by_hand =
            Found { account: Some("anna".to_owned()), by_person: true, ..found("b.txt", "Anna Muster", None) };
        assert_eq!(locks(answer.as_bytes()), [by_hand, found("c.md", "Text", None)]);
    }

    #[test]
    fn nonsense_is_no_lock() {
        for nonsense in ["", "<", "<html>locked</html>", "<d:multistatus><d:response><d:activelock>", "\0\0"] {
            assert_eq!(locks(nonsense.as_bytes()), [], "{nonsense}");
        }
        for token in ["", "a b", "a>b", "a\r\nX: y", "ü"] {
            assert!(!fits(token), "{token}");
        }
    }
}
