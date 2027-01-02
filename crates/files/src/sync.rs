//! Does on the server what was done here.
//!
//! There is no list of tasks. Each round looks for differences between the two places of every file and folder, and
//! takes the next step that is possible: first new folders, then new names, then deletions. Uploads run next to that.

use std::{
    collections::BTreeMap,
    sync::{Arc, MutexGuard},
    time::{Duration, Instant, SystemTime},
};

use futures_util::{StreamExt, stream};
use mountli_storage::{AWAY, Entry, Error, Expect, Mark, Progress, Result, Source, Storage};
use tokio::sync::{Notify, watch};

use crate::{
    Change, Core, DEEPEST, Link, SOME, Shared, Upload,
    content::blocks,
    db::{ROOT, Row, moment},
};

const UPLOADS: usize = 4;
/// Pauses between attempts get longer, from the first to the last.
const PAUSES: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(300)];
/// Until something that the server refuses is tried again.
const REFUSED: Duration = Duration::from_secs(300);
/// Until a file that somebody else has open is tried again.
const TAKEN: Duration = Duration::from_secs(20);
/// The storage does not ask a server again for a moment that did not answer.
const BREATH: Duration = Duration::from_secs(4);
const IDLE: Duration = Duration::from_secs(3_600);

enum Step {
    Create { id: i64, place: (i64, String), path: String },
    Move { row: Row, place: (i64, String), from: String, to: String },
    Delete { row: Row, place: (i64, String), path: String },
}

pub async fn run(shared: Arc<Shared>) {
    loop {
        let wait = shared.round().await.unwrap_or_else(|error| {
            tracing::error!("the database has a problem: {error}");
            PAUSES[1]
        });
        let _ = tokio::time::timeout(wait.max(Duration::from_millis(10)), shared.wake.notified()).await;
    }
}

impl Shared {
    /// Remembers whether the server can be reached.
    pub(crate) fn heard<T>(&self, answer: &Result<T>) {
        let mut core = self.core();
        let link = match answer {
            Err(Error::Unreachable(why)) => {
                // Many questions fail together. That counts as once.
                if core.again <= Instant::now() {
                    core.pause = (core.pause * 2).clamp(PAUSES[0], PAUSES[1]);
                    core.again = Instant::now() + core.pause;
                }
                Link::Offline(why.clone())
            }
            // Only a person can change something about these.
            Err(error) if stops(error) => Link::Stopped(error.clone()),
            // This says nothing about the server.
            Err(Error::Here(_)) => return,
            _ => {
                if matches!(core.link, Link::Offline(_)) {
                    (core.again, core.pause) = (Instant::now(), Duration::ZERO);
                    self.wake.notify_one();
                    self.keep.notify_one();
                }
                Link::Online
            }
        };
        if core.link != link {
            tracing::info!("the server is {}", if link == Link::Online { "reachable" } else { "not available" });
            core.link = link;
            core.since = SystemTime::now();
            drop(core);
            self.announce(Change::Status);
        }
    }

    /// The server was not there, and nothing is waiting that would find out when it is back.
    fn nobody_asks(&self) -> bool {
        let core = self.core();
        matches!(core.link, Link::Offline(_)) && core.uploads.is_empty()
    }

    /// Does everything that can be done now. Returns how long there is nothing more to do.
    async fn round(self: &Arc<Self>) -> Result<Duration> {
        loop {
            let (step, storage) = {
                let mut core = self.core();
                if matches!(core.link, Link::Stopped(_)) {
                    return Ok(IDLE);
                }
                let now = Instant::now();
                if core.again > now {
                    return Ok(core.again - now);
                }
                let mut wait = IDLE;
                match core.next_step(self, &mut wait)? {
                    Some(step) => {
                        core.begin(&step.places());
                        (Ok(step), core.storage.clone())
                    }
                    None => {
                        let storage = core.storage.clone();
                        drop(core);
                        (Err(wait.min(self.start_uploads()?)), storage)
                    }
                }
            };
            let step = match step {
                Ok(step) => step,
                Err(wait) if !self.nobody_asks() => return Ok(wait),
                Err(_) => {
                    let answer = storage.look("/", true).await;
                    self.heard(&answer);
                    // This says nothing about the server, so it changes nothing either.
                    if matches!(answer, Err(Error::Here(_))) {
                        return Ok(PAUSES[0]);
                    }
                    continue;
                }
            };
            let places = step.places();
            let (id, answer) = match step {
                Step::Create { id, place, path } => (id, self.create(&storage, id, place, &path).await),
                Step::Move { row, place, from, to } => {
                    // A folder that cannot be deleted completely keeps its name.
                    let leaves = row.folder && row.parent.is_none();
                    let answer = match if leaves { storage.removable(&from).await } else { Ok(()) } {
                        Err(error @ (Error::Refused(_) | Error::Unreachable(_))) => Err(error),
                        _ => self.shift(&storage, &row, place, &from, &to).await,
                    };
                    let only_to_delete =
                        row.parent.is_none() && matches!(answer, Err(Error::Refused(_) | Error::Locked(_)));
                    if only_to_delete {
                        let mut core = self.core();
                        // If something else needs its place, the same step comes again. Then it has to wait.
                        let again = !core.rooted.insert(row.id);
                        let left = core.db.set_leaves(row.id, None);
                        (row.id, if again { left.and(answer) } else { left })
                    } else {
                        (row.id, answer)
                    }
                }
                Step::Delete { row, place, path } => (row.id, self.delete(&storage, &row, place, &path).await),
            };
            self.core().end(&places);
            self.heard(&answer);
            if let Err(error) = answer {
                self.failed(id, &error)?;
            }
            self.announce(Change::Status);
        }
    }

    fn failed(&self, id: i64, error: &Error) -> Result<()> {
        let mut core = self.core();
        match error {
            // It is the server and not this file.
            Error::Unreachable(_) => {}
            error if stops(error) => {}
            // Something is different than expected. The next round looks again.
            Error::Absent | Error::Changed | Error::Exists => core.wait(id, PAUSES[0]),
            Error::Locked(_) => {
                core.db.set_problem(id, Some(&error.to_string()))?;
                core.wait(id, TAKEN);
            }
            error => {
                tracing::warn!("a change is not accepted: {}", error.kind());
                core.db.set_problem(id, Some(&error.to_string()))?;
                core.wait(id, REFUSED);
            }
        }
        Ok(())
    }

    async fn create(self: &Arc<Self>, storage: &Storage, id: i64, place: (i64, String), path: &str) -> Result<()> {
        match storage.create_folder(path).await {
            Ok(()) => {
                let core = self.core();
                if !core.reaches(place.0) {
                    return Err(Error::Absent);
                }
                core.db.change(|db| {
                    db.set_there(id, Some((place.0, &place.1)))?;
                    db.set_problem(id, None)
                })
            }
            Err(error @ (Error::Exists | Error::Refused(_))) => {
                // Perhaps there is a file with this name.
                let entry = storage.look(path, false).await.map_err(|_| error)?;
                self.step_aside(id, &place, &entry)
            }
            Err(Error::Absent) => {
                // The folder around it is gone. Trying again changes nothing before somebody has noticed that.
                self.look_again(place.0);
                Err(Error::Absent)
            }
            Err(error) => Err(error),
        }
    }

    async fn shift(
        self: &Arc<Self>,
        storage: &Storage,
        row: &Row,
        place: (i64, String),
        from: &str,
        to: &str,
    ) -> Result<()> {
        let same = |entry: &Entry| matches!((&entry.mark, &row.mark), (Some(new), Some(old)) if new.same(old));
        // Some servers give a file a new mark when it moves. Only who looks before knows whose change that is.
        let before = if row.folder {
            None
        } else {
            match storage.look(from, false).await {
                Ok(entry) => same(&entry).then_some(entry.size),
                Err(Error::Absent) => None,
                Err(error) => return Err(error),
            }
        };
        let answer = storage.rename(from, to, row.folder).await;
        let there = match &answer {
            // The answer to an earlier attempt may have got lost.
            Ok(()) | Err(Error::Absent | Error::Exists) => storage.look(to, row.folder).await,
            Err(_) => Err(Error::Absent),
        };
        match (answer, there) {
            (Ok(()), there) => {
                // Somebody may have replaced it right after it arrived.
                let known = there.as_ref().is_ok_and(|entry| row.folder || before == Some(entry.size) || same(entry));
                self.moved(row, place, there.ok(), known)
            }
            (Err(Error::Absent), Ok(entry)) if row.folder || same(&entry) => self.moved(row, place, Some(entry), true),
            // Nobody else uses such a name, so an earlier attempt has arrived. Whatever is in the old place now is new.
            (Err(Error::Absent | Error::Exists), Ok(entry)) if place.1.starts_with(AWAY) => {
                let known = same(&entry);
                self.moved(row, place, Some(entry), known)
            }
            (Err(Error::Exists), Ok(entry)) => self.step_aside(row.id, &place, &entry),
            // If something is in the new place now, somebody has put it there after an earlier attempt had arrived.
            (Err(Error::Absent), Ok(_) | Err(Error::Absent)) if Self::lost(storage, row, from).await? => {
                self.forget_lost(row, from)
            }
            (Err(Error::Absent), _) => {
                // Somebody else has moved or deleted it, or the folder that it should go to. A look into both shows what
                // remains.
                self.core().db.set_leaves(row.id, None)?;
                if let Some((above, _)) = &row.there {
                    self.look_again(*above);
                }
                if row.there.as_ref().is_none_or(|(above, _)| *above != place.0) {
                    self.look_again(place.0);
                }
                Err(Error::Absent)
            }
            (Err(error), _) => Err(error),
        }
    }

    /// Something with a hidden name is gone for good, see [`Shared::lost`].
    pub(crate) fn forget_lost(&self, row: &Row, path: &str) -> Result<()> {
        let mut core = self.core();
        core.db.set_leaves(row.id, None)?;
        let current = core.db.get(row.id)?;
        // If its folder has moved here in the meantime, this was a look into the wrong place.
        if current.there != row.there || core.db.server_path(row.id).is_ok_and(|now| now != path) {
            return Err(Error::Absent);
        }
        core.vanished += u64::from(row.folder);
        self.nowhere(core, &current)
    }

    /// Whether something with a hidden name is gone for good. No list shows such names, so somebody has to ask for it.
    pub(crate) async fn lost(storage: &Storage, row: &Row, path: &str) -> Result<bool> {
        if !row.there.as_ref().is_some_and(|(_, called)| called.starts_with(AWAY)) {
            return Ok(false);
        }
        let absent = |answer: Result<Entry>| match answer {
            Ok(_) => Ok(false),
            Err(Error::Absent) => Ok(true),
            Err(error) => Err(error),
        };
        let above = path.rsplit_once('/').map_or("/", |(above, _)| if above.is_empty() { "/" } else { above });
        // Without the folder around it, this says nothing about the thing itself.
        Ok(absent(storage.look(path, row.folder).await)? && !absent(storage.look(above, true).await)?)
    }

    /// Finds out in the background what has happened in a folder on the server.
    fn look_again(self: &Arc<Self>, folder: i64) {
        let shared = self.clone();
        self.spawn(async move {
            let _ = shared.clone().look_at(folder, Duration::ZERO).await;
            shared.wake.notify_one();
        });
    }

    /// `known` says that the file on the server was still the one that this device knows, right before it moved.
    fn moved(&self, row: &Row, place: (i64, String), entry: Option<Entry>, known: bool) -> Result<()> {
        let mut core = self.core();
        core.db.set_leaves(row.id, None)?;
        let current = core.db.get(row.id)?;
        if !core.reaches(place.0) {
            return self.nowhere(core, &current);
        }
        core.db.set_there(row.id, Some((place.0, &place.1)))?;
        core.db.set_problem(row.id, None)?;
        let Some(entry) = entry.filter(|_| !row.folder) else { return Ok(()) };
        if known {
            return core.db.set_mark(row.id, entry.mark.as_ref());
        }
        // Somebody has changed it before it moved. If it was changed or deleted here as well, the old mark stays, and
        // the next step for this file notices that there is another version.
        if core.db.alive(row.id)? && !current.changed() && !core.written(row.id) {
            core.db.adopt(row.id, &entry, false)?;
            // Who has it open keeps the old version. Everybody else gets the new one.
            core.contents.remove(&row.id);
            core.discard(self, row.id, current.store);
            drop(core);
            self.announce(Change::Content { id: row.id as u64 });
        }
        Ok(())
    }

    /// While something arrived in a folder, somebody else has moved or deleted that folder with everything in it.
    fn nowhere(&self, mut core: MutexGuard<'_, Core>, row: &Row) -> Result<()> {
        let (mut changes, mut old) = (Vec::new(), Vec::new());
        core.vanish(row, &mut changes, &mut old)?;
        for row in old {
            core.contents.remove(&row.id);
            core.discard(self, row.id, row.store);
        }
        drop(core);
        changes.into_iter().for_each(|change| self.announce(change));
        Ok(())
    }

    /// The name is taken on the server, so the one here gets another.
    fn step_aside(&self, id: i64, place: &(i64, String), entry: &Entry) -> Result<()> {
        let mut changes = Vec::new();
        {
            let mut core = self.core();
            let row = core.db.get(id)?;
            if row.parent == Some(place.0) && row.name == place.1 {
                let name = core.second_name(place.0, &place.1)?;
                core.db.set_place(id, Some((place.0, &name)))?;
                changes.push(Change::Name { parent: place.0 as u64, name });
            }
            let entry = Entry { name: place.1.clone(), ..entry.clone() };
            // In a folder that was deleted here in the meantime, it stays unknown, so that it is not deleted as well.
            let wanted = core.reaches(place.0) && core.db.alive(place.0)?;
            if wanted && core.db.at_server(place.0, &place.1)?.is_none() {
                core.appear(place.0, &entry, &mut changes)?;
            }
            core.later.remove(&id);
        }
        for change in changes {
            self.announce(change);
        }
        Ok(())
    }

    async fn delete(self: &Arc<Self>, storage: &Storage, row: &Row, place: (i64, String), path: &str) -> Result<()> {
        let answer = if row.folder {
            match self.only_known(storage, row, path).await {
                Ok(true) => storage.delete_folder(path).await,
                Ok(false) => Err(Error::Changed),
                Err(error) => Err(error),
            }
        } else {
            storage.delete_file(path, row.mark.as_ref()).await
        };
        let mut core = self.core();
        match answer {
            Ok(()) | Err(Error::Absent) => {
                core.agreed.remove(&row.id);
                let below = core.db.below_on_server(row.id)?;
                core.db.change(|db| {
                    below.iter().try_for_each(|item| db.delete(item.id))?;
                    db.delete(row.id)
                })
            }
            Err(Error::Changed) => {
                // Somebody has worked on it. That is worth more than a deletion.
                core.revive(row, place.0, &place.1)?;
                for item in core.db.below_on_server(row.id)?.iter().filter(|item| item.parent.is_none()) {
                    if let Some((above, called)) = &item.there {
                        core.revive(item, *above, called)?;
                    }
                }
                drop(core);
                self.announce_name(place.0, &place.1);
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    /// Whether everything in this folder is what was there when it was deleted here.
    async fn only_known(&self, storage: &Storage, row: &Row, path: &str) -> Result<bool> {
        let mut folders = vec![(row.id, path.to_owned())];
        while let Some((id, path)) = folders.pop() {
            let mut entries = match storage.list(&path).await {
                Err(Error::Absent) if id != row.id => continue,
                answer => answer?,
            };
            // What has already left its place has a name that no list shows, but it goes together with this folder.
            let inside = self.core().db.children_on_server(id)?;
            for row in inside {
                let Some((_, called)) = row.there.filter(|(_, called)| called.starts_with(AWAY)) else { continue };
                match storage.look(&join(&path, &called), row.folder).await {
                    Ok(entry) => entries.push(Entry { name: called, ..entry }),
                    Err(Error::Absent) => {}
                    Err(error) => return Err(error),
                }
            }
            let core = self.core();
            for entry in entries {
                let Some(known) = core.db.at_server(id, &entry.name)? else {
                    if core.db.get(id)?.listed {
                        return Ok(false);
                    }
                    // Nobody here ever looked into this folder. Whoever deletes it means all of it.
                    continue;
                };
                let same = match (&known.mark, &entry.mark) {
                    (Some(known), Some(found)) => known.same(found),
                    _ => known.folder,
                };
                if known.folder != entry.folder || !same {
                    return Ok(false);
                }
                if entry.folder {
                    folders.push((known.id, format!("{path}/{}", entry.name)));
                }
            }
        }
        Ok(true)
    }

    fn start_uploads(self: &Arc<Self>) -> Result<Duration> {
        if self.saves() {
            return Ok(IDLE);
        }
        let mut core = self.core();
        let mut wait = IDLE;
        for row in core.waiting()? {
            if core.uploads.len() >= UPLOADS {
                break;
            }
            let Some(parent) = row.parent else { continue };
            let writers = core.open.get(&row.id).is_some_and(|(_, writers)| *writers > 0);
            if core.uploads.contains_key(&row.id) || writers || !core.db.get(parent)?.on_server() {
                continue;
            }
            if let Some(more) = core.not_yet(row.id) {
                wait = wait.min(more);
                continue;
            }
            // Further up, a folder may just have disappeared. Then that one is created again first.
            let path = match core.db.server_path(parent) {
                Ok(path) => join(&path, &row.name),
                Err(Error::Absent) => continue,
                Err(error) => return Err(error),
            };
            let place = (parent, row.name.clone());
            let mut mark = row.mark.clone();
            match &row.there {
                // First its new name, then its new content.
                Some(there) if *there != place => continue,
                Some(_) => {}
                None => match core.db.at_server(place.0, &place.1)? {
                    // Deleted, and then written again: for the server that is a new version.
                    Some(old) if old.parent.is_none() && !old.folder && !core.uploads.contains_key(&old.id) => {
                        mark = old.mark;
                        core.db.change(|db| {
                            db.delete(old.id)?;
                            db.set_there(row.id, Some((place.0, &place.1)))?;
                            db.set_mark(row.id, mark.as_ref())
                        })?;
                    }
                    Some(_) => continue,
                    None => mark = None,
                },
            }
            if core.busy.contains(&place) {
                continue;
            }
            let expect = match (&row.there, mark) {
                (_, Some(mark)) => Expect::Same(mark),
                // It is known to be there, but not which version. That never matches, and then the content is compared.
                (Some(_), None) => Expect::Same(Mark::from("~".to_owned())),
                (None, None) => Expect::Absent,
            };
            let upload = Upload {
                store: row.store,
                size: row.size,
                progress: Progress::default(),
                cancel: Arc::new(Notify::new()),
            };
            let (progress, cancel) = (upload.progress.clone(), upload.cancel.clone());
            core.uploads.insert(row.id, upload);
            core.ready.remove(&row.id);
            core.begin(std::slice::from_ref(&place));
            let (shared, storage) = (self.clone(), core.storage.clone());
            self.spawn(async move {
                let (id, version, store) = (row.id, row.version, row.store);
                let sending = shared.send(&storage, &row, &path, &expect, &progress);
                let answer = tokio::select! {
                    answer = sending => Some(answer),
                    () = cancel.notified() => None,
                };
                shared.sent(id, version, store, place, answer);
            });
        }
        Ok(wait)
    }

    async fn send(
        &self,
        storage: &Storage,
        row: &Row,
        path: &str,
        expect: &Expect,
        progress: &Progress,
    ) -> Result<Sent> {
        if row.safe != row.version {
            self.save(row.id)?;
        }
        let source = Source::file(&self.content_path(row.store), Some(moment(row.modified)))?;
        let answer = storage.replace(path, expect, &source, progress).await;
        self.heard(&answer);
        match answer {
            Ok(entry) => Ok(Sent::Done(entry)),
            Err(Error::Changed | Error::Exists) => {
                let entry = match storage.look(path, false).await {
                    Ok(entry) => entry,
                    Err(Error::Absent) => return Ok(Sent::Gone),
                    Err(error) => return Err(error),
                };
                // An earlier upload may have arrived although nobody heard about it, or both did the same.
                if equal(storage, path, &entry, &source).await? {
                    Ok(Sent::Done(entry))
                } else {
                    Ok(Sent::Conflict(entry))
                }
            }
            Err(Error::Absent) => Ok(Sent::Gone),
            Err(error) => Err(error),
        }
    }

    /// An upload has ended, in one way or another.
    fn sent(self: &Arc<Self>, id: i64, version: i64, store: i64, place: (i64, String), answer: Option<Result<Sent>>) {
        let result = self.note_sent(id, version, store, &place, answer);
        self.wake.notify_one();
        self.announce(Change::Status);
        if let Err(error) = result {
            tracing::error!("the end of an upload cannot be noted: {error}");
        }
    }

    fn note_sent(
        self: &Arc<Self>,
        id: i64,
        version: i64,
        store: i64,
        place: &(i64, String),
        answer: Option<Result<Sent>>,
    ) -> Result<()> {
        let mut guard = self.core();
        let core = &mut *guard;
        core.uploads.remove(&id);
        core.untidy = true;
        core.end(std::slice::from_ref(place));
        let row = match core.db.get(id) {
            Ok(row) => row,
            Err(Error::Absent) => {
                core.discard(self, id, store);
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        if row.store != store {
            // It was changed or deleted in the meantime. The old content was only kept for this upload.
            core.discard(self, id, store);
        }
        let alive = core.db.alive(id)?;
        match answer {
            Some(Ok(Sent::Done(entry))) => {
                core.saved.retain(|(known, _)| *known != id);
                core.saved.push_front((id, SystemTime::now()));
                core.saved.truncate(SOME);
                if !core.reaches(place.0) {
                    return self.nowhere(guard, &row);
                }
                // Changed once more and then deleted: nobody has that content any more, so it is not waiting either.
                let version = if row.changed() { version } else { row.version };
                core.db.change(|db| {
                    db.set_there(id, Some((place.0, &place.1)))?;
                    db.set_sent(id, version, entry.mark.as_ref())
                })?;
                // SharePoint writes something into a document while it stores it. What is here is the older one then.
                let older = core.db.get(id).is_ok_and(|row| !row.changed() && row.size != entry.size);
                drop(guard);
                if older {
                    self.look_again(place.0);
                }
                Ok(())
            }
            Some(Ok(Sent::Conflict(entry))) if alive => {
                tracing::info!("a file was changed in two places, both versions are kept");
                core.db.change(|db| {
                    db.set_there(id, None)?;
                    db.set_mark(id, None)
                })?;
                drop(guard);
                self.step_aside(id, place, &entry)?;
                let core = self.core();
                if let Some(other) = core.db.at_server(place.0, &place.1)? {
                    core.db.add_conflict(id, other.id)?;
                }
                Ok(())
            }
            Some(Ok(Sent::Gone)) if alive => {
                // Deleted on the server, changed here: the change is worth more. If the folder is gone as well, a look
                // into it finds out.
                core.db.change(|db| {
                    db.set_there(id, None)?;
                    db.set_mark(id, None)
                })?;
                core.wait(id, self.options.quiet);
                drop(guard);
                self.look_again(place.0);
                Ok(())
            }
            // Cancelled because something newer is on its way, or deleted here.
            None | Some(Ok(_)) => {
                if row.parent.is_none() && row.there.is_none() {
                    core.db.delete(id)
                } else {
                    Ok(())
                }
            }
            Some(Err(error)) => {
                if row.parent.is_none() && row.there.is_none() {
                    return core.db.delete(id);
                }
                drop(guard);
                self.failed(id, &error)
            }
        }
    }
}

enum Sent {
    Done(Entry),
    Conflict(Entry),
    Gone,
}

/// Whether nothing works with this location until a person changes it.
fn stops(error: &Error) -> bool {
    matches!(
        error,
        Error::Login
            | Error::Fingerprint(_)
            | Error::Address(_)
            | Error::Password
            | Error::NoVault { .. }
            | Error::Vault(_)
    )
}

/// Whether the server has exactly this content.
async fn equal(storage: &Storage, path: &str, entry: &Entry, source: &Source) -> Result<bool> {
    if entry.size != source.size() {
        return Ok(false);
    }
    if entry.size == 0 {
        return Ok(true);
    }
    let mut pieces = storage.stream(path, 0..entry.size, entry.mark.as_ref()).await?;
    let mut rest = source.content().clone();
    while let Some(piece) = pieces.next().await {
        let piece = piece?;
        if piece.len() > rest.len() || rest.split_to(piece.len()) != piece {
            return Ok(false);
        }
    }
    Ok(rest.is_empty())
}

/// Whether a name on the server becomes free.
enum Room {
    After(Box<Step>),
    /// Too much would be deleted for that, so a person decides first.
    AfterAYes,
    /// Something else has to happen before.
    NotYet,
}

impl Step {
    /// The places on the server that change.
    fn places(&self) -> Vec<(i64, String)> {
        match self {
            Self::Create { place, .. } | Self::Delete { place, .. } => vec![place.clone()],
            Self::Move { row, place, .. } => row.there.iter().chain([place]).cloned().collect(),
        }
    }
}

pub fn join(folder: &str, name: &str) -> String {
    format!("{}/{name}", folder.trim_end_matches('/'))
}

impl Core {
    /// How long something still has to wait.
    fn not_yet(&mut self, id: i64) -> Option<Duration> {
        let now = Instant::now();
        match self.later.get(&id) {
            Some(later) if *later > now => Some(*later - now),
            _ => {
                self.later.remove(&id);
                None
            }
        }
    }

    /// Whether an upload runs in a folder that is about to move or to disappear.
    fn sending_in(&self, folder: i64) -> Result<bool> {
        for id in self.uploads.keys() {
            // Deleted and not yet on the server: its upload ends without a place.
            if self.db.get(*id).is_ok() && (self.db.inside(*id, folder)? || self.db.inside_on_server(*id, folder)?) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn next_step(&mut self, shared: &Shared, wait: &mut Duration) -> Result<Option<Step>> {
        // After a lost answer, and perhaps after a restart, nobody knows where these are. Nothing else makes sense before.
        for row in self.db.leaving()? {
            if let Some(more) = self.not_yet(row.id) {
                *wait = (*wait).min(more);
            } else if let Some((above, _)) = row.there.clone().filter(|_| !self.sending_in(row.id).unwrap_or(true)) {
                return self.step_away(row, above).map(Some);
            }
        }
        let mut stuck = None;
        // One that has already left its place would not help anybody by leaving again.
        let can_leave = |row: &Row| row.there.as_ref().is_some_and(|(_, called)| !called.starts_with(AWAY));
        for row in self.db.new_folders()? {
            let Some(parent) = row.parent.filter(|_| !self.never.stays(&row.name)) else { continue };
            if let Some(more) = self.not_yet(row.id) {
                *wait = (*wait).min(more);
            } else if let Some(old) = self.db.at_server(parent, &row.name)? {
                if let Some(more) = self.not_yet(old.id) {
                    *wait = (*wait).min(more);
                    continue;
                }
                match self.make_room(shared, &old)? {
                    Room::After(step) => return Ok(Some(*step)),
                    Room::AfterAYes => continue,
                    Room::NotYet => {}
                }
                // The old folder may be on its way into this new one, or something in it is.
                if (old.parent != row.parent || old.name != row.name) && can_leave(&old) {
                    stuck = stuck.or(Some(old));
                }
            } else {
                let path = join(&self.db.server_path(parent)?, &row.name);
                return Ok(Some(Step::Create { id: row.id, place: (parent, row.name), path }));
            }
        }
        for row in self.db.moved()? {
            let Some(parent) = row.parent else { continue };
            if let Some(more) = self.not_yet(row.id) {
                *wait = (*wait).min(more);
                continue;
            }
            // Into a folder that is itself still inside this one. That one goes first.
            if self.sending_in(row.id)? || self.db.inside_on_server(parent, row.id)? {
                continue;
            }
            if let Some(old) = self.db.at_server(parent, &row.name)? {
                if let Some(more) = self.not_yet(old.id) {
                    *wait = (*wait).min(more);
                    continue;
                }
                match self.make_room(shared, &old)? {
                    Room::After(step) => return Ok(Some(*step)),
                    Room::AfterAYes => {}
                    // If it is already away, it may be inside the one that has its name. Then that one leaves.
                    Room::NotYet => stuck = stuck.or(Some(row).filter(can_leave)).or(Some(old).filter(can_leave)),
                }
                continue;
            }
            return self.step_to(row.clone(), (parent, row.name)).map(Some);
        }
        if let Some(row) = stuck
            && let Some((above, _)) = row.there.clone()
            && self.uploads.is_empty()
        {
            // Two files have swapped their names, or more in a circle. One of them has to leave first.
            return self.step_away(row, above).map(Some);
        }
        self.next_deletion(shared, wait)
    }

    fn step_to(&self, row: Row, place: (i64, String)) -> Result<Step> {
        let (from, to) = (self.db.server_path(row.id)?, join(&self.db.server_path(place.0)?, &place.1));
        Ok(Step::Move { row, place, from, to })
    }

    /// It gets a name that nobody is shown. If an answer gets lost, the next attempt uses the same name again and finds
    /// out what has happened.
    fn step_away(&mut self, row: Row, above: i64) -> Result<Step> {
        let called = row.there.as_ref().map_or("", |(_, called)| called);
        let name = row.leaves.clone().unwrap_or_else(|| self.storage.away(called));
        self.db.set_leaves(row.id, Some(&name))?;
        self.step_to(row, (above, name))
    }

    /// Something else still has this place on the server. If it was deleted here, that is done first.
    fn make_room(&mut self, shared: &Shared, old: &Row) -> Result<Room> {
        if old.parent.is_some() || self.sending_in(old.id)? {
            return Ok(Room::NotYet);
        }
        let Some(step) = self.deletion(old.clone())? else { return Ok(Room::NotYet) };
        // A folder that cannot leave first would be gone before anybody has said yes.
        if old.folder && matches!(step, Step::Delete { .. }) && !self.agreed.contains(&old.id) {
            let mut waiting = Vec::new();
            for row in self.db.deleted()? {
                if !self.covered(&row)? && !self.replaced(&row)? {
                    waiting.push(row);
                }
            }
            if self.unanswered(&waiting)? > shared.options.ask_above {
                return Ok(Room::AfterAYes);
            }
        }
        Ok(Room::After(Box::new(step)))
    }

    /// Whether it goes together with a folder that it is in.
    fn covered(&self, row: &Row) -> Result<bool> {
        let mut at = row.there.as_ref().map_or(ROOT, |(above, _)| *above);
        while at != ROOT {
            let folder = self.db.get(at)?;
            if folder.parent.is_none() {
                return Ok(true);
            }
            at = folder.there.map_or(ROOT, |(above, _)| above);
        }
        Ok(false)
    }

    /// How many things would go without a yes.
    fn unanswered(&self, rows: &[Row]) -> Result<usize> {
        let mut count = 0;
        for row in rows.iter().filter(|row| !self.agreed.contains(&row.id)) {
            count += if row.folder { self.db.below_on_server(row.id)?.len() + 1 } else { 1 };
        }
        Ok(count)
    }

    fn deletion(&mut self, row: Row) -> Result<Option<Step>> {
        // Something was moved out of this folder. It has to leave first.
        let leaves = |item: &Row| item.parent.is_some() && item.parent != item.there.as_ref().map(|(above, _)| *above);
        if row.folder && self.db.below_on_server(row.id)?.iter().any(leaves) {
            return Ok(None);
        }
        let Some(place) = row.there.clone() else { return Ok(None) };
        // A server deletes a folder with everything that is in it at that moment. So it leaves first, and after that
        // nobody can put anything into it between the last look and the deletion.
        let leaves = row.folder && !place.1.starts_with(AWAY) && !self.rooted.contains(&row.id);
        if leaves && self.storage.moves_folders() {
            return self.step_away(row, place.0).map(Some);
        }
        let path = self.db.server_path(row.id)?;
        Ok(Some(Step::Delete { row, place, path }))
    }

    /// A new file waits for the same name. Its upload replaces the old one in one step, so that there is always one.
    pub fn replaced(&self, row: &Row) -> Result<bool> {
        let Some((above, called)) = row.there.as_ref().filter(|_| !row.folder) else { return Ok(false) };
        let new = self.db.child(*above, called)?;
        Ok(new.is_some_and(|new| !new.folder && new.changed() && new.there.is_none() && !self.never.stays(called)))
    }

    fn next_deletion(&mut self, shared: &Shared, wait: &mut Duration) -> Result<Option<Step>> {
        let mut rows = Vec::new();
        let mut settled = true;
        for row in self.db.deleted()? {
            if let Some(more) = self.not_yet(row.id) {
                *wait = (*wait).min(more);
                // One that the server refuses waits for long, and the others do not wait for it.
                settled &= row.problem.is_some();
                continue;
            }
            if !self.covered(&row)? && !self.replaced(&row)? {
                rows.push(row);
            }
        }
        // More may follow. Only the whole number shows whether somebody has to be asked.
        if !settled {
            return Ok(None);
        }
        let count = self.unanswered(&rows)?;
        if count <= shared.options.ask_above {
            self.asked = 0;
            self.asked_about.clear();
        } else {
            let (agreed, open): (Vec<_>, Vec<_>) = rows.into_iter().partition(|row| self.agreed.contains(&row.id));
            (rows, self.asked_about) = (agreed, open.iter().map(|row| row.id).collect());
            if self.asked != count {
                tracing::warn!("{count} deletions wait for a yes");
                self.asked = count;
                shared.announce(Change::Status);
            }
        }
        for row in rows {
            if !self.sending_in(row.id)?
                && let Some(step) = self.deletion(row)?
            {
                return Ok(Some(step));
            }
        }
        Ok(None)
    }
}

/// Fetches everything that is to be kept on this device.
pub async fn keep(shared: Arc<Shared>) {
    loop {
        let pause = match shared.fetch_kept().await {
            Ok(()) => Duration::from_secs(300),
            Err(_) => Duration::from_secs(30),
        };
        let _ = tokio::time::timeout(pause, shared.keep.notified()).await;
    }
}

/// Stops what is on its way when the network begins to cost money, and goes on when it no longer does.
pub async fn save_money(shared: Arc<Shared>, mut costly: watch::Receiver<bool>) {
    while costly.changed().await.is_ok() {
        if shared.saves() {
            tracing::info!("content waits, because the network costs money");
            shared.core().uploads.values().for_each(Upload::stop);
        } else {
            shared.wake.notify_one();
            shared.keep.notify_one();
        }
        shared.announce(Change::Status);
    }
}

impl Shared {
    async fn fetch_kept(self: &Arc<Self>) -> Result<()> {
        let mut waiting: Vec<(Row, usize)> = self.core().db.kept()?.into_iter().map(|row| (row, 0)).collect();
        let mut missing = BTreeMap::new();
        while let Some((row, deep)) = waiting.pop() {
            if self.saves() {
                return Ok(());
            }
            if deep > DEEPEST {
                tracing::warn!("a folder is too deep to be kept on this device");
                missing.insert(row.id, "The folders in it have no end.".to_owned());
                continue;
            }
            if !row.folder {
                missing.extend(self.one(&row, self.bring(&row).await).await?);
                continue;
            }
            missing.extend(self.one(&row, self.bring(&row).await).await?);
            let (folders, files): (Vec<_>, Vec<_>) =
                self.core().db.children(row.id)?.into_iter().partition(|row| row.folder);
            waiting.extend(folders.into_iter().map(|row| (row, deep + 1)));
            let wanted = files.into_iter().filter(|row| row.blocks.as_ref().is_none_or(|blocks| !blocks.is_empty()));
            let fetch = async |row: Row| {
                let answer = self.bring(&row).await;
                (row, answer)
            };
            let mut fetched = stream::iter(wanted).map(fetch).buffer_unordered(4);
            while let Some((row, answer)) = fetched.next().await {
                missing.extend(self.one(&row, answer).await?);
            }
        }
        let mut core = self.core();
        if core.missing != missing {
            core.missing = missing;
            drop(core);
            self.announce(Change::Status);
        }
        Ok(())
    }

    /// What is in a folder, or the content of a file.
    async fn bring(self: &Arc<Self>, row: &Row) -> Result<()> {
        if row.folder {
            self.refresh(row.id, Duration::from_secs(60), Duration::from_secs(60)).await
        } else {
            self.fetch(row.id).await
        }
    }

    /// A file that nobody can read does not stop the others, but somebody has to hear about it.
    async fn one(self: &Arc<Self>, row: &Row, mut answer: Result<()>) -> Result<Option<(i64, String)>> {
        // For some servers, one broken file is a problem of the whole server. As long as they answer something else, and
        // say the same about this file once more, it is the file.
        if matches!(answer, Err(Error::Unreachable(_))) && self.answers().await {
            answer = self.bring(row).await;
            if let Err(Error::Unreachable(why)) = &answer
                && self.answers().await
            {
                tracing::warn!("the server cannot read a file");
                return Ok(Some((row.id, why.clone())));
            }
        }
        match answer {
            Ok(()) | Err(Error::Absent) => Ok(None),
            Err(error) if stops(&error) || matches!(error, Error::Unreachable(_) | Error::Full | Error::Here(_)) => {
                Err(error)
            }
            Err(error) => {
                tracing::warn!("a file cannot be kept on this device: {}", error.kind());
                Ok(Some((row.id, error.to_string())))
            }
        }
    }

    /// Whether the server says anything at all. Right after an error, nobody asks it for a moment.
    async fn answers(&self) -> bool {
        tokio::time::sleep(BREATH).await;
        let storage = self.core().storage.clone();
        let answer = storage.look("/", true).await;
        self.heard(&answer);
        answer.is_ok()
    }

    async fn fetch(self: &Arc<Self>, id: i64) -> Result<()> {
        let handle = match self.open(id, false) {
            Ok(handle) => handle,
            Err(Error::Absent) => return Ok(()),
            Err(error) => return Err(error),
        };
        for block in 0..blocks(handle.content.size()) {
            if self.saves() {
                break;
            }
            let fetched = handle.content.fetch(block, || {
                let row = self.core().db.get(id)?;
                self.reader(&row, &handle.content)
            });
            let fetched = fetched.await;
            self.heard(&fetched);
            match fetched {
                Ok(None) => {}
                // No space left. Trying the next block would be useless.
                Ok(Some(_)) => return Err(Error::Full),
                // A newer version, or none at all. The next round sees it.
                Err(Error::Changed | Error::Absent) => return Ok(()),
                Err(error) => return Err(error),
            }
        }
        handle.content.rest();
        self.write_news(&handle.content).await?;
        self.announce(Change::Status);
        Ok(())
    }

    async fn write_news(&self, content: &Arc<crate::Content>) -> Result<()> {
        let of = content.clone();
        let news = tokio::task::spawn_blocking(move || of.news()).await.map_err(crate::here)?.map_err(crate::here)?;
        match news {
            Some((blocks, here)) => self.core().db.set_blocks(content.store, &blocks, here),
            None => Ok(()),
        }
    }
}

/// Looks again at the folders that somebody has used, for systems that only ask once.
pub async fn watch(shared: Arc<Shared>) {
    const PAUSE: Duration = Duration::from_secs(20);
    /// Folders that are in use, and as many of the others in turn.
    const EACH: usize = 6;
    let mut turn = 0;
    loop {
        tokio::time::sleep(PAUSE).await;
        let told = shared.core().told;
        if told == Some(true) {
            // The server names every folder in which something changes.
            continue;
        }
        let all = shared.core().db.visited(2_000).unwrap_or_default();
        let (now, others) = all.split_at(all.len().min(EACH));
        let later = others.iter().cycle().skip(turn).take(EACH.min(others.len()));
        turn = if others.is_empty() { 0 } else { (turn + EACH) % others.len() };
        // Whoever says that something has changed gets the question about the folders in use right then.
        let now = if told.is_some() { &[] } else { now };
        for folder in now.iter().chain(later) {
            if shared.refresh(*folder, PAUSE, PAUSE).await.is_err() {
                break;
            }
        }
    }
}

/// Writes down what has arrived, closes what nobody uses, and frees space.
pub async fn tidy(shared: Arc<Shared>) {
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        if let Err(error) = shared.tidy_up().await {
            tracing::warn!("the local copies cannot be tidied up: {}", error.kind());
        }
    }
}

impl Shared {
    async fn tidy_up(&self) -> Result<()> {
        let contents: Vec<_> = {
            let mut core = self.core();
            if !std::mem::take(&mut core.untidy) && core.contents.is_empty() {
                return Ok(());
            }
            core.contents.values().cloned().collect()
        };
        for content in &contents {
            self.write_news(content).await?;
        }
        drop(contents);
        let mut guard = self.core();
        let core = &mut *guard;
        core.contents.retain(|id, content| {
            Arc::strong_count(content) > 1 || core.ready.contains_key(id) || core.open.contains_key(id)
        });
        self.trim(core)
    }

    fn trim(&self, core: &mut Core) -> Result<()> {
        if core.db.space()? <= self.options.limit {
            return Ok(());
        }
        let mut spare = Vec::new();
        for row in core.db.spare()? {
            if self.options.system_keeps || !core.db.is_kept(row.id)? {
                spare.push(row);
            }
        }
        let mut space: u64 = spare.iter().map(|row| row.here).sum();
        // A little more than necessary, so that this does not start again with the next file.
        for row in spare {
            if space <= self.options.limit / 10 * 9 {
                break;
            }
            if core.forget_content(self, &row)? {
                space -= row.here;
            }
        }
        Ok(())
    }
}
