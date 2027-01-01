//! Earlier versions of a file, where the server keeps them anyway.

use std::{fmt, time::SystemTime};

use futures_util::{StreamExt, TryStreamExt};
use http::{Method, StatusCode, header};
use opendal::{HttpTransporter, Operator, services};
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::{Error, PATIENCE, Pieces, Result, http as way};

/// Nobody reads a longer list. The newest ones are in it.
const SHOWN: usize = 100;
/// What comes before the name of the account in the address of a Nextcloud.
pub(crate) const FILES: &str = "/remote.php/dav/files/";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    /// What the server calls it.
    pub id: String,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

/// The newest first.
pub(crate) fn sorted(mut versions: Vec<Version>) -> Vec<Version> {
    versions.sort_by_key(|version| std::cmp::Reverse(version.modified));
    versions.truncate(SHOWN);
    versions
}

pub(crate) async fn pieces(reader: opendal::Reader, size: u64) -> Result<Pieces> {
    Ok(reader.into_bytes_stream(0..size).await?.map_err(Error::from).boxed())
}

/// A Nextcloud keeps them in a second tree next to the files, below the number of the file.
#[derive(Clone)]
pub struct History {
    http: reqwest::Client,
    /// The folder of the location.
    files: Url,
    user: String,
    password: String,
    tree: Operator,
    account: String,
}

impl fmt::Debug for History {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("History")
    }
}

impl History {
    /// Nothing if this is not the address of a Nextcloud.
    pub fn new(address: &str, folder: &str, user: &str, password: &str) -> Result<Option<Self>> {
        let Some((top, rest)) = address.split_once(FILES) else { return Ok(None) };
        let account = rest.split('/').next().unwrap_or_default();
        let account = percent_decode_str(account).decode_utf8_lossy().into_owned();
        // It becomes a part of a path, and has to stay one.
        if account.is_empty() || account.contains('/') || matches!(account.as_str(), "." | "..") {
            return Ok(None);
        }
        let mut files = Url::parse(address).map_err(|_| Error::Address("this is not an address".to_owned()))?;
        extend(&mut files, folder)?;
        let endpoint = format!("{top}/remote.php/dav");
        let tree = Operator::new(services::Webdav::default().endpoint(&endpoint).username(user).password(password))?;
        let context = tree.base_context().with_http_transport(HttpTransporter::new(way::Transport::new(None)?));
        let tree = tree.with_context(context);
        let (user, password) = (user.to_owned(), password.to_owned());
        Ok(Some(Self { http: way::careful()?, files, user, password, tree, account }))
    }

    /// The number of a file stays the same when it moves.
    async fn number(&self, file: &str) -> Result<String> {
        const QUESTION: &str = r#"<?xml version="1.0"?><d:propfind xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns"><d:prop><oc:fileid/></d:prop></d:propfind>"#;
        let mut url = self.files.clone();
        extend(&mut url, file)?;
        let method = Method::from_bytes(b"PROPFIND").map_err(|error| Error::Here(error.to_string()))?;
        let request = self.http.request(method, url).basic_auth(&self.user, Some(&self.password)).timeout(PATIENCE);
        let request = request.header("Depth", "0").header(header::CONTENT_TYPE, "application/xml").body(QUESTION);
        let (status, body) = way::small(request).await?;
        match status {
            StatusCode::MULTI_STATUS => {}
            StatusCode::NOT_FOUND => return Err(Error::Absent),
            StatusCode::UNAUTHORIZED => return Err(Error::Login),
            status => return Err(Error::Refused(format!("the server answers with {status}"))),
        }
        number(&String::from_utf8_lossy(&body)).ok_or_else(none)
    }

    async fn folder(&self, file: &str) -> Result<String> {
        Ok(format!("versions/{}/versions/{}/", self.account, self.number(file).await?))
    }

    /// `now` is the time of the file as it is, because the list contains that one as well.
    pub async fn list(&self, file: &str, now: Option<SystemTime>) -> Result<Vec<Version>> {
        let folder = self.folder(file).await?;
        let mut found = self.tree.lister(&folder).await?;
        let mut versions = Vec::new();
        while let Some(entry) = found.try_next().await? {
            let about = entry.metadata();
            let modified = about.last_modified().map(Into::into);
            if about.is_file() && modified != now {
                versions.push(Version { id: entry.name().to_owned(), size: about.content_length(), modified });
            }
        }
        Ok(sorted(versions))
    }

    pub async fn stream(&self, file: &str, version: &Version) -> Result<Pieces> {
        let path = format!("{}{}", self.folder(file).await?, version.id);
        pieces(self.tree.reader(&path).await?, version.size).await
    }
}

pub(crate) fn none() -> Error {
    Error::Refused("this storage keeps no earlier versions".to_owned())
}

fn extend(url: &mut Url, path: &str) -> Result<()> {
    let mut segments = url.path_segments_mut().map_err(|()| Error::Address("this is not an address".to_owned()))?;
    segments.pop_if_empty().extend(path.split('/').filter(|name| !name.is_empty()));
    Ok(())
}

/// Nothing else in the answer is of interest, so it is not worth reading all of it.
fn number(answer: &str) -> Option<String> {
    let (_, rest) = answer.split_once("fileid>")?;
    let (number, _) = rest.split_once('<')?;
    let number = number.trim();
    (!number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())).then(|| number.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_number_is_a_number() {
        assert_eq!(number("<d:prop><oc:fileid>4711</oc:fileid></d:prop>").as_deref(), Some("4711"));
        for wrong in ["<oc:fileid/>", "<oc:fileid></oc:fileid>", "<oc:fileid>../7</oc:fileid>", ""] {
            assert_eq!(number(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_account_is_a_part_of_the_address() {
        let history = |address| History::new(address, "/", "anna", "").unwrap();
        let found = history("https://example.ch/cloud/remote.php/dav/files/Anna%20M%C3%BCller/Work").unwrap();
        assert_eq!(found.account, "Anna Müller");
        for other in [
            "https://example.ch/dav",
            "https://example.ch/remote.php/dav/files/",
            "https://example.ch/remote.php/dav/files/..%2F..",
        ] {
            assert!(history(other).is_none(), "{other}");
        }
        let mut url = found.files;
        extend(&mut url, "/A & B/100%.txt").unwrap();
        assert!(url.path().ends_with("/Work/A%20&%20B/100%25.txt"), "{url}");
    }
}
