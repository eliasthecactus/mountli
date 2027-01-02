//! The database of one device.
//!
//! Only one process may write it. Whoever opens the store holds a lock on `mountli.lock` until it is dropped.

use std::{
    collections::HashSet,
    fs::{self, File, TryLockError},
    path::Path,
    time::Duration,
};

use mountli_storage::Target;
use rusqlite::{Connection, OptionalExtension, params};

use crate::{Error, Result, Settings};

/// Each step brings the database from its position in this list to the next. A step is never changed after a release,
/// only new ones are added.
const STEPS: &[&str] = &[
    "CREATE TABLE setting (name TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;",
    "CREATE TABLE location (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        -- Which storage and how to reach it, as JSON. Logins are in the vault and never here.
        target TEXT NOT NULL,
        read_only INTEGER NOT NULL,
        paused INTEGER NOT NULL DEFAULT 0,
        space INTEGER NOT NULL
    ) STRICT;",
    "ALTER TABLE location ADD COLUMN never TEXT NOT NULL DEFAULT '[]';
     ALTER TABLE location ADD COLUMN everything INTEGER NOT NULL DEFAULT 0;",
    "ALTER TABLE location ADD COLUMN save_money INTEGER NOT NULL DEFAULT 0;
     ALTER TABLE location ADD COLUMN photos TEXT NOT NULL DEFAULT '';
     -- What a location has got already. It never gets the same photo twice, also if somebody deletes it there.
     CREATE TABLE photo (
        location TEXT NOT NULL REFERENCES location (id) ON DELETE CASCADE,
        photo TEXT NOT NULL,
        -- For a photo with a name that nobody wants there: the rules from that time. With others, it may be wanted.
        unwanted TEXT,
        PRIMARY KEY (location, photo)
     ) STRICT, WITHOUT ROWID;",
];

/// A location as it is stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub id: String,
    pub name: String,
    pub target: Target,
    pub read_only: bool,
    pub paused: bool,
    pub limit: u64,
    /// Names that are never uploaded.
    pub never: Vec<String>,
    /// All files are always on this device as well.
    pub everything: bool,
    /// No content goes over a network that costs money, unless somebody asks for it.
    pub save_money: bool,
    /// The folder that gets the photos of this phone, such as `/Photos`, or nothing.
    pub photos: String,
}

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

    /// In the order in which they were added.
    pub fn locations(&self) -> Result<Vec<Saved>> {
        let mut query = self.db.prepare(
            "SELECT id, name, target, read_only, paused, space, never, everything, save_money, photos
             FROM location ORDER BY rowid",
        )?;
        let rows = query.query_map([], |row| {
            let (target, never): (String, String) = (row.get(2)?, row.get(6)?);
            let wrong =
                |error| rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, Box::new(error));
            Ok(Saved {
                id: row.get(0)?,
                name: row.get(1)?,
                target: serde_json::from_str(&target).map_err(wrong)?,
                read_only: row.get(3)?,
                paused: row.get(4)?,
                limit: row.get(5)?,
                never: serde_json::from_str(&never).map_err(wrong)?,
                everything: row.get(7)?,
                save_money: row.get(8)?,
                photos: row.get(9)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn location(&self, id: &str) -> Result<Saved> {
        self.locations()?.into_iter().find(|saved| saved.id == id).ok_or(Error::Unknown)
    }

    /// Adds a location, or changes the one with this number.
    pub fn set_location(&self, saved: &Saved) -> Result<()> {
        let (target, never) = (serde_json::json!(saved.target).to_string(), serde_json::json!(saved.never).to_string());
        self.db.execute(
            "INSERT INTO location (id, name, target, read_only, paused, space, never, everything,
                 save_money, photos)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT (id) DO UPDATE SET name = ?2, target = ?3, read_only = ?4, paused = ?5, space = ?6,
                 never = ?7, everything = ?8, save_money = ?9, photos = ?10",
            params![
                saved.id,
                saved.name,
                target,
                saved.read_only,
                saved.paused,
                saved.limit,
                never,
                saved.everything,
                saved.save_money,
                saved.photos
            ],
        )?;
        Ok(())
    }

    pub fn remove_location(&self, id: &str) -> Result<()> {
        self.db.execute("DELETE FROM location WHERE id = ?1", [id])?;
        Ok(())
    }

    /// The photos that this location has got already, and those with a name that nobody wants there.
    pub fn photos(&self, id: &str) -> Result<HashSet<String>> {
        let mut query = self.db.prepare(
            "SELECT photo FROM photo JOIN location ON location.id = photo.location
             WHERE location.id = ?1 AND (unwanted IS NULL OR unwanted = location.photos || location.never)",
        )?;
        let photos = query.query_map([id], |row| row.get(0))?;
        Ok(photos.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_photo(&self, id: &str, photo: &str, wanted: bool) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO photo (location, photo, unwanted)
             SELECT id, ?2, CASE WHEN ?3 THEN NULL ELSE photos || never END FROM location WHERE id = ?1",
            params![id, photo, wanted],
        )?;
        Ok(())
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
        store.set_settings(&Settings { theme: Theme::Dark, ..Settings::default() }).unwrap();
        drop(store);
        assert_eq!(Store::open(dir.path()).unwrap().settings().unwrap().theme, Theme::Dark);
    }

    #[test]
    fn a_location_remembers_its_photos() {
        let store = Store::in_memory().unwrap();
        let place = |id: &str| Saved {
            id: id.to_owned(),
            name: id.to_owned(),
            target: Target { provider: mountli_storage::Provider::WebDav, options: [].into() },
            read_only: false,
            paused: false,
            limit: 0,
            never: Vec::new(),
            everything: false,
            save_money: true,
            photos: "/Photos".to_owned(),
        };
        for id in ["a", "b"] {
            store.set_location(&place(id)).unwrap();
        }
        assert_eq!(store.locations().unwrap(), [place("a"), place("b")]);
        for _ in 0..2 {
            store.add_photo("a", "1", true).unwrap();
        }
        store.add_photo("b", "2", false).unwrap();
        assert_eq!(store.photos("b").unwrap(), ["2".to_owned()].into());
        // With other rules, somebody may want it.
        store.set_location(&Saved { never: vec!["*.mov".to_owned()], ..place("b") }).unwrap();
        // They stay known when the location changes, and not when it is removed.
        store.set_location(&Saved { photos: String::new(), ..place("a") }).unwrap();
        assert_eq!(store.photos("a").unwrap(), ["1".to_owned()].into());
        assert!(store.photos("b").unwrap().is_empty());
        store.remove_location("a").unwrap();
        store.set_location(&place("a")).unwrap();
        assert!(store.photos("a").unwrap().is_empty());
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
