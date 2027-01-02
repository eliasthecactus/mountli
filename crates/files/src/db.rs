//! What Mountli knows about every file and folder.
//!
//! Each has two places: the one here, and the one on the server. Whatever differs is still to be done, so there is no
//! list of tasks that could get out of step with reality. After a crash, looking at the differences is enough.

use std::{
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use mountli_storage::{Entry, Error, Mark, Result};
use rusqlite::{Connection, OptionalExtension, Params, Row as Found, named_params, params};

use crate::content::here;

pub const ROOT: i64 = 1;

/// Each step brings the database to the next version. A step is never changed after a release.
const STEPS: &[&str] = &[
    "
    CREATE TABLE item (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        -- The place here. Without a parent it was deleted here.
        parent INTEGER,
        name TEXT NOT NULL,
        -- The place on the server: in which folder, and how it is called there. Empty if the server does not have it.
        above INTEGER,
        called TEXT,
        -- The hidden name that it is getting on the server. Until the answer is here, it may have either of the two.
        leaves TEXT,
        folder INTEGER NOT NULL,
        size INTEGER NOT NULL DEFAULT 0,
        -- Milliseconds since 1970.
        modified INTEGER NOT NULL DEFAULT 0,
        -- The version on the server that the content here comes from.
        mark TEXT,
        -- Goes up with every change here. The server has everything if both are the same.
        version INTEGER NOT NULL DEFAULT 0,
        sent INTEGER NOT NULL DEFAULT 0,
        -- The last version that is completely on this disk, also after a power cut.
        safe INTEGER NOT NULL DEFAULT 0,
        -- The file with the content, and which blocks of it are here. Empty means all of them.
        store INTEGER NOT NULL DEFAULT 0,
        blocks BLOB,
        here INTEGER NOT NULL DEFAULT 0,
        kept INTEGER NOT NULL DEFAULT 0,
        used INTEGER NOT NULL DEFAULT 0,
        -- For folders: whether everything in it is known.
        listed INTEGER NOT NULL DEFAULT 0,
        -- Why the last attempt failed.
        problem TEXT,
        -- Goes up whenever the content is another one, no matter who changed it.
        edition INTEGER NOT NULL DEFAULT 1
    ) STRICT;
    CREATE UNIQUE INDEX item_here ON item (parent, name) WHERE parent IS NOT NULL;
    CREATE UNIQUE INDEX item_there ON item (above, called) WHERE above IS NOT NULL;
    CREATE INDEX item_waiting ON item (id) WHERE version != sent;
    CREATE INDEX item_space ON item (used) WHERE here > 0;
    INSERT INTO item (id, name, folder) VALUES (1, '', 1);
    -- Two versions of the same file, until somebody has decided.
    CREATE TABLE conflict (mine INTEGER PRIMARY KEY, other INTEGER NOT NULL, time INTEGER NOT NULL) STRICT;
    CREATE TABLE number (name TEXT PRIMARY KEY, value INTEGER NOT NULL) STRICT;
    INSERT INTO number VALUES ('store', 0), ('forgotten', 0);
    -- What happened, in order, for systems that keep a list of their own. Only the last news about each item.
    CREATE TABLE news (number INTEGER PRIMARY KEY AUTOINCREMENT, item INTEGER NOT NULL UNIQUE, gone INTEGER NOT NULL)
        STRICT;
    CREATE TRIGGER item_new AFTER INSERT ON item BEGIN
        INSERT OR REPLACE INTO news (item, gone) VALUES (new.id, new.parent IS NULL);
    END;
    CREATE TRIGGER item_changed AFTER UPDATE OF parent, name, above, size, modified, version, sent, kept, edition
        ON item WHEN new.id != 1 AND (new.parent, new.name, new.above, new.size, new.modified, new.version, new.sent,
            new.kept, new.edition) IS NOT (old.parent, old.name, old.above, old.size, old.modified, old.version,
            old.sent, old.kept, old.edition) BEGIN
        INSERT OR REPLACE INTO news (item, gone) VALUES (new.id, new.parent IS NULL);
    END;
    CREATE TRIGGER item_gone AFTER DELETE ON item BEGIN
        INSERT OR REPLACE INTO news (item, gone) VALUES (old.id, 1);
    END;
",
    "
    CREATE INDEX item_elsewhere ON item (id) WHERE parent IS NOT above OR (parent IS NOT NULL AND called IS NOT name);
",
    "
    -- The last edition that did not come from the copy that the system keeps itself. All later ones did.
    ALTER TABLE item ADD COLUMN outside INTEGER NOT NULL DEFAULT 0;
    UPDATE item SET outside = edition;
",
];

/// New, moved or deleted here, and the server does not know it yet. In the words of the index, so that it is used.
const ELSEWHERE: &str = "(parent IS NOT above OR (parent IS NOT NULL AND called IS NOT name))";

const COLUMNS: &str = "id, parent, name, above, called, folder, size, modified, mark, version, sent, store, blocks, \
                       here, kept, listed, problem, safe, edition, leaves, outside";

#[derive(Clone, Debug)]
pub struct Row {
    pub id: i64,
    pub parent: Option<i64>,
    pub name: String,
    /// Folder and name on the server.
    pub there: Option<(i64, String)>,
    pub leaves: Option<String>,
    pub folder: bool,
    pub size: u64,
    pub modified: u64,
    pub mark: Option<Mark>,
    pub version: i64,
    pub sent: i64,
    pub store: i64,
    pub blocks: Option<Vec<u8>>,
    pub here: u64,
    pub kept: bool,
    pub listed: bool,
    pub problem: Option<String>,
    pub safe: i64,
    pub edition: i64,
    pub outside: i64,
}

impl Row {
    fn read(row: &Found<'_>) -> rusqlite::Result<Self> {
        let (above, called): (Option<i64>, Option<String>) = (row.get(3)?, row.get(4)?);
        Ok(Self {
            id: row.get(0)?,
            parent: row.get(1)?,
            name: row.get(2)?,
            there: above.zip(called),
            folder: row.get(5)?,
            size: row.get(6)?,
            modified: row.get(7)?,
            mark: row.get::<_, Option<String>>(8)?.map(Mark::from),
            version: row.get(9)?,
            sent: row.get(10)?,
            store: row.get(11)?,
            blocks: row.get(12)?,
            here: row.get(13)?,
            kept: row.get(14)?,
            listed: row.get(15)?,
            problem: row.get(16)?,
            safe: row.get(17)?,
            edition: row.get(18)?,
            outside: row.get(20)?,
            leaves: row.get(19)?,
        })
    }

    /// The server does not have what is here.
    pub fn changed(&self) -> bool {
        self.version != self.sent
    }

    pub fn on_server(&self) -> bool {
        self.id == ROOT || self.there.is_some()
    }
}

pub fn millis(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

pub fn moment(millis: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(millis)
}

pub struct Db(Connection);

/// Everything below a folder, by the places here or by the places on the server.
const BELOW: &str = "WITH RECURSIVE below (id) AS (VALUES (?1) UNION SELECT item.id FROM item JOIN below ON item.";

impl Db {
    pub fn open(dir: &Path) -> Result<Self> {
        let db = Connection::open(dir.join("files.db")).map_err(here)?;
        // FULL: a change that was confirmed is still there after a power cut.
        db.pragma_update(None, "journal_mode", "WAL").map_err(here)?;
        db.pragma_update(None, "synchronous", "FULL").map_err(here)?;
        let db = Self(db);
        let found: u32 = db.0.pragma_query_value(None, "user_version", |row| row.get(0)).map_err(here)?;
        if found as usize > STEPS.len() {
            return Err(Error::Here("the data of this location comes from a newer Mountli".to_owned()));
        }
        for (position, step) in STEPS.iter().enumerate().skip(found as usize) {
            db.change(|db| {
                db.0.execute_batch(step).map_err(here)?;
                db.0.pragma_update(None, "user_version", position as u32 + 1).map_err(here)
            })?;
        }
        Ok(db)
    }

    /// Everything or nothing.
    pub fn change<T>(&self, work: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        self.0.execute_batch("BEGIN IMMEDIATE").map_err(here)?;
        let result = work(self);
        let end = self.0.execute_batch(if result.is_ok() { "COMMIT" } else { "ROLLBACK" }).map_err(here);
        if end.is_err() && !self.0.is_autocommit() {
            let _ = self.0.execute_batch("ROLLBACK");
        }
        let result = result?;
        end.map(|()| result)
    }

    fn run(&self, text: &str, values: impl Params) -> Result<usize> {
        self.0.prepare_cached(text).and_then(|mut query| query.execute(values)).map_err(here)
    }

    fn one<T: rusqlite::types::FromSql>(&self, text: &str, values: impl Params) -> Result<Option<T>> {
        let found =
            self.0.prepare_cached(text).and_then(|mut query| query.query_row(values, |row| row.get(0)).optional());
        found.map_err(here)
    }

    fn rows(&self, condition: &str, values: impl Params) -> Result<Vec<Row>> {
        let read = || {
            let mut query = self.0.prepare_cached(&format!("SELECT {COLUMNS} FROM item {condition}"))?;
            query.query_map(values, Row::read)?.collect::<rusqlite::Result<Vec<_>>>()
        };
        read().map_err(here)
    }

    pub fn get(&self, id: i64) -> Result<Row> {
        self.rows("WHERE id = ?1", [id])?.pop().ok_or(Error::Absent)
    }

    pub fn child(&self, parent: i64, name: &str) -> Result<Option<Row>> {
        Ok(self.rows("WHERE parent = ?1 AND name = ?2", params![parent, name])?.pop())
    }

    pub fn children(&self, parent: i64) -> Result<Vec<Row>> {
        self.rows("WHERE parent = ?1 ORDER BY name", [parent])
    }

    /// Who has this place on the server.
    pub fn at_server(&self, above: i64, called: &str) -> Result<Option<Row>> {
        Ok(self.rows("WHERE above = ?1 AND called = ?2", params![above, called])?.pop())
    }

    pub fn children_on_server(&self, above: i64) -> Result<Vec<Row>> {
        self.rows("WHERE above = ?1", [above])
    }

    /// The path here, for people.
    pub fn path(&self, id: i64) -> Result<String> {
        self.walk(id, |row| row.parent.map(|parent| (parent, row.name)))
    }

    pub fn server_path(&self, id: i64) -> Result<String> {
        self.walk(id, |row| row.there)
    }

    fn walk(&self, id: i64, up: impl Fn(Row) -> Option<(i64, String)>) -> Result<String> {
        let mut names = Vec::new();
        let mut at = id;
        while at != ROOT {
            let (parent, name) = up(self.get(at)?).ok_or(Error::Absent)?;
            names.push(name);
            at = parent;
        }
        names.reverse();
        Ok(format!("/{}", names.join("/")))
    }

    /// Whether `id` is `folder` or in it, here.
    pub fn inside(&self, id: i64, folder: i64) -> Result<bool> {
        let mut at = Some(id);
        while let Some(id) = at {
            if id == folder {
                return Ok(true);
            }
            at = self.get(id)?.parent;
        }
        Ok(false)
    }

    /// Whether it still exists here, with every folder above it. What is in a folder that was deleted here keeps its
    /// place in there until the server has deleted the folder as well.
    pub fn alive(&self, id: i64) -> Result<bool> {
        self.inside(id, ROOT)
    }

    /// The same as `inside`, on the server.
    pub fn inside_on_server(&self, id: i64, folder: i64) -> Result<bool> {
        let mut at = Some(id);
        while let Some(id) = at {
            if id == folder {
                return Ok(true);
            }
            at = self.get(id)?.there.map(|(above, _)| above);
        }
        Ok(false)
    }

    /// Everything in a folder and below, here.
    pub fn below(&self, id: i64) -> Result<Vec<Row>> {
        self.rows(&format!("WHERE id != ?1 AND id IN ({BELOW}parent = below.id) SELECT id FROM below)"), [id])
    }

    pub fn below_on_server(&self, id: i64) -> Result<Vec<Row>> {
        self.rows(&format!("WHERE id != ?1 AND id IN ({BELOW}above = below.id) SELECT id FROM below)"), [id])
    }

    pub fn insert_known(&self, folder: i64, entry: &Entry) -> Result<i64> {
        self.run(
            "INSERT INTO item (parent, name, above, called, folder, size, modified, mark)
             VALUES (?1, ?2, ?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                folder,
                entry.name,
                entry.folder,
                entry.size,
                entry.modified.map_or(0, millis),
                entry.mark.as_ref().map(Mark::as_str)
            ],
        )?;
        Ok(self.0.last_insert_rowid())
    }

    pub fn insert_new(&self, parent: i64, name: &str, folder: bool, store: i64) -> Result<i64> {
        self.run(
            "INSERT INTO item (parent, name, folder, modified, version, store, blocks, listed)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, x'', ?3)",
            params![parent, name, folder, millis(SystemTime::now()), !folder, store],
        )?;
        Ok(self.0.last_insert_rowid())
    }

    pub fn delete(&self, id: i64) -> Result<()> {
        self.run("DELETE FROM item WHERE id = ?1", [id])?;
        self.run("DELETE FROM conflict WHERE mine = ?1 OR other = ?1", [id])?;
        Ok(())
    }

    pub fn set_place(&self, id: i64, place: Option<(i64, &str)>) -> Result<()> {
        match place {
            Some((parent, name)) => {
                self.run("UPDATE item SET parent = ?2, name = ?3 WHERE id = ?1", params![id, parent, name])?
            }
            None => self.run("UPDATE item SET parent = NULL WHERE id = ?1", [id])?,
        };
        Ok(())
    }

    pub fn set_there(&self, id: i64, place: Option<(i64, &str)>) -> Result<()> {
        let (above, called) = place.unzip();
        self.run("UPDATE item SET above = ?2, called = ?3 WHERE id = ?1", params![id, above, called])?;
        // Only what is in a deleted folder on the server as well goes together with it. Everything else is deleted on
        // its own.
        match self.get(id) {
            Ok(row) if row.parent.is_some() && row.parent != above && !self.alive(id)? => self.set_place(id, None),
            Ok(_) | Err(Error::Absent) => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub fn set_leaves(&self, id: i64, name: Option<&str>) -> Result<()> {
        self.run("UPDATE item SET leaves = ?2 WHERE id = ?1", params![id, name])?;
        Ok(())
    }

    /// Everything that may already have a hidden name on the server.
    pub fn leaving(&self) -> Result<Vec<Row>> {
        self.rows("WHERE leaves IS NOT NULL AND above IS NOT NULL", [])
    }

    pub fn set_mark(&self, id: i64, mark: Option<&Mark>) -> Result<()> {
        self.run("UPDATE item SET mark = ?2 WHERE id = ?1", params![id, mark.map(Mark::as_str)])?;
        Ok(())
    }

    /// The server has this version now.
    pub fn set_sent(&self, id: i64, version: i64, mark: Option<&Mark>) -> Result<()> {
        self.run(
            "UPDATE item SET sent = ?2, mark = ?3, problem = NULL WHERE id = ?1",
            params![id, version, mark.map(Mark::as_str)],
        )?;
        Ok(())
    }

    /// Takes what the server has. The old content here is worth nothing any more. If the new one is still `ours`, a
    /// program that goes on with the old one has not missed anything.
    pub fn adopt(&self, id: i64, entry: &Entry, ours: bool) -> Result<()> {
        self.run(
            "UPDATE item SET size = :size, modified = :modified, mark = :mark, sent = version, edition = edition + 1,
                outside = iif(:ours, outside, edition + 1), store = 0, blocks = NULL, here = 0, problem = NULL
             WHERE id = :id",
            named_params! {
                ":id": id,
                ":ours": ours,
                ":size": entry.size,
                ":modified": entry.modified.map_or(0, millis),
                ":mark": entry.mark.as_ref().map(Mark::as_str),
            },
        )?;
        Ok(())
    }

    /// A program is about to change the content. `outside` says that the copy of the system does not have it.
    pub fn set_changed(&self, id: i64, store: i64, outside: bool) -> Result<()> {
        self.run(
            "UPDATE item SET version = version + 1, edition = edition + 1, store = ?2, blocks = x'', problem = NULL,
                outside = iif(?3, edition + 1, outside) WHERE id = ?1",
            params![id, store, outside],
        )?;
        Ok(())
    }

    pub fn set_safe(&self, id: i64, version: i64) -> Result<()> {
        self.run("UPDATE item SET safe = ?2 WHERE id = ?1", params![id, version])?;
        Ok(())
    }

    pub fn set_about(&self, id: i64, size: u64, modified: u64) -> Result<()> {
        self.run(
            "UPDATE item SET size = ?2, modified = ?3, here = iif(blocks = x'', ?2, here) WHERE id = ?1",
            params![id, size, modified],
        )?;
        Ok(())
    }

    pub fn set_store(&self, id: i64, store: i64) -> Result<()> {
        self.run("UPDATE item SET store = ?2, blocks = NULL, here = 0 WHERE id = ?1", params![id, store])?;
        Ok(())
    }

    /// Only if the content is still the one that the blocks belong to.
    pub fn set_blocks(&self, store: i64, blocks: &[u8], here: u64) -> Result<()> {
        self.run(
            "UPDATE item SET blocks = ?2, here = ?3 WHERE store = ?1 AND version = sent",
            params![store, blocks, here],
        )?;
        Ok(())
    }

    pub fn set_kept(&self, id: i64, kept: bool) -> Result<()> {
        self.run("UPDATE item SET kept = ?2 WHERE id = ?1", params![id, kept])?;
        Ok(())
    }

    pub fn set_listed(&self, id: i64) -> Result<()> {
        self.run("UPDATE item SET listed = 1 WHERE id = ?1 AND NOT listed", [id])?;
        Ok(())
    }

    pub fn set_problem(&self, id: i64, problem: Option<&str>) -> Result<()> {
        self.run("UPDATE item SET problem = ?2 WHERE id = ?1 AND problem IS NOT ?2", params![id, problem])?;
        Ok(())
    }

    pub fn use_now(&self, id: i64) -> Result<()> {
        // Once a minute is exact enough, and keeps the disk quiet.
        let now = millis(SystemTime::now());
        self.run("UPDATE item SET used = ?2 WHERE id = ?1 AND used < ?2 - 60000", params![id, now])?;
        Ok(())
    }

    pub fn next_store(&self) -> Result<i64> {
        self.run("UPDATE number SET value = value + 1 WHERE name = 'store'", [])?;
        Ok(self.one("SELECT value FROM number WHERE name = 'store'", [])?.unwrap_or(1))
    }

    pub fn stores(&self) -> Result<Vec<i64>> {
        let read = || {
            let mut query = self.0.prepare("SELECT store FROM item WHERE store != 0")?;
            query.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<_>>()
        };
        read().map_err(here)
    }

    /// A new file whose content is already complete.
    pub fn insert_whole(&self, parent: i64, name: &str, store: i64, size: u64, modified: u64) -> Result<i64> {
        self.run(
            "INSERT INTO item (parent, name, folder, size, modified, version, safe, store, blocks, here)
             VALUES (?1, ?2, 0, ?4, ?5, 1, 1, ?3, x'', ?4)",
            params![parent, name, store, size, modified],
        )?;
        Ok(self.0.last_insert_rowid())
    }

    /// Something about it is different that is not written down here.
    pub fn tell(&self, id: i64) -> Result<()> {
        self.run("INSERT OR REPLACE INTO news (item, gone) VALUES (?1, 0)", [id]).map(drop)
    }

    /// The number of the last news.
    pub fn latest(&self) -> Result<u64> {
        Ok(self.one("SELECT coalesce(max(number), 0) FROM news", [])?.unwrap_or(0))
    }

    /// Number, item and whether it is gone. `None` if that was too long ago to know everything.
    pub fn news(&self, since: u64, count: usize) -> Result<Option<Vec<(u64, i64, bool)>>> {
        let forgotten: u64 = self.one("SELECT value FROM number WHERE name = 'forgotten'", [])?.unwrap_or(0);
        if since < forgotten || since > self.latest()? {
            return Ok(None);
        }
        let read = || {
            let text = "SELECT number, item, gone FROM news WHERE number > ?1 ORDER BY number LIMIT ?2";
            let mut query = self.0.prepare_cached(text)?;
            let rows = query.query_map(params![since, count], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        };
        read().map(Some).map_err(here)
    }

    /// Nobody needs to know for ever what was deleted once.
    pub fn forget_news(&self, keep: u64) -> Result<()> {
        let last = self.latest()?.saturating_sub(keep);
        if self.run("DELETE FROM news WHERE gone AND number <= ?1", [last])? > 0 {
            self.run("UPDATE number SET value = ?1 WHERE name = 'forgotten'", [last])?;
        }
        Ok(())
    }

    /// Folders that somebody has looked into, the ones of today first.
    pub fn visited(&self, count: usize) -> Result<Vec<i64>> {
        let read = || {
            let text = "SELECT id FROM item WHERE folder AND listed AND (above IS NOT NULL OR id = 1)
                AND (parent IS NOT NULL OR id = 1) ORDER BY used DESC LIMIT ?1";
            let mut query = self.0.prepare_cached(text)?;
            query.query_map([count], |row| row.get(0))?.collect::<rusqlite::Result<Vec<_>>>()
        };
        read().map_err(here)
    }

    /// Left over from uploads that were given up because the file was deleted here.
    pub fn delete_ghosts(&self) -> Result<()> {
        self.run("DELETE FROM item WHERE parent IS NULL AND above IS NULL AND id != 1", [])?;
        Ok(())
    }

    /// Folders that the server does not have yet, but the folder above them.
    pub fn new_folders(&self) -> Result<Vec<Row>> {
        let new = "folder AND above IS NULL AND parent IN (SELECT id FROM item WHERE above IS NOT NULL OR id = 1)";
        self.rows(&format!("WHERE {ELSEWHERE} AND {new}"), [])
    }

    /// Everything that has another place here than on the server.
    pub fn moved(&self) -> Result<Vec<Row>> {
        let moved = "above IS NOT NULL AND parent IN (SELECT id FROM item WHERE above IS NOT NULL OR id = 1)";
        self.rows(&format!("WHERE {ELSEWHERE} AND {moved}"), [])
    }

    pub fn deleted(&self) -> Result<Vec<Row>> {
        self.rows(&format!("WHERE {ELSEWHERE} AND parent IS NULL AND above IS NOT NULL"), [])
    }

    /// Everything that is new, moved or deleted here.
    pub fn elsewhere(&self) -> Result<Vec<Row>> {
        self.rows(&format!("WHERE {ELSEWHERE}"), [])
    }

    /// Files with content that the server does not have.
    pub fn waiting(&self) -> Result<Vec<Row>> {
        self.rows("WHERE version != sent AND NOT folder AND parent IS NOT NULL", [])
    }

    pub fn troubled(&self) -> Result<Vec<Row>> {
        self.rows("WHERE problem IS NOT NULL", [])
    }

    pub fn kept(&self) -> Result<Vec<Row>> {
        self.rows(&format!("WHERE kept AND (parent IS NOT NULL OR id = {ROOT})"), [])
    }

    pub fn is_kept(&self, id: i64) -> Result<bool> {
        let mut at = Some(id);
        while let Some(id) = at {
            let row = self.get(id)?;
            if row.kept {
                return Ok(true);
            }
            at = row.parent;
        }
        Ok(false)
    }

    pub fn space(&self) -> Result<u64> {
        Ok(self.one("SELECT coalesce(sum(here), 0) FROM item", [])?.unwrap_or(0))
    }

    /// What programs have used last, and when.
    pub fn opened(&self, count: usize) -> Result<Vec<(Row, u64)>> {
        let rows =
            self.rows("WHERE used > 0 AND NOT folder AND parent IS NOT NULL ORDER BY used DESC LIMIT ?1", [count])?;
        rows.into_iter()
            .map(|row| {
                let used = self.one("SELECT used FROM item WHERE id = ?1", [row.id])?.unwrap_or(0);
                Ok((row, used))
            })
            .collect()
    }

    /// Everything with this text in its name, the newest first. SQLite itself only knows that "a" and "A" are the same
    /// letter, but not "ü" and "Ü".
    pub fn named(&self, text: &str, count: usize) -> Result<Vec<Row>> {
        let text = text.to_lowercase();
        let fits = |row: &Found<'_>| {
            let name: String = row.get("name")?;
            if name.to_lowercase().contains(&text) { Row::read(row).map(Some) } else { Ok(None) }
        };
        let all = format!("SELECT {COLUMNS} FROM item WHERE parent IS NOT NULL ORDER BY modified DESC");
        let read = || {
            let mut query = self.0.prepare_cached(&all)?;
            let found = query.query_map([], fits)?.filter_map(rusqlite::Result::transpose);
            found.take(count).collect::<rusqlite::Result<Vec<_>>>()
        };
        read().map_err(here)
    }

    /// Content that could be fetched again, the longest unused first.
    pub fn spare(&self) -> Result<Vec<Row>> {
        self.rows("WHERE here > 0 AND version = sent AND above IS NOT NULL AND parent IS NOT NULL ORDER BY used", [])
    }

    pub fn add_conflict(&self, mine: i64, other: i64) -> Result<()> {
        let now = millis(SystemTime::now());
        self.run("INSERT OR REPLACE INTO conflict VALUES (?1, ?2, ?3)", params![mine, other, now])?;
        Ok(())
    }

    pub fn end_conflict(&self, mine: i64) -> Result<()> {
        self.run("DELETE FROM conflict WHERE mine = ?1", [mine])?;
        Ok(())
    }

    pub fn conflicts(&self) -> Result<Vec<(i64, i64, u64)>> {
        let read = || {
            let mut query = self.0.prepare_cached("SELECT mine, other, time FROM conflict ORDER BY time")?;
            query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?.collect::<rusqlite::Result<_>>()
        };
        read().map_err(here)
    }

    /// Day and month as the clock of this device shows them.
    pub fn today(&self) -> Result<(u32, u32)> {
        let text: String = self.one("SELECT strftime('%d%m', 'now', 'localtime')", [])?.unwrap_or_default();
        let part = |range: std::ops::Range<usize>| text.get(range).and_then(|part| part.parse().ok()).unwrap_or(1);
        Ok((part(0..2), part(2..4)))
    }
}
