//! Earlier versions of a file, where the server keeps them anyway.

use std::{fmt, time::SystemTime};

use futures_util::{StreamExt, TryStreamExt};
use opendal::{HttpTransporter, Operator, services};
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};

use crate::{Error, Pieces, Result, http as way, properties::Properties};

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

/// The server, the name of the account, and the rest of the address, if it is the one of a Nextcloud.
pub(crate) fn account(address: &str) -> Option<(&str, String, &str)> {
    let (top, rest) = address.split_once(FILES)?;
    let (account, rest) = rest.split_once('/').unwrap_or((rest, ""));
    let account = percent_decode_str(account).decode_utf8_lossy().into_owned();
    // It becomes a part of a path, and has to stay one.
    let fits = !account.is_empty() && !account.contains('/') && !matches!(account.as_str(), "." | "..");
    fits.then_some((top, account, rest))
}

/// A Nextcloud keeps them in a second tree next to the files, below the number of the file.
#[derive(Clone)]
pub struct History {
    files: Properties,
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
    pub fn new(address: &str, files: &Properties, user: &str, password: &str) -> Result<Option<Self>> {
        let Some((top, account, _)) = account(address) else { return Ok(None) };
        let endpoint = format!("{top}/remote.php/dav");
        let tree = Operator::new(services::Webdav::default().endpoint(&endpoint).username(user).password(password))?;
        let context = tree.base_context().with_http_transport(HttpTransporter::new(way::Transport::new(None)?));
        let tree = tree.with_context(context);
        Ok(Some(Self { files: files.clone(), tree, account }))
    }

    async fn folder(&self, file: &str) -> Result<String> {
        let number = self.files.number(file).await?.ok_or_else(none)?;
        Ok(format!("versions/{}/versions/{number}/", self.account))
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

#[cfg(test)]
mod tests {
    use mountli_testserver::password;

    use super::*;

    #[test]
    fn the_account_is_a_part_of_the_address() {
        let history = |address| {
            let files = Properties::new(address, "/", "anna", &password()).unwrap();
            History::new(address, &files, "anna", &password()).unwrap()
        };
        let found = history("https://example.ch/cloud/remote.php/dav/files/Anna%20M%C3%BCller/Work").unwrap();
        assert_eq!(found.account, "Anna Müller");
        for other in [
            "https://example.ch/dav",
            "https://example.ch/remote.php/dav/files/",
            "https://example.ch/remote.php/dav/files/..%2F..",
        ] {
            assert!(history(other).is_none(), "{other}");
        }
    }
}
