//! Photos and videos of this phone that go into a location by themselves. Android knows which ones there are and copies
//! them. What happens then is in `crates/files/src/photos.rs`.

use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use mountli_system::documents::Place;

use super::{Device, Failure, Result, STILL};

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

    /// Those that this location has never got, without what never goes there.
    pub fn new_photos(&self, location: String, mut photos: Vec<Photo>) -> Result<Vec<Photo>> {
        let place = self.place(&location)?;
        let (folder, known) = self.engine.photos(&location)?;
        // What a crash in the middle has left behind.
        for entry in fs::read_dir(place.files.dir()).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with(COPY) {
                let _ = fs::remove_file(entry.path());
            }
        }
        photos.retain(|photo| {
            !known.contains(&photo.key()) && !place.files.never_wants(&folder, &photo.month, &photo.name)
        });
        Ok(photos)
    }

    /// Where Android puts the copy of a photo. [`Device::add_photos`] takes it from there.
    pub fn photo_copy(&self, location: String, photo: Photo) -> Result<String> {
        let path = copy(&*self.place(&location)?, &photo);
        path.into_os_string().into_string().map_err(|_| Failure::Here)
    }

    /// Takes the copies of these photos and waits until the server has them. What did not arrive comes again the next
    /// time.
    pub fn add_photos(&self, location: String, photos: Vec<Photo>) -> Result<()> {
        let place = self.place(&location)?;
        let folder = self.engine.photos(&place.id)?.0;
        let copies = photos.iter().map(|photo| mountli_files::Photo {
            name: photo.name.clone(),
            size: photo.size,
            taken: photo.taken,
            month: photo.month.clone(),
            copy: copy(&place, photo),
        });
        let copies: Vec<_> = copies.collect();
        let there = place.runtime.block_on(place.files.take_photos(&folder, &copies, STILL))?;
        for (photo, _) in photos.iter().zip(there).filter(|(_, there)| *there) {
            self.engine.add_photo(&place.id, &photo.key(), true)?;
        }
        Ok(())
    }
}

fn copy(place: &Place, photo: &Photo) -> PathBuf {
    place.files.dir().join(format!("{COPY}{}", photo.number))
}
