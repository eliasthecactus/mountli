//! Brings the photos of an iPhone into a location. The app is the one that may see them, and the extension has the
//! files. On Android, both is the same, so that has a way of its own: `crates/ffi/src/device/photos.rs`.

use mountli_engine::Engine;
use mountli_files::{Answer, Photo, Wish, only_these};
use mountli_storage::{Error, Result};
use serde::Deserialize;

/// At most this many are copied before the server has them.
const SOME: usize = 8;
/// After so many portions in a row that the server does not want, it is not about single photos.
const REFUSED: usize = 5;

/// The photos of this phone. Only Swift can reach them.
pub trait Camera {
    /// What iOS calls each of them, the newest first.
    fn all(&self) -> Result<Vec<String>>;

    /// Copies them. If they are large, only the first ones.
    fn copy(&self, photos: &[String]) -> Result<Vec<Copied>>;
}

/// One photo is two files if it moves. It is none if nobody can read it, and then it comes again the next time.
#[derive(Debug, Deserialize)]
pub struct Copied(pub Vec<Photo>);

/// Everything that this location has never got. `ask` reaches its files. What the server does not take is an error at the
/// end, after all the others have arrived.
pub fn bring(
    engine: &Engine,
    location: &str,
    camera: &dyn Camera,
    ask: &dyn Fn(&Wish) -> Result<Answer>,
) -> mountli_engine::Result<()> {
    let take = |folder: String, photos| match ask(&Wish::Photos { folder, photos })? {
        Answer::Photos(there) => Ok(there),
        _ => Err(Error::Here("the parts of Mountli have different versions".to_owned())),
    };
    let (folder, known) = engine.photos(location)?;
    if folder.is_empty() {
        return Ok(());
    }
    // Nobody copies anything as long as nothing may be sent.
    take(folder, Vec::new())?;
    let mut new = camera.all()?;
    new.retain(|photo| !known.contains(photo));
    let (mut left, mut answer, mut refused) = (&new[..], Ok(()), 0);
    while !left.is_empty() {
        let copied = camera.copy(&left[..left.len().min(SOME)])?;
        if copied.is_empty() || copied.len() > left.len() {
            return Err(Error::Here("the photos cannot be copied".to_owned()).into());
        }
        let (now, next) = left.split_at(copied.len());
        left = next;
        // Somebody may have changed their mind in the meantime.
        let ((folder, _), never) = (engine.photos(location)?, engine.never(location)?);
        let wanted = |photo: &&Photo| !never.stays_in(&format!("{folder}/{}", photo.month), &photo.name);
        let files: Vec<Photo> = copied.iter().flat_map(|Copied(files)| files).filter(wanted).cloned().collect();
        let mut there = if files.is_empty() {
            Vec::new().into_iter()
        } else {
            match take(folder.clone(), files) {
                Ok(there) => {
                    refused = 0;
                    there.into_iter()
                }
                Err(error) if only_these(&error) && refused + 1 < REFUSED => {
                    (answer, refused) = (Err(error.into()), refused + 1);
                    continue;
                }
                Err(error) => return Err(error.into()),
            }
        };
        for (photo, Copied(files)) in now.iter().zip(&copied) {
            let wanted = files.iter().filter(wanted).count();
            let arrived = there.by_ref().take(wanted).filter(|arrived| *arrived).count();
            if arrived == wanted && !files.is_empty() {
                engine.add_photo(location, photo, wanted > 0)?;
            }
        }
    }
    answer
}

#[cfg(test)]
mod tests {
    use std::{
        cell::{Cell, RefCell},
        fs,
        path::PathBuf,
        time::{Duration, SystemTime},
    };

    use mountli_engine::vault::KeyFile;
    use mountli_testserver::TestServer;
    use serde_json::json;

    use super::*;
    use crate::documents::Documents;

    /// A name or a number, and what belongs to it.
    type Named<T> = Vec<(&'static str, T)>;

    /// Each photo has these files, with their content.
    struct Album {
        folder: PathBuf,
        photos: RefCell<Named<Named<&'static str>>>,
        /// More than this at once is too large.
        most: usize,
        copied: Cell<usize>,
    }

    impl Camera for Album {
        fn all(&self) -> Result<Vec<String>> {
            Ok(self.photos.borrow().iter().map(|(id, _)| (*id).to_owned()).collect())
        }

        fn copy(&self, ids: &[String]) -> Result<Vec<Copied>> {
            let photos = self.photos.borrow();
            let copy = |id: &String| {
                let files = photos.iter().find(|(known, _)| known == id).map(|(_, files)| files.clone());
                let files = files.unwrap_or_default().into_iter().map(|(name, content)| {
                    self.copied.set(self.copied.get() + 1);
                    let copy = self.folder.join(format!("copy {}", self.copied.get()));
                    fs::write(&copy, content).unwrap();
                    let taken = SystemTime::UNIX_EPOCH + Duration::from_secs(1_798_800_000);
                    Photo { name: name.into(), size: content.len() as u64, taken, month: "2027/01".into(), copy }
                });
                Copied(files.collect())
            };
            Ok(ids.iter().take(self.most).map(copy).collect())
        }
    }

    #[test]
    fn the_photos_of_an_iphone_arrive_once_and_only_if_somebody_wants_them() {
        let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
        let documents = Documents::default();
        let safe = Box::new(KeyFile(dir.path().join("vault.key")));
        let engine = Engine::open(&dir.path().join("data"), Box::new(documents.clone()), safe).unwrap();
        engine.start().unwrap();
        let form = |folder: &str| json!({ "name": "Cloud", "provider": "webdav", "options": { "address": server.address() }, "photos": folder });
        engine.call("location.add", json!({ "form": form("") })).unwrap();
        let id = documents.all()[0].id.clone();
        let album = Album {
            folder: dir.path().join("group"),
            photos: RefCell::new(vec![
                ("c", vec![("3.HEIC", "a lake"), ("3.MOV", "a lake that moves")]),
                ("b", vec![]),
                ("a", vec![("1.HEIC", "the sea")]),
            ]),
            most: 2,
            copied: Cell::new(0),
        };
        fs::create_dir(&album.folder).unwrap();
        // On the iPhone, this goes from one process to another.
        let ask = |wish: &Wish| {
            let wish = serde_json::from_str(&serde_json::to_string(wish).unwrap()).unwrap();
            let place = &documents.all()[0];
            let answer = place.runtime.block_on(place.files.answer(wish));
            serde_json::from_str::<Result<Answer>>(&serde_json::to_string(&answer).unwrap()).unwrap()
        };
        let bring = || bring(&engine, &id, &album, &ask);
        let there = || server.control.all().into_keys().filter(|path| path.contains('.')).collect::<Vec<_>>();

        bring().unwrap();
        assert!(there().is_empty() && album.copied.get() == 0);
        engine.call("location.change", json!({ "id": id, "form": form("Camera") })).unwrap();
        bring().unwrap();
        let all = ["/Camera/2027/01/1.HEIC", "/Camera/2027/01/3.HEIC", "/Camera/2027/01/3.MOV"];
        assert_eq!(there(), all);
        assert_eq!(engine.photos(&id).unwrap().1, ["a".to_owned(), "c".to_owned()].into());
        assert_eq!(fs::read_dir(&album.folder).unwrap().count(), 0);

        // What is deleted there stays away. What nobody could read before comes now, and nothing else is copied again.
        server.control.remove("/Camera/2027/01/3.MOV");
        album.photos.borrow_mut()[1].1.push(("2.HEIC", "a hill"));
        bring().unwrap();
        assert_eq!(there(), ["/Camera/2027/01/1.HEIC", "/Camera/2027/01/2.HEIC", "/Camera/2027/01/3.HEIC"]);
        assert_eq!(album.copied.get(), 4);

        // The server never takes one of them, and that stops nobody else.
        album.photos.borrow_mut().splice(
            0..0,
            [
                ("g", vec![("7.MOV", "a long film")]),
                ("f", vec![("6.HEIC", "a bird")]),
                ("e", vec![("5.HEIC", "a dog")]),
            ],
        );
        let small = |wish: &Wish| match wish {
            Wish::Photos { photos, .. } if photos.iter().any(|photo| photo.name == "7.MOV") => {
                photos.iter().for_each(|photo| fs::remove_file(&photo.copy).unwrap());
                Err(Error::Refused("too large".to_owned()))
            }
            wish => ask(wish),
        };
        assert!(super::bring(&engine, &id, &album, &small).is_err());
        assert!(there().contains(&"/Camera/2027/01/5.HEIC".to_owned()));
        let known = engine.photos(&id).unwrap().1;
        assert!(known.contains("e") && !known.contains("g"));

        // Nobody wants films there. They are copied once to find out their names, and come as soon as the rule is gone.
        let change = |never: serde_json::Value| {
            let mut form = form("Camera");
            form["never"] = never;
            engine.call("location.change", json!({ "id": id, "form": form })).unwrap();
        };
        change(json!(["*.mov"]));
        bring().unwrap();
        let before = album.copied.get();
        bring().unwrap();
        assert_eq!(album.copied.get(), before);
        assert!(there().contains(&"/Camera/2027/01/6.HEIC".to_owned()));
        assert!(!there().contains(&"/Camera/2027/01/7.MOV".to_owned()));
        change(json!([]));
        bring().unwrap();
        assert!(there().contains(&"/Camera/2027/01/7.MOV".to_owned()));

        // No answer, and the photo is not forgotten.
        album.photos.borrow_mut().insert(0, ("d", vec![("4.HEIC", "a tree")]));
        let away = |wish: &Wish| match wish {
            Wish::Photos { photos, .. } if !photos.is_empty() => Err(Error::Unreachable("away".to_owned())),
            wish => ask(wish),
        };
        assert!(super::bring(&engine, &id, &album, &away).is_err());
        assert!(!engine.photos(&id).unwrap().1.contains("d"));
        bring().unwrap();
        assert!(there().contains(&"/Camera/2027/01/4.HEIC".to_owned()));
    }
}
