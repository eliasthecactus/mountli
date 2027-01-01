//! The locations that are running: their files, their folder, and how they look from outside.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use mountli_files::{Files, Item, Link, Options, State, Status};
use mountli_storage::{Access, Secrets, Storage};
use tokio::runtime::Handle;

use crate::{
    Activity, Conflict, Entry, Error, Event, Kept, Kind, Location, Place, Problem, Refused, Result, Space, Waiting,
    store::Saved,
    system::{Setup, Shown, System},
};

/// More than this does not fit on a screen.
const ACTIVITIES: usize = 20;

/// One location between its start and its end.
pub struct Running {
    pub files: Option<Files>,
    shown: Option<Box<dyn Shown>>,
    problem: Option<Problem>,
}

impl From<&Error> for Problem {
    fn from(error: &Error) -> Self {
        Self { code: error.code().to_owned(), message: error.to_string(), detail: error.detail().map(str::to_owned) }
    }
}

/// The folder with everything that belongs to one location.
pub fn dir(data: &Path, id: &str) -> PathBuf {
    data.join("locations").join(id)
}

impl Running {
    /// Never fails as a whole: a location with a problem is still there, and says what is wrong.
    pub fn start(
        data: &Path,
        saved: &Saved,
        login: Result<(Secrets, Access)>,
        system: &dyn System,
        runtime: &Handle,
    ) -> Self {
        let mut running = Self { files: None, shown: None, problem: None };
        let started = login.and_then(|(secrets, access)| {
            let _inside = runtime.enter();
            let system_keeps = system.keeps_files();
            let limit = if system_keeps { 0 } else { saved.limit };
            let options = Options { limit, read_only: saved.read_only, system_keeps, ..Options::default() };
            let storage = Storage::with(&saved.target, &secrets, &access)?;
            let files = open(&dir(data, &saved.id), storage, options)?;
            running.files = Some(files.clone());
            let setup = Setup { id: &saved.id, name: &saved.name, read_only: saved.read_only, files };
            running.shown = Some(system.show(setup, runtime).map_err(Error::System)?);
            Ok(())
        });
        if let Err(error) = started {
            tracing::warn!("a location cannot start: {}", error.code());
            running.problem = Some(Problem::from(&error));
        }
        running
    }

    pub fn end(mut self) -> Result<()> {
        if let Some(files) = &self.files {
            files.settle()?;
        }
        self.shown.take().map_or(Ok(()), |shown| shown.end().map_err(Error::System))
    }

    /// Takes the location away for good, with everything that is on this device.
    pub fn remove(mut self, data: &Path, id: &str) -> Result<()> {
        if let Some(shown) = self.shown.take() {
            shown.remove().map_err(Error::System)?;
        }
        self.files = None;
        clean(&dir(data, id));
        Ok(())
    }

    /// Changes that only exist on this device. Without files, nobody can say that there are none.
    pub fn waiting(&self) -> Result<usize> {
        match &self.files {
            Some(files) => Ok(files.status()?.waiting_files),
            None => {
                Err(Error::System(self.problem.as_ref().map_or_else(String::new, |problem| problem.message.clone())))
            }
        }
    }
}

/// After a location has ended, its last tasks may need a moment to let go.
fn open(dir: &Path, storage: Storage, options: Options) -> mountli_storage::Result<Files> {
    for _ in 0..60 {
        match Files::open(dir, storage.clone(), options.clone()) {
            Err(mountli_storage::Error::Here(why)) if why == Files::IN_USE => {
                std::thread::sleep(Duration::from_millis(50));
            }
            answer => return answer,
        }
    }
    Files::open(dir, storage, options)
}

/// Deletes a folder of Mountli. Tasks that are just ending may still hold a file for a moment.
pub fn clean(dir: &Path) {
    for _ in 0..20 {
        match fs::remove_dir_all(dir) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => std::thread::sleep(Duration::from_millis(50)),
            _ => return,
        }
    }
    tracing::warn!("the files of a removed location are still on this disk, the next start removes them");
}

/// Removes what earlier locations have left behind.
pub fn sweep(data: &Path, known: &[&str]) {
    let Ok(entries) = fs::read_dir(data.join("locations")) else { return };
    for entry in entries.flatten() {
        if entry.file_name().to_str().is_some_and(|name| !known.contains(&name)) {
            clean(&entry.path());
        }
    }
}

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_owned()
}

pub fn kind(name: &str, folder: bool) -> Kind {
    const IMAGES: [&str; 10] = ["avif", "bmp", "gif", "heic", "jpeg", "jpg", "png", "svg", "tiff", "webp"];
    if folder {
        return Kind::Folder;
    }
    let end = name.rsplit_once('.').map(|(_, end)| end.to_lowercase()).unwrap_or_default();
    if IMAGES.contains(&end.as_str()) { Kind::Image } else { Kind::File }
}

fn place(state: State, reachable: bool) -> Place {
    match state {
        State::Both | State::Here => Place::Both,
        State::Server | State::Partly => Place::Server,
        State::Waiting | State::Sending if !reachable => Place::Unreachable,
        State::Waiting | State::Sending => Place::Sending,
    }
}

pub fn entry(item: Item) -> Entry {
    Entry {
        id: item.id,
        kind: kind(&item.name, item.folder),
        name: item.name,
        size: item.size,
        modified: seconds(item.modified),
        place: place(item.state, true),
        kept: item.kept,
    }
}

/// How a location looks from outside.
pub fn describe(saved: &Saved, running: Option<&Running>) -> Result<Location> {
    let mut location = Location {
        id: saved.id.clone(),
        name: saved.name.clone(),
        provider: saved.target.provider,
        address: saved.target.address(),
        options: saved.target.options.clone(),
        read_only: saved.read_only,
        folder: None,
        paused: saved.paused,
        problem: None,
        place: Place::Server,
        waiting: Waiting::default(),
        conflicts: Vec::new(),
        refused: Vec::new(),
        deletions: 0,
        unreachable_since: None,
        space: Space { used: 0, limit: saved.limit },
        activity: Vec::new(),
        kept: Vec::new(),
    };
    let Some(running) = running else { return Ok(location) };
    let waits = running.shown.as_ref().and_then(|shown| shown.problem());
    let waits = waits.map(|message| Problem::from(&Error::System(message)));
    location.problem = running.problem.clone().or(waits);
    let folder = running.shown.as_ref().and_then(|shown| shown.folder());
    location.folder = folder.map(|folder| folder.display().to_string());
    let Some(files) = &running.files else {
        location.place = if location.problem.is_some() { Place::Unreachable } else { Place::Both };
        return Ok(location);
    };
    let status = files.status()?;
    let reachable = !matches!(status.link, Link::Offline(_) | Link::Stopped(_));
    if let Link::Stopped(error) = &status.link {
        location.problem = Some(Problem::from(&Error::from(error.clone())));
    }
    location.unreachable_since = matches!(status.link, Link::Offline(_)).then(|| seconds(status.since));
    location.waiting = Waiting { files: status.waiting_files as u32, bytes: status.waiting_bytes };
    location.deletions = status.asked_deletions as u32;
    location.space.used = status.here;
    location.place = if !reachable {
        Place::Unreachable
    } else if !status.conflicts.is_empty() {
        Place::Conflict
    } else if status.waiting_files > 0 {
        Place::Sending
    } else if status.here == 0 {
        Place::Server
    } else {
        Place::Both
    };
    location.activity = activity(&status, reachable);
    location.conflicts = status
        .conflicts
        .into_iter()
        .map(|found| Conflict {
            id: found.mine,
            mine: found.mine_path,
            other: found.other_path,
            at: seconds(found.time),
        })
        .collect();
    location.refused = status.problems.into_iter().map(|(name, reason)| Refused { name, reason }).collect();
    location.kept = files
        .kept()?
        .into_iter()
        .map(|(id, path, folder)| Kept { id, kind: kind(&path, folder), name: path.trim_start_matches('/').to_owned() })
        .collect();
    Ok(location)
}

/// What is going on first, then what waits, then what has happened.
fn activity(status: &Status, reachable: bool) -> Vec<Activity> {
    let mut found: Vec<Activity> = Vec::new();
    let mut shown = BTreeMap::new();
    let mut add = |path: &str, place: Place, event: Event| {
        if shown.len() < ACTIVITIES && shown.insert(path.to_owned(), ()).is_none() {
            let name = name(path);
            found.push(Activity { kind: kind(&name, false), name, place, event });
        }
    };
    for sending in &status.transfers {
        let percent = (sending.done * 100).checked_div(sending.size).unwrap_or(0).min(100) as u8;
        add(&sending.path, Place::Sending, Event::Sending { percent });
    }
    for conflict in &status.conflicts {
        add(&conflict.mine_path, Place::Conflict, Event::Changed);
    }
    for (path, bytes) in &status.next {
        match reachable {
            true => add(path, Place::Sending, Event::Queued { bytes: *bytes }),
            false => add(path, Place::Unreachable, Event::Held),
        }
    }
    let mut past: Vec<_> = status.saved.iter().map(|past| (past, true)).collect();
    past.extend(status.opened.iter().map(|past| (past, false)));
    past.sort_by_key(|(past, _)| std::cmp::Reverse(past.time));
    for (past, saved) in past {
        let at = seconds(past.time);
        let event = if saved { Event::Saved { at, files: 1 } } else { Event::Opened { at } };
        add(&past.path, place(past.state, reachable), event);
    }
    found
}
