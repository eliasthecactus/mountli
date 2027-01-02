//! Keeps the folder and the files of Mountli the same. One thread does this, one step after the other.
//!
//! It never relies on hearing about everything. Windows and Mountli only say where something may be different, and then
//! three things are compared: how the entry is in the folder, how it is for Mountli, and the note in the entry that
//! says how it was when both were the same. So it does not matter whether a change happened now, or while Mountli was
//! not running.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt, fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

use cloud_filter::placeholder::PinState;
use mountli_files::{DEEPEST, Files, Item, State, stays_here};
use mountli_storage::Error;
use tokio::{runtime::Handle, sync::Semaphore};

use crate::{
    Shared,
    disk::{self, Found, Note, millis},
    index::Seen,
    memory::Memory,
    native,
};

#[derive(Debug)]
pub enum Event {
    /// Something may have happened to these, from the top of the folder.
    Look(Vec<PathBuf>),
    /// Mountli knows something new.
    News,
    /// Nobody needs the content of this any more.
    Free(u64),
    /// Windows has just got all names in this folder.
    Listed(u64),
    /// Windows does not say any more what happens.
    Blind,
    /// Only to wake the keeper up. What counts is that `Shared::end` says so.
    End,
}

/// Many changes come together.
const TOGETHER: Duration = Duration::from_millis(100);
/// What is not there any more may turn up somewhere else a moment later.
const GRACE: Duration = Duration::from_secs(1);
/// How often to look at everything if Windows does not say what happens.
const BLIND: Duration = Duration::from_secs(60);
const FIRST_PAUSE: Duration = Duration::from_millis(200);
const LONGEST_PAUSE: Duration = Duration::from_secs(10);
/// How long a folder on the server may take to answer before the rest goes on.
const PATIENCE: Duration = Duration::from_secs(20);
/// Files that are brought here at the same time because a person wants to have them on this device.
const FETCHES: usize = 2;

#[derive(Debug)]
enum Trouble {
    /// Another program is not done yet.
    Busy,
    /// Mountli ends now, and goes on here after its next start.
    Ending,
    Disk(io::Error),
    Files(Error),
}

impl fmt::Display for Trouble {
    /// For the log, so without names and addresses.
    fn fmt(&self, text: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy => text.write_str("it is in use"),
            Self::Ending => text.write_str("Mountli ends"),
            Self::Disk(error) => write!(text, "{error}"),
            Self::Files(error) => text.write_str(error.kind()),
        }
    }
}

impl From<io::Error> for Trouble {
    fn from(error: io::Error) -> Self {
        if disk::is_in_use(&error) { Self::Busy } else { Self::Disk(error) }
    }
}

impl From<Error> for Trouble {
    fn from(error: Error) -> Self {
        if matches!(error, Error::Changed) { Self::Busy } else { Self::Files(error) }
    }
}

type Result<T> = std::result::Result<T, Trouble>;

/// Something in the folder.
struct Entry {
    parent: u64,
    name: String,
    /// From the top of the folder.
    path: PathBuf,
    found: Found,
}

pub struct Keeper {
    files: Files,
    runtime: Handle,
    shared: Shared,
    events: Receiver<Event>,
    memory: Memory,
    /// The same as it is on the disk.
    saved: Memory,
    /// What has to be tried again, when, and how often that was so already.
    later: HashMap<PathBuf, Instant>,
    tries: HashMap<PathBuf, u32>,
    /// Entries that are not where they were, and until when to wait for them.
    lost: HashMap<u64, Instant>,
    /// Files that have a new place, which one, and since when.
    moved: HashMap<u64, (PathBuf, Instant)>,
    /// Entries that were found and not compared yet.
    found: HashMap<u64, Entry>,
    /// When a file was taken over last, and how long that took.
    taken: HashMap<u64, (Instant, Duration)>,
    /// Folders in which something has happened. When it is quiet again, their names are compared once more.
    touched: HashSet<u64>,
    fetches: Arc<Semaphore>,
    /// When to bring everything here, if the whole folder is kept.
    everything: Option<Instant>,
    /// In how many folders it is right now while it brings everything here. New folders are brought from several places.
    deep: usize,
    /// Whether this is still about what happened before the start.
    starting: bool,
    blind: bool,
}

/// Windows does not distinguish capital and small letters.
fn same_path(one: &Path, other: &Path) -> bool {
    one.to_string_lossy().to_lowercase() == other.to_string_lossy().to_lowercase()
}

fn same_content(found: &Found, item: &Item) -> bool {
    found.size == item.size && millis(found.modified) == millis(item.modified)
}

impl Keeper {
    pub fn new(files: Files, runtime: Handle, shared: Shared, events: Receiver<Event>, memory: Memory) -> Self {
        Self {
            files,
            runtime,
            shared,
            events,
            saved: memory.clone(),
            memory,
            later: HashMap::new(),
            tries: HashMap::new(),
            lost: HashMap::new(),
            moved: HashMap::new(),
            found: HashMap::new(),
            taken: HashMap::new(),
            touched: HashSet::new(),
            fetches: Arc::new(Semaphore::new(FETCHES)),
            everything: Some(Instant::now()),
            deep: 0,
            starting: true,
            blind: false,
        }
    }

    pub fn run(mut self) {
        if let Err(trouble) = self.catch_up() {
            tracing::error!("the folder cannot be compared with the server: {trouble}");
        }
        self.starting = false;
        loop {
            self.keep_everything();
            let next = self.later.values().chain(self.lost.values()).chain(&self.everything).min().copied();
            let longest = if self.blind { BLIND } else { Duration::from_secs(3600) };
            let longest = if self.touched.is_empty() { longest } else { GRACE };
            let wait = next.map_or(longest, |next| next.saturating_duration_since(Instant::now()).min(longest));
            let mut events = Vec::new();
            match self.events.recv_timeout(wait) {
                Ok(event) => events.push(event),
                Err(RecvTimeoutError::Timeout) if next.is_none() && !self.touched.is_empty() => {
                    for folder in std::mem::take(&mut self.touched) {
                        self.names(folder);
                    }
                }
                Err(RecvTimeoutError::Timeout) if self.blind && next.is_none() => events.push(Event::Blind),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if let Some(Event::Look(_) | Event::News) = events.first() {
                let end = Instant::now() + TOGETHER;
                while let Ok(event) = self.events.recv_timeout(end.saturating_duration_since(Instant::now())) {
                    events.push(event);
                }
            }
            if !self.step(events) {
                return;
            }
        }
    }

    /// Answers with `false` at the end.
    fn step(&mut self, events: Vec<Event>) -> bool {
        let mut paths = Vec::new();
        for event in events {
            match event {
                Event::Look(more) => paths.extend(more),
                Event::News => {}
                Event::Free(id) => self.free(id),
                Event::Listed(folder) => {
                    self.shared.index().fill(folder);
                    self.names(folder);
                }
                Event::Blind => {
                    self.blind = true;
                    paths.extend(self.walk(|_| {}));
                }
                Event::End => return false,
            }
        }
        let now = Instant::now();
        paths.extend(self.later.extract_if(|_, when| *when <= now).map(|(path, _)| path));
        self.go_through(paths);
        self.give_up_lost();
        if let Err(trouble) = self.news() {
            tracing::warn!("what is new cannot be shown in the folder: {trouble}");
        }
        self.uncover();
        self.remember();
        !self.ends()
    }

    fn ends(&self) -> bool {
        *self.shared.end.borrow()
    }

    /// Waits for something, but not longer than Mountli runs.
    fn wait<T>(&self, work: impl Future<Output = std::result::Result<T, Error>>) -> Result<T> {
        let mut end = self.shared.end.subscribe();
        self.runtime.block_on(async {
            tokio::select! {
                answer = work => Ok(answer?),
                _ = end.wait_for(|end| *end) => Err(Trouble::Ending),
            }
        })
    }

    /// Asks the server what is in a folder.
    fn list(&self, folder: u64) -> Result<()> {
        let late = |_| Error::Unreachable("it does not answer".to_owned());
        self.wait(async { tokio::time::timeout(PATIENCE, self.files.list(folder)).await.map_err(late)?.map(drop) })
    }

    // What belongs to Mountli's own memory.

    fn seen(&self, id: u64) -> Option<Seen> {
        self.shared.index().get(id).cloned()
    }

    fn path(&self, id: u64) -> Option<PathBuf> {
        self.shared.index().path(id)
    }

    /// The number of the last news only as long as nothing is left to do. Otherwise it stays in doubt, and the next
    /// start looks again.
    fn remember(&mut self) {
        if self.ends() {
            // Something may have been skipped.
            return;
        }
        let done = self.later.is_empty() && self.lost.is_empty();
        let until = if done { self.memory.until } else { self.saved.until };
        let memory = Memory { until, ..self.memory.clone() };
        if memory != self.saved && memory.write(self.files.dir(), &self.shared.root).is_ok() {
            self.saved = memory;
        }
    }

    fn put_off(&mut self, path: PathBuf, trouble: &Trouble) {
        let tries = self.tries.entry(path.clone()).or_default();
        *tries += 1;
        match trouble {
            Trouble::Busy | Trouble::Ending => tracing::debug!("a file is in use, try {tries}"),
            // It went away together with the folder around it. The next look finds out.
            Trouble::Disk(error) if error.kind() == io::ErrorKind::NotFound => {}
            trouble if *tries <= 3 => tracing::warn!("a file cannot be brought over: {trouble}"),
            _ => {}
        }
        let pause = (FIRST_PAUSE * 2_u32.pow((*tries - 1).min(10))).min(LONGEST_PAUSE);
        self.later.insert(path, Instant::now() + pause);
    }

    fn done(&mut self, path: &Path, answer: Result<()>) {
        match answer {
            Ok(()) => drop(self.tries.remove(path)),
            Err(trouble) => self.put_off(path.to_owned(), &trouble),
        }
    }

    // From the folder to the server.

    /// The number of a folder, as it is written in the folder itself. `None` if Mountli does not know it yet.
    fn folder(&self, path: &Path) -> Option<u64> {
        if path.as_os_str().is_empty() {
            return self.shared.root.exists().then_some(Files::ROOT);
        }
        let found = disk::look(&self.shared.at(path)).ok()??;
        found.note.filter(|_| found.folder).map(|note| note.id)
    }

    fn go_through(&mut self, paths: Vec<PathBuf>) {
        tracing::debug!("looking at {} places", paths.len());
        // Each one once, and folders before what is in them.
        let paths: BTreeMap<_, _> =
            paths.into_iter().map(|path| (path.to_string_lossy().to_lowercase(), path)).collect();
        let mut folders = HashMap::new();
        let (mut order, mut new, mut gone) = (Vec::new(), Vec::new(), Vec::new());
        for path in paths.into_values() {
            if self.ends() {
                return;
            }
            let (Some(above), Some(name)) = (path.parent(), path.file_name()) else { continue };
            self.later.remove(&path);
            // What is in a folder that nobody knows yet is found together with it.
            let parent = *folders.entry(above.to_owned()).or_insert_with(|| self.folder(above));
            let Some(parent) = parent else { continue };
            self.touched.insert(parent);
            match disk::look(&self.shared.at(&path)) {
                Ok(Some(found)) => {
                    let Some(name) = found.name.clone() else {
                        tracing::warn!("a name is no real text, so the file stays here");
                        continue;
                    };
                    let entry = Entry { parent, path: above.join(&name), name, found };
                    let Some(id) = entry.found.note.as_ref().map(|note| note.id) else {
                        new.push(entry);
                        continue;
                    };
                    match self.found.remove(&id) {
                        None => {
                            order.push(id);
                            self.found.insert(id, entry);
                        }
                        // Two files say that they are the same one. It is the one in the place that Mountli knows.
                        Some(other) => {
                            let known = self.path(id).is_some_and(|known| same_path(&known, &entry.path));
                            let (one, other) = if known { (entry, other) } else { (other, entry) };
                            self.found.insert(id, one);
                            new.push(other);
                        }
                    }
                }
                Ok(None) => gone.push((path.clone(), parent, name.to_string_lossy().into_owned())),
                Err(error) => self.put_off(path, &error.into()),
            }
        }
        for id in order {
            self.compare_next(id);
        }
        for entry in new {
            let path = entry.path.clone();
            let answer = self.newcomer(entry);
            self.done(&path, answer);
        }
        for (path, parent, name) in gone {
            self.tries.remove(&path);
            let moved = || self.moved.iter().find(|(_, (to, _))| same_path(to, &path)).map(|(id, _)| *id);
            let id = self.shared.index().at(parent, &name).or_else(moved);
            if let Some(id) = id {
                self.moved.remove(&id);
                self.lost.entry(id).or_insert_with(|| Instant::now() + GRACE);
            }
        }
    }

    /// Whoever needs the place of another entry lets that one go first.
    fn compare_next(&mut self, id: u64) {
        if let Some(entry) = self.found.remove(&id) {
            let path = entry.path.clone();
            let answer = self.compare(entry);
            self.done(&path, answer);
        }
    }

    /// An entry that Mountli knows.
    fn compare(&mut self, mut entry: Entry) -> Result<()> {
        let Some(mut written) = entry.found.note.clone() else { return Ok(()) };
        let (id, folder) = (written.id, entry.found.folder);
        if !folder && entry.found.whole && self.has_successor(id, &entry.path) {
            // The new file is the next version, so this one is a file of its own. This comes before everything else: its
            // content does not belong to the new file, and it is no old version of it either.
            return self.newcomer(entry);
        }
        self.lost.remove(&id);
        let seen = self.seen(id);
        let item = match self.files.there(id) {
            Ok(item) if item.folder == folder => item,
            Ok(_) | Err(Error::Absent) => return self.orphan(entry, seen.is_some()),
            Err(error) => return Err(error.into()),
        };
        // The memory can be newer than the note, if another program had the file open.
        let mut base = seen.map_or_else(|| written.clone(), |seen| seen.note);
        let mut item = if folder {
            if !entry.found.in_sync && disk::agree(&self.shared.at(&entry.path), true, &base, 0)? {
                written = base.clone();
            }
            item
        } else {
            let (item, note) = self.content(&mut entry, &base, item)?;
            if let Some(note) = note {
                (base, written) = (note.clone(), note);
            }
            item
        };

        if (entry.parent, &entry.name) != (base.parent, &base.name) {
            if !folder && entry.found.whole && !self.waited_long_enough(id, &entry.path) {
                self.later.insert(entry.path, Instant::now() + GRACE);
                return Ok(());
            }
            item = self.move_there(&entry, item)?;
        }
        if (entry.parent, &entry.name) != (item.parent, &item.name) && !self.move_here(&mut entry, &item)? {
            return Ok(());
        }
        let kept = self.pin(&entry, &base, &item)?;
        // The size and the time of a file are those on this disk, as others may say the same with another time.
        let note = Note { kept, size: base.size, modified: base.modified, ..Note::of(&item) };
        self.shared.index().set(note.clone(), folder);
        if folder && entry.found.whole {
            self.shared.index().fill(id);
        }
        if note != written {
            disk::remember(&self.shared.at(&entry.path), &note)?;
        }
        if folder && kept && !base.kept {
            self.bring_all(id)?;
        }
        if folder && !kept && base.kept && !self.shared.index().is_kept_above(id) {
            self.let_go(id);
        }
        Ok(())
    }

    /// Brings over the content in one of the two directions. Answers with the note that is now in the entry, if it is
    /// another one.
    fn content(&mut self, entry: &mut Entry, base: &Note, item: Item) -> Result<(Item, Option<Note>)> {
        let (path, found) = (self.shared.at(&entry.path), &mut entry.found);
        let (newer, read_only) = (item.edition != base.edition, self.files.read_only());
        let note = Note { edition: item.edition, size: found.size, modified: millis(found.modified), ..base.clone() };
        // Mountli has it already, and was ended before it could say so in the entry.
        let taken = newer && found.whole && same_content(found, &item);
        let changed = found.changed(base) && !taken;
        if changed && read_only {
            return Ok((item, None));
        }
        if changed {
            if !disk::nobody_writes(&path)? || self.was_just_taken(note.id) {
                return Err(Trouble::Busy);
            }
            let (start, usn) = (Instant::now(), found.usn);
            let same = || disk::usn(&path).is_ok_and(|now| now == usn);
            let work = self.files.take_if(note.id, base.edition, &path, found.modified, same);
            let item = self.wait(work)?;
            self.taken.insert(note.id, (Instant::now(), start.elapsed()));
            // From here on, Mountli has it, whatever happens to the file.
            let (size, modified) = (item.size, millis(item.modified));
            let note = Note { edition: item.edition, size, modified, ..note };
            self.shared.index().set(note.clone(), false);
            tracing::debug!("a changed file is taken over");
            return if disk::agree(&path, false, &note, usn)? { Ok((item, Some(note))) } else { Err(Trouble::Busy) };
        }
        if !found.in_sync {
            let note = Note { edition: base.edition, ..note.clone() };
            if !disk::agree(&path, false, &note, found.usn)? {
                return Err(Trouble::Busy);
            }
            if !newer {
                return Ok((item, Some(note)));
            }
        }
        if !newer {
            return Ok((item, None));
        }
        let note = if taken {
            disk::remember(&path, &note)?;
            note
        } else {
            let note = Note { size: item.size, modified: millis(item.modified), ..note };
            disk::renew(&path, found, &note, &item, read_only)?;
            found.whole = false;
            tracing::debug!("a file has a newer version");
            if matches!(found.pin, PinState::Pinned) {
                disk::pin(&path, PinState::Pinned)?;
            }
            note
        };
        self.shared.index().set(note.clone(), false);
        Ok((item, Some(note)))
    }

    /// A file that is written again and again must not keep Mountli busy all the time.
    fn was_just_taken(&self, id: u64) -> bool {
        self.taken.get(&id).is_some_and(|(when, took)| when.elapsed() < *took * 5)
    }

    /// Some programs move the old version away before they put the new one there. So a file with a new place waits, to
    /// find out whether something takes the old one.
    fn waited_long_enough(&mut self, id: u64, path: &Path) -> bool {
        let moved = self.moved.entry(id).or_insert_with(|| (PathBuf::new(), Instant::now()));
        path.clone_into(&mut moved.0);
        let over = self.starting || moved.1.elapsed() >= GRACE;
        if over {
            self.moved.remove(&id);
        }
        over
    }

    /// Whether another file is the same for Mountli now.
    fn has_successor(&self, id: u64, path: &Path) -> bool {
        let Some(known) = self.path(id).filter(|known| !same_path(known, path)) else { return false };
        let other = disk::look(&self.shared.at(&known)).ok().flatten();
        other.and_then(|other| other.note).is_some_and(|note| note.id == id)
    }

    /// A person has given it another place.
    fn move_there(&mut self, entry: &Entry, item: Item) -> Result<Item> {
        let other = self.shared.index().at(entry.parent, &entry.name).filter(|other| *other != item.id);
        if let Some(other) = other {
            // It may have moved on as well. Otherwise it was replaced, as many programs do when they save.
            self.compare_next(other);
        }
        let replaced = self.shared.index().at(entry.parent, &entry.name).filter(|other| *other != item.id);
        // The person has replaced what was to be seen here. If the server has something else there by now, both stay.
        let same = |seen: &Seen| {
            let there = self.files.there(seen.note.id);
            there.is_ok_and(|there| {
                (there.parent, &there.name) == (entry.parent, &entry.name) && there.edition == seen.note.edition
            })
        };
        let replace = replaced.and_then(|other| self.seen(other)).is_some_and(|seen| seen.folder || same(&seen));
        let answer = self.files.rename(item.id, entry.parent, &entry.name, replace);
        let answer = match answer {
            Err(Error::Exists) => self.files.place(item.id, entry.parent, &entry.name).map(drop),
            answer => answer,
        };
        match answer {
            // Then it goes back to where it was.
            Err(Error::Refused(_) | Error::Locked(_)) => return Ok(item),
            answer => answer?,
        }
        if let Some(other) = replaced {
            self.lost.remove(&other);
            self.shared.index().remove(other);
            if !replace {
                // It is still on the server, and is shown again as soon as its name is free.
                self.memory.hidden.insert(other);
            }
        }
        tracing::debug!("something has a new place");
        Ok(self.files.there(item.id)?)
    }

    /// Mountli has another place for it. Answers with `false` if it is not in the folder any more.
    fn move_here(&mut self, entry: &mut Entry, item: &Item) -> Result<bool> {
        let from = self.shared.at(&entry.path);
        let filled = self.shared.index().is_filled(item.parent);
        let Some(above) = self.path(item.parent).filter(|_| filled && disk::possible(&item.name)) else {
            // Nobody has looked there yet. Windows asks when somebody does.
            if !self.sweep(&entry.path, &entry.found, &|_| true)? {
                return Err(Trouble::Busy);
            }
            self.shared.index().remove(item.id);
            return Ok(false);
        };
        if self.files.read_only() {
            // Not even Mountli can move something into such a folder. It can only make it again.
            if !self.sweep(&entry.path, &entry.found, &|_| true)? {
                return Err(Trouble::Busy);
            }
            self.shared.index().remove(item.id);
            self.appear(item)?;
            return Ok(false);
        }
        let path = above.join(&item.name);
        let to = self.shared.at(&path);
        if !same_path(&path, &entry.path) && disk::look(&to)?.is_some() {
            self.make_room(item.parent, &item.name, &above, item.id)?;
        }
        native::rename(&from, &to)?;
        (entry.parent, entry.name, entry.path) = (item.parent, item.name.clone(), path);
        Ok(true)
    }

    /// Two entries that change places cannot both go first.
    fn make_room(&mut self, parent: u64, name: &str, above: &Path, id: u64) -> Result<()> {
        let other = self.shared.index().at(parent, name).filter(|other| *other != id);
        let seen = other.and_then(|other| self.seen(other)).ok_or(Trouble::Busy)?;
        let moves =
            self.files.there(seen.note.id).is_ok_and(|item| (item.parent, item.name.as_str()) != (parent, name));
        if !moves {
            return Err(Trouble::Busy);
        }
        let aside = above.join(format!(".mountli-{}", seen.note.id));
        native::rename(&self.shared.at(&above.join(name)), &self.shared.at(&aside))?;
        let note = Note { name: format!(".mountli-{}", seen.note.id), ..seen.note };
        self.shared.index().set(note.clone(), seen.folder);
        self.later.insert(aside.clone(), Instant::now());
        disk::remember(&self.shared.at(&aside), &note)?;
        Ok(())
    }

    /// An entry that does not exist for Mountli any more. `known` means that it was deleted just now, and not that it
    /// came back from somewhere else.
    fn orphan(&mut self, entry: Entry, known: bool) -> Result<()> {
        let id = entry.found.note.as_ref().map(|note| note.id);
        let changed = entry.found.note.as_ref().is_some_and(|note| !entry.found.folder && entry.found.changed(note));
        if !changed && (known || (!entry.found.whole && !entry.found.folder)) {
            let absent = |id: u64| matches!(self.files.there(id), Err(Error::Absent));
            if self.sweep(&entry.path, &entry.found, &absent)? {
                tracing::debug!("something is not on the server any more");
                id.into_iter().for_each(|id| self.shared.index().remove(id));
                return Ok(());
            }
        }
        // Nobody else has this content any more, so it is new.
        id.into_iter().for_each(|id| self.shared.index().remove(id));
        self.newcomer(entry)
    }

    /// Deletes something from this device that was not changed here. Answers with `false` if something had to stay.
    fn sweep(&self, path: &Path, found: &Found, may: &dyn Fn(u64) -> bool) -> io::Result<bool> {
        sweep(&self.shared.at(path), found, may)
    }

    /// Something that programs have put into the folder.
    fn newcomer(&mut self, entry: Entry) -> Result<()> {
        if self.files.stays_here(&entry.name) || self.files.read_only() {
            self.files.sign(entry.parent, &entry.name);
            return Ok(());
        }
        let (path, found, parent) = (self.shared.at(&entry.path), &entry.found, entry.parent);
        let other = self.shared.index().at(parent, &entry.name);
        if let Some(other) = other {
            self.compare_next(other);
        }
        // Another file with this name was there, and is not any more. So this is a new version of it.
        let other = self.shared.index().at(parent, &entry.name);
        let seen = other.and_then(|other| self.seen(other)).filter(|seen| seen.folder == found.folder);
        let before = seen.and_then(|seen| Some((self.files.there(seen.note.id).ok()?, seen.note)));
        if let Some((item, _)) = &before {
            self.lost.remove(&item.id);
        }
        if found.folder {
            return self.new_folder(&entry, before.map(|(item, _)| item));
        }
        if !disk::nobody_writes(&path)? {
            return Err(Trouble::Busy);
        }
        let (usn, modified) = (found.usn, found.modified);
        let same = || disk::usn(&path).is_ok_and(|now| now == usn);
        let item = match before {
            Some((item, _)) if same_content(found, &item) => item,
            Some((item, note)) => self.wait(self.files.take_if(item.id, note.edition, &path, modified, same))?,
            None => self.wait(self.files.add_if(parent, &entry.name, &path, modified, same))?,
        };
        let (size, modified) = (found.size, millis(modified));
        let note = Note { parent, name: entry.name.clone(), size, modified, ..Note::of(&item) };
        self.shared.index().set(note.clone(), false);
        tracing::debug!("a new file is taken over");
        if !disk::agree(&path, false, &note, usn)? {
            return Err(Trouble::Busy);
        }
        if (item.parent, &item.name) != (parent, &entry.name) {
            // Somebody else was faster with this name. Both stay.
            let name = entry.name.clone();
            self.go_through(vec![entry.path]);
            self.names_like(parent, &name)?;
        }
        Ok(())
    }

    fn new_folder(&mut self, entry: &Entry, before: Option<Item>) -> Result<()> {
        let item = match before {
            Some(item) => item,
            None => match self.files.create_folder(entry.parent, &entry.name) {
                // Both sides have created it. From now on it is one.
                Err(Error::Exists) => {
                    let all = self.files.known(entry.parent)?;
                    all.into_iter().find(|item| item.folder && item.name == entry.name).ok_or(Error::Exists)?
                }
                answer => answer?,
            },
        };
        let path = self.shared.at(&entry.path);
        disk::agree(&path, true, &Note::of(&item), 0)?;
        self.shared.index().set(Note::of(&item), true);
        tracing::debug!("a new folder is taken over");
        if !entry.found.whole {
            // Windows asks for what is in it when somebody looks.
            return Ok(());
        }
        self.shared.index().fill(item.id);
        let mut inside: Vec<_> =
            fs::read_dir(&path)?.flatten().map(|found| entry.path.join(found.file_name())).collect();
        // If there was another folder with this name, whatever was in it is gone as well.
        let before = self.shared.index().children(item.id);
        inside.extend(before.into_iter().filter_map(|id| self.path(id)));
        self.go_through(inside);
        if !matches!(item.state, State::Waiting | State::Here) {
            // The server may have something in it.
            let _ = self.list(item.id);
            self.names(item.id);
        }
        Ok(())
    }

    /// What did not turn up anywhere else was deleted by a person.
    fn give_up_lost(&mut self) {
        let now = Instant::now();
        let over: Vec<u64> = self.lost.extract_if(|_, until| *until <= now).map(|(id, _)| id).collect();
        for id in over {
            // Together with the folder above it, it may be gone already.
            let (Some(seen), Some(path)) = (self.seen(id), self.path(id)) else { continue };
            let above = path.parent().and_then(|above| self.folder(above));
            if above != Some(seen.note.parent) {
                // The folder above is gone as well, and that is a question of its own.
                continue;
            }
            match disk::look(&self.shared.at(&path)) {
                Ok(None) => {}
                // Something is there again.
                _ => {
                    self.later.insert(path, now);
                    continue;
                }
            }
            self.shared.index().remove(id);
            let answer = match self.files.there(id) {
                Err(Error::Absent) => Ok(()),
                // Somebody else has changed it in the meantime, and that is worth more.
                Ok(item) if self.files.read_only() || (!item.folder && item.edition != seen.note.edition) => {
                    self.appear(&item)
                }
                Ok(_) => {
                    tracing::debug!("something was deleted here");
                    self.files.remove(id, true).map_err(Trouble::from)
                }
                Err(error) => Err(error.into()),
            };
            if let Err(trouble) = answer {
                tracing::warn!("a deletion cannot be brought over: {trouble}");
                self.later.insert(path, now + LONGEST_PAUSE);
            }
        }
    }

    // From the server to the folder.

    fn news(&mut self) -> Result<()> {
        while self.files.latest()? != self.memory.until {
            let Some(news) = self.files.news(self.memory.until)? else {
                let latest = self.files.latest()?;
                self.everything();
                self.memory.until = latest;
                continue;
            };
            let (here, new): (Vec<_>, Vec<_>) =
                news.changed.into_iter().partition(|item| self.shared.index().get(item.id).is_some());
            // First whatever moves out of a folder that is gone.
            let paths: Vec<_> = here.iter().filter_map(|item| self.path(item.id)).collect();
            self.go_through(paths);
            let paths: Vec<_> = news.gone.iter().filter_map(|id| self.path(*id)).collect();
            self.go_through(paths);
            for item in new {
                self.show(&item);
            }
            self.memory.until = news.until;
            if !news.more {
                break;
            }
        }
        Ok(())
    }

    fn show(&mut self, item: &Item) {
        if let Err(trouble) = self.appear(item) {
            self.memory.hidden.insert(item.id);
            let above = self.path(item.parent);
            if let Some(above) = above {
                self.put_off(above.join(&item.name), &trouble);
            }
        }
    }

    /// Shows what was hidden, if its name is free by now.
    fn uncover(&mut self) {
        for id in std::mem::take(&mut self.memory.hidden) {
            if let Ok(item) = self.files.there(id) {
                self.show(&item);
            }
        }
    }

    /// Mountli knows something that is not in the folder.
    fn appear(&mut self, item: &Item) -> Result<()> {
        let (known, other, above) = {
            let index = self.shared.index();
            let above = index.path(item.parent).filter(|_| index.is_filled(item.parent));
            (index.get(item.id).is_some(), index.at(item.parent, &item.name).is_some(), above)
        };
        let Some(above) = above.filter(|_| !known && item.state != State::Here && disk::possible(&item.name)) else {
            return Ok(());
        };
        if other {
            self.memory.hidden.insert(item.id);
            return Ok(());
        }
        match disk::create(&self.shared.at(&above), item, self.files.read_only()) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                // Somebody has just put something else there. Perhaps it is on its way to another place.
                self.memory.hidden.insert(item.id);
                self.later.entry(above.join(&item.name)).or_insert_with(|| Instant::now() + GRACE);
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        }
        self.shared.index().set(Note::of(item), item.folder);
        let kept = item.kept || self.shared.index().is_kept_above(item.id);
        if kept {
            self.keep(item.id, item.folder)?;
        }
        Ok(())
    }

    /// Compares the names in a folder that Windows knows.
    fn names(&mut self, folder: u64) {
        let Ok(items) = self.files.known(folder) else { return };
        for item in &items {
            let known = self.seen(item.id).is_some();
            if !known {
                self.show(item);
            }
        }
        let there: HashSet<_> = items.iter().map(|item| item.id).collect();
        let inside = self.shared.index().children(folder);
        let gone: Vec<_> = inside.into_iter().filter(|id| !there.contains(id)).collect();
        let paths: Vec<_> = gone.into_iter().filter_map(|id| self.path(id)).collect();
        self.go_through(paths);
    }

    fn names_like(&mut self, folder: u64, name: &str) -> Result<()> {
        let found = self.files.known(folder)?.into_iter().find(|item| item.name == name);
        found.map_or(Ok(()), |item| self.appear(&item))
    }

    // Content that a person wants to have here, or not.

    /// Answers with whether it is kept here on purpose.
    fn pin(&mut self, entry: &Entry, base: &Note, item: &Item) -> Result<bool> {
        let (path, found) = (self.shared.at(&entry.path), &entry.found);
        let pinned = matches!(found.pin, PinState::Pinned);
        let mut kept = item.kept;
        if item.kept != base.kept {
            // Somebody has said so in the app.
            if item.kept != pinned {
                disk::pin(&path, if item.kept { PinState::Pinned } else { PinState::Unspecified })?;
            }
        } else if pinned != item.kept && !(pinned && self.shared.index().is_kept_above(item.id)) {
            // Somebody has said so in Explorer.
            self.files.keep(item.id, pinned)?;
            kept = pinned;
        }
        if matches!(found.pin, PinState::Unpinned) {
            // The next program that reads the file brings its content back, and then it may stay.
            if !item.folder && found.whole && item.size > 0 {
                disk::free(&path, found)?;
            } else {
                disk::pin(&path, PinState::Unspecified)?;
            }
        }
        if (kept || (pinned && item.kept == base.kept)) && !item.folder && !found.whole {
            self.fetch(path);
        }
        Ok(kept)
    }

    fn keep(&mut self, id: u64, folder: bool) -> Result<()> {
        let Some(path) = self.path(id) else { return Ok(()) };
        let path = self.shared.at(&path);
        disk::pin(&path, PinState::Pinned)?;
        if folder {
            return self.bring_all(id);
        }
        self.fetch(path);
        Ok(())
    }

    /// The mark is on everything in a folder that was kept. It goes away again, except where somebody wants it for that
    /// file or folder alone. Otherwise it would look as if they had said so for each of them.
    fn let_go(&mut self, folder: u64) {
        let inside = self.shared.index().children(folder);
        for id in inside {
            let (Some(seen), Some(path)) = (self.seen(id).filter(|seen| !seen.note.kept), self.path(id)) else {
                continue;
            };
            if let Err(error) = disk::pin(&self.shared.at(&path), PinState::Unspecified) {
                tracing::info!("a file stays on this device: {error}");
            }
            if seen.folder {
                self.let_go(id);
            }
        }
    }

    /// The whole location, if a person wants that. This only changes while Mountli does not show the folder.
    fn keep_everything(&mut self) {
        if self.everything.is_none_or(|when| when > Instant::now()) {
            return;
        }
        let kept = self.files.about(Files::ROOT).is_ok_and(|root| root.kept);
        self.shared.index().kept = kept;
        if self.memory.everything && !kept {
            self.let_go(Files::ROOT);
        }
        self.memory.everything = kept;
        let done = if kept { self.bring_all(Files::ROOT) } else { Ok(()) };
        self.everything = done.is_err().then(|| Instant::now() + LONGEST_PAUSE);
        if let Err(trouble) = done {
            tracing::warn!("not everything can be brought here yet: {trouble}");
        }
    }

    /// A folder is kept with everything in it, also what nobody has looked at yet.
    fn bring_all(&mut self, folder: u64) -> Result<()> {
        if self.deep > DEEPEST {
            tracing::warn!("a folder is too deep to be kept on this device");
            return Ok(());
        }
        self.deep += 1;
        let done = self.bring_inside(folder);
        self.deep -= 1;
        done
    }

    fn bring_inside(&mut self, folder: u64) -> Result<()> {
        let filled = self.shared.index().is_filled(folder);
        if !filled {
            let Some(path) = self.path(folder) else { return Ok(()) };
            self.list(folder)?;
            self.shared.index().fill(folder);
            self.names(folder);
            disk::complete(&self.shared.at(&path))?;
        }
        let inside = self.shared.index().children(folder);
        for id in inside {
            if self.ends() {
                return Err(Trouble::Ending);
            }
            let Some(seen) = self.seen(id) else { continue };
            self.keep(id, seen.folder)?;
        }
        Ok(())
    }

    /// In the background, because the server may be slow.
    fn fetch(&self, path: PathBuf) {
        let (places, free) = (self.fetches.clone(), self.files.until_free());
        self.runtime.spawn(async move {
            free.await;
            let Ok(_place) = places.acquire().await else { return };
            let work = tokio::task::spawn_blocking(move || disk::fetch(&path)).await;
            if let Ok(Err(error)) = work {
                tracing::info!("a file that should stay here cannot be brought: {error}");
            }
        });
    }

    fn free(&mut self, id: u64) {
        let (mut ids, mut at) = (vec![id], 0);
        while at < ids.len() {
            ids.extend(self.shared.index().children(ids[at]));
            at += 1;
        }
        for id in ids {
            let (Some(seen), Some(path)) = (self.seen(id), self.path(id)) else { continue };
            let path = self.shared.at(&path);
            let freed = match disk::look(&path) {
                Ok(Some(found)) if !seen.folder && found.whole && found.size > 0 && !found.changed(&seen.note) => {
                    disk::free(&path, &found)
                }
                Ok(Some(found)) if matches!(found.pin, PinState::Pinned) => disk::pin(&path, PinState::Unspecified),
                _ => Ok(()),
            };
            if let Err(error) = freed {
                // Some program may be using it right now.
                tracing::info!("a file keeps its space: {error}");
            } else if seen.note.kept {
                let note = Note { kept: false, ..seen.note };
                self.shared.index().set(note, seen.folder);
            }
        }
    }

    // After a start, and when nobody knows what has happened.

    /// Everything in the folder, except what Windows would have to ask for.
    fn walk(&self, mut each: impl FnMut(&Entry)) -> Vec<PathBuf> {
        let (mut paths, mut folders) = (Vec::new(), vec![(PathBuf::new(), Files::ROOT)]);
        while let Some((above, parent)) = folders.pop() {
            let Ok(all) = fs::read_dir(self.shared.at(&above)) else { continue };
            for name in all.flatten().map(|found| found.file_name()) {
                let path = above.join(name);
                let Ok(Some(found)) = disk::look(&self.shared.at(&path)) else { continue };
                paths.push(path.clone());
                let Some(name) = found.name.clone() else { continue };
                // An ordinary folder is new, and is looked at later as a whole.
                let inside = found.note.as_ref().filter(|_| found.folder && found.whole).map(|note| note.id);
                each(&Entry { parent, name, path: path.clone(), found });
                folders.extend(inside.map(|id| (path, id)));
            }
        }
        paths
    }

    fn everything(&mut self) {
        let paths = self.walk(|_| {});
        self.go_through(paths);
        let mut folders = vec![Files::ROOT];
        while let Some(folder) = folders.pop() {
            let filled = self.shared.index().is_filled(folder);
            if filled {
                self.names(folder);
                folders.extend(self.shared.index().children(folder));
            }
        }
    }

    /// Everything that changed since a number, without what it was. `None` if nobody knows any more.
    fn changed_since(&self, since: u64) -> Result<Option<HashSet<u64>>> {
        let (mut all, mut since) = (HashSet::new(), since);
        loop {
            let Some(news) = self.files.news(since)? else { return Ok(None) };
            all.extend(news.changed.iter().map(|item| item.id).chain(news.gone));
            since = news.until;
            if !news.more {
                return Ok(Some(all));
            }
        }
    }

    /// Finds out what happened while Mountli was not running.
    fn catch_up(&mut self) -> Result<()> {
        let start = Instant::now();
        let known = self.memory.until;
        let read_only = self.files.read_only();
        let other_rights = self.memory.read_only != read_only;
        if other_rights {
            disk::close(&self.shared.root, read_only)?;
        }
        let latest = self.files.latest()?;
        let root = disk::look(&self.shared.root)?.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        if root.whole {
            self.shared.index().fill(Files::ROOT);
        }
        let news = self.changed_since(known)?;
        let (files, shared) = (self.files.clone(), self.shared.clone());
        let (mut count, mut seen, mut occupied) = (0, HashSet::new(), HashSet::new());
        let paths = self.walk(|entry| {
            count += 1;
            occupied.insert((entry.parent, entry.name.to_lowercase()));
            let Some(note) = &entry.found.note else { return };
            if other_rights && !entry.found.folder {
                let _ = disk::protect(&shared.at(&entry.path), read_only);
            }
            // Mountli knew already that this one is gone. Somebody has brought it back.
            let back = matches!(files.there(note.id), Err(Error::Absent))
                && news.as_ref().is_none_or(|news| !news.contains(&note.id));
            // Two files can say that they are the same one, if the first was moved away for the second. Then the one that
            // is still in its place counts.
            let in_place = (note.parent, &note.name) == (entry.parent, &entry.name);
            if !back && (seen.insert(note.id) || in_place) {
                let mut index = shared.index();
                index.set(note.clone(), entry.found.folder);
                if entry.found.folder && entry.found.whole {
                    index.fill(note.id);
                }
            }
        });
        // What should be there and is not. First the names, and then the news: whatever somebody else does in the
        // meantime is among those.
        let folders: Vec<u64> = seen.iter().copied().chain([Files::ROOT]).collect();
        let mut missing = Vec::new();
        for folder in folders {
            let filled = self.shared.index().is_filled(folder);
            if filled {
                let items = self.files.known(folder).unwrap_or_default();
                let mut names: HashMap<String, usize> = HashMap::new();
                for item in items.iter().filter(|item| !self.memory.hidden.contains(&item.id)) {
                    *names.entry(item.name.to_lowercase()).or_default() += 1;
                }
                for item in items {
                    if seen.contains(&item.id) || self.memory.hidden.contains(&item.id) {
                        continue;
                    }
                    if names[&item.name.to_lowercase()] > 1 {
                        // Only one of these was there, and nobody knows which one.
                        self.memory.hidden.insert(item.id);
                    } else if item.state != State::Here && disk::possible(&item.name) {
                        missing.push(item);
                    }
                }
            }
        }
        let news = self.changed_since(known)?;
        let (mut replaced, mut deleted) = (Vec::new(), Vec::new());
        for item in missing {
            let sure = news.as_ref().is_some_and(|news| !news.contains(&item.id));
            if !sure {
                continue;
            }
            if occupied.contains(&(item.parent, item.name.to_lowercase())) {
                replaced.push(item);
            } else {
                deleted.push(item);
            }
        }
        // Another file has the name now, so it is a new version.
        for item in replaced {
            let free = self.shared.index().at(item.parent, &item.name).is_none();
            if free {
                self.shared.index().set(Note::of(&item), item.folder);
            }
        }
        self.go_through(paths);
        if self.ends() {
            return Err(Trouble::Ending);
        }
        let deletions = deleted.len();
        for item in deleted {
            let moved = self.seen(item.id).is_some();
            let now = self.files.there(item.id).ok();
            if read_only {
                self.show(&item);
            } else if let Some(newer) = now.filter(|now| !moved && !now.folder && now.edition != item.edition) {
                // Somebody else has changed it, and Mountli has heard of it only now. That is worth more.
                self.show(&newer);
            } else if !moved {
                self.files.remove(item.id, true).or_else(|error| match error {
                    Error::Absent => Ok(()),
                    error => Err(error),
                })?;
            }
        }
        self.memory.read_only = read_only;
        if news.is_none() {
            self.memory.until = latest;
            self.everything();
        }
        tracing::info!(
            "compared {count} entries of the folder in {:?}, {deletions} were deleted before",
            start.elapsed()
        );
        self.news()?;
        self.uncover();
        self.remember();
        Ok(())
    }
}

/// See [`Keeper::sweep`].
pub fn sweep(path: &Path, found: &Found, may: &dyn Fn(u64) -> bool) -> io::Result<bool> {
    let Some(note) = &found.note else { return Ok(false) };
    if (!found.folder && found.changed(note)) || !may(note.id) {
        return Ok(false);
    }
    if !found.folder {
        disk::delete(path)?;
        return Ok(true);
    }
    if found.whole {
        sweep_inside(path, may)?;
    }
    match fs::remove_dir(path) {
        Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(false),
        answer => answer.map(|()| true),
    }
}

pub fn sweep_inside(folder: &Path, may: &dyn Fn(u64) -> bool) -> io::Result<()> {
    for entry in fs::read_dir(folder)?.flatten() {
        let path = entry.path();
        let Some(found) = disk::look(&path)? else { continue };
        if found.note.is_none() && !found.folder && entry.file_name().to_str().is_some_and(stays_here) {
            // Nobody misses these, and they would keep the folder.
            let _ = disk::delete(&path);
        } else {
            sweep(&path, &found, may)?;
        }
    }
    Ok(())
}
