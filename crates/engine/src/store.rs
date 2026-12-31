//! The database of one device.
//!
//! Only one process may write it. Whoever opens the store holds a lock on `mountli.lock` until it is dropped.

use std::{
    fs::{self, File, TryLockError},
    path::Path,
    time::Duration,
};

use rusqlite::{Connection, OptionalExtension, params};

use crate::{Error, Result, Settings};

/// Each step brings the database from its position in this list to the next. A step is never changed after a release,
/// only new ones are added.
const STEPS: &[&str] = &["CREATE TABLE setting (name TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;"];

pub struct Store {
    db: Connection,
    // Keeps the lock. The operating system frees it even after a crash.
    _lock: Option<File>,
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        let folder = |source| Error::Folder { path: dir.to_owned(), source };
        fs::create_dir_all(dir).map_err(folder)?;
        let lock =
            File::options().create(true).truncate(false).write(true).open(dir.join("mountli.lock")).map_err(folder)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(Error::InUse),
            Err(TryLockError::Error(source)) => return Err(folder(source)),
        }
        let db = Connection::open(dir.join("mountli.db"))?;
        // FULL: a change that was confirmed is still there after a power cut.
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "FULL")?;
        db.busy_timeout(Duration::from_secs(5))?;
        Self::prepare(db, Some(lock), STEPS)
    }

    /// For examples and tests. Nothing is written to the disk.
    pub fn in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?, None, STEPS)
    }

    fn prepare(mut db: Connection, lock: Option<File>, steps: &[&str]) -> Result<Self> {
        db.pragma_update(None, "foreign_keys", true)?;
        let known = steps.len() as u32;
        let found: u32 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if found > known {
            return Err(Error::TooNew { found, known });
        }
        for (position, step) in steps.iter().enumerate().skip(found as usize) {
            // Both or nothing: a step that stops halfway leaves the old version untouched.
            let change = db.transaction()?;
            change.execute_batch(step)?;
            change.pragma_update(None, "user_version", position as u32 + 1)?;
            change.commit()?;
        }
        Ok(Self { db, _lock: lock })
    }

    pub fn settings(&self) -> Result<Settings> {
        let text: Option<String> =
            self.db.query_row("SELECT value FROM setting WHERE name = 'settings'", [], |row| row.get(0)).optional()?;
        // Settings are a convenience. A damaged entry must not keep anybody away from their files.
        Ok(text
            .and_then(|text| {
                serde_json::from_str(&text)
                    .inspect_err(|e| tracing::warn!("the settings are not readable, using the defaults: {e}"))
                    .ok()
            })
            .unwrap_or_default())
    }

    pub fn set_settings(&self, settings: &Settings) -> Result<()> {
        let text = serde_json::json!(settings).to_string();
        self.db.execute(
            "INSERT INTO setting (name, value) VALUES ('settings', ?1)
             ON CONFLICT (name) DO UPDATE SET value = excluded.value",
            params![text],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Theme;

    #[test]
    fn settings_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.settings().unwrap(), Settings::default());
        store.set_settings(&Settings { theme: Theme::Dark }).unwrap();
        drop(store);
        assert_eq!(Store::open(dir.path()).unwrap().settings().unwrap().theme, Theme::Dark);
    }

    #[test]
    fn only_one_process_owns_the_data() {
        let dir = tempfile::tempdir().unwrap();
        let first = Store::open(dir.path()).unwrap();
        assert!(matches!(Store::open(dir.path()), Err(Error::InUse)));
        drop(first);
        assert!(Store::open(dir.path()).is_ok());
    }

    #[test]
    fn data_from_a_newer_version_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        drop(Store::open(dir.path()).unwrap());
        let db = Connection::open(dir.path().join("mountli.db")).unwrap();
        db.pragma_update(None, "user_version", 99).unwrap();
        drop(db);
        assert!(matches!(Store::open(dir.path()), Err(Error::TooNew { found: 99, .. })));
    }

    #[test]
    fn a_failing_step_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        let open = |steps| Store::prepare(Connection::open(&path).unwrap(), None, steps);
        drop(open(&["CREATE TABLE a (x);"]).unwrap());
        assert!(open(&["CREATE TABLE a (x);", "CREATE TABLE b (x); CREATE TABLE a (x);"]).is_err());
        let db = Connection::open(&path).unwrap();
        let tables: u32 = db.query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get(0)).unwrap();
        let version: u32 = db.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
        assert_eq!((tables, version), (1, 1));
    }

    #[test]
    fn damaged_settings_fall_back_to_the_defaults() {
        let store = Store::in_memory().unwrap();
        store.db.execute("INSERT INTO setting VALUES ('settings', '{broken')", []).unwrap();
        assert_eq!(store.settings().unwrap(), Settings::default());
    }
}
