//! Brings together what the server shows and what is known here.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use mountli_storage::{AWAY, Entry, Error, Mark, Result};

use crate::{
    Change, Core, Link, Shared,
    content::here,
    db::{ROOT, Row},
};

/// A folder that is known is shown after this time at the latest. What the server says then comes later.
pub const FOR_A_FOLDER: Duration = Duration::from_millis(1_500);
/// The same for a single file that is known.
pub const FOR_A_FILE: Duration = Duration::from_millis(300);
/// A folder with more files than this does not become empty without a second look.
const SUSPICIOUS: usize = 3;
/// How long a folder that nobody here has seen yet waits for its own way to another place on the server.
const ON_THE_WAY: Duration = Duration::from_secs(30);

impl Shared {
    /// Makes sure that a folder is known, and not older than `fresh` if the server answers soon enough.
    pub(crate) async fn refresh(self: &Arc<Self>, folder: i64, fresh: Duration, patience: Duration) -> Result<()> {
        let listed = {
            let core = self.core();
            let row = core.db.get(folder)?;
            if !row.folder || !core.db.alive(folder)? {
                return Err(Error::Absent);
            }
            if !row.on_server() || core.seen.get(&folder).is_some_and(|seen| seen.elapsed() < fresh) {
                return Ok(());
            }
            if let Link::Stopped(error) = &core.link {
                return if row.listed { Ok(()) } else { Err(error.clone()) };
            }
            if row.listed && core.moves(folder, core.clock)? {
                return Ok(());
            }
            row.listed
        };
        let shared = self.clone();
        let work = self.spawn(async move { shared.look_at(folder, fresh).await });
        if !listed {
            return work.await.map_err(here)?;
        }
        match tokio::time::timeout(patience, work).await {
            // The folder itself is gone.
            Ok(Ok(Err(Error::Absent))) if self.core().db.get(folder).is_err() => Err(Error::Absent),
            _ => Ok(()),
        }
    }

    pub(crate) async fn look_at(self: Arc<Self>, folder: i64, fresh: Duration) -> Result<()> {
        // Many programs ask at the same time. One question is enough. The number keeps it apart from the file itself.
        let start = Instant::now();
        let _gate = self.gate(-folder).lock_owned().await;
        let changes = loop {
            if let Some(changes) = self.list_and_merge(folder, fresh).await? {
                break changes;
            }
            if start.elapsed() > ON_THE_WAY {
                return Err(Error::Unreachable("the folder is still moving".to_owned()));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        let news = !changes.is_empty();
        for change in changes {
            self.announce(change);
        }
        if news {
            self.wake.notify_one();
        }
        let storage = self.core().storage.clone();
        self.spawn(async move { storage.sweep().await });
        Ok(())
    }

    /// Answers with nothing if this has to be done once more.
    async fn list_and_merge(self: &Arc<Self>, folder: i64, fresh: Duration) -> Result<Option<Vec<Change>>> {
        let (storage, path, clock, vanished) = {
            let mut core = self.core();
            if core.seen.get(&folder).is_some_and(|seen| seen.elapsed() < fresh) {
                return Ok(Some(Vec::new()));
            }
            if core.moves(folder, core.clock)? {
                return Ok(None);
            }
            let path = core.db.server_path(folder)?;
            core.listings += 1;
            (core.storage.clone(), path, core.clock, core.vanished)
        };
        let _listing = Listing(self.clone());
        let (mut answer, taken) = futures_util::join!(storage.list(&path), storage.taken(&path));
        if answer.as_ref().is_ok_and(Vec::is_empty) && self.core().db.children_on_server(folder)?.len() > SUSPICIOUS {
            // A disk that is not mounted looks exactly like this.
            tokio::time::sleep(Duration::from_secs(1)).await;
            answer = storage.list(&path).await;
        }
        self.heard(&answer);
        if self.core().moves(folder, clock)? {
            return Ok(None);
        }
        let entries = match answer {
            Ok(entries) => entries,
            Err(Error::Absent) if folder != ROOT => {
                let row = self.core().db.get(folder)?;
                if Self::lost(&storage, &row, &path).await? {
                    self.forget_lost(&row, &path)?;
                    return Err(Error::Absent);
                }
                // Whoever listed the folder above knows more.
                if let Some((above, _)) = row.there {
                    Box::pin(self.clone().look_at(above, Duration::ZERO)).await?;
                }
                return Err(Error::Absent);
            }
            Err(error) => return Err(error),
        };
        let changes = self.merge_all(folder, &entries, clock, vanished)?;
        if changes.is_some()
            && let Ok(taken) = taken
        {
            self.note_taken(folder, &taken)?;
        }
        Ok(changes)
    }

    fn merge_all(&self, folder: i64, entries: &[Entry], clock: u64, vanished: u64) -> Result<Option<Vec<Change>>> {
        let mut core = self.core();
        // While a folder gets another place, the old one can look empty without anything being gone.
        if core.vanished != vanished || core.moves(folder, clock)? {
            return Ok(None);
        }
        core.merge(self, folder, entries, clock).map(Some)
    }
}

/// While somebody lists, changes are written down.
struct Listing(Arc<Shared>);

impl Drop for Listing {
    fn drop(&mut self) {
        let mut core = self.0.core();
        core.listings -= 1;
        if core.listings == 0 {
            core.touched.clear();
        }
    }
}

fn same(a: Option<&Mark>, b: Option<&Mark>) -> bool {
    matches!((a, b), (Some(a), Some(b)) if a.same(b))
}

impl Core {
    /// Mountli itself is changing these places, so nobody else should believe what the server shows there.
    pub(crate) fn begin(&mut self, places: &[(i64, String)]) {
        self.busy.extend(places.iter().cloned());
    }

    pub(crate) fn end(&mut self, places: &[(i64, String)]) {
        self.clock += 1;
        for place in places {
            self.busy.remove(place);
            if self.listings > 0 {
                self.touched.insert(place.clone(), self.clock);
            }
        }
    }

    fn outdated(&self, folder: i64, name: &str, clock: u64) -> bool {
        let place = (folder, name.to_owned());
        self.busy.contains(&place) || self.touched.get(&place).is_some_and(|touched| *touched > clock)
    }

    /// Whether Mountli itself moves or deletes this folder on the server, or one around it, or has done so after `clock`.
    fn moves(&self, folder: i64, clock: u64) -> Result<bool> {
        let mut at = folder;
        while let Some((above, name)) = self.db.get(at)?.there {
            if self.outdated(above, &name, clock) {
                return Ok(true);
            }
            at = above;
        }
        Ok(false)
    }

    fn merge(&mut self, shared: &Shared, folder: i64, entries: &[Entry], clock: u64) -> Result<Vec<Change>> {
        let mut changes = Vec::new();
        // Deleted here, but the server still has it. What is new in there stays unknown, so that it is not deleted.
        let gone = !self.db.alive(folder)?;
        let known = self.db.children_on_server(folder)?;
        let mut known: HashMap<String, Row> =
            known.into_iter().filter_map(|row| Some((row.there.clone()?.1, row))).collect();
        // All or nothing. The content files are only touched after that.
        let mut old = Vec::new();
        let mut vanished = false;
        self.db.change(|_| {
            for entry in entries {
                let row = known.remove(&entry.name);
                if self.outdated(folder, &entry.name, clock) {
                    continue;
                }
                match row {
                    Some(row) if row.folder == entry.folder => {
                        // The same version with another size: the server has changed it while it stored it.
                        let ours = same(row.mark.as_ref(), entry.mark.as_ref());
                        let other = row.size != entry.size || !ours;
                        if !row.folder && other {
                            self.newer(&row, entry, ours, &mut changes, &mut old)?;
                        } else if let (Some(known), Some(now)) = (&row.mark, &entry.mark)
                            && now.renews(known)
                        {
                            self.db.set_mark(row.id, Some(now))?;
                        }
                        continue;
                    }
                    Some(row) => {
                        vanished |= row.folder;
                        self.vanish(&row, &mut changes, &mut old)?;
                    }
                    None => {}
                }
                if !gone {
                    self.appear(folder, entry, &mut changes)?;
                }
            }
            for (name, row) in known {
                // It has a name for a moment that nobody is shown, or it is just getting one.
                let hidden = name.starts_with(AWAY) && (row.parent != Some(folder) || row.name != name);
                if !hidden && row.leaves.is_none() && !self.outdated(folder, &name, clock) {
                    vanished |= row.folder;
                    self.vanish(&row, &mut changes, &mut old)?;
                }
            }
            self.db.set_listed(folder)
        })?;
        self.vanished += u64::from(vanished);
        for row in old {
            self.contents.remove(&row.id);
            self.discard(shared, row.id, row.store);
        }
        self.seen.insert(folder, Instant::now());
        Ok(changes)
    }

    /// This file has other content on the server. `ours` says that it is the version from here with something that the server has added.
    fn newer(&self, row: &Row, entry: &Entry, ours: bool, changes: &mut Vec<Change>, old: &mut Vec<Row>) -> Result<()> {
        // If it was deleted or changed here as well, the next step for this file notices it.
        if self.db.alive(row.id)? && !row.changed() && !self.written(row.id) {
            self.db.adopt(row.id, entry, ours)?;
            old.push(row.clone());
            changes.push(Change::Content { id: row.id as u64 });
        }
        Ok(())
    }

    pub(crate) fn written(&self, id: i64) -> bool {
        self.open.get(&id).is_some_and(|(_, writers)| *writers > 0) || self.uploads.contains_key(&id)
    }

    /// The server has something that nobody here knows.
    pub(crate) fn appear(&self, folder: i64, entry: &Entry, changes: &mut Vec<Change>) -> Result<()> {
        match self.db.child(folder, &entry.name)? {
            None => {
                self.db.insert_known(folder, entry)?;
                changes.push(Change::Name { parent: folder as u64, name: entry.name.clone() });
            }
            // The same folder was created on both sides. From now on it is one.
            Some(row) if row.folder && entry.folder && row.there.is_none() => {
                self.db.set_there(row.id, Some((folder, &entry.name)))?;
            }
            // Two different things want the same name. That is decided when it is the turn of the one here.
            Some(_) => {}
        }
        Ok(())
    }

    /// Whether this folder is still on the server, as far as this device knows.
    pub(crate) fn reaches(&self, folder: i64) -> bool {
        self.db.get(folder).is_ok_and(|row| row.on_server())
    }

    /// Something is not on the server any more.
    pub(crate) fn vanish(&self, row: &Row, changes: &mut Vec<Change>, old: &mut Vec<Row>) -> Result<()> {
        if !row.folder {
            return self.vanish_file(row, changes, old);
        }
        let below = self.db.below_on_server(row.id)?;
        for item in below.iter().filter(|item| !item.folder) {
            self.vanish_file(item, changes, old)?;
        }
        // What is left in there was changed here, or is new. It keeps its folder, which is then created again.
        let mut folders: Vec<&Row> = below.iter().filter(|item| item.folder).chain([row]).collect();
        for folder in &folders {
            self.db.set_there(folder.id, None)?;
        }
        loop {
            let before = folders.len();
            let mut left = Vec::new();
            for folder in folders {
                if folder.parent.is_some() && !self.db.children(folder.id)?.is_empty() {
                    left.push(folder);
                    continue;
                }
                self.db.delete(folder.id)?;
                if let Some(parent) = folder.parent {
                    changes.push(Change::Name { parent: parent as u64, name: folder.name.clone() });
                }
            }
            folders = left;
            if folders.len() == before {
                return Ok(());
            }
        }
    }

    fn vanish_file(&self, row: &Row, changes: &mut Vec<Change>, old: &mut Vec<Row>) -> Result<()> {
        let alive = self.db.alive(row.id)?;
        let Some(parent) = row.parent.filter(|_| alive) else { return self.db.delete(row.id) };
        if row.changed() || self.written(row.id) {
            // A change is worth more than a deletion. It is sent as a new file.
            self.db.set_there(row.id, None)?;
            return self.db.set_mark(row.id, None);
        }
        self.db.delete(row.id)?;
        old.push(row.clone());
        changes.push(Change::Name { parent: parent as u64, name: row.name.clone() });
        Ok(())
    }
}
