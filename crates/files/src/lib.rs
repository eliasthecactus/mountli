//! Keeps the files of one location on this device, and every change until the server has it.
//!
//! Programs never wait for an upload. They write into a file on this disk, and Mountli sends it as soon as they are
//! done. What was read once is there the next time, also without a network.

mod content;
mod db;
mod hold;
mod listen;
mod merge;
mod names;
mod photos;
mod sync;
mod trash;
mod versions;
mod wish;

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fs::{self, File, TryLockError},
    io::{Read, Seek, SeekFrom, Write},
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime},
};

use bytes::Bytes;
use futures_util::StreamExt;
use mountli_storage::{AWAY, Error, Mark, Progress, Result, Space, Storage};
use serde::{Deserialize, Serialize};
use tokio::{
    sync::{Notify, broadcast, watch},
    task::{AbortHandle, JoinHandle},
};

use content::{Content, here};
use db::{Db, ROOT, Row, millis, moment};
pub use names::{Never, numbered, stays_here};
pub use photos::{Photo, only_these};
pub use wish::{Answer, Look, Wish};

#[derive(Clone, Debug)]
pub struct Options {
    /// Content that was read may take this much space. Files that are kept on purpose, and changes that the server does
    /// not have yet, are not counted.
    pub limit: u64,
    /// More deletions than this at once wait for a person.
    pub ask_above: usize,
    /// How long nothing may happen to a file before it is sent. Programs often write a file several times.
    pub quiet: Duration,
    /// How long a folder counts as current.
    pub fresh: Duration,
    /// The time between two short questions whether anything has changed, for servers that do not say it by themselves.
    pub ask: Duration,
    /// Nothing here ever changes anything on the server.
    pub read_only: bool,
    /// New files and folders with these names stay on this device. What the server has already is not affected.
    pub never: Never,
    /// The system has its own copies, as Finder does. Then only changes are stored here, and folders that somebody has
    /// looked into are looked at again from time to time, because the system never asks twice.
    pub system_keeps: bool,
    /// Says whether the network costs money at the moment. As long as it does, no content is sent, and none is fetched
    /// ahead. What somebody opens comes anyway.
    pub costly: Option<watch::Receiver<bool>>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            limit: 10 << 30,
            ask_above: 50,
            quiet: Duration::from_millis(1_500),
            fresh: Duration::from_secs(5),
            ask: Duration::from_secs(15),
            read_only: false,
            never: Never::default(),
            system_keeps: false,
            costly: None,
        }
    }
}

/// What is deeper is never fetched by itself. On some servers, a folder can be in itself, and then there is no end.
pub const DEEPEST: usize = 100;

/// Where a file is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    /// Only its name is here.
    Server,
    /// Parts of it are here as well.
    Partly,
    /// The same on both sides.
    Both,
    /// Changed here, and not yet on the server.
    Waiting,
    Sending,
    /// A file that a program writes only for itself. It is never sent.
    Here,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: u64,
    pub parent: u64,
    pub name: String,
    pub folder: bool,
    pub size: u64,
    pub modified: SystemTime,
    pub state: State,
    /// Marked by a person: always keep this on the device.
    pub kept: bool,
    /// Another number means other content.
    pub edition: u64,
    /// Somebody else has it open, so it can only be read for the moment. The name is empty if nobody says who it is.
    pub taken: Option<String>,
}

/// What happened since a system asked the last time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct News {
    /// Ask with this the next time.
    pub until: u64,
    pub changed: Vec<Item>,
    /// A folder takes everything in it along.
    pub gone: Vec<u64>,
    /// There is more to ask for.
    pub more: bool,
}

/// What a system has to hear, because it remembers names and content on its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// Something with this name appeared or disappeared.
    Name { parent: u64, name: String },
    /// The file has other content now.
    Content { id: u64 },
    /// Nobody needs this file or folder on this device any more. For systems with copies of their own.
    Free { id: u64 },
    /// Somebody wants to have this file or folder on this device, now. For systems with copies of their own.
    Keep { id: u64 },
    /// Worth asking for the status again.
    Status,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Link {
    /// Nothing was asked yet.
    Unknown,
    Online,
    Offline(String),
    /// Nothing goes on before a person has done something. The error says what.
    Stopped(Error),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transfer {
    pub path: String,
    pub up: bool,
    pub done: u64,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    pub mine: u64,
    pub mine_path: String,
    pub other: u64,
    pub other_path: String,
    pub time: SystemTime,
}

/// Something that happened to a file a while ago.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Past {
    pub path: String,
    pub time: SystemTime,
    pub state: State,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Status {
    pub link: Link,
    /// Since when this is so.
    pub since: SystemTime,
    /// Files and folders that are new, changed, moved or deleted here, and the server does not know it yet.
    pub waiting_changes: usize,
    pub waiting_bytes: u64,
    /// Content is ready, but the network costs money at the moment.
    #[serde(default)]
    pub saving: bool,
    /// Deletions that wait for a yes.
    pub asked_deletions: usize,
    pub transfers: Vec<Transfer>,
    pub conflicts: Vec<Conflict>,
    /// Path and reason of everything that the server does not take.
    pub problems: Vec<(String, String)>,
    /// The same for what should always stay on this device and cannot be fetched.
    #[serde(default)]
    pub missing: Vec<(String, String)>,
    /// Path of every document that is open here and somewhere else as well, and who has it open there.
    pub shared: Vec<(String, String)>,
    /// Space on this device.
    pub here: u64,
    /// The next ones that wait, with their sizes.
    pub next: Vec<(String, u64)>,
    /// What the server has confirmed since Mountli started, the newest first.
    pub saved: Vec<Past>,
    /// What programs have opened, the newest first.
    pub opened: Vec<Past>,
}

/// What to do about two versions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Choice {
    Both,
    Mine,
    Other,
}

/// One location. Cheap to clone; it ends with the last copy.
#[derive(Clone)]
pub struct Files {
    shared: Arc<Shared>,
    _tasks: Arc<Tasks>,
}

struct Tasks(Arc<Shared>);

impl Drop for Tasks {
    fn drop(&mut self) {
        // Every step can be repeated, so nobody has to wait for a server that may not answer.
        for task in self.0.tasks.lock().unwrap_or_else(PoisonError::into_inner).drain(..) {
            task.abort();
        }
    }
}

struct Shared {
    dir: PathBuf,
    options: Options,
    core: Mutex<Core>,
    /// Something is to be done for the server.
    wake: Notify,
    /// Something is to be kept here.
    keep: Notify,
    /// From now on, there is another connection.
    another: Notify,
    changes: broadcast::Sender<Change>,
    tasks: Mutex<Vec<AbortHandle>>,
    _lock: File,
}

struct Upload {
    store: i64,
    size: u64,
    progress: Progress,
    cancel: Arc<Notify>,
}

impl Upload {
    /// As long as a part is missing, the server cannot have taken the file, and stopping is safe. After that, nobody
    /// would know which version the server has, and the next one would look like a change of somebody else.
    fn stop(&self) {
        if self.progress.bytes() + (1 << 20) < self.size {
            self.cancel.notify_one();
        }
    }
}

/// Everything that changes, behind one lock. Nobody waits for a server while holding it.
struct Core {
    db: Db,
    storage: Storage,
    never: Never,
    contents: HashMap<i64, Arc<Content>>,
    /// Open files: how many read, how many write.
    open: HashMap<i64, (usize, usize)>,
    /// Files whose next write needs no preparation, and when they were last written.
    ready: HashMap<i64, u64>,
    gates: HashMap<i64, Arc<tokio::sync::Mutex<()>>>,
    uploads: HashMap<i64, Upload>,
    /// Nothing is done with these before this moment.
    later: HashMap<i64, Instant>,
    /// When a folder was last listed.
    seen: HashMap<i64, Instant>,
    /// Places on the server that are being changed right now.
    busy: HashSet<(i64, String)>,
    /// Places that were changed while somebody was listing. An older listing knows nothing about that.
    touched: HashMap<(i64, String), u64>,
    clock: u64,
    listings: usize,
    /// How often folders have disappeared from the server. What was listed before that may be about an older folder
    /// with the same path.
    vanished: u64,
    link: Link,
    since: SystemTime,
    saved: VecDeque<(i64, SystemTime)>,
    /// What should be here and cannot be fetched, and why.
    missing: BTreeMap<i64, String>,
    again: Instant,
    pause: Duration,
    /// Folders that the server does not let go. They are deleted where they are.
    rooted: HashSet<i64>,
    /// A person agreed to delete these, and nothing that is deleted later.
    agreed: HashSet<i64>,
    /// How much waits for a yes, and what belongs to it.
    asked: usize,
    asked_about: Vec<i64>,
    space: Option<(Instant, Option<Space>)>,
    /// Documents that are open here: the folder, and the sign that a program has put into it.
    holds: HashMap<(i64, String), hold::Hold>,
    /// Files that others have open, and who that is.
    taken: HashMap<i64, String>,
    /// Where the system shows this location, if it keeps the files itself.
    top: Option<PathBuf>,
    /// The server says it when anything changes, and whether it says where.
    told: Option<bool>,
    /// Something has happened that may allow local copies to go, although nobody has a file open.
    untidy: bool,
}

/// An open file. Closes itself.
pub struct Handle {
    shared: Arc<Shared>,
    id: i64,
    write: bool,
    /// Readers stay with the version that they have opened, as long as nobody changes it here.
    content: Arc<Content>,
}

impl Handle {
    pub fn id(&self) -> u64 {
        self.id as u64
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.shared.close(self.id, self.write);
    }
}

impl Files {
    /// Must be called inside a Tokio runtime, which then does the work in the background.
    pub fn open(dir: &Path, storage: Storage, options: Options) -> Result<Self> {
        fs::create_dir_all(dir.join("content")).map_err(here)?;
        let lock = File::options().create(true).truncate(false).write(true).open(dir.join("lock")).map_err(here)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(here(Self::IN_USE)),
            Err(TryLockError::Error(error)) => return Err(here(error)),
        }
        let mut core = Core {
            db: Db::open(dir)?,
            storage,
            never: options.never.clone(),
            contents: HashMap::new(),
            open: HashMap::new(),
            ready: HashMap::new(),
            gates: HashMap::new(),
            uploads: HashMap::new(),
            later: HashMap::new(),
            seen: HashMap::new(),
            busy: HashSet::new(),
            touched: HashMap::new(),
            clock: 0,
            listings: 0,
            vanished: 0,
            link: Link::Unknown,
            since: SystemTime::now(),
            saved: VecDeque::new(),
            missing: BTreeMap::new(),
            again: Instant::now(),
            pause: Duration::ZERO,
            rooted: HashSet::new(),
            agreed: HashSet::new(),
            asked: 0,
            asked_about: Vec::new(),
            space: None,
            holds: HashMap::new(),
            taken: HashMap::new(),
            top: None,
            told: None,
            untidy: true,
        };
        core.recover(dir)?;
        let shared = Arc::new(Shared {
            dir: dir.to_owned(),
            options,
            core: Mutex::new(core),
            wake: Notify::new(),
            keep: Notify::new(),
            another: Notify::new(),
            changes: broadcast::channel(1_024).0,
            tasks: Mutex::default(),
            _lock: lock,
        });
        shared.spawn(sync::run(shared.clone()));
        if shared.options.system_keeps {
            shared.spawn(sync::watch(shared.clone()));
            shared.spawn(listen::listen(shared.clone()));
        } else {
            shared.spawn(sync::keep(shared.clone()));
        }
        shared.spawn(sync::tidy(shared.clone()));
        if let Some(costly) = shared.options.costly.clone() {
            shared.spawn(sync::save_money(shared.clone(), costly));
        }
        shared.hold_again();
        Ok(Self { shared: shared.clone(), _tasks: Arc::new(Tasks(shared)) })
    }

    pub const ROOT: u64 = ROOT as u64;
    /// What [`Files::open`] says while somebody else has the same folder open.
    pub const IN_USE: &str = "another Mountli already works with this location";

    /// Whether something new with this name never goes to the server.
    pub fn stays_here(&self, name: &str) -> bool {
        self.shared.options.never.stays(name)
    }

    /// The network costs money at the moment, and this location leaves it to what somebody asks for.
    pub fn saves(&self) -> bool {
        self.shared.saves()
    }

    /// Ends when that is over. Whoever fetches something that nobody has asked for waits for this first. It does not
    /// keep the location open.
    pub fn until_free(&self) -> impl Future<Output = ()> + Send + use<> {
        let costly = self.shared.options.costly.clone();
        async move {
            if let Some(mut costly) = costly {
                let _ = costly.wait_for(|costly| !costly).await;
            }
        }
    }

    pub fn read_only(&self) -> bool {
        self.shared.options.read_only
    }

    /// The folder with the data of this location. What a system has to remember about it belongs here as well.
    pub fn dir(&self) -> &Path {
        &self.shared.dir
    }

    pub fn changes(&self) -> broadcast::Receiver<Change> {
        self.shared.changes.subscribe()
    }

    /// Everything in a folder. Without a connection, what was known last.
    pub async fn list(&self, folder: u64) -> Result<Vec<Item>> {
        let folder = folder as i64;
        self.shared.refresh(folder, self.shared.options.fresh, merge::FOR_A_FOLDER).await?;
        let core = self.shared.core();
        if self.shared.options.system_keeps {
            core.db.use_now(folder)?;
        }
        Ok(core.db.children(folder)?.into_iter().map(|row| core.item(row)).collect())
    }

    pub async fn find(&self, folder: u64, name: &str) -> Result<Item> {
        let known = self.shared.core().db.child(folder as i64, name)?.is_some();
        let patience = if known { merge::FOR_A_FILE } else { merge::FOR_A_FOLDER };
        self.shared.refresh(folder as i64, self.shared.options.fresh, patience).await?;
        let core = self.shared.core();
        core.db.child(folder as i64, name)?.map(|row| core.item(row)).ok_or(Error::Absent)
    }

    /// By the path from the top of the location.
    pub async fn at(&self, path: &str) -> Result<Item> {
        let mut item = self.about(Self::ROOT)?;
        for name in path.split('/').filter(|name| !name.is_empty()) {
            item = self.find(item.id, name).await?;
        }
        Ok(item)
    }

    pub fn about(&self, id: u64) -> Result<Item> {
        let core = self.shared.core();
        core.db.get(id as i64).map(|row| core.item(row))
    }

    /// The same, but something that was deleted here is gone, even if the server does not know yet.
    pub fn there(&self, id: u64) -> Result<Item> {
        let core = self.shared.core();
        let row = core.db.get(id as i64)?;
        if core.db.alive(row.id)? { Ok(core.item(row)) } else { Err(Error::Absent) }
    }

    /// What is known about a folder, without asking anybody.
    pub fn known(&self, folder: u64) -> Result<Vec<Item>> {
        let core = self.shared.core();
        Ok(core.db.children(folder as i64)?.into_iter().map(|row| core.item(row)).collect())
    }

    /// Everything that is known and has this text in its name, without asking anybody.
    pub fn named(&self, text: &str, count: usize) -> Result<Vec<Item>> {
        let core = self.shared.core();
        Ok(core.db.named(text, count)?.into_iter().map(|row| core.item(row)).collect())
    }

    /// The files that programs have opened last.
    pub fn opened(&self, count: usize) -> Result<Vec<Item>> {
        let core = self.shared.core();
        Ok(core.db.opened(count)?.into_iter().map(|(row, _)| core.item(row)).collect())
    }

    pub fn path(&self, id: u64) -> Result<String> {
        self.shared.core().db.path(id as i64)
    }

    pub fn open_file(&self, id: u64, write: bool) -> Result<Handle> {
        self.shared.open(id as i64, write)
    }

    pub fn create_file(&self, folder: u64, name: &str) -> Result<Handle> {
        self.shared.may_change()?;
        let id = {
            let mut core = self.shared.core();
            core.free(folder as i64, name)?;
            let store = core.db.next_store()?;
            File::create(self.shared.content_path(store)).map_err(here)?;
            core.db.insert_new(folder as i64, name, false, store)?
        };
        self.shared.announce_name(folder as i64, name);
        self.shared.sign(folder as i64, name);
        self.shared.open(id, true)
    }

    pub fn create_folder(&self, folder: u64, name: &str) -> Result<Item> {
        self.shared.may_change()?;
        let item = {
            let mut core = self.shared.core();
            core.free(folder as i64, name)?;
            let id = core.db.insert_new(folder as i64, name, true, 0)?;
            core.wait(id, self.shared.options.quiet);
            core.item(core.db.get(id)?)
        };
        self.shared.announce_name(folder as i64, name);
        self.shared.wake.notify_one();
        Ok(item)
    }

    pub async fn read(&self, handle: &Handle, range: Range<u64>) -> Result<Bytes> {
        self.shared.read(handle, range).await
    }

    pub async fn write(&self, handle: &Handle, offset: u64, bytes: &[u8]) -> Result<()> {
        if !handle.write {
            return Err(Error::Refused("the file is only open for reading".to_owned()));
        }
        let content = self.shared.prepare(handle.id, u64::MAX).await?;
        content.write(bytes, offset).map_err(here_or_full)
    }

    pub async fn set_size(&self, id: u64, size: u64) -> Result<()> {
        let handle = self.open_file(id, true)?;
        let content = self.shared.prepare(handle.id, size).await?;
        content.set_size(size).map_err(here_or_full)
    }

    pub fn set_modified(&self, id: u64, time: SystemTime) -> Result<()> {
        self.shared.may_change()?;
        let id = id as i64;
        let mut core = self.shared.core();
        let row = core.db.get(id)?;
        if let Some(last) = core.ready.get_mut(&id) {
            *last = millis(time);
        }
        let size = core.item(row).size;
        core.db.set_about(id, size, millis(time))
    }

    /// Everything that was written is on the disk of this device when this returns.
    pub fn save(&self, handle: &Handle) -> Result<()> {
        if handle.write { self.shared.save(handle.id) } else { Ok(()) }
    }

    /// Creates a file with the content of another file on this device. What has the name already stays, and the new one
    /// gets another, unless both are the same.
    pub async fn add(&self, folder: u64, name: &str, from: &Path, modified: SystemTime) -> Result<Item> {
        self.add_if(folder, name, from, modified, || true).await
    }

    /// The same for a file that somebody may still write into. `same` is asked after the copy, and says whether it is
    /// still the same file. Otherwise the answer is [`Error::Changed`], and nothing has happened.
    pub async fn add_if(
        &self,
        folder: u64,
        name: &str,
        from: &Path,
        modified: SystemTime,
        same: impl FnOnce() -> bool,
    ) -> Result<Item> {
        self.shared.may_change()?;
        check(name)?;
        let (store, size) = self.shared.copy_in(from, same).await?;
        if let Some(item) = self.is_there(folder, name, store, size, millis(modified)).await {
            self.shared.core().discard(&self.shared, 0, store);
            return Ok(item);
        }
        let (item, old) = {
            let mut core = self.shared.core();
            let free = core.free(folder as i64, name);
            let old = core.db.child(folder as i64, name)?;
            match (free, &old) {
                (Ok(()), _) | (Err(Error::Exists), Some(_)) => {}
                (answer, _) => {
                    core.discard(&self.shared, 0, store);
                    return Err(answer.err().unwrap_or(Error::Absent));
                }
            }
            let name = if old.is_some() { core.second_name(folder as i64, name)? } else { name.to_owned() };
            let id = core.db.insert_whole(folder as i64, &name, store, size, millis(modified))?;
            if let Some(old) = old.as_ref().filter(|old| !old.folder) {
                core.db.add_conflict(id, old.id)?;
            }
            core.wait(id, self.shared.options.quiet);
            (core.item(core.db.get(id)?), old)
        };
        drop(old);
        self.shared.announce_name(folder as i64, &item.name);
        self.shared.wake.notify_one();
        Ok(item)
    }

    /// The file with this name, if it is the same as the one in `store`. Size and time can be the same by chance, when
    /// two people work on a file at once, so only the content counts.
    async fn is_there(&self, folder: u64, name: &str, store: i64, size: u64, modified: u64) -> Option<Item> {
        const CLOSE: u64 = 2_000;
        let row = self.shared.core().db.child(folder as i64, name).ok()??;
        if row.folder || row.size != size || row.modified.abs_diff(modified) >= CLOSE {
            return None;
        }
        if row.modified != modified {
            let mut store = File::open(self.shared.content_path(store)).ok()?;
            let (item, source) = self.source(row.id as u64).ok()?;
            let mut mine = Vec::new();
            let compare = |piece: &[u8]| {
                mine.resize(piece.len(), 0);
                store.read_exact(&mut mine).map_err(here)?;
                if mine == piece { Ok(()) } else { Err(Error::Exists) }
            };
            self.pieces(&item, source, 0..size, compare).await.ok()?;
        }
        let core = self.shared.core();
        let now = core.db.child(folder as i64, name).ok()??;
        (now.id == row.id && now.edition == row.edition).then(|| core.item(now))
    }

    /// Replaces the whole content with that of another file on this device. `edition` is the one that was changed. If
    /// there is a newer one by now, both are kept.
    pub async fn take(&self, id: u64, edition: u64, from: &Path, modified: SystemTime) -> Result<Item> {
        self.replace(id, edition, from, modified, || true, true).await
    }

    /// The same for the copy that the system keeps itself, and that somebody may still write into, see
    /// [`Files::add_if`]. If Mountli was ended before it could tell the system about a new edition, the system still
    /// names an old one. That is no conflict, as long as everything since then came from the same copy.
    pub async fn take_if(
        &self,
        id: u64,
        edition: u64,
        from: &Path,
        modified: SystemTime,
        same: impl FnOnce() -> bool,
    ) -> Result<Item> {
        self.replace(id, edition, from, modified, same, false).await
    }

    async fn replace(
        &self,
        id: u64,
        edition: u64,
        from: &Path,
        modified: SystemTime,
        same: impl FnOnce() -> bool,
        outside: bool,
    ) -> Result<Item> {
        self.shared.may_change()?;
        let id = id as i64;
        let _gate = self.shared.gate(id).lock_owned().await;
        let (store, size) = self.shared.copy_in(from, same).await?;
        let item = {
            let mut core = self.shared.core();
            let row = match core.db.get(id) {
                Ok(row) if !row.folder && core.db.alive(id)? => row,
                answer => {
                    core.discard(&self.shared, 0, store);
                    return Err(answer.err().unwrap_or(Error::Absent));
                }
            };
            // All at once, because after a crash in the middle nobody would know whether the content is complete.
            let taken = core.db.change(|db| {
                let known = if outside { row.edition } else { row.outside };
                if !row.changed() && (edition as i64) < known && row.mark.is_some() {
                    // No server has this version, so the upload finds out that there are two.
                    db.set_mark(id, Some(&mountli_storage::Mark::from("outdated".to_owned())))?;
                }
                db.set_changed(id, store, outside)?;
                db.set_about(id, size, millis(modified))?;
                db.set_safe(id, db.get(id)?.version)
            });
            if let Err(error) = taken {
                core.discard(&self.shared, 0, store);
                return Err(error);
            }
            core.contents.remove(&id);
            core.discard(&self.shared, id, row.store);
            core.ready.remove(&id);
            core.changed_content(&self.shared, id)?;
            core.wait(id, self.shared.options.quiet);
            core.item(core.db.get(id)?)
        };
        self.shared.announce(Change::Status);
        self.shared.wake.notify_one();
        Ok(item)
    }

    /// Writes a part of a file into another file on this device, at the same place, without keeping it. Returns what
    /// the file was when that began.
    pub async fn copy_out(&self, id: u64, range: Range<u64>, to: &Path, arrived: impl Fn(u64)) -> Result<Item> {
        let (item, source) = self.source(id)?;
        let range = range.start.min(item.size)..range.end.min(item.size);
        if let Source::Here(store) = source {
            let (to, all, part) = (to.to_owned(), range == (0..item.size), range.clone());
            let copy = move || if all { fs::copy(store, to).map(drop) } else { copy_part(&store, &to, part) };
            tokio::task::spawn_blocking(copy).await.map_err(here)?.map_err(here_or_full)?;
            arrived(range.end - range.start);
            return Ok(item);
        }
        let mut target = File::options().create(true).truncate(false).write(true).open(to).map_err(here)?;
        target.seek(SeekFrom::Start(range.start)).map_err(here)?;
        let write = |piece: &[u8]| {
            target.write_all(piece).map_err(here_or_full)?;
            arrived(piece.len() as u64);
            Ok(())
        };
        self.pieces(&item, source, range, write).await.map(|()| item)
    }

    /// Hands over a part of a file piece by piece, without keeping it. Another content than that of `edition` would not
    /// fit to what the system shows, and is refused with [`Error::Changed`].
    pub async fn hand_out(
        &self,
        id: u64,
        edition: u64,
        range: Range<u64>,
        piece: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let (item, source) = self.source(id)?;
        if item.edition != edition || range.end > item.size {
            return Err(Error::Changed);
        }
        self.pieces(&item, source, range, piece).await
    }

    fn source(&self, id: u64) -> Result<(Item, Source)> {
        let core = self.shared.core();
        let row = core.db.get(id as i64)?;
        let source = if row.store != 0 && row.blocks.as_ref().is_some_and(Vec::is_empty) {
            Source::Here(self.shared.content_path(row.store))
        } else if row.size == 0 {
            Source::Nothing
        } else {
            Source::Server(core.storage.clone(), core.db.server_path(row.id)?, row.mark.clone())
        };
        Ok((core.item(row), source))
    }

    async fn pieces(
        &self,
        item: &Item,
        source: Source,
        range: Range<u64>,
        mut piece: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let mut missing = range.end - range.start;
        let (storage, path, mark) = match source {
            _ if missing == 0 => return Ok(()),
            Source::Nothing => return Err(Error::Changed),
            Source::Here(store) => {
                let mut store = File::open(store).map_err(here)?;
                store.seek(SeekFrom::Start(range.start)).map_err(here)?;
                let mut bytes = vec![0; 1 << 20];
                while missing > 0 {
                    let count = missing.min(bytes.len() as u64) as usize;
                    store.read_exact(&mut bytes[..count]).map_err(here)?;
                    piece(&bytes[..count])?;
                    missing -= count as u64;
                }
                return Ok(());
            }
            Source::Server(storage, path, mark) => (storage, path, mark),
        };
        let answer = async {
            let mark = mark.as_ref().ok_or(Error::Changed)?;
            let mut pieces = storage.stream(&path, range, Some(mark)).await?;
            while let Some(found) = pieces.next().await {
                let found = found?;
                piece(&found)?;
                missing = missing.saturating_sub(found.len() as u64);
            }
            if missing > 0 {
                return Err(Error::Unreachable("the transfer ended early".to_owned()));
            }
            Ok(())
        };
        let answer = answer.await;
        self.shared.heard(&answer);
        if matches!(answer, Err(Error::Changed | Error::Absent)) {
            // There is a newer version. The next look at the folder finds it.
            self.shared.core().seen.remove(&(item.parent as i64));
            let _ = self.shared.refresh(item.parent as i64, Duration::ZERO, Duration::from_secs(20)).await;
        }
        answer
    }

    /// Gives something a new place. What has the name already stays, and this one gets another.
    pub fn place(&self, id: u64, folder: u64, name: &str) -> Result<Item> {
        match self.rename(id, folder, name, false) {
            Err(Error::Exists) => {
                let name = self.shared.core().second_name(folder as i64, name)?;
                self.rename(id, folder, &name, false)?;
            }
            answer => answer?,
        }
        self.about(id)
    }

    /// The number of the last news, to ask from there on.
    pub fn latest(&self) -> Result<u64> {
        self.shared.core().db.latest()
    }

    /// What happened since `since`. `None` means that nobody knows any more, and that everything has to be listed again.
    pub fn news(&self, since: u64) -> Result<Option<News>> {
        const MOST: usize = 500;
        let core = self.shared.core();
        let Some(found) = core.db.news(since, MOST)? else { return Ok(None) };
        let mut news = News {
            until: found.last().map_or(since, |(number, ..)| *number),
            changed: Vec::new(),
            gone: Vec::new(),
            more: found.len() == MOST,
        };
        for (_, id, gone) in found {
            match core.db.get(id) {
                Ok(row) if !gone => news.changed.push(core.item(row)),
                Ok(_) | Err(Error::Absent) => news.gone.push(id as u64),
                Err(error) => return Err(error),
            }
        }
        Ok(Some(news))
    }

    /// What is new since `since` and is to stay on this device, and the number to ask with the next time. For systems
    /// with copies of their own. A folder is only named as long as nobody has looked into it. Afterwards, what is in it
    /// is named itself.
    pub fn news_to_keep(&self, since: u64) -> Result<(Vec<u64>, u64)> {
        let (mut wanted, mut until) = (Vec::new(), since);
        loop {
            let Some(news) = self.news(until)? else {
                let all = self.kept()?.into_iter().map(|(id, ..)| id).collect();
                return Ok((all, self.latest()?));
            };
            until = news.until;
            let core = self.shared.core();
            for item in news.changed {
                let seen = item.folder && core.db.get(item.id as i64)?.listed;
                if !seen && core.db.is_kept(item.id as i64)? {
                    wanted.push(item.id);
                }
            }
            if !news.more {
                return Ok((wanted, until));
            }
        }
    }

    /// Whether this is to stay on this device, because of itself or a folder that it is in.
    pub fn stays(&self, id: u64) -> Result<bool> {
        self.shared.core().db.is_kept(id as i64)
    }

    /// Gives something a new place. With `replace`, a file there disappears, in the one step that programs rely on.
    pub fn rename(&self, id: u64, folder: u64, name: &str, replace: bool) -> Result<()> {
        self.shared.rename(id as i64, folder as i64, name, replace)
    }

    /// This name, or one like it if something in the folder has it already, such as `Letter (2).txt`.
    pub fn spare_name(&self, folder: u64, name: &str) -> Result<String> {
        let core = self.shared.core();
        let (start, end) = names::split(name);
        let (mut found, mut number) = (name.to_owned(), 1);
        while core.db.child(folder as i64, &found)?.is_some() || core.db.at_server(folder as i64, &found)?.is_some() {
            number += 1;
            found = format!("{start} ({number}){end}");
        }
        Ok(found)
    }

    /// Without `all`, a folder has to be empty.
    pub fn remove(&self, id: u64, all: bool) -> Result<()> {
        self.shared.remove(id as i64, all)
    }

    /// Keeps a file, or everything in a folder, on this device.
    pub fn keep(&self, id: u64, keep: bool) -> Result<()> {
        {
            let mut core = self.shared.core();
            core.db.set_kept(id as i64, keep)?;
            core.untidy |= !keep;
        }
        self.shared.keep.notify_one();
        self.shared.announce(Change::Status);
        if keep {
            self.shared.announce(Change::Keep { id });
        }
        Ok(())
    }

    /// Frees the space of a file, or of everything in a folder. Changes that the server does not have yet stay.
    pub fn free(&self, id: u64) -> Result<()> {
        let mut core = self.shared.core();
        let mut rows = core.db.below(id as i64)?;
        rows.push(core.db.get(id as i64)?);
        for row in rows {
            if row.kept {
                core.db.set_kept(row.id, false)?;
            }
            core.forget_content(&self.shared, &row)?;
        }
        drop(core);
        self.shared.announce(Change::Free { id });
        self.shared.announce(Change::Status);
        Ok(())
    }

    /// The network is back, or somebody does not want to wait.
    pub fn wake(&self) {
        {
            let mut core = self.shared.core();
            core.again = Instant::now();
            core.pause = Duration::ZERO;
            core.later.clear();
            core.seen.clear();
        }
        self.shared.wake.notify_one();
        self.shared.keep.notify_one();
    }

    /// A person agrees to everything that is waiting to be deleted now.
    pub fn agree_to_delete(&self) {
        {
            let mut core = self.shared.core();
            let now = std::mem::take(&mut core.asked_about);
            core.agreed.extend(now);
        }
        self.shared.wake.notify_one();
    }

    /// Brings back everything that is waiting to be deleted.
    pub fn undo_delete(&self) -> Result<()> {
        self.shared.undo_delete()
    }

    /// Goes on with another login.
    pub fn set_storage(&self, storage: Storage) {
        {
            let mut core = self.shared.core();
            core.keep_locks(&storage);
            core.storage = storage;
            core.link = Link::Unknown;
        }
        self.shared.another.notify_waiters();
        self.wake();
    }

    pub fn decide(&self, mine: u64, choice: Choice) -> Result<()> {
        let other = {
            let core = self.shared.core();
            let conflicts = core.db.conflicts()?;
            let (_, other, _) = conflicts.into_iter().find(|(known, ..)| *known == mine as i64).ok_or(Error::Absent)?;
            core.db.end_conflict(mine as i64)?;
            core.db.get(other)
        };
        match (choice, other) {
            (Choice::Mine, Ok(Row { parent: Some(parent), name, .. })) => {
                self.shared.rename(mine as i64, parent, &name, true)?;
            }
            (Choice::Other, _) => self.shared.remove(mine as i64, false)?,
            _ => {}
        }
        self.shared.announce(Change::Status);
        Ok(())
    }

    /// Room on the server, if it says so. An old answer is good enough for a minute.
    pub async fn space(&self) -> Option<Space> {
        let (storage, last) = {
            let core = self.shared.core();
            (core.storage.clone(), core.space)
        };
        if let Some((_, space)) = last.filter(|(time, _)| time.elapsed() < Duration::from_secs(60)) {
            return space;
        }
        let space = storage.space().await.ok().flatten();
        self.shared.core().space = Some((Instant::now(), space));
        space
    }

    /// Before the end: everything that programs wrote is on the disk of this device.
    pub fn settle(&self) -> Result<()> {
        let open: Vec<i64> = self.shared.core().ready.keys().copied().collect();
        open.into_iter().try_for_each(|id| self.shared.save(id))
    }

    /// Everything that a person wants to have on this device: its number, its path, and whether it is a folder.
    pub fn kept(&self) -> Result<Vec<(u64, String, bool)>> {
        let core = self.shared.core();
        core.db.kept()?.into_iter().map(|row| Ok((row.id as u64, core.db.path(row.id)?, row.folder))).collect()
    }

    pub fn status(&self) -> Result<Status> {
        let core = self.shared.core();
        let saving = self.shared.saves() && !core.waiting()?.is_empty();
        Ok(Status { saving, ..core.status()? })
    }

    /// Waits until the server has everything. For programs that end afterwards.
    pub async fn finished(&self) -> Result<()> {
        loop {
            {
                let core = self.shared.core();
                match &core.link {
                    Link::Offline(why) => return Err(Error::Unreachable(why.clone())),
                    Link::Stopped(error) => return Err(error.clone()),
                    _ => {}
                }
                if !core.unfinished()? {
                    return Ok(());
                }
                if self.shared.saves() && !core.waiting()?.is_empty() && core.elsewhere()? == 0 {
                    return Err(Error::Unreachable("the files wait for a network that costs nothing".to_owned()));
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// The same for somebody who cannot wait for ever: it ends with an error if nothing moves for this long. A server
    /// that was away gets another chance at once.
    pub async fn finish(&self, still: Duration) -> Result<()> {
        if matches!(self.status()?.link, Link::Offline(_)) {
            self.wake();
        }
        let (mut last, mut moved) = (None, Instant::now());
        loop {
            match tokio::time::timeout(LOOK, self.finished()).await {
                Ok(Err(error)) if !matches!(error, Error::Unreachable(_)) || self.saves() => return Err(error),
                Ok(Err(_)) => tokio::time::sleep(LOOK).await,
                Ok(Ok(())) => return Ok(()),
                Err(_) => {}
            }
            let Status { waiting_changes, waiting_bytes, transfers, .. } = self.status()?;
            let sent: u64 = transfers.iter().map(|transfer| transfer.done).sum();
            let now = Some((waiting_changes, waiting_bytes, sent));
            if now != last {
                (last, moved) = (now, Instant::now());
            } else if moved.elapsed() >= still {
                return Err(Error::Unreachable("nothing moves".to_owned()));
            }
        }
    }
}

/// Enough for a screen.
const SOME: usize = 20;
/// How often somebody who waits has another look.
const LOOK: Duration = Duration::from_millis(250);

fn here_or_full(error: std::io::Error) -> Error {
    match error.kind() {
        std::io::ErrorKind::StorageFull => Error::Full,
        // This is about one file, and the others can still come.
        std::io::ErrorKind::FileTooLarge => Error::Refused("the disk does not take files of this size".to_owned()),
        _ => here(error),
    }
}

impl Shared {
    fn core(&self) -> MutexGuard<'_, Core> {
        self.core.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn saves(&self) -> bool {
        self.options.costly.as_ref().is_some_and(|costly| *costly.borrow())
    }

    /// Work that ends together with the location.
    fn spawn<T: Send + 'static>(&self, work: impl Future<Output = T> + Send + 'static) -> JoinHandle<T> {
        let task = tokio::spawn(work);
        let mut tasks = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        tasks.retain(|task| !task.is_finished());
        tasks.push(task.abort_handle());
        task
    }

    fn content_path(&self, store: i64) -> PathBuf {
        content_path(&self.dir, store)
    }

    /// Copies a file into the store and makes sure that it stays. On most disks that needs no space.
    async fn copy_in(&self, from: &Path, same: impl FnOnce() -> bool) -> Result<(i64, u64)> {
        let store = self.core().db.next_store()?;
        let path = self.content_path(store);
        // What lies in the folder of this location was only put there for this. A film would need its space twice.
        let own = from.parent() == Some(&self.dir);
        let (from, to) = (from.to_owned(), path.clone());
        let size = tokio::task::spawn_blocking(move || {
            let moved = if own { fs::rename(from, &to) } else { fs::copy(from, &to).map(drop) };
            let copied = moved.and_then(|()| {
                writable(&to)?;
                let file = File::options().write(true).open(&to)?;
                file.sync_data()?;
                Ok(file.metadata()?.len())
            });
            copied.inspect_err(|_| drop(fs::remove_file(&to)))
        });
        let size = size.await.map_err(here)?.map_err(here_or_full)?;
        if !same() {
            let _ = fs::remove_file(path);
            return Err(Error::Changed);
        }
        Ok((store, size))
    }

    fn announce(&self, change: Change) {
        // Nobody has to listen.
        let _ = self.changes.send(change);
    }

    fn announce_name(&self, parent: i64, name: &str) {
        self.announce(Change::Name { parent: parent as u64, name: name.to_owned() });
    }

    /// Only one at a time prepares a file for changes.
    fn gate(&self, id: i64) -> Arc<tokio::sync::Mutex<()>> {
        let mut core = self.core();
        core.gates.retain(|_, gate| Arc::strong_count(gate) > 1);
        core.gates.entry(id).or_default().clone()
    }

    fn may_change(&self) -> Result<()> {
        if self.options.read_only { Err(Error::Refused("this location is read only".to_owned())) } else { Ok(()) }
    }

    fn open(self: &Arc<Self>, id: i64, write: bool) -> Result<Handle> {
        if write {
            self.may_change()?;
        }
        let mut core = self.core();
        let row = core.db.get(id)?;
        if row.folder {
            return Err(Error::Refused("this is a folder".to_owned()));
        }
        if let Some(who) = core.taken_by(&row).filter(|_| write) {
            return Err(Error::Locked(who.clone()));
        }
        let content = core.content(self, &row)?;
        core.db.use_now(id)?;
        let count = core.open.entry(id).or_default();
        if write {
            count.1 += 1
        } else {
            count.0 += 1
        }
        Ok(Handle { shared: self.clone(), id, write, content })
    }

    fn close(self: &Arc<Self>, id: i64, write: bool) {
        let mut core = self.core();
        let Some(count) = core.open.get_mut(&id) else { return };
        if write {
            count.1 -= 1
        } else {
            count.0 -= 1
        }
        let (last, last_writer) = (*count == (0, 0), write && count.1 == 0);
        if last {
            core.open.remove(&id);
        }
        if !last_writer {
            return;
        }
        if !core.ready.contains_key(&id) {
            // Nothing was written, but the file may be new.
            core.wait(id, self.options.quiet);
            drop(core);
            return self.wake.notify_one();
        }
        if let Err(error) = core.note(id) {
            tracing::error!("a change cannot be noted: {error}");
        }
        core.wait(id, self.options.quiet);
        drop(core);
        // The program does not have to wait for the disk. Until this is done, the change counts as unsafe.
        let shared = self.clone();
        let save = move || {
            if let Err(error) = shared.save(id) {
                tracing::error!("a change cannot be written to this disk: {error}");
            }
            shared.wake.notify_one();
        };
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => drop(runtime.spawn_blocking(save)),
            Err(_) => save(),
        }
        self.announce(Change::Status);
    }

    fn save(&self, id: i64) -> Result<()> {
        let (content, version, done) = {
            let mut core = self.core();
            let row = match core.db.get(id) {
                Ok(row) if row.changed() => row,
                // Deleted in the meantime, or nothing to save.
                Ok(_) | Err(Error::Absent) => return Ok(()),
                Err(error) => return Err(error),
            };
            let content = core.content(self, &row)?;
            core.note(id)?;
            // As long as a program writes, more can follow at any time.
            let done = core.open.get(&id).is_none_or(|(_, writers)| *writers == 0);
            if done {
                // Whoever writes again has to say so first.
                core.ready.remove(&id);
            }
            (content, row.version, done)
        };
        content.save().map_err(here_or_full)?;
        if done { self.core().db.set_safe(id, version) } else { Ok(()) }
    }

    async fn read(self: &Arc<Self>, handle: &Handle, range: Range<u64>) -> Result<Bytes> {
        let (content, row) = {
            let core = self.core();
            match core.db.get(handle.id) {
                // Somebody changes the file here, and everybody sees that.
                Ok(row) if row.changed() => {
                    (core.contents.get(&handle.id).cloned().unwrap_or_else(|| handle.content.clone()), Some(row))
                }
                Ok(row) => (handle.content.clone(), Some(row)),
                // A program may go on reading a file that was deleted.
                Err(_) => (handle.content.clone(), None),
            }
        };
        let answer = content.read(range, || self.reader(row.as_ref().ok_or(Error::Absent)?, &content)).await;
        self.heard(&answer);
        if matches!(answer, Err(Error::Changed | Error::Absent))
            && let Some(parent) = row.and_then(|row| row.parent)
        {
            // There is a newer version. Whoever opens the file again gets it.
            self.core().seen.remove(&parent);
        }
        answer
    }

    fn reader(&self, row: &Row, content: &Content) -> Result<mountli_storage::Reader> {
        // Parts of two versions do not fit together. Without a mark nobody knows which version the server has.
        let same = row.store == content.store;
        let mark = row.mark.clone().filter(|_| same).ok_or(Error::Changed)?;
        let core = self.core();
        Ok(core.storage.open(&core.db.server_path(row.id)?, content.size(), Some(mark)))
    }

    /// Makes a file ready to be changed. `needed` is how much of the old content has to stay.
    async fn prepare(self: &Arc<Self>, id: i64, needed: u64) -> Result<Arc<Content>> {
        let now = millis(SystemTime::now());
        {
            let mut core = self.core();
            if let (Some(last), true) = (core.ready.get_mut(&id).map(|last| *last = now), needed > 0) {
                let () = last;
                if let Some(content) = core.contents.get(&id) {
                    return Ok(content.clone());
                }
            }
        }
        let _gate = self.gate(id).lock_owned().await;
        let content = {
            let mut core = self.core();
            let row = core.db.get(id)?;
            core.content(self, &row)?
        };
        // The rest of the old version has to be here first. Later it may not exist any more.
        let needed = needed.min(content.size());
        for block in 0..content::blocks(needed) {
            let fetched = content.fetch(block, || {
                let row = self.core().db.get(id)?;
                self.reader(&row, &content)
            });
            let fetched = fetched.await;
            self.heard(&fetched);
            if fetched?.is_some() {
                return Err(Error::Full);
            }
        }
        // An upload reads from the old file, which therefore stays as it is.
        let sending = self.core().uploads.get(&id).is_some_and(|upload| upload.store == content.store);
        let mut store = None;
        if sending || needed == 0 {
            let new = self.core().db.next_store()?;
            let path = self.content_path(new);
            if needed == 0 {
                File::create(path).map_err(here_or_full)?;
            } else {
                let content = content.clone();
                tokio::task::spawn_blocking(move || content.copy(&path)).await.map_err(here)?.map_err(here_or_full)?;
            }
            store = Some(new);
        }
        let mut core = self.core();
        let content = core.start_change(self, id, store)?;
        core.ready.insert(id, now);
        Ok(content)
    }

    fn rename(self: &Arc<Self>, id: i64, folder: i64, name: &str, replace: bool) -> Result<()> {
        self.may_change()?;
        check(name)?;
        let mut guard = self.core();
        let core = &mut *guard;
        let row = core.db.get(id)?;
        if !core.db.alive(id)? {
            return Err(Error::Absent);
        }
        let old = (row.parent.ok_or(Error::Absent)?, row.name.clone());
        if old == (folder, name.to_owned()) {
            return Ok(());
        }
        if !core.db.get(folder)?.folder || core.db.inside(folder, id)? {
            return Err(Error::Refused("this folder cannot be the target".to_owned()));
        }
        let target = core.db.child(folder, name)?;
        let mut gone = None;
        if let Some(target) = &target {
            if !replace || target.folder != row.folder {
                return Err(Error::Exists);
            }
            if target.folder && !core.empty(target)? {
                return Err(Error::Refused("the folder is not empty".to_owned()));
            }
            gone = Some(target.clone());
        }
        let sending = gone.as_ref().is_some_and(|gone| core.uploads.contains_key(&gone.id));
        core.db.change(|db| {
            if let Some(gone) = &gone {
                db.set_place(gone.id, None)?;
                match &gone.there {
                    // Mine is not on the server as it is, so it becomes a new version of the other one. That is one step
                    // on the server, and the file there is never missing.
                    Some((above, called)) if row.changed() && !row.folder && !sending => {
                        db.set_there(gone.id, None)?;
                        db.set_there(id, Some((*above, called)))?;
                        db.set_mark(id, gone.mark.as_ref())?;
                        match &row.there {
                            Some((above, called)) => {
                                db.set_there(gone.id, Some((*above, called)))?;
                                db.set_mark(gone.id, row.mark.as_ref())?;
                            }
                            None => db.delete(gone.id)?,
                        }
                    }
                    None if !sending => db.delete(gone.id)?,
                    _ => {}
                }
            }
            db.set_place(id, Some((folder, name)))
        })?;
        if let Some(gone) = gone {
            core.drop_content(self, &gone)?;
            core.wait(gone.id, self.options.quiet);
        }
        // A folder that was never listed cannot be shown without a connection, and that stays so.
        core.wait(id, self.options.quiet);
        drop(guard);
        self.announce_name(old.0, &old.1);
        self.announce_name(folder, name);
        self.wake.notify_one();
        Ok(())
    }

    fn remove(self: &Arc<Self>, id: i64, all: bool) -> Result<()> {
        self.may_change()?;
        let mut guard = self.core();
        let core = &mut *guard;
        let row = core.db.get(id)?;
        let parent = row.parent.ok_or(Error::Absent)?;
        let below = if row.folder { core.db.below(id)? } else { Vec::new() };
        if !all && row.folder && !core.empty(&row)? {
            return Err(Error::Refused("the folder is not empty".to_owned()));
        }
        let sending: HashSet<i64> = core.uploads.keys().copied().collect();
        core.db.change(|db| {
            // What the server did not take does not matter any more.
            below.iter().chain([&row]).try_for_each(|item| db.set_problem(item.id, None))?;
            for item in &below {
                match &item.there {
                    // Goes together with the folder above it.
                    Some((above, _)) if Some(*above) == item.parent => {}
                    // Was moved into this folder, but is still somewhere else on the server.
                    Some(_) => db.set_place(item.id, None)?,
                    None if sending.contains(&item.id) => db.set_place(item.id, None)?,
                    None => db.delete(item.id)?,
                }
            }
            if row.there.is_some() || sending.contains(&id) { db.set_place(id, None) } else { db.delete(id) }
        })?;
        for item in below.iter().chain([&row]).filter(|item| !item.folder) {
            core.drop_content(self, item)?;
        }
        core.agreed.remove(&id);
        core.wait(id, self.options.quiet);
        drop(guard);
        self.announce_name(parent, &row.name);
        self.announce(Change::Status);
        self.wake.notify_one();
        Ok(())
    }

    fn undo_delete(self: &Arc<Self>) -> Result<()> {
        let mut guard = self.core();
        let core = &mut *guard;
        for row in core.db.deleted()? {
            if let Some((above, called)) = &row.there {
                core.revive(&row, *above, called)?;
                self.announce_name(*above, called);
            }
        }
        core.asked = 0;
        core.asked_about.clear();
        core.agreed.clear();
        drop(guard);
        // Something new can have waited for the name of what comes back now.
        self.wake.notify_one();
        self.announce(Change::Status);
        Ok(())
    }
}

/// Where the content of a file comes from.
enum Source {
    /// All of it is in this file.
    Here(PathBuf),
    /// The path there, and the version that is known here.
    Server(Storage, String, Option<Mark>),
    Nothing,
}

/// A copy of a file that may not be changed is such a file as well, and could then neither be saved nor deleted.
fn writable(path: &Path) -> std::io::Result<()> {
    let mut permissions = fs::metadata(path)?.permissions();
    if permissions.readonly() {
        #[cfg(unix)]
        std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o600);
        #[cfg(not(unix))]
        #[expect(clippy::permissions_set_readonly_false, reason = "there is only this one attribute")]
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions)?;
    }
    Ok(())
}

fn copy_part(from: &Path, to: &Path, range: Range<u64>) -> std::io::Result<()> {
    let (mut from, mut to) = (File::open(from)?, File::options().create(true).truncate(false).write(true).open(to)?);
    from.seek(SeekFrom::Start(range.start))?;
    to.seek(SeekFrom::Start(range.start))?;
    std::io::copy(&mut from.take(range.end - range.start), &mut to).map(drop)
}

/// Names that no system could show, or that would lead somewhere else.
fn check(name: &str) -> Result<()> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']) || name.len() > 255 {
        return Err(Error::Refused("this name is not possible".to_owned()));
    }
    Ok(())
}

fn content_path(dir: &Path, store: i64) -> PathBuf {
    dir.join("content").join(format!("{store:x}"))
}

impl Core {
    /// After a crash or a normal end: looks at what is really on the disk.
    fn recover(&mut self, dir: &Path) -> Result<()> {
        self.db.delete_ghosts()?;
        self.db.forget_news(100_000)?;
        for row in self.db.waiting()? {
            let path = content_path(dir, row.store);
            let Ok(about) = fs::metadata(&path) else {
                tracing::error!("the content of a change is not on this disk any more");
                // The server still has the old version, if there was one.
                match row.there {
                    Some(_) => {
                        self.db.set_sent(row.id, row.version, None)?;
                        self.db.set_store(row.id, 0)?;
                    }
                    None => self.db.delete(row.id)?,
                }
                continue;
            };
            if row.safe == row.version {
                continue;
            }
            // Nobody knows whether the program was done. What is there is kept, but it does not replace anything.
            let time = about.modified().map_or(row.modified, millis);
            self.db.set_about(row.id, about.len(), time)?;
            if let (Some(parent), Some((above, called))) = (row.parent, &row.there) {
                let name = self.second_name(parent, &row.name)?;
                self.db.change(|db| {
                    db.set_there(row.id, None)?;
                    db.set_mark(row.id, None)?;
                    db.set_place(row.id, Some((parent, &name)))
                })?;
                // The next listing brings the version of the server back under the old name.
                tracing::warn!("a file was open when Mountli ended, both versions are kept");
                let _ = (above, called);
            }
        }
        for row in self.db.below(ROOT)?.into_iter().filter(|row| !row.folder && row.store != 0 && !row.changed()) {
            if !content_path(dir, row.store).exists() {
                self.db.set_store(row.id, 0)?;
            }
        }
        let known: HashSet<String> = self.db.stores()?.into_iter().map(|store| format!("{store:x}")).collect();
        for file in fs::read_dir(dir.join("content")).map_err(here)?.flatten() {
            if file.file_name().to_str().is_some_and(|name| !known.contains(name)) {
                let _ = fs::remove_file(file.path());
            }
        }
        Ok(())
    }

    fn item(&self, row: Row) -> Item {
        let mut item = Item {
            id: row.id as u64,
            parent: row.parent.unwrap_or(ROOT) as u64,
            state: self.state(&row),
            taken: self.taken_by(&row).cloned(),
            name: row.name,
            folder: row.folder,
            size: row.size,
            modified: moment(row.modified),
            kept: row.kept,
            edition: row.edition as u64,
        };
        if row.version != row.sent
            && let Some(last) = self.ready.get(&row.id)
            && let Some(content) = self.contents.get(&row.id)
        {
            item.size = content.size();
            item.modified = moment(*last);
        }
        item
    }

    fn state(&self, row: &Row) -> State {
        if self.uploads.contains_key(&row.id) {
            State::Sending
        } else if row.there.is_none() && row.id != ROOT && self.never.stays(&row.name) {
            State::Here
        } else if row.changed() || !row.on_server() {
            State::Waiting
        } else if row.folder {
            State::Both
        } else {
            match &row.blocks {
                _ if row.size == 0 => State::Both,
                Some(blocks) if blocks.is_empty() => State::Both,
                Some(_) => State::Partly,
                None => State::Server,
            }
        }
    }

    fn status(&self) -> Result<Status> {
        let waiting = self.waiting()?;
        let path = |id| self.db.path(id).unwrap_or_default();
        let mut transfers: Vec<_> = self
            .uploads
            .iter()
            .filter(|(id, _)| self.db.get(**id).is_ok_and(|row| row.parent.is_some()))
            .map(|(id, upload)| Transfer {
                path: path(*id),
                up: true,
                done: upload.progress.bytes().min(upload.size),
                size: upload.size,
            })
            .collect();
        transfers.sort_by(|a, b| a.path.cmp(&b.path));
        let conflict = |(mine, other, time)| Conflict {
            mine: mine as u64,
            mine_path: path(mine),
            other: other as u64,
            other_path: path(other),
            time: moment(time),
        };
        // What is deleted here has no place any more, and people know it by the one that it had.
        let place = |row: &Row| match (&row.parent, &row.there) {
            (None, Some((above, _))) => sync::join(&self.db.server_path(*above).unwrap_or_default(), &row.name),
            _ => path(row.id),
        };
        let problems = self.db.troubled()?.into_iter().map(|row| (place(&row), row.problem.unwrap_or_default()));
        let next = waiting.iter().filter(|row| !self.uploads.contains_key(&row.id)).take(SOME);
        let past = |row: Row, time| Past { path: path(row.id), time, state: self.state(&row) };
        // Deleted in the meantime: nothing to say about it any more.
        let saved = self.saved.iter().filter_map(|(id, time)| Some(past(self.db.get(*id).ok()?, *time)));
        Ok(Status {
            link: self.link.clone(),
            waiting_changes: waiting.len() + self.elsewhere()?,
            waiting_bytes: waiting.iter().map(|row| row.size).sum(),
            saving: false,
            asked_deletions: self.asked,
            transfers,
            conflicts: self.db.conflicts()?.into_iter().map(conflict).collect(),
            problems: problems.collect(),
            missing: self.missing.iter().map(|(id, why)| (path(*id), why.clone())).collect(),
            shared: self.shared(),
            here: self.db.space()?,
            since: self.since,
            next: next.map(|row| (path(row.id), row.size)).collect(),
            saved: saved.collect(),
            opened: self.db.opened(SOME)?.into_iter().map(|(row, time)| past(row, moment(time))).collect(),
        })
    }

    /// Files that are on their way to the server, without those that stay here.
    fn waiting(&self) -> Result<Vec<Row>> {
        let mut rows = self.db.waiting()?;
        rows.retain(|row| row.there.is_some() || !self.stays_here(row).unwrap_or(false));
        rows.retain(|row| self.db.alive(row.id).unwrap_or(false));
        Ok(rows)
    }

    /// How many others are new, moved or deleted here. Deletions that wait for a yes have a number of their own.
    fn elsewhere(&self) -> Result<usize> {
        let mut count = 0;
        for row in self.db.elsewhere()? {
            let waits = match row.parent {
                None => (self.asked == 0 || self.agreed.contains(&row.id)) && !self.replaced(&row)?,
                Some(_) if row.changed() && !row.folder => false,
                Some(_) => self.db.alive(row.id)? && !self.stays_here(&row)?,
            };
            count += usize::from(waits);
        }
        Ok(count)
    }

    /// Whether this or a folder around it never goes to the server, such as the trash of Linux.
    fn stays_here(&self, row: &Row) -> Result<bool> {
        let stays = |row: &Row| row.there.is_none() && row.id != ROOT && self.never.stays(&row.name);
        let (mut found, mut above) = (stays(row), row.parent);
        while let Some(id) = above.filter(|_| !found) {
            let row = self.db.get(id)?;
            (found, above) = (stays(&row), row.parent);
        }
        Ok(found)
    }

    fn unfinished(&self) -> Result<bool> {
        let folders = self.db.new_folders()?.iter().any(|row| !self.never.stays(&row.name));
        Ok(folders
            || !self.waiting()?.is_empty()
            || !self.uploads.is_empty()
            || !self.db.moved()?.is_empty()
            || !self.db.deleted()?.is_empty())
    }

    /// Nothing is sent for a while, because more is likely to follow.
    fn wait(&mut self, id: i64, quiet: Duration) {
        self.later.insert(id, Instant::now() + quiet);
    }

    /// Whether a folder is known to have nothing in it.
    fn empty(&self, folder: &Row) -> Result<bool> {
        Ok((folder.listed || !folder.on_server()) && self.db.children(folder.id)?.is_empty())
    }

    /// Checks that something new can have this name.
    fn free(&mut self, folder: i64, name: &str) -> Result<()> {
        check(name)?;
        let row = self.db.get(folder)?;
        if !row.folder || !self.db.alive(folder)? {
            return Err(Error::Absent);
        }
        if self.db.child(folder, name)?.is_some() { Err(Error::Exists) } else { Ok(()) }
    }

    fn content(&mut self, shared: &Shared, row: &Row) -> Result<Arc<Content>> {
        if let Some(content) = self.contents.get(&row.id) {
            return Ok(content.clone());
        }
        let (mut store, mut blocks) = (row.store, row.blocks.clone());
        if store == 0 {
            store = self.db.next_store()?;
            self.db.set_store(row.id, store)?;
            blocks = None;
        }
        let content = Content::open(shared.content_path(store), store, row.size, blocks).map_err(here_or_full)?;
        let content = Arc::new(content);
        self.contents.insert(row.id, content.clone());
        Ok(content)
    }

    /// Writes down that the content here is not the one of the server any more, before that is so.
    fn start_change(&mut self, shared: &Shared, id: i64, store: Option<i64>) -> Result<Arc<Content>> {
        let old = self.db.get(id)?;
        self.db.set_changed(id, store.unwrap_or(old.store), true)?;
        if let Some(store) = store {
            let size = fs::metadata(shared.content_path(store)).map_err(here)?.len();
            self.db.set_about(id, size, old.modified)?;
            self.contents.remove(&id);
            self.discard(shared, id, old.store);
        }
        self.changed_content(shared, id)
    }

    /// The content that is not the one of the server any more. Nobody needs what is being sent now, if something is.
    fn changed_content(&mut self, shared: &Shared, id: i64) -> Result<Arc<Content>> {
        if let Some(upload) = self.uploads.get(&id) {
            upload.stop();
        }
        let row = self.db.get(id)?;
        let content = self.content(shared, &row)?;
        content.own();
        content.rest();
        Ok(content)
    }

    /// Writes down size and time of a file that was changed.
    fn note(&mut self, id: i64) -> Result<()> {
        let Some(last) = self.ready.get(&id).copied() else { return Ok(()) };
        let Some(content) = self.contents.get(&id) else { return Ok(()) };
        let _ = content.set_modified(moment(last));
        match self.db.get(id) {
            Ok(_) => self.db.set_about(id, content.size(), last),
            Err(Error::Absent) => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Deletes a file with content that nobody needs any more. An upload that still reads it keeps it alive.
    fn discard(&self, shared: &Shared, id: i64, store: i64) {
        let sending = self.uploads.get(&id).is_some_and(|upload| upload.store == store);
        if store != 0 && !sending {
            let _ = fs::remove_file(shared.content_path(store));
        }
    }

    /// For something that was deleted here.
    fn drop_content(&mut self, shared: &Shared, row: &Row) -> Result<()> {
        self.contents.remove(&row.id);
        self.ready.remove(&row.id);
        self.discard(shared, row.id, row.store);
        if self.db.get(row.id).is_ok() {
            self.db.set_sent(row.id, row.version, self.db.get(row.id)?.mark.as_ref())?;
            self.db.set_store(row.id, 0)?;
        }
        Ok(())
    }

    /// Frees space, if the server has the same content and nobody uses it.
    fn forget_content(&mut self, shared: &Shared, row: &Row) -> Result<bool> {
        let used = self.open.contains_key(&row.id) || self.uploads.contains_key(&row.id);
        if row.folder || row.changed() || !row.on_server() || row.store == 0 || used {
            return Ok(false);
        }
        self.contents.remove(&row.id);
        self.db.set_store(row.id, 0)?;
        self.discard(shared, row.id, row.store);
        Ok(true)
    }

    /// A name for the second version, next to the first.
    fn second_name(&self, folder: i64, name: &str) -> Result<String> {
        let today = self.db.today()?;
        let mut number = 1;
        loop {
            let second = names::second(name, today, number);
            if self.db.child(folder, &second)?.is_none() && self.db.at_server(folder, &second)?.is_none() {
                return Ok(second);
            }
            number += 1;
        }
    }

    /// Something that was deleted here comes back, because the server has something newer.
    fn revive(&mut self, row: &Row, above: i64, called: &str) -> Result<()> {
        self.agreed.remove(&row.id);
        // Deleted in the middle of a swap of names, when it had none on the server.
        let called = if called.starts_with(AWAY) { &row.name } else { called };
        let name = match self.db.child(above, called)? {
            None => called.to_owned(),
            Some(_) => self.second_name(above, called)?,
        };
        self.db.set_place(row.id, Some((above, &name)))?;
        self.seen.remove(&above);
        // What was here is gone, also of everything that was deleted together with a folder. The next listing brings
        // what the server has.
        let inside = if row.folder { self.db.below_on_server(row.id)? } else { vec![self.db.get(row.id)?] };
        for item in inside.iter().filter(|item| !item.folder && item.store == 0) {
            if let Some((above, _)) = item.there.as_ref().filter(|(above, _)| item.parent == Some(*above)) {
                self.db.set_mark(item.id, None)?;
                self.seen.remove(above);
            }
        }
        Ok(())
    }
}
