//! Tells others that somebody has a document open here, and knows what others have open.
//!
//! No system says for how long a program has a file open. But Office and LibreOffice put a sign next to a document: a
//! small file that they take away again when it is closed. As long as there is such a sign here, the document is locked
//! on the server, if the server knows locks.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use mountli_storage::{Error, LOCK_LASTS, Result, Storage};
use serde::{Deserialize, Serialize};

use crate::{Change, Core, Files, Link, Shared, db::Row, names};

/// How often somebody looks whether the document is still open.
const LOOK: Duration = Duration::from_secs(2);
/// How often somebody asks again while another person has it open.
const AGAIN: Duration = Duration::from_secs(20);
/// The list of locks, for the next start. Whoever does not give them back keeps everybody out for a while, even
/// themselves.
const LIST: &str = "locks.json";

/// A document that is open here.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Hold {
    /// Its path on the server, and the secret of the lock, once there is one.
    lock: Option<(String, String)>,
    /// Somebody else was faster: the path here, and who it is.
    #[serde(skip)]
    other: Option<(String, String)>,
}

#[derive(Serialize, Deserialize)]
struct Kept {
    folder: i64,
    sign: String,
    path: String,
    token: String,
}

impl Files {
    /// Where the system shows this location. There, Mountli can see whether a sign is gone that the system keeps to
    /// itself.
    pub fn shown_at(&self, top: PathBuf) {
        self.shared.core().top = Some(top);
    }

    /// A program has written a file that stays here. If it is the sign for an open document, others get to know that.
    pub fn sign(&self, folder: u64, name: &str) {
        self.shared.sign(folder as i64, name);
    }
}

impl Shared {
    pub(crate) fn sign(self: &Arc<Self>, folder: i64, name: &str) {
        if !names::is_sign(name) || self.options.read_only {
            return;
        }
        let key = (folder, name.to_owned());
        if self.core().holds.contains_key(&key) {
            return;
        }
        self.core().holds.insert(key.clone(), Hold::default());
        let shared = self.clone();
        self.spawn(async move { shared.hold(key).await });
    }

    /// After a start: what was open then may still be open now.
    pub(crate) fn hold_again(self: &Arc<Self>) {
        let list = std::fs::read(self.dir.join(LIST)).unwrap_or_default();
        for kept in serde_json::from_slice::<Vec<Kept>>(&list).unwrap_or_default() {
            let key = (kept.folder, kept.sign);
            {
                let mut core = self.core();
                core.storage.remember_lock(&kept.path, &kept.token);
                core.holds.insert(key.clone(), Hold { lock: Some((kept.path, kept.token)), other: None });
            }
            let shared = self.clone();
            self.spawn(async move { shared.hold(key).await });
        }
    }

    /// Runs as long as the document is open.
    async fn hold(self: Arc<Self>, key: (i64, String)) {
        let mut next = Instant::now();
        loop {
            let open = self.sign_is_there(&key).await;
            let (storage, document) = {
                let core = self.core();
                (core.storage.clone(), core.document(&key).ok().flatten())
            };
            // What was written has to arrive before somebody else may open it.
            let waits = document.as_ref().is_some_and(|(.., waits)| *waits);
            if !open && !waits {
                break;
            }
            let Some((here, path, _)) = document else {
                tokio::time::sleep(LOOK).await;
                continue;
            };
            let before = self.core().holds.get(&key).and_then(|hold| hold.lock.clone());
            if let Some((old, _)) = before.as_ref().filter(|(old, _)| *old != path) {
                // The document has another name or another folder now.
                let _ = storage.unlock(old).await;
                self.note(&key, None, None);
                next = Instant::now();
            }
            match storage.lock_of(&path) {
                Some(token) => self.note(&key, Some((path.clone(), token)), None),
                // It went together with the old file: programs save with other names first, and then swap them.
                None if before.is_some() => next = Instant::now(),
                None => {}
            }
            if next <= Instant::now() {
                match storage.lock(&path).await {
                    Ok(Some(token)) => {
                        self.note(&key, Some((path, token)), None);
                        next = Instant::now() + LOCK_LASTS / 3;
                    }
                    // This server knows no locks.
                    Ok(None) => break,
                    Err(Error::Locked(who)) => {
                        self.note(&key, None, Some((here, who)));
                        next = Instant::now() + AGAIN;
                    }
                    Err(_) => {
                        if storage.lock_of(&path).is_none() {
                            self.note(&key, None, None);
                        }
                        next = Instant::now() + AGAIN;
                    }
                }
            }
            tokio::time::sleep(LOOK).await;
        }
        let (storage, hold) = {
            let core = self.core();
            (core.storage.clone(), core.holds.get(&key).cloned().unwrap_or_default())
        };
        if let Some((path, _)) = hold.lock {
            let _ = storage.unlock(&path).await;
        }
        self.core().holds.remove(&key);
        self.keep_list();
        self.announce(Change::Status);
    }

    fn note(&self, key: &(i64, String), lock: Option<(String, String)>, other: Option<(String, String)>) {
        let (new_lock, new_other) = {
            let mut core = self.core();
            let hold = core.holds.entry(key.clone()).or_default();
            let new = (hold.lock != lock, hold.other != other);
            (hold.lock, hold.other) = (lock, other);
            new
        };
        if new_lock {
            self.keep_list();
        }
        if new_other {
            self.announce(Change::Status);
        }
    }

    fn keep_list(&self) {
        let list: Vec<_> = {
            let core = self.core();
            let kept = core.holds.iter().filter_map(|((folder, sign), hold)| {
                let (path, token) = hold.lock.clone()?;
                Some(Kept { folder: *folder, sign: sign.clone(), path, token })
            });
            kept.collect()
        };
        let file = self.dir.join(LIST);
        let written = if list.is_empty() {
            std::fs::remove_file(&file).or_else(|error| match error.kind() {
                std::io::ErrorKind::NotFound => Ok(()),
                _ => Err(error),
            })
        } else {
            serde_json::to_vec(&list).map_err(Into::into).and_then(|list| std::fs::write(&file, list))
        };
        if let Err(error) = written {
            tracing::warn!("the list of locks cannot be written: {error}");
        }
    }

    async fn sign_is_there(&self, (folder, sign): &(i64, String)) -> bool {
        let path = {
            let core = self.core();
            if core.db.child(*folder, sign).is_ok_and(|found| found.is_some()) {
                return true;
            }
            if !self.options.system_keeps {
                return false;
            }
            let Ok(path) = core.db.path(*folder) else { return false };
            // The system has not said yet where its folder is.
            let Some(top) = core.top.clone() else { return true };
            path.split('/').filter(|name| !name.is_empty()).fold(top, |path, name| path.join(name)).join(sign)
        };
        let there = tokio::task::spawn_blocking(move || match path.symlink_metadata() {
            Err(error) => error.kind() != std::io::ErrorKind::NotFound,
            Ok(_) => true,
        });
        // A system that is busy says nothing about the document.
        tokio::time::timeout(Duration::from_secs(10), there).await.is_ok_and(|there| there.unwrap_or(true))
    }

    /// Who has what open in this folder. The system has to hear about every difference, because nobody can write into
    /// these files.
    pub(crate) fn note_taken(&self, folder: i64, found: &HashMap<String, String>) -> Result<()> {
        let mut changes = Vec::new();
        {
            let mut guard = self.core();
            let core = &mut *guard;
            for row in core.db.children_on_server(folder)?.into_iter().filter(|row| !row.folder) {
                let who = row.there.as_ref().and_then(|(_, called)| found.get(called));
                if core.taken.get(&row.id) == who {
                    continue;
                }
                match who {
                    Some(who) => core.taken.insert(row.id, who.clone()),
                    None => core.taken.remove(&row.id),
                };
                core.db.tell(row.id)?;
                if let Some(parent) = row.parent {
                    changes.push(Change::Name { parent: parent as u64, name: row.name });
                }
            }
        }
        changes.into_iter().for_each(|change| self.announce(change));
        Ok(())
    }
}

impl Core {
    /// The document that belongs to a sign: its path here, its path on the server, and whether something of it waits.
    fn document(&self, (folder, sign): &(i64, String)) -> Result<Option<(String, String, bool)>> {
        let files: Vec<Row> = self.db.children(*folder)?.into_iter().filter(|row| !row.folder).collect();
        let Some(at) = names::document(sign, files.iter().map(|row| row.name.as_str())) else { return Ok(None) };
        let row = &files[at];
        if row.there.is_none() {
            return Ok(None);
        }
        let waits = row.changed() || self.uploads.contains_key(&row.id);
        Ok(Some((self.db.path(row.id)?, self.db.server_path(row.id)?, waits)))
    }

    /// Who has this file open somewhere else, so that it can only be read here. Whoever has changed it here already, or
    /// has it open, goes on: then there are two versions in the end, and none is lost.
    pub(crate) fn taken_by(&self, row: &Row) -> Option<&String> {
        let who = self.taken.get(&row.id).filter(|_| !row.changed() && matches!(self.link, Link::Online))?;
        let writes = self.open.get(&row.id).is_some_and(|(_, writers)| *writers > 0);
        let mut signs = self.holds.keys().filter(|(folder, _)| Some(*folder) == row.parent);
        (!writes && !signs.any(|(_, sign)| names::document(sign, [row.name.as_str()]).is_some())).then_some(who)
    }

    /// Documents that are open here and somewhere else: the path here, and who it is.
    pub(crate) fn shared(&self) -> Vec<(String, String)> {
        let mut shared: Vec<_> = self.holds.values().filter_map(|hold| hold.other.clone()).collect();
        shared.sort();
        shared
    }

    /// Another connection knows nothing about the locks that this device has.
    pub(crate) fn keep_locks(&self, new: &Storage) {
        for (path, token) in self.holds.values().filter_map(|hold| hold.lock.as_ref()) {
            new.remember_lock(path, &self.storage.lock_of(path).unwrap_or_else(|| token.clone()));
        }
    }
}
