//! For the documents provider of Android, which lives in the same process as the app: the engine with all its
//! locations, their files, and what happens to them.
//!
//! A file is known by its location and its number in there. The number stays the same when the file gets another name.

pub mod photos;

use std::{
    cmp::Reverse,
    collections::BTreeSet,
    path::Path,
    sync::{
        Arc, PoisonError, Weak,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use futures_util::FutureExt;
use mountli_engine::{Engine, Provider};
use mountli_files::{Change, Files, Handle, Item, Link, numbered};
use mountli_storage::Error;
use mountli_system::documents::{DOCUMENTS, Documents, News, Place};
use tokio::{
    sync::broadcast::{
        Receiver,
        error::{RecvError, TryRecvError},
    },
    time::timeout,
};

/// Android ends an app that keeps the Files app waiting for 20 seconds.
const PATIENCE: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 15 });
/// If nothing moves for this long, there is no use in waiting any longer.
const STILL: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 60 });
/// Nobody reads a longer list of files that were found.
const SOME: usize = 50;

/// These texts end up in the log of other programs, so they say nothing about files and servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum Failure {
    #[error("There is no such file, folder or location.")]
    Absent,
    #[error("Something with this name already exists.")]
    Exists,
    #[error("The storage is full.")]
    Full,
    #[error("This cannot be changed here.")]
    Denied,
    #[error("The server does not accept the login.")]
    Login,
    #[error("The server is not reachable.")]
    Unreachable,
    #[error("Mountli has a problem on this device.")]
    Here,
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match error {
            Error::Absent => Self::Absent,
            Error::Exists => Self::Exists,
            Error::Full => Self::Full,
            Error::Refused(_) | Error::Locked(_) | Error::NoTrash | Error::NoFolder => Self::Denied,
            // Only the app can ask for another password.
            Error::Login | Error::Fingerprint(_) => Self::Login,
            Error::Password | Error::NoVault { .. } | Error::Vault(_) => Self::Login,
            Error::Changed | Error::Unreachable(_) | Error::Address(_) => Self::Unreachable,
            Error::Damaged | Error::Here(_) => Self::Here,
        }
    }
}

impl From<mountli_engine::Error> for Failure {
    fn from(error: mountli_engine::Error) -> Self {
        match error {
            mountli_engine::Error::Storage(error) => error.into(),
            mountli_engine::Error::Unknown => Self::Absent,
            _ => Self::Here,
        }
    }
}

type Result<T, E = Failure> = std::result::Result<T, E>;

/// A location, as an entry in a list.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Root {
    pub location: String,
    pub name: String,
    /// What kind of storage it is, such as "WebDAV".
    pub service: String,
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Document {
    pub id: u64,
    pub name: String,
    pub folder: bool,
    pub size: u64,
    pub modified: SystemTime,
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Listing {
    pub documents: Vec<Document>,
    /// The server has not answered yet. [`Observer::folder`] says when it is time to ask again.
    pub loading: bool,
}

/// Hears what happens to files and locations, on a thread of its own.
#[uniffi::export(callback_interface)]
pub trait Observer: Send + Sync {
    /// There are other locations than before.
    fn locations(&self);
    /// A folder has other entries. Without a folder, anything in this location may be different.
    fn folder(&self, location: String, folder: Option<u64>);
    /// The server does not have everything yet. With `saving`, all of it waits for a network that costs nothing.
    fn waiting(&self, saving: bool);
}

/// The engine of this app. The window uses the same one.
#[derive(uniffi::Object)]
pub struct Device {
    engine: Arc<Engine>,
    documents: Documents,
    next: AtomicU64,
}

#[uniffi::export]
impl Device {
    /// Waits until all locations are there.
    #[uniffi::constructor]
    pub fn open(data: String, observer: Box<dyn Observer>) -> Result<Arc<Self>> {
        let news = DOCUMENTS.news();
        let engine = mountli_system::started(Path::new(&data))?;
        Ok(Self::with(engine, DOCUMENTS.clone(), news, observer))
    }

    /// The way in that the window uses as well, with parameters and answer in JSON.
    pub fn call(&self, name: String, params: String) -> Result<String> {
        let params = serde_json::from_str(&params).map_err(|_| Failure::Here)?;
        Ok(self.engine.call(&name, params)?.to_string())
    }

    pub fn roots(&self) -> Result<Vec<Root>> {
        let known = self.engine.overview()?.locations;
        let service = |id: &str| known.iter().find(|known| known.id == id).map_or("", |known| service(known.provider));
        let root = |place: Arc<Place>| Root {
            location: place.id.clone(),
            name: place.name.clone(),
            service: service(&place.id).to_owned(),
            read_only: place.read_only,
        };
        Ok(self.documents.all().into_iter().map(root).collect())
    }

    /// The folder that holds everything in a location.
    pub fn top(&self) -> u64 {
        Files::ROOT
    }

    pub fn about(&self, location: String, id: u64) -> Result<Document> {
        document(&*self.place(&location)?, id)
    }

    pub fn list(&self, location: String, folder: u64) -> Result<Listing> {
        let place = self.place(&location)?;
        let files = place.files.clone();
        let mut asked = place.runtime.spawn(async move { files.list(folder).await });
        let Ok(answer) = place.runtime.block_on(async { timeout(PATIENCE, &mut asked).await }) else {
            let documents = self.documents.clone();
            place.runtime.spawn(async move {
                // Also worth telling if it did not work.
                let _ = asked.await;
                documents.tell(News::Inside(location, Some(Change::Name { parent: folder, name: String::new() })));
            });
            return Ok(Listing { documents: Vec::new(), loading: true });
        };
        let items = answer.map_err(|_| Failure::Here)??;
        Ok(Listing { documents: items.into_iter().map(|item| describe(&place, item)).collect(), loading: false })
    }

    /// What has this text in its name, as far as this device knows. The server is not asked.
    pub fn search(&self, location: String, text: String) -> Result<Vec<Document>> {
        let place = self.place(&location)?;
        Ok(present(&place, place.files.named(&text, SOME)?))
    }

    /// The files that programs have opened last. Android wants to have them in the order of their last change.
    pub fn recent(&self, location: String) -> Result<Vec<Document>> {
        let place = self.place(&location)?;
        let mut documents = present(&place, place.files.opened(SOME)?);
        documents.sort_by_key(|document| Reverse(document.modified));
        Ok(documents)
    }

    /// The way from the top of the location down to a file or folder, including both.
    pub fn way(&self, location: String, id: u64) -> Result<Vec<u64>> {
        let place = self.place(&location)?;
        exists(&place.files, id)?;
        let mut way = vec![id];
        while let Some(at) = way.last().copied().filter(|at| *at != Files::ROOT) {
            way.push(place.files.about(at)?.parent);
        }
        way.reverse();
        Ok(way)
    }

    /// Creates an empty file or a folder. If the name is taken, it gets a number.
    pub fn create(&self, location: String, parent: u64, name: String, folder: bool) -> Result<Document> {
        let place = self.place(&location)?;
        look(&place, parent)?;
        let mut number = 0;
        loop {
            let name = numbered(&name, number);
            let created = if folder {
                place.files.create_folder(parent, &name).map(|item| item.id)
            } else {
                place.files.create_file(parent, &name).map(|handle| handle.id())
            };
            match created {
                Err(Error::Exists) => number += 1,
                created => return document(&place, created?),
            }
        }
    }

    pub fn rename(&self, location: String, id: u64, name: String) -> Result<()> {
        let place = self.place(&location)?;
        exists(&place.files, id)?;
        let parent = place.files.about(id)?.parent;
        look(&place, parent)?;
        Ok(place.files.rename(id, parent, &name, false)?)
    }

    /// Puts something into another folder of the same location.
    pub fn relocate(&self, location: String, id: u64, parent: u64) -> Result<()> {
        let place = self.place(&location)?;
        exists(&place.files, id)?;
        let name = place.files.about(id)?.name;
        look(&place, parent)?;
        Ok(place.files.rename(id, parent, &name, false)?)
    }

    /// Deletes a file, or a folder with everything in it.
    pub fn remove(&self, location: String, id: u64) -> Result<()> {
        let place = self.place(&location)?;
        exists(&place.files, id)?;
        Ok(place.files.remove(id, true)?)
    }

    pub fn open_file(&self, location: String, id: u64, write: bool, empty: bool) -> Result<Arc<OpenDocument>> {
        let place = self.place(&location)?;
        exists(&place.files, id)?;
        let handle = place.files.open_file(id, write)?;
        if empty {
            place.runtime.block_on(place.files.set_size(id, 0))?;
        }
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        place.open.lock().unwrap_or_else(PoisonError::into_inner).insert(number, Arc::new(handle));
        Ok(Arc::new(OpenDocument { place: Arc::downgrade(&place), number }))
    }

    /// Whether a server does not have everything yet, and nobody has to do anything about it.
    pub fn waiting(&self) -> bool {
        !self.left().is_empty()
    }

    /// Whether all of that waits for a network that costs nothing.
    pub fn saving(&self) -> bool {
        let saves = |(id, ..): (String, usize, u64, u64)| self.place(&id).is_ok_and(|place| place.files.saves());
        let left = self.left();
        !left.is_empty() && left.into_iter().all(saves)
    }

    /// Android has another network, or the same one costs something else now.
    pub fn network(&self, costly: bool) {
        self.documents.network(costly);
    }

    /// Waits until the servers have everything, or until nothing moves any more. Says whether something is left.
    pub fn finish(&self) -> bool {
        for place in self.documents.all() {
            if place.files.status().is_ok_and(|status| matches!(status.link, Link::Offline(_))) {
                place.files.wake();
            }
        }
        let (mut last, mut moved) = (Vec::new(), Instant::now());
        loop {
            let left = self.left();
            if left.is_empty() {
                return false;
            }
            if self.saving() {
                return true;
            }
            if left != last {
                (last, moved) = (left, Instant::now());
            } else if moved.elapsed() >= STILL {
                return true;
            }
            thread::sleep(Duration::from_millis(500));
        }
    }
}

impl Device {
    fn with(engine: Arc<Engine>, documents: Documents, news: Receiver<News>, observer: Box<dyn Observer>) -> Arc<Self> {
        let device = Arc::new(Self { engine, documents, next: AtomicU64::new(1) });
        let listener = device.clone();
        thread::spawn(move || listener.listen(news, &*observer));
        device
    }

    fn place(&self, location: &str) -> Result<Arc<Place>> {
        self.documents.get(location).ok_or(Failure::Absent)
    }

    /// Each location that has something to do for its server, and how far it is.
    fn left(&self) -> Vec<(String, usize, u64, u64)> {
        let left = |place: Arc<Place>| {
            let answer = {
                let _inside = place.runtime.enter();
                place.files.finished().now_or_never()
            };
            match answer {
                Some(Ok(())) => None,
                // Somebody has to do something about this first.
                Some(Err(error)) if !matches!(error, Error::Unreachable(_)) => None,
                _ => {
                    let status = place.files.status().ok()?;
                    let sent = status.transfers.iter().map(|transfer| transfer.done).sum();
                    Some((place.id.clone(), status.waiting_changes, status.waiting_bytes, sent))
                }
            }
        };
        self.documents.all().into_iter().filter_map(left).collect()
    }

    /// Tells each thing only once, however often it has happened in the meantime.
    fn listen(&self, mut news: Receiver<News>, observer: &dyn Observer) {
        let mut places = false;
        let mut folders = BTreeSet::new();
        loop {
            if std::mem::take(&mut places) {
                observer.locations();
            }
            for (location, folder) in std::mem::take(&mut folders) {
                observer.folder(location, folder);
            }
            if self.waiting() {
                observer.waiting(self.saving());
            }
            let mut next = news.blocking_recv().map_err(|error| matches!(error, RecvError::Lagged(_)));
            // Where something happens, more follows, and then one answer is enough for all of it.
            thread::sleep(Duration::from_millis(50));
            loop {
                match next {
                    Ok(News::Places) => places = true,
                    Ok(News::Inside(location, None)) => drop(folders.insert((location, None))),
                    Ok(News::Inside(location, Some(Change::Name { parent, .. }))) => {
                        folders.insert((location, Some(parent)));
                    }
                    Ok(News::Inside(location, Some(Change::Content { id }))) => {
                        let item = self.place(&location).ok().and_then(|place| place.files.about(id).ok());
                        folders.extend(item.map(|item| (location, Some(item.parent))));
                    }
                    // Android has no copies of its own that could be freed or fetched.
                    Ok(News::Inside(_, Some(Change::Status | Change::Free { .. } | Change::Keep { .. }))) => {}
                    // Nobody knows what was missed.
                    Err(true) => {
                        places = true;
                        folders.extend(self.documents.all().into_iter().map(|place| (place.id.clone(), None)));
                    }
                    Err(false) => return,
                }
                next = match news.try_recv() {
                    Err(TryRecvError::Empty) => break,
                    news => news.map_err(|error| matches!(error, TryRecvError::Lagged(_))),
                };
            }
        }
    }
}

/// A file that a program has open. It is closed when this is dropped, or when the location ends.
#[derive(uniffi::Object)]
pub struct OpenDocument {
    place: Weak<Place>,
    number: u64,
}

impl OpenDocument {
    fn handle(&self) -> Result<(Arc<Place>, Arc<Handle>)> {
        let place = self.place.upgrade().ok_or(Failure::Absent)?;
        let handle = place.open.lock().unwrap_or_else(PoisonError::into_inner).get(&self.number).cloned();
        Ok((place, handle.ok_or(Failure::Absent)?))
    }
}

#[uniffi::export]
impl OpenDocument {
    pub fn size(&self) -> Result<u64> {
        let (place, handle) = self.handle()?;
        Ok(place.files.about(handle.id())?.size)
    }

    pub fn read(&self, offset: u64, count: u32) -> Result<Vec<u8>> {
        let (place, handle) = self.handle()?;
        Ok(place.runtime.block_on(place.files.read(&handle, offset..offset + u64::from(count)))?.to_vec())
    }

    pub fn write(&self, offset: u64, bytes: Vec<u8>) -> Result<()> {
        let (place, handle) = self.handle()?;
        Ok(place.runtime.block_on(place.files.write(&handle, offset, &bytes))?)
    }

    /// Everything that was written is on the disk of this device when this returns.
    pub fn save(&self) -> Result<()> {
        let (place, handle) = self.handle()?;
        Ok(place.files.save(&handle)?)
    }
}

impl Drop for OpenDocument {
    fn drop(&mut self) {
        if let Some(place) = self.place.upgrade() {
            let handle = place.open.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.number);
            // Writes down that the program is done, and that takes a moment.
            drop(handle);
        }
    }
}

/// Finds out which names are taken on the server.
fn look(place: &Place, folder: u64) -> Result<()> {
    let listing = place.runtime.block_on(async { timeout(PATIENCE, place.files.list(folder)).await });
    Ok(listing.map_err(|_| Failure::Unreachable)?.map(drop)?)
}

/// What was deleted here stays known until the server has heard about it, but not for anybody else.
fn exists(files: &Files, id: u64) -> Result<()> {
    Ok(files.path(id).map(drop)?)
}

fn document(place: &Place, id: u64) -> Result<Document> {
    exists(&place.files, id)?;
    Ok(describe(place, place.files.about(id)?))
}

/// Without what is in a deleted folder.
fn present(place: &Place, mut items: Vec<Item>) -> Vec<Document> {
    items.retain(|item| exists(&place.files, item.id).is_ok());
    items.into_iter().map(|item| describe(place, item)).collect()
}

fn describe(place: &Place, item: Item) -> Document {
    Document {
        id: item.id,
        name: if item.id == Files::ROOT { place.name.clone() } else { item.name },
        folder: item.folder,
        size: item.size,
        modified: item.modified,
        read_only: place.read_only || item.taken.is_some(),
    }
}

fn service(provider: Provider) -> &'static str {
    match provider {
        Provider::WebDav => "WebDAV",
        Provider::Sftp => "SFTP",
        Provider::Ftp => "FTP",
        Provider::Smb => "Network share",
        Provider::S3 => "S3",
        Provider::Azure => "Azure Blob Storage",
        Provider::Gcs => "Google Cloud Storage",
        Provider::Swift => "OpenStack Swift",
        Provider::Seafile => "Seafile",
        Provider::Koofr => "Koofr",
        Provider::PCloud => "pCloud",
        Provider::Dropbox => "Dropbox",
        Provider::GoogleDrive => "Google Drive",
        Provider::OneDrive => "OneDrive",
        Provider::Local => "This computer",
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, slice, sync::Mutex};

    use mountli_engine::vault::KeyFile;
    use mountli_testserver::{TestServer, content::fill};
    use serde_json::{Value, json};
    use tempfile::TempDir;

    use super::{
        photos::{Photo, PhotoPlace},
        *,
    };

    /// Writes down what it hears.
    #[derive(Clone, Default)]
    struct Notes(Arc<Mutex<Vec<String>>>);

    impl Observer for Notes {
        fn locations(&self) {
            self.0.lock().unwrap().push("locations".to_owned());
        }

        fn folder(&self, _: String, folder: Option<u64>) {
            self.0.lock().unwrap().push(format!("folder {folder:?}"));
        }

        fn waiting(&self, saving: bool) {
            self.0.lock().unwrap().push(if saving { "saving" } else { "waiting" }.to_owned());
        }
    }

    struct Phone {
        device: Arc<Device>,
        location: String,
        notes: Notes,
        _dir: TempDir,
    }

    fn phone(server: &TestServer, read_only: bool) -> Phone {
        let (dir, documents, notes) = (tempfile::tempdir().unwrap(), Documents::default(), Notes::default());
        let safe = Box::new(KeyFile(dir.path().join("vault.key")));
        let engine = Engine::open(dir.path(), Box::new(documents.clone()), safe).unwrap();
        engine.start().unwrap();
        let news = documents.news();
        let device = Device::with(Arc::new(engine), documents, news, Box::new(notes.clone()));
        let options = json!({ "address": server.address() });
        let form = json!({ "name": "Cloud", "provider": "webdav", "options": options, "readOnly": read_only });
        let added = device.call("location.add".to_owned(), json!({ "form": form }).to_string()).unwrap();
        let added: Value = serde_json::from_str(&added).unwrap();
        let location = added["locations"][0]["id"].as_str().unwrap().to_owned();
        Phone { device, location, notes, _dir: dir }
    }

    impl Phone {
        fn create(&self, parent: u64, name: &str, folder: bool) -> Result<Document> {
            self.device.create(self.location.clone(), parent, name.to_owned(), folder)
        }

        fn find(&self, name: &str) -> Document {
            let all = self.device.list(self.location.clone(), Files::ROOT).unwrap();
            all.documents.into_iter().find(|document| document.name == name).unwrap()
        }

        fn open(&self, id: u64, write: bool, empty: bool) -> Result<Arc<OpenDocument>> {
            self.device.open_file(self.location.clone(), id, write, empty)
        }

        fn bring_photos(&self, server: &TestServer, folder: &str) {
            let options = json!({ "address": server.address() });
            let form = json!({ "name": "Cloud", "provider": "webdav", "options": options, "photos": folder, "never": ["*.mp4"] });
            let params = json!({ "id": self.location, "form": form }).to_string();
            self.device.call("location.change".to_owned(), params).unwrap();
        }

        fn pause(&self, paused: bool) {
            let params = json!({ "id": self.location, "paused": paused }).to_string();
            self.device.call("location.pause".to_owned(), params).unwrap();
        }
    }

    #[test]
    fn what_a_program_does_arrives_on_the_server() {
        let server = TestServer::empty().unwrap();
        server.control.write("/Letter.txt", "hello");
        let phone = phone(&server, false);
        let (device, location) = (&phone.device, || phone.location.clone());
        let root = Root { location: location(), name: "Cloud".into(), service: "WebDAV".into(), read_only: false };
        assert_eq!(device.roots().unwrap(), [root]);

        let second = phone.create(Files::ROOT, "Letter.txt", false).unwrap();
        assert_eq!(second.name, "Letter (1).txt");
        let file = phone.open(second.id, true, true).unwrap();
        file.write(0, b"a letter".to_vec()).unwrap();
        file.write(2, b"better".to_vec()).unwrap();
        assert_eq!(file.size().unwrap(), 8);
        drop(file);
        let folder = phone.create(Files::ROOT, "Post", true).unwrap();
        device.relocate(location(), second.id, folder.id).unwrap();
        device.rename(location(), second.id, "New.txt".to_owned()).unwrap();
        assert_eq!(device.way(location(), second.id).unwrap(), [Files::ROOT, folder.id, second.id]);
        device.remove(location(), phone.find("Letter.txt").id).unwrap();
        phone.create(folder.id, "Empty", false).unwrap();

        assert!(!device.finish());
        let all = server.control.all();
        assert_eq!(all.keys().collect::<Vec<_>>(), ["/Post", "/Post/Empty", "/Post/New.txt"]);
        assert_eq!(server.control.read("/Post/New.txt").unwrap(), "a better");
        let notes = phone.notes.0.lock().unwrap();
        for note in
            ["waiting".to_owned(), format!("folder Some({})", Files::ROOT), format!("folder Some({})", folder.id)]
        {
            assert!(notes.contains(&note), "{note} is missing in {notes:?}");
        }
    }

    #[test]
    fn photos_go_into_their_folder_once() {
        let server = TestServer::empty().unwrap();
        // One of them is there from before, and another one only has the same name.
        for folder in ["/Phone", "/Phone/Camera", "/Phone/Camera/2027", "/Phone/Camera/2027/01"] {
            server.control.create_folder(folder);
        }
        server.control.write("/Phone/Camera/2027/01/1.jpg", "another sea");
        server.control.write("/Phone/Camera/2027/01/2.jpg", "a lake");
        // Some cameras make every file the same size.
        server.control.write("/Phone/Camera/2027/01/3.dng", "a tree");
        let phone = phone(&server, false);
        let (device, location) = (&phone.device, || phone.location.clone());
        let photo = |number: i64, name: &str, content: &str| Photo {
            number,
            name: name.to_owned(),
            size: content.len() as u64,
            taken: SystemTime::UNIX_EPOCH + Duration::from_secs(1_798_800_000 + number as u64),
            month: "2027/01".to_owned(),
        };
        let bring = |photo: &Photo, content: &str| {
            fs::write(device.photo_copy(location(), photo.clone()).unwrap(), content).unwrap();
            photo.clone()
        };
        let (sea, lake) = (photo(1, "1.jpg", "the sea"), photo(2, "2.jpg", "a lake"));
        let (hill, film) = (photo(3, "3.dng", "a hill"), photo(4, "4.mp4", "a film"));
        assert!(device.photo_places().unwrap().is_empty());
        assert_eq!(device.add_photos(location(), vec![bring(&sea, "the sea")]), Err(Failure::Absent));
        phone.bring_photos(&server, " Phone / Camera/");
        assert_eq!(device.photo_places().unwrap(), [PhotoPlace { location: location(), saving: false }]);
        // Nobody copies what is never uploaded, and nobody notes that it has arrived.
        let mut all = vec![sea.clone(), lake.clone(), hill.clone(), film.clone()];
        assert_eq!(device.new_photos(location(), all.clone()).unwrap(), all[..3]);
        assert_eq!(all.pop(), Some(film.clone()));
        // The one in the front cannot arrive, because its folder is a file there. The others do not wait for it.
        server.control.write("/Phone/Camera/2026", "notes");
        let old = Photo { month: "2026/12".to_owned(), ..photo(5, "5.jpg", "old") };
        let copies = vec![bring(&old, "old"), bring(&sea, "the sea"), bring(&lake, "a lake"), bring(&hill, "a hill")];
        device.add_photos(location(), copies).unwrap();
        assert_eq!(device.new_photos(location(), vec![old.clone(), sea.clone()]).unwrap(), [old]);
        let there = server.control.all();
        let there: Vec<_> = there.keys().filter_map(|path| path.strip_prefix("/Phone/Camera/2027/01/")).collect();
        assert_eq!(there, ["1 (1).jpg", "1.jpg", "2.jpg", "3 (1).dng", "3.dng"]);
        assert_eq!(server.control.read("/Phone/Camera/2027/01/3 (1).dng").unwrap(), "a hill");
        assert_eq!(server.control.read("/Phone/Camera/2027/01/1 (1).jpg").unwrap(), "the sea");
        // Deleted there is deleted there. The phone needs no copy of what it has already.
        server.control.remove("/Phone/Camera/2027/01/1 (1).jpg");
        assert!(device.new_photos(location(), all.clone()).unwrap().is_empty());
        let changed = photo(1, "1.jpg", "the sea at night");
        assert_eq!(device.new_photos(location(), vec![changed.clone(), sea]).unwrap(), [changed]);
        let place = device.place(&phone.location).unwrap();
        assert_eq!(place.files.status().unwrap().here, 0);
        let left = fs::read_dir(place.files.dir()).unwrap().flatten();
        assert!(left.into_iter().all(|entry| !entry.file_name().to_string_lossy().starts_with(".photo-")));
    }

    #[test]
    fn a_photo_that_did_not_arrive_comes_again() {
        let server = TestServer::empty().unwrap();
        let phone = phone(&server, false);
        phone.bring_photos(&server, "Photos");
        let (device, location) = (&phone.device, || phone.location.clone());
        let sea = Photo { number: 1, name: "1.jpg".into(), size: 7, taken: SystemTime::now(), month: "2027/01".into() };
        let bring = || {
            fs::write(device.photo_copy(location(), sea.clone()).unwrap(), "the sea").unwrap();
            device.add_photos(location(), vec![sea.clone()])
        };
        phone.device.list(location(), Files::ROOT).unwrap();
        server.control.fall_silent();
        assert_eq!(bring(), Err(Failure::Unreachable));
        assert_eq!(device.new_photos(location(), vec![sea.clone()]).unwrap(), slice::from_ref(&sea));
        server.control.come_back();
        // The first try may still be on its way, and is not there twice.
        let end = Instant::now() + Duration::from_secs(30);
        while let Err(error) = bring() {
            assert!(error == Failure::Unreachable && Instant::now() < end, "{error}");
        }
        assert!(device.new_photos(location(), vec![sea.clone()]).unwrap().is_empty());
        let there: Vec<_> = server.control.all().into_keys().collect();
        assert_eq!(there, ["/Photos", "/Photos/2027", "/Photos/2027/01", "/Photos/2027/01/1.jpg"]);
    }

    #[test]
    fn a_part_of_a_file_changes_and_the_rest_stays() {
        let server = TestServer::empty().unwrap();
        let mut content = vec![0; 700_000];
        fill("/Film.mov", 0, &mut content);
        server.control.write("/Film.mov", content.clone());
        let phone = phone(&server, false);
        let file = phone.open(phone.find("Film.mov").id, true, false).unwrap();
        file.write(300_000, b"here".to_vec()).unwrap();
        content[300_000..300_004].copy_from_slice(b"here");
        assert_eq!(file.read(299_990, 20).unwrap(), content[299_990..300_010]);
        file.save().unwrap();
        drop(file);
        assert!(!phone.device.finish());
        assert!(server.control.read("/Film.mov").unwrap() == content);
    }

    #[test]
    fn nothing_changes_in_a_location_that_is_read_only() {
        let server = TestServer::empty().unwrap();
        server.control.write("/Letter.txt", "hello");
        let phone = phone(&server, true);
        let letter = phone.find("Letter.txt");
        assert!(letter.read_only);
        assert_eq!(phone.create(Files::ROOT, "New", true), Err(Failure::Denied));
        assert_eq!(phone.device.remove(phone.location.clone(), letter.id), Err(Failure::Denied));
        assert_eq!(phone.device.rename(phone.location.clone(), letter.id, "B".into()), Err(Failure::Denied));
        assert_eq!(phone.open(letter.id, true, true).map(drop), Err(Failure::Denied));
        assert_eq!(phone.open(letter.id, false, false).unwrap().read(0, 100).unwrap(), b"hello");
    }

    #[test]
    fn a_location_can_end_while_a_program_has_a_file_open() {
        let server = TestServer::empty().unwrap();
        server.control.write("/Letter.txt", "hello");
        let phone = phone(&server, false);
        let letter = phone.find("Letter.txt");
        let file = phone.open(letter.id, true, false).unwrap();
        file.write(0, b"H".to_vec()).unwrap();
        phone.pause(true);
        assert_eq!(file.read(0, 5), Err(Failure::Absent));
        assert!(phone.device.roots().unwrap().is_empty());
        phone.pause(false);
        assert_eq!(phone.find("Letter.txt").id, letter.id);
        assert!(!phone.device.finish());
        assert_eq!(server.control.read("/Letter.txt").unwrap(), "Hello");
    }

    #[test]
    fn a_slow_server_does_not_keep_the_system_waiting() {
        let server = TestServer::empty().unwrap();
        server.control.create_folder("/Post");
        server.control.write("/Post/Letter.txt", "hello");
        let phone = phone(&server, false);
        let post = phone.find("Post").id;
        server.control.fall_silent();
        let list = || phone.device.list(phone.location.clone(), post).unwrap();
        assert_eq!(list(), Listing { documents: Vec::new(), loading: true });
        phone.notes.0.lock().unwrap().clear();
        server.control.come_back();
        let end = Instant::now() + Duration::from_secs(30);
        while !phone.notes.0.lock().unwrap().contains(&format!("folder Some({post})")) {
            assert!(Instant::now() < end, "nobody said that the folder is there");
            thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(list().documents[0].name, "Letter.txt");
    }

    #[test]
    fn what_was_deleted_is_not_there_any_more() {
        let server = TestServer::empty().unwrap();
        server.control.write("/Letter.txt", "hello");
        let phone = phone(&server, false);
        let letter = phone.find("Letter.txt");
        server.control.fall_silent();
        phone.device.remove(phone.location.clone(), letter.id).unwrap();
        assert_eq!(phone.device.about(phone.location.clone(), letter.id), Err(Failure::Absent));
        assert_eq!(phone.open(letter.id, false, false).map(drop), Err(Failure::Absent));
        assert!(phone.device.waiting());
        server.control.come_back();
    }

    #[test]
    fn a_search_finds_what_is_known_without_the_server() {
        let server = TestServer::empty().unwrap();
        for number in 0..60 {
            server.control.write(&format!("/Übung {number}.txt"), "hello");
        }
        server.control.write("/Letter.txt", "hello");
        server.control.create_folder("/Post");
        server.control.write("/Post/Letters.txt", "hello");
        let phone = phone(&server, false);
        let post = phone.find("Post").id;
        phone.device.list(phone.location.clone(), post).unwrap();
        server.control.fall_silent();
        let search = |text: &str| {
            let found = phone.device.search(phone.location.clone(), text.to_owned()).unwrap();
            found.into_iter().map(|document| document.name).collect::<BTreeSet<_>>()
        };
        assert_eq!(search("LETTER"), ["Letter.txt".to_owned(), "Letters.txt".to_owned()].into());
        assert_eq!(search("übung").len(), SOME);
        assert_eq!(search("%"), BTreeSet::new());
        phone.device.remove(phone.location.clone(), post).unwrap();
        assert_eq!(search("letter"), ["Letter.txt".to_owned()].into());
        server.control.come_back();
    }

    #[test]
    fn what_was_opened_is_recent() {
        let server = TestServer::empty().unwrap();
        for name in ["/Letter.txt", "/Never opened.txt"] {
            server.control.write(name, "hello");
        }
        let phone = phone(&server, false);
        let recent = || phone.device.recent(phone.location.clone()).unwrap();
        phone.find("Letter.txt");
        assert!(recent().is_empty());
        let new = phone.create(Files::ROOT, "New.txt", false).unwrap();
        drop(phone.open(phone.find("Letter.txt").id, true, true).unwrap());
        assert_eq!(recent().into_iter().map(|document| document.name).collect::<Vec<_>>(), ["Letter.txt", "New.txt"]);
        phone.device.remove(phone.location.clone(), new.id).unwrap();
        assert_eq!(recent().len(), 1);
    }
}
