//! Photos and videos of a phone that go into a location by themselves. The phone knows which ones there are and copies
//! them, and this is what happens to the copies. Nothing is ever deleted on the server.

use std::{
    fs::{self, File},
    io::Read,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

use mountli_storage::{Error, Result};
use serde::{Deserialize, Serialize};
use tokio::time::{sleep, timeout};

use crate::{Files, Item, LOOK, Link, State, Status, content::here as here_error, names::numbered};

/// So much of a photo is compared with one that has the same name and size.
const START: u64 = 64 << 10;

/// Whether an error is about single files, so that it makes sense to try others.
pub fn only_these(error: &Error) -> bool {
    matches!(
        error,
        Error::Absent | Error::Exists | Error::Changed | Error::Damaged | Error::Locked(_) | Error::Refused(_)
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Photo {
    pub name: String,
    pub size: u64,
    pub taken: SystemTime,
    /// The folder that it goes into, such as `2027/01`. Only the phone knows which month it was where the photo was
    /// taken.
    pub month: String,
    /// Where the phone has put a copy of it. That is gone afterwards.
    pub copy: PathBuf,
}

impl Files {
    /// Puts these photos into a folder, and waits until the server has them or until nothing moves for this long. So
    /// only a few of them need their space twice at the same time. Says for each of them whether nothing is left to do
    /// about it: the server has it, or a person never wants one with this name there. It is an error if it has got none,
    /// as when it is full, and while nothing may be sent.
    pub async fn take_photos(&self, folder: &str, photos: &[Photo], still: Duration) -> Result<Vec<bool>> {
        let mut there = vec![false; photos.len()];
        let answer = self.bring(folder, photos, &mut there, still).await;
        for photo in photos {
            // Usually it is not there any more.
            let _ = fs::remove_file(&photo.copy);
        }
        if there.contains(&true) { Ok(there) } else { answer.map(|()| there) }
    }

    async fn bring(&self, folder: &str, photos: &[Photo], there: &mut [bool], still: Duration) -> Result<()> {
        if folder.is_empty() {
            return Err(Error::Absent);
        }
        if self.saves() {
            return Err(Error::Unreachable("the photos wait for a network that costs nothing".to_owned()));
        }
        let (mut waiting, mut answer) = (Vec::new(), Ok(()));
        for (at, photo) in photos.iter().enumerate() {
            if self.never_wants(folder, &photo.month, &photo.name) {
                there[at] = true;
                continue;
            }
            match self.put(folder, photo, still).await {
                Ok(id) => waiting.push((at, id)),
                // The next one can have more luck.
                Err(error) if only_these(&error) => answer = Err(error),
                Err(error) => {
                    answer = Err(error);
                    break;
                }
            }
        }
        answer.and(self.arrive(waiting, there, still).await)
    }

    /// Whether a person has said that something with this name, or in this folder, never goes to the server.
    pub fn never_wants(&self, folder: &str, month: &str, name: &str) -> bool {
        folder.split('/').chain(month.split('/')).chain([name]).any(|name| self.stays_here(name))
    }

    /// After a new installation, nobody remembers what the server has. Two phones can have different photos with the same
    /// name, and some cameras make every file the same size.
    async fn put(&self, folder: &str, photo: &Photo, still: Duration) -> Result<u64> {
        let mut parent = Self::ROOT;
        for name in folder.split('/').chain(photo.month.split('/')).filter(|name| !name.is_empty()) {
            parent = match self.look_for(parent, name, still).await? {
                Some(item) if item.folder => item.id,
                Some(_) => return Err(Error::Exists),
                None => self.create_folder(parent, name)?.id,
            };
        }
        let mut number = 0;
        loop {
            let name = numbered(&photo.name, number);
            match self.look_for(parent, &name, still).await? {
                Some(item) if !item.folder && item.size == photo.size && self.starts_like(&item, photo).await? => {
                    return Ok(item.id);
                }
                Some(_) => number += 1,
                None => return Ok(self.add(parent, &name, &photo.copy, photo.taken).await?.id),
            }
        }
    }

    /// A camera writes the time and its own name into the first part of a file, so that is enough to tell two photos
    /// apart. The time on the server says nothing, because many servers do not keep it.
    async fn starts_like(&self, item: &Item, photo: &Photo) -> Result<bool> {
        let mut here = Vec::new();
        File::open(&photo.copy).and_then(|file| file.take(START).read_to_end(&mut here)).map_err(here_error)?;
        let handle = self.open_file(item.id, false)?;
        let same = self.read(&handle, 0..item.size.min(START)).await? == here;
        drop(handle);
        // Nobody on this phone has asked for the other one.
        if !same && item.state == State::Server {
            self.free(item.id)?;
        }
        Ok(same)
    }

    /// Only after a look into the folder, because somebody else may have put something there.
    async fn look_for(&self, folder: u64, name: &str, still: Duration) -> Result<Option<Item>> {
        let late = |_| Error::Unreachable("the server does not answer".to_owned());
        timeout(still, self.list(folder)).await.map_err(late)??;
        match self.find(folder, name).await {
            Ok(item) => Ok(Some(item)),
            Err(Error::Absent) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// A photo that the server refuses does not stop the others.
    async fn arrive(&self, mut waiting: Vec<(usize, u64)>, there: &mut [bool], still: Duration) -> Result<()> {
        let (mut last, mut moved) = (None, Instant::now());
        loop {
            let mut next = Vec::new();
            for (at, id) in waiting {
                // Somebody may have deleted it in the meantime, and then it is not wanted.
                if self.path(id).is_ok() && matches!(self.about(id)?.state, State::Waiting | State::Sending) {
                    next.push((at, id));
                    continue;
                }
                there[at] = true;
                // The phone has it already.
                if !self.stays(id)? {
                    self.free(id)?;
                }
            }
            waiting = next;
            let Status { link, transfers, problems, .. } = self.status()?;
            if let Link::Stopped(error) = link {
                return Err(error);
            }
            let refused = |id| self.path(id).ok().and_then(|path| problems.iter().find(|(wrong, _)| *wrong == path));
            let Some((_, first)) = waiting.first() else { return Ok(()) };
            if waiting.iter().all(|(_, id)| refused(*id).is_some()) {
                return Err(Error::Refused(refused(*first).map(|(_, why)| why.clone()).unwrap_or_default()));
            }
            let now = Some((waiting.len(), transfers.iter().map(|transfer| transfer.done).sum::<u64>()));
            if now != last {
                (last, moved) = (now, Instant::now());
            } else if moved.elapsed() >= still || self.saves() {
                return Err(Error::Unreachable("nothing moves".to_owned()));
            }
            sleep(LOOK).await;
        }
    }
}
