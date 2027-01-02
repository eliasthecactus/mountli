//! Photos and videos of this phone that go into a location by themselves. Android knows which ones there are and copies
//! them, and this is what happens to the copies. Nothing is ever deleted on the server.

use std::{
    fs,
    path::PathBuf,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use mountli_engine::Engine;
use mountli_files::{Files, Item, Link, State, Status};
use mountli_storage::Error;
use mountli_system::documents::Place;

use super::{Device, Failure, Result, STILL, look, numbered};

/// A copy that is on its way into a location starts with this.
const COPY: &str = ".photo-";

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Photo {
    /// Only Android knows what this means, and it may become another one.
    pub number: i64,
    pub name: String,
    pub size: u64,
    pub taken: SystemTime,
    /// The folder that it goes into, such as `2027/01`. Only Android knows which month it was where the photo was taken.
    pub month: String,
}

impl Photo {
    /// A photo that somebody has changed is another one.
    fn key(&self) -> String {
        let taken = self.taken.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        format!("{}/{}/{taken}", self.name, self.size)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PhotoPlace {
    pub location: String,
    /// The photos wait for a network that costs nothing, and there is none at the moment.
    pub saving: bool,
}

#[uniffi::export]
impl Device {
    /// The locations that want the photos of this phone.
    pub fn photo_places(&self) -> Result<Vec<PhotoPlace>> {
        let mut places = Vec::new();
        for place in self.documents.all() {
            if !place.read_only && !self.engine.photos(&place.id)?.0.is_empty() {
                places.push(PhotoPlace { location: place.id.clone(), saving: place.files.saves() });
            }
        }
        Ok(places)
    }

    /// Those that this location has never got.
    pub fn new_photos(&self, location: String, mut photos: Vec<Photo>) -> Result<Vec<Photo>> {
        let known = self.engine.photos(&location)?.1;
        // What a crash in the middle has left behind.
        for entry in fs::read_dir(self.place(&location)?.files.dir()).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with(COPY) {
                let _ = fs::remove_file(entry.path());
            }
        }
        photos.retain(|photo| !known.contains(&photo.key()));
        Ok(photos)
    }

    /// Where Android puts the copy of a photo. [`Device::add_photos`] takes it from there.
    pub fn photo_copy(&self, location: String, photo: Photo) -> Result<String> {
        let path = copy(&*self.place(&location)?, &photo);
        path.into_os_string().into_string().map_err(|_| Failure::Here)
    }

    /// Takes the copies of these photos and waits until the server has them. So only a few of them need their space
    /// twice at the same time. What did not arrive comes again the next time.
    pub fn add_photos(&self, location: String, photos: Vec<Photo>) -> Result<()> {
        let place = self.place(&location)?;
        let answer = self.take(&place, &photos);
        for photo in &photos {
            // Usually it is not there any more.
            let _ = fs::remove_file(copy(&place, photo));
        }
        answer
    }
}

impl Device {
    fn take(&self, place: &Place, photos: &[Photo]) -> Result<()> {
        let folder = self.engine.photos(&place.id)?.0;
        if folder.is_empty() {
            return Err(Failure::Absent);
        }
        let mut waiting = Vec::new();
        let answer = photos.iter().try_for_each(|photo| {
            let parent = way(place, &format!("{folder}/{}", photo.month))?;
            waiting.push((add(place, parent, photo)?, photo));
            Ok(())
        });
        answer.and(arrive(&self.engine, place, waiting))
    }
}

fn copy(place: &Place, photo: &Photo) -> PathBuf {
    place.files.dir().join(format!("{COPY}{}", photo.number))
}

/// The folder with this path, which is created if it is not there.
fn way(place: &Place, path: &str) -> Result<u64> {
    let mut folder = Files::ROOT;
    for name in path.split('/').filter(|name| !name.is_empty()) {
        folder = match find(place, folder, name)? {
            Some(item) if item.folder => item.id,
            Some(_) => return Err(Failure::Exists),
            None => place.files.create_folder(folder, name)?.id,
        };
    }
    Ok(folder)
}

fn find(place: &Place, folder: u64, name: &str) -> Result<Option<Item>> {
    look(place, folder)?;
    match place.runtime.block_on(place.files.find(folder, name)) {
        Ok(item) => Ok(Some(item)),
        Err(Error::Absent) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// After a new installation, nobody remembers what the server has. A photo with the same name and size is the same one,
/// because many servers do not keep the time. Two phones can have another photo with the same name.
fn add(place: &Place, folder: u64, photo: &Photo) -> Result<u64> {
    let mut number = 0;
    loop {
        let name = numbered(&photo.name, number);
        match find(place, folder, &name)? {
            Some(item) if !item.folder && item.size == photo.size => return Ok(item.id),
            Some(_) => number += 1,
            None => {
                let copy = copy(place, photo);
                let added = place.runtime.block_on(place.files.add(folder, &name, &copy, photo.taken));
                return Ok(added?.id);
            }
        }
    }
}

/// Waits for the server, and remembers what it has got. A photo that it refuses does not stop the others, unless it
/// takes none at all, as when it is full.
fn arrive(engine: &Engine, place: &Place, mut waiting: Vec<(u64, &Photo)>) -> Result<()> {
    let (files, all) = (&place.files, waiting.len());
    let (mut last, mut moved) = (None, Instant::now());
    loop {
        let mut next = Vec::new();
        for (id, photo) in waiting {
            // Somebody may have deleted it in the meantime, and then it is not wanted.
            if files.path(id).is_ok() && matches!(files.about(id)?.state, State::Waiting | State::Sending) {
                next.push((id, photo));
                continue;
            }
            engine.add_photo(&place.id, &photo.key())?;
            // The phone has it already.
            if !files.stays(id)? {
                files.free(id)?;
            }
        }
        waiting = next;
        let Status { link, transfers, problems, .. } = files.status()?;
        if let Link::Stopped(error) = link {
            return Err(error.into());
        }
        let refused = |id| files.path(id).is_ok_and(|path| problems.iter().any(|(wrong, _)| *wrong == path));
        if waiting.iter().all(|(id, _)| refused(*id)) {
            return if waiting.is_empty() || waiting.len() < all { Ok(()) } else { Err(Failure::Denied) };
        }
        let now = Some((waiting.len(), transfers.iter().map(|transfer| transfer.done).sum::<u64>()));
        if now != last {
            (last, moved) = (now, Instant::now());
        } else if moved.elapsed() >= STILL || files.saves() {
            return Err(Failure::Unreachable);
        }
        thread::sleep(Duration::from_millis(200));
    }
}
