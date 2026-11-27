//! The stock tables (`git-history.md` §7.4), beside `dict_commits` in
//! `dict_edits.db`: which dictionary files came from a pack, the updates
//! offered and what the user decided, and the file kept for Roll back.

use rusqlite::{params, Connection, OptionalExtension};

use super::{now_ms, Overlay};

pub(super) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS stock_files (
    dict_id   TEXT PRIMARY KEY,
    version   TEXT NOT NULL,
    hash      TEXT NOT NULL,
    state     TEXT NOT NULL CHECK (state IN ('current', 'pending', 'rejected', 'own'))
);
CREATE TABLE IF NOT EXISTS stock_updates (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    dict_id   TEXT NOT NULL,
    from_ver  TEXT,
    to_ver    TEXT NOT NULL,
    decision  TEXT NOT NULL CHECK (decision IN ('offered', 'accepted', 'rejected', 'rolled_back')),
    added     INTEGER NOT NULL DEFAULT 0,
    changed   INTEGER NOT NULL DEFAULT 0,
    removed   INTEGER NOT NULL DEFAULT 0,
    hand_edited INTEGER NOT NULL DEFAULT 0,
    at        INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS stock_snapshots (
    dict_id   TEXT NOT NULL,
    version   TEXT NOT NULL,
    content   BLOB NOT NULL,
    at        INTEGER NOT NULL,
    PRIMARY KEY (dict_id, version)
);";

/// A dictionary file that came from a pack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StockFile {
    /// `lapwing/lapwing-base.json`: its path under `dicts/`.
    pub dict_id: String,
    /// The stock version on disk.
    pub version: String,
    /// What was written, to spot a hand edit.
    pub hash: String,
    /// `current`; `pending` (a newer version is offered); `rejected`; or
    /// `own`: a file of that name was there first, and is never touched.
    pub state: String,
}

/// An update offered, and what became of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StockUpdate {
    pub id: i64,
    pub dict_id: String,
    pub from_ver: Option<String>,
    pub to_ver: String,
    /// `offered`, `accepted`, `rejected` or `rolled_back`.
    pub decision: String,
    pub added: i64,
    pub changed: i64,
    pub removed: i64,
    /// The file on disk was edited outside the app when it was offered.
    pub hand_edited: bool,
    pub at: i64,
}

impl Overlay {
    fn reading<T: Default>(&self, read: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> T {
        let Some(db) = &self.db else { return T::default() };
        // No table (a read-only open of an older file): nothing yet.
        read(&db.lock().unwrap()).unwrap_or_default()
    }

    fn writing<T>(&self, write: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T, String> {
        let refused = || if self.error.is_empty() { "The edit history is read-only here.".to_owned() } else { self.error.clone() };
        let db = self.db.as_ref().filter(|_| !self.read_only).ok_or_else(refused)?;
        write(&db.lock().unwrap()).map_err(|e| e.to_string())
    }

    pub fn can_write(&self) -> bool {
        self.db.is_some() && !self.read_only
    }

    /// Every stock file, by `dict_id`.
    pub fn stock_files(&self) -> Vec<StockFile> {
        self.reading(|db| {
            let mut q = db.prepare("SELECT dict_id, version, hash, state FROM stock_files ORDER BY dict_id")?;
            let rows = q.query_map([], |r| Ok(StockFile { dict_id: r.get(0)?, version: r.get(1)?, hash: r.get(2)?, state: r.get(3)? }))?;
            rows.collect()
        })
    }

    pub fn stock_file(&self, dict_id: &str) -> Option<StockFile> {
        self.stock_files().into_iter().find(|f| f.dict_id == dict_id)
    }

    pub fn set_stock_file(&self, f: &StockFile) -> Result<(), String> {
        self.writing(|db| {
            db.execute(
                "INSERT INTO stock_files (dict_id, version, hash, state) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(dict_id) DO UPDATE SET version = ?2, hash = ?3, state = ?4",
                params![f.dict_id, f.version, f.hash, f.state],
            )
            .map(|_| ())
        })
    }

    pub fn forget_stock_file(&self, dict_id: &str) -> Result<(), String> {
        self.writing(|db| db.execute("DELETE FROM stock_files WHERE dict_id = ?1", [dict_id]).map(|_| ()))
    }

    /// Every update, oldest first.
    pub fn stock_updates(&self) -> Vec<StockUpdate> {
        self.reading(|db| {
            let mut q = db.prepare(
                "SELECT id, dict_id, from_ver, to_ver, decision, added, changed, removed, hand_edited, at FROM stock_updates ORDER BY id",
            )?;
            let rows = q.query_map([], |r| {
                Ok(StockUpdate {
                    id: r.get(0)?,
                    dict_id: r.get(1)?,
                    from_ver: r.get(2)?,
                    to_ver: r.get(3)?,
                    decision: r.get(4)?,
                    added: r.get(5)?,
                    changed: r.get(6)?,
                    removed: r.get(7)?,
                    hand_edited: r.get::<_, i64>(8)? != 0,
                    at: r.get(9)?,
                })
            })?;
            rows.collect()
        })
    }

    /// Adds an update row (its `id` and `at` are set here). Returns its id.
    pub fn add_stock_update(&self, u: &StockUpdate) -> Result<i64, String> {
        self.writing(|db| {
            db.execute(
                "INSERT INTO stock_updates (dict_id, from_ver, to_ver, decision, added, changed, removed, hand_edited, at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![u.dict_id, u.from_ver, u.to_ver, u.decision, u.added, u.changed, u.removed, u.hand_edited as i64, now_ms()],
            )?;
            Ok(db.last_insert_rowid())
        })
    }

    pub fn set_stock_decision(&self, id: i64, decision: &str) -> Result<(), String> {
        self.writing(|db| db.execute("UPDATE stock_updates SET decision = ?2, at = ?3 WHERE id = ?1", params![id, decision, now_ms()]).map(|_| ()))
    }

    /// Keeps `content` as the file's version before an update: one per
    /// file, so an older one goes.
    pub fn put_snapshot(&self, dict_id: &str, version: &str, content: &[u8]) -> Result<(), String> {
        self.writing(|db| {
            db.execute("DELETE FROM stock_snapshots WHERE dict_id = ?1", [dict_id])?;
            db.execute(
                "INSERT INTO stock_snapshots (dict_id, version, content, at) VALUES (?1, ?2, ?3, ?4)",
                params![dict_id, version, content, now_ms()],
            )
            .map(|_| ())
        })
    }

    /// The file kept before the last update: (version, content).
    pub fn snapshot(&self, dict_id: &str) -> Option<(String, Vec<u8>)> {
        self.reading(|db| {
            db.query_row("SELECT version, content FROM stock_snapshots WHERE dict_id = ?1", [dict_id], |r| Ok((r.get(0)?, r.get(1)?))).optional()
        })
    }

    pub fn drop_snapshot(&self, dict_id: &str) -> Result<(), String> {
        self.writing(|db| db.execute("DELETE FROM stock_snapshots WHERE dict_id = ?1", [dict_id]).map(|_| ()))
    }
}
