//! What an extension can ask for, and how that is answered.

use std::{
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use mountli_files::{Files, State, stays_here};
use mountli_storage::Error;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub struct Question {
    /// The number of the location, as the app gives it.
    pub location: String,
    pub ask: Ask,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "camelCase")]
pub enum Ask {
    About {
        id: u64,
    },
    List {
        folder: u64,
    },
    /// The number of the last news.
    Latest,
    News {
        since: u64,
    },
    /// Writes a part of a file into another one, at the same place.
    Fetch {
        id: u64,
        start: u64,
        end: u64,
        to: PathBuf,
    },
    CreateFolder {
        folder: u64,
        name: String,
    },
    Create {
        folder: u64,
        name: String,
        from: PathBuf,
        modified: u64,
    },
    /// Everything that is not empty is changed. `edition` is the content that the system knows.
    Change {
        id: u64,
        edition: u64,
        folder: Option<u64>,
        name: Option<String>,
        from: Option<PathBuf>,
        modified: Option<u64>,
    },
    Delete {
        id: u64,
        edition: u64,
        /// With everything in it.
        all: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "swift", derive(uniffi::Record))]
pub struct Item {
    pub id: u64,
    pub parent: u64,
    pub name: String,
    pub folder: bool,
    pub size: u64,
    /// Milliseconds since 1970.
    pub modified: u64,
    /// Another number means other content.
    pub edition: u64,
    /// Another number means that something else is different.
    pub about: u64,
    pub kept: bool,
    /// The server has it as it is here.
    pub uploaded: bool,
    pub writable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "swift", derive(uniffi::Record))]
pub struct News {
    /// Ask with this the next time.
    pub until: u64,
    pub changed: Vec<Item>,
    pub gone: Vec<u64>,
    /// There is more to ask for.
    pub more: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Reply {
    Item(Item),
    Items(Vec<Item>),
    Number(u64),
    /// Empty if nobody knows any more what happened since then.
    News(Option<News>),
    Done,
}

/// `code` is for programs, `message` for people.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[error("{message}")]
#[cfg_attr(feature = "swift", derive(uniffi::Error))]
pub enum Refusal {
    #[error("{message}")]
    Because { code: String, message: String },
}

impl Refusal {
    pub fn new(code: &str, message: impl ToString) -> Self {
        Self::Because { code: code.to_owned(), message: message.to_string() }
    }

    pub fn code(&self) -> &str {
        let Self::Because { code, .. } = self;
        code
    }
}

impl From<Error> for Refusal {
    fn from(error: Error) -> Self {
        Self::new(error.kind(), error)
    }
}

/// How long a program in the extension waits for the server, before the system is told to come back later.
const PATIENCE: Duration = Duration::from_secs(40);

fn moment(millis: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(millis)
}

fn millis(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

/// FNV-1a. It has to give the same number tomorrow.
fn number(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3))
}

fn item(files: &Files, item: mountli_files::Item) -> Item {
    let uploaded = !matches!(item.state, State::Waiting | State::Sending | State::Here);
    let (modified, writable) = (millis(item.modified), !files.read_only() && item.taken.is_none());
    let about = format!("{} {} {modified} {} {uploaded} {writable}", item.parent, item.name, item.kept);
    Item {
        about: number(&about),
        id: item.id,
        parent: item.parent,
        name: item.name,
        folder: item.folder,
        size: item.size,
        modified,
        edition: item.edition,
        kept: item.kept,
        uploaded,
        writable,
    }
}

/// Does what was asked for. `arrived` hears about every piece of a file.
pub async fn answer(files: &Files, ask: Ask, arrived: impl Fn(u64)) -> Result<Reply, Refusal> {
    let one = |found| Reply::Item(item(files, found));
    let all = |found: Vec<_>| found.into_iter().map(|found| item(files, found)).collect::<Vec<_>>();
    Ok(match ask {
        Ask::About { id } => one(files.there(id)?),
        Ask::List { folder } => {
            let late = || Error::Unreachable("it does not answer".to_owned());
            let found = tokio::time::timeout(PATIENCE, files.list(folder)).await.map_err(|_| late())??;
            Reply::Items(all(found.into_iter().filter(|item| item.state != State::Here).collect()))
        }
        Ask::Latest => Reply::Number(files.latest()?),
        Ask::News { since } => Reply::News(files.news(since)?.map(|news| News {
            until: news.until,
            changed: all(news.changed),
            gone: news.gone,
            more: news.more,
        })),
        Ask::Fetch { id, start, end, to } => one(files.copy_out(id, start..end, &to, arrived).await?),
        Ask::CreateFolder { folder, name } if excluded(files, folder, &name).await? => return Err(stays()),
        Ask::CreateFolder { folder, name } => match files.create_folder(folder, &name) {
            // Both sides have created it. From now on it is one.
            Err(Error::Exists) => one(files
                .find(folder, &name)
                .await
                .and_then(|found| if found.folder { Ok(found) } else { Err(Error::Exists) })?),
            created => one(created?),
        },
        Ask::Create { folder, name, .. } if excluded(files, folder, &name).await? => {
            files.sign(folder, &name);
            return Err(stays());
        }
        Ask::Create { folder, name, from, modified } => one(files.add(folder, &name, &from, moment(modified)).await?),
        // For the system, this means that the item leaves the server. What a person has excluded only stays away from it
        // when it is new, so these names are not meant here.
        Ask::Change { name: Some(name), .. } if stays_here(&name) => return Err(stays()),
        Ask::Change { id, edition, folder, name, from, modified } => {
            let now = files.there(id)?;
            if let Some(from) = from {
                let time = modified.map_or(SystemTime::now(), moment);
                files.take_if(id, edition, &from, time, || true).await?;
            }
            if folder.is_some() || name.is_some() {
                files.place(id, folder.unwrap_or(now.parent), name.as_deref().unwrap_or(&now.name))?;
            }
            one(files.about(id)?)
        }
        Ask::Delete { id, edition, all } => {
            let found = match files.there(id) {
                Err(Error::Absent) => return Ok(Reply::Done),
                found => found?,
            };
            if !found.folder && found.edition > edition {
                return Err(Refusal::new("newer", "there is a newer version of this file"));
            }
            files.remove(id, all)?;
            Reply::Done
        }
    })
}

/// Whether this is new and never goes to the server. After the system has lost its own list, it also creates what has
/// been there for a long time.
async fn excluded(files: &Files, folder: u64, name: &str) -> Result<bool, Error> {
    if !files.stays_here(name) || stays_here(name) {
        return Ok(stays_here(name));
    }
    match files.find(folder, name).await {
        Ok(found) => Ok(found.state == State::Here),
        Err(Error::Absent) => Ok(true),
        Err(error) => Err(error),
    }
}

fn stays() -> Refusal {
    Refusal::new("stays", "this file stays on this device")
}
