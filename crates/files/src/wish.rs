//! What the interface wants from the files of a location. On the iPhone, they are in another process, so all of this can
//! be sent.

use std::time::Duration;

use mountli_storage::{Result, Space, Trash, Version};
use serde::{Deserialize, Serialize};

use crate::{Choice, Files, Item, Photo, Status};

/// If nothing moves for this long, there is no use in waiting any longer.
const STILL: Duration = Duration::from_secs(20);
/// After the last piece of a large video, a server can need some minutes until it says that it has it.
const THINKS: Duration = Duration::from_secs(200);
/// Nobody reads a longer list.
const FOUND: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Wish {
    /// How everything is.
    Look,
    List {
        folder: u64,
    },
    /// Everything that is known and has this text in its name.
    Find {
        text: String,
    },
    Keep {
        id: u64,
        keep: bool,
    },
    /// Removes the copy on this device.
    Free {
        id: u64,
    },
    Decide {
        id: u64,
        choice: Choice,
    },
    /// The answer to many deletions at once.
    Delete {
        agree: bool,
    },
    /// A new folder.
    Create {
        folder: u64,
        name: String,
    },
    /// A new name, or a new place, or both. Never replaces anything.
    Move {
        id: u64,
        folder: u64,
        name: String,
    },
    /// With everything in it.
    Remove {
        id: u64,
    },
    /// Earlier versions that the server has.
    Versions {
        id: u64,
    },
    Restore {
        id: u64,
        version: String,
    },
    /// What was deleted on the server and can come back.
    Trash,
    /// Puts something from there back to where it was.
    Recover {
        id: String,
    },
    /// Room on the server.
    Space,
    /// Waits until the server has everything, as long as something moves.
    Finish,
    /// Takes the copies of these photos, see [`Files::take_photos`]. Without any, this only asks whether it would.
    Photos {
        folder: String,
        photos: Vec<Photo>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Answer {
    Look(Box<Look>),
    List {
        /// The folders above this one, from the top, and the folder itself.
        way: Vec<Item>,
        items: Vec<Item>,
    },
    /// Each with the path of the folder it is in. The newest first.
    Found(Vec<(Item, String)>),
    /// The newest first.
    Versions(Vec<Version>),
    Trash(Trash),
    /// The path that it has now.
    Recovered(String),
    /// Nothing if the server does not say it.
    Space(Option<Space>),
    /// For each photo, whether the server has it.
    Photos(Vec<bool>),
    Done,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Look {
    pub status: Status,
    /// Number and path of everything that always stays on this device, and whether it is a folder.
    pub kept: Vec<(u64, String, bool)>,
}

impl Files {
    pub fn look(&self) -> Result<Look> {
        Ok(Look { status: self.status()?, kept: self.kept()? })
    }

    pub async fn answer(&self, wish: Wish) -> Result<Answer> {
        match wish {
            Wish::Look => return Ok(Answer::Look(Box::new(self.look()?))),
            Wish::List { folder } => {
                let items = self.list(folder).await?;
                let mut way = Vec::new();
                let mut at = folder;
                while at != Self::ROOT {
                    let item = self.about(at)?;
                    at = item.parent;
                    way.insert(0, item);
                }
                return Ok(Answer::List { way, items });
            }
            Wish::Find { text } => {
                let found = self.named(&text, FOUND)?.into_iter();
                // Without what is in a deleted folder.
                let found = found.filter_map(|item| self.path(item.parent).ok().map(|folder| (item, folder)));
                return Ok(Answer::Found(found.collect()));
            }
            Wish::Versions { id } => return Ok(Answer::Versions(self.versions(id).await?)),
            Wish::Trash => return Ok(Answer::Trash(self.trash().await?)),
            Wish::Recover { id } => return Ok(Answer::Recovered(self.recover(&id).await?)),
            Wish::Photos { folder, photos } => {
                return Ok(Answer::Photos(self.take_photos(&folder, &photos, THINKS).await?));
            }
            Wish::Space => return Ok(Answer::Space(self.space().await)),
            Wish::Restore { id, version } => self.restore(id, &version).await?,
            Wish::Create { folder, name } => drop(self.create_folder(folder, &name)?),
            Wish::Move { id, folder, name } => self.rename(id, folder, &name, false)?,
            Wish::Remove { id } => self.remove(id, true)?,
            Wish::Keep { id, keep } => self.keep(id, keep)?,
            Wish::Free { id } => self.free(id)?,
            Wish::Decide { id, choice } => self.decide(id, choice)?,
            Wish::Delete { agree: true } => self.agree_to_delete(),
            Wish::Delete { agree: false } => self.undo_delete()?,
            Wish::Finish => self.finish(STILL).await?,
        }
        Ok(Answer::Done)
    }
}
