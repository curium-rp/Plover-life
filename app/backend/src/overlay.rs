//! Dictionary edits as commits (`search-engine.md` §3): the git-style overlay.
//!
//! The dictionary files are never written by the editor. Each edit appends
//! rows to `dict_commits` in `userdata/dict_edits.db`; loading a dictionary reads
//! its file (the base) and replays its commits on top. So an edit can be
//! undone, one entry or a whole dictionary reset, and the history shown,
//! while an app update may replace the files freely.
//!
//! A commit's `key` is the outline as `outline_text` writes it (`KAT/-S`), or
//! the key as written when it is not steno, so a bad key can be hidden.
//!
//! - `set`: the entry writes `translation` (added, or changed).
//! - `delete`: the entry is gone from this dictionary (a lower one may answer).
//! - `reset`: the override is dropped; the base's entry, if any, is back.
//! - `reset_dict`: every override of the dictionary is dropped.
//!
//! Undo appends the opposite commit and records which one it `undoes`, so the
//! history only grows and undo itself shows in it. A commit undone and the
//! commit undoing it cancel out when replayed. Undoing a `reset_dict` appends
//! a `reset_dict` that cancels it: the commits before it count again.
//!
//! The commits of one edit (a stroke changed: `delete` the old, `set` the new)
//! share a `batch`, the first one's id, and are undone together.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OpenFlags};

use crate::dictionary::{outline_text, Dictionary, Entry, Notation};

mod stock;
mod tidy;
pub use stock::{StockFile, StockUpdate};
pub use tidy::{cleanup, goto_batches, same_result, squash, Backup, Squash, Unsafe, KEEP_BACKUPS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Set,
    Delete,
    Reset,
    ResetDict,
}

impl Op {
    pub fn id(self) -> &'static str {
        match self {
            Op::Set => "set",
            Op::Delete => "delete",
            Op::Reset => "reset",
            Op::ResetDict => "reset_dict",
        }
    }

    fn from_id(id: &str) -> Option<Op> {
        [Op::Set, Op::Delete, Op::Reset, Op::ResetDict].into_iter().find(|o| o.id() == id)
    }
}

/// One row of `dict_commits`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub id: i64,
    pub dict_id: String,
    pub key: String,
    pub op: Op,
    pub translation: Option<String>,
    /// What the base file said for `key` when the commit was made.
    pub base_before: Option<String>,
    /// Unix milliseconds.
    pub created_at: i64,
    pub note: String,
    /// The commit this one undoes.
    pub undoes: Option<i64>,
    /// The first id of the commits appended with this one (one edit).
    pub batch: i64,
}

/// A commit to append.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewCommit {
    pub key: String,
    pub op: Op,
    pub translation: Option<String>,
    pub base_before: Option<String>,
    pub note: String,
    pub undoes: Option<i64>,
}

impl NewCommit {
    pub fn new(key: &str, op: Op, translation: Option<&str>, base_before: Option<&str>) -> NewCommit {
        NewCommit {
            key: key.to_owned(),
            op,
            translation: translation.map(str::to_owned),
            base_before: base_before.map(str::to_owned),
            note: String::new(),
            undoes: None,
        }
    }

    pub fn note(mut self, note: &str) -> NewCommit {
        self.note = note.to_owned();
        self
    }
}

/// What an entry is now, after the commits: `Some` writes it, `None` deleted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub key: String,
    pub value: Option<String>,
    /// The base when the newest commit for this key was made.
    pub base_before: Option<String>,
    /// That newest commit.
    pub id: i64,
}

/// An override whose base changed since the edit (an update, or the file
/// edited outside the app).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub key: String,
    pub base_before: Option<String>,
    pub base_now: Option<String>,
    /// The user's value: `None` is a delete.
    pub mine: Option<String>,
}

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS dict_commits (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    dict_id     TEXT NOT NULL,
    outline     TEXT NOT NULL,
    op          TEXT NOT NULL CHECK (op IN ('set', 'delete', 'reset', 'reset_dict')),
    translation TEXT,
    base_before TEXT,
    created_at  INTEGER NOT NULL,
    note        TEXT NOT NULL DEFAULT '',
    undoes      INTEGER,
    batch       INTEGER
);
CREATE INDEX IF NOT EXISTS idx_dict_commits_dict ON dict_commits(dict_id, id);";

/// A table made before `batch` gets it; its rows are each their own batch.
fn add_batch(db: &Connection) -> rusqlite::Result<()> {
    if !has_batch(db) {
        db.execute_batch("ALTER TABLE dict_commits ADD COLUMN batch INTEGER")?;
    }
    Ok(())
}

fn has_batch(db: &Connection) -> bool {
    db.prepare("SELECT batch FROM dict_commits LIMIT 0").is_ok()
}

/// The commit table. Without a database (it could not be opened) nothing
/// is overlaid and edits are refused.
pub struct Overlay {
    db: Option<Mutex<Connection>>,
    error: String,
    read_only: bool,
    /// The database file: its backups go beside it, in `backups/`.
    path: Option<PathBuf>,
}

impl Overlay {
    pub fn open(path: &Path) -> Overlay {
        let opened = (|| -> Result<Connection, String> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            }
            let db = Connection::open(path).map_err(|e| e.to_string())?;
            db.busy_timeout(Duration::from_secs(2)).map_err(|e| e.to_string())?;
            db.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
            db.execute_batch(stock::SCHEMA).map_err(|e| e.to_string())?;
            add_batch(&db).map_err(|e| e.to_string())?;
            Ok(db)
        })();
        match opened {
            Ok(db) => Overlay { db: Some(Mutex::new(db)), error: String::new(), read_only: false, path: Some(path.to_owned()) },
            Err(e) => Overlay::unavailable(format!("Could not open the edit history in {}: {e}", path.display())),
        }
    }

    /// Reads only; appending is refused. A file with no table has no commits.
    pub fn open_read_only(path: &Path) -> Overlay {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        match Connection::open_with_flags(path, flags) {
            Ok(db) => Overlay { db: Some(Mutex::new(db)), error: String::new(), read_only: true, path: Some(path.to_owned()) },
            Err(_) => Overlay { db: None, error: String::new(), read_only: true, path: None },
        }
    }

    /// For tests and tools: nothing reaches the disk.
    pub fn in_memory() -> Overlay {
        let db = Connection::open_in_memory().and_then(|db| db.execute_batch(SCHEMA).and_then(|_| db.execute_batch(stock::SCHEMA)).map(|_| db));
        match db {
            Ok(db) => Overlay { db: Some(Mutex::new(db)), error: String::new(), read_only: false, path: None },
            Err(e) => Overlay::unavailable(e.to_string()),
        }
    }

    pub fn unavailable(error: String) -> Overlay {
        Overlay { db: None, error, read_only: true, path: None }
    }

    pub fn error(&self) -> &str {
        &self.error
    }

    /// Appends `commits` for `dict_id` in one transaction. Returns their ids.
    pub fn append(&self, dict_id: &str, commits: &[NewCommit]) -> Result<Vec<i64>, String> {
        self.append_at(dict_id, None, commits)
    }

    /// [`Overlay::append`], refused when `dict_id`'s [`Overlay::revision`] isn't
    /// `at` any more: another process (the app, a console) edited it since
    /// the commits were worked out.
    pub fn append_at(&self, dict_id: &str, at: Option<i64>, commits: &[NewCommit]) -> Result<Vec<i64>, String> {
        Ok(self.append_many(&[(dict_id, at, commits)])?.pop().unwrap_or_default())
    }

    /// [`Overlay::append_at`] for several dictionaries in one transaction:
    /// every one written, or none. One batch each; their ids, in order.
    pub fn append_many(&self, each: &[(&str, Option<i64>, &[NewCommit])]) -> Result<Vec<Vec<i64>>, String> {
        let db = self.writable()?;
        let mut db = db.lock().unwrap();
        let now = now_ms();
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        let mut all = Vec::with_capacity(each.len());
        for &(dict_id, at, commits) in each {
            if let Some(at) = at {
                check_revision(&tx, dict_id, at)?;
            }
            let mut ids = Vec::with_capacity(commits.len());
            for c in commits {
                tx.execute(
                    "INSERT INTO dict_commits (dict_id, outline, op, translation, base_before, created_at, note, undoes) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![dict_id, c.key, c.op.id(), c.translation, c.base_before, now, c.note, c.undoes],
                )
                .map_err(|e| e.to_string())?;
                ids.push(tx.last_insert_rowid());
            }
            if let (Some(first), Some(last)) = (ids.first(), ids.last()) {
                tx.execute("UPDATE dict_commits SET batch = ?1 WHERE id BETWEEN ?1 AND ?2", params![first, last]).map_err(|e| e.to_string())?;
            }
            all.push(ids);
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(all)
    }

    /// Every commit of `dict_id`, oldest first.
    pub fn all(&self, dict_id: &str) -> Vec<Commit> {
        let Some(db) = &self.db else { return Vec::new() };
        // No table yet (a read-only open of an older file): no commits.
        read_all(&db.lock().unwrap(), dict_id).unwrap_or_default()
    }

    /// A renamed dictionary keeps its history. Refused when the new name has
    /// history of its own (a removed dictionary's): the two would merge.
    pub fn rename_dict(&self, from: &str, to: &str) -> Result<(), String> {
        let db = self.db.as_ref().filter(|_| !self.read_only).ok_or("The edit history is read-only here.")?;
        let db = db.lock().unwrap();
        let theirs: i64 = db.query_row("SELECT count(*) FROM dict_commits WHERE dict_id = ?1", [to], |r| r.get(0)).map_err(|e| e.to_string())?;
        if theirs > 0 && !from.eq_ignore_ascii_case(to) {
            let name = to.rsplit('/').next().unwrap_or(to);
            return Err(format!("{name} still has the history of a removed dictionary ({theirs} edits). Forget it first (History, or `dict forget {name}`)."));
        }
        db.execute("UPDATE dict_commits SET dict_id = ?2 WHERE dict_id = ?1", params![from, to]).map_err(|e| e.to_string())?;
        Ok(())
    }

    fn writable(&self) -> Result<&Mutex<Connection>, String> {
        let refused = || if self.error.is_empty() { "The edit history is read-only here.".to_owned() } else { self.error.clone() };
        self.db.as_ref().filter(|_| !self.read_only).ok_or_else(refused)
    }

    /// The newest commit id of `dict_id`, 0 for none: changes with every edit.
    pub fn revision(&self, dict_id: &str) -> i64 {
        let Some(db) = &self.db else { return 0 };
        let db = db.lock().unwrap();
        db.query_row("SELECT coalesce(max(id), 0) FROM dict_commits WHERE dict_id = ?1", [dict_id], |r| r.get(0)).unwrap_or(0)
    }
}

/// Every commit of `dict_id`, oldest first. Rows with an op this version
/// doesn't know are left out.
fn read_all(db: &Connection, dict_id: &str) -> rusqlite::Result<Vec<Commit>> {
    // A read-only open of an older table has no `batch`.
    let batch = if has_batch(db) { "coalesce(batch, id)" } else { "id" };
    let mut query = db.prepare(&format!(
        "SELECT id, dict_id, outline, op, translation, base_before, created_at, note, undoes, {batch} FROM dict_commits WHERE dict_id = ?1 ORDER BY id"
    ))?;
    let rows = query.query_map([dict_id], |r| {
        let op: String = r.get(3)?;
        // An op this version doesn't know is skipped, never guessed.
        let Some(op) = Op::from_id(&op) else { return Ok(None) };
        Ok(Some(Commit {
            id: r.get(0)?,
            dict_id: r.get(1)?,
            key: r.get(2)?,
            op,
            translation: r.get(4)?,
            base_before: r.get(5)?,
            created_at: r.get(6)?,
            note: r.get(7)?,
            undoes: r.get(8)?,
            batch: r.get(9)?,
        }))
    })?;
    rows.filter_map(Result::transpose).collect()
}

fn check_revision(db: &Connection, dict_id: &str, at: i64) -> Result<(), String> {
    let now: i64 = db.query_row("SELECT coalesce(max(id), 0) FROM dict_commits WHERE dict_id = ?1", [dict_id], |r| r.get(0)).map_err(|e| e.to_string())?;
    if now != at {
        return Err("The dictionary was edited somewhere else just now (the app or a console). Look again, then try once more.".into());
    }
    Ok(())
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// The commits that count now: after the last `reset_dict` nobody undid,
/// leaving out each commit undone and the commit that undid it.
pub fn active(all: &[Commit]) -> Vec<&Commit> {
    live_commits(all, &HashSet::new())
}

/// [`active`], as if the commits `dropped` were undone too.
fn live_commits<'a>(all: &'a [Commit], dropped: &HashSet<i64>) -> Vec<&'a Commit> {
    let undone: HashSet<i64> = all.iter().filter_map(|c| c.undoes).chain(dropped.iter().copied()).collect();
    let live = |c: &&Commit| c.undoes.is_none() && !undone.contains(&c.id);
    let start = all.iter().rev().filter(live).find(|c| c.op == Op::ResetDict).map_or(0, |c| c.id);
    all.iter().filter(live).filter(|c| c.id > start && c.op != Op::ResetDict).collect()
}

/// The overrides, replayed in order, in the order their keys were first changed.
pub fn changes(all: &[Commit]) -> Vec<Change> {
    replay(active(all).into_iter())
}

fn replay<'a>(commits: impl Iterator<Item = &'a Commit>) -> Vec<Change> {
    let mut order: Vec<String> = Vec::new();
    let mut ordered: HashSet<String> = HashSet::new();
    let mut now: HashMap<String, Change> = HashMap::new();
    for c in commits {
        let value = match c.op {
            Op::Set => Some(c.translation.clone().unwrap_or_default()),
            Op::Delete => None,
            Op::Reset => {
                now.remove(&c.key);
                continue;
            }
            Op::ResetDict => continue,
        };
        if ordered.insert(c.key.clone()) {
            order.push(c.key.clone());
        }
        now.insert(c.key.clone(), Change { key: c.key.clone(), value, base_before: c.base_before.clone(), id: c.id });
    }
    order.into_iter().filter_map(|k| now.remove(&k)).collect()
}

/// The commits that undo the newest edit nobody undid yet (every commit of
/// its batch, newest first), empty when there is nothing to undo. `base`
/// gives the base's entry for a key. Append them together.
pub fn undo(all: &[Commit], base: impl Fn(&str) -> Option<String>) -> Vec<NewCommit> {
    let undone: HashSet<i64> = all.iter().filter_map(|c| c.undoes).collect();
    let Some(newest) = all.iter().rev().find(|c| c.undoes.is_none() && !undone.contains(&c.id)) else { return Vec::new() };
    revert(all, &[newest.batch], base, "undo").unwrap_or_default()
}

/// Why an edit can't be reverted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Blocked {
    /// Nothing of those edits still counts (undone already, or an undo).
    Nothing,
    /// `key` was edited again later, by commit `id`: revert that first.
    Later { key: String, id: i64, at: i64 },
    /// The whole dictionary was restored later, by commit `id`.
    Restored { id: i64, at: i64 },
}

/// The commits that take back the edits of `batches` (any of them, not just
/// the newest), newest first: each entry goes back to what it was just
/// before them. Refused when an entry was edited again after, outside those
/// batches, so a revert never overwrites a newer edit. `note` marks them in
/// the history ("undo", "revert").
pub fn revert(all: &[Commit], batches: &[i64], base: impl Fn(&str) -> Option<String>, note: &str) -> Result<Vec<NewCommit>, Blocked> {
    let undone: HashSet<i64> = all.iter().filter_map(|c| c.undoes).collect();
    let live = |c: &&Commit| c.undoes.is_none() && !undone.contains(&c.id);
    let targets: Vec<&Commit> = all.iter().rev().filter(live).filter(|c| batches.contains(&c.batch)).collect();
    if targets.is_empty() {
        return redo(all, batches, base);
    }
    let ids: HashSet<i64> = targets.iter().map(|c| c.id).collect();
    // The oldest target commit of each key.
    let mut first: HashMap<&str, i64> = HashMap::new();
    for t in &targets {
        first.insert(&t.key, t.id); // newest first, so the oldest wins
    }
    for c in all.iter().filter(live).filter(|c| !ids.contains(&c.id)) {
        if c.op == Op::ResetDict {
            // A later restore drops these edits anyway: undo it first.
            if targets.iter().any(|t| t.id < c.id) {
                return Err(Blocked::Restored { id: c.id, at: c.created_at });
            }
        } else if first.get(c.key.as_str()).is_some_and(|&f| c.id > f) {
            return Err(Blocked::Later { key: c.key.clone(), id: c.id, at: c.created_at });
        }
    }
    // Replay skips a reverted commit and its revert, so each key becomes what
    // the commits left would make it; the revert records that value for History.
    let after: HashMap<String, Option<String>> = replay(live_commits(all, &ids).into_iter()).into_iter().map(|c| (c.key, c.value)).collect();
    Ok(targets
        .into_iter()
        .map(|target| {
            let mut commit = if target.op == Op::ResetDict {
                NewCommit::new("*", Op::ResetDict, None, None).note(&format!("{note} restore"))
            } else {
                let base_now = base(&target.key);
                match after.get(&target.key) {
                    Some(Some(text)) => NewCommit::new(&target.key, Op::Set, Some(text), base_now.as_deref()),
                    Some(None) => NewCommit::new(&target.key, Op::Delete, None, base_now.as_deref()),
                    None => NewCommit::new(&target.key, Op::Reset, None, base_now.as_deref()),
                }
                .note(note)
            };
            commit.undoes = Some(target.id);
            commit
        })
        .collect())
}

/// Reverting an undo (or a revert) does the edits it took back again, as new
/// commits, oldest first. Refused when an entry was edited since the undo.
fn redo(all: &[Commit], batches: &[i64], base: impl Fn(&str) -> Option<String>) -> Result<Vec<NewCommit>, Blocked> {
    let undone: HashSet<i64> = all.iter().filter_map(|c| c.undoes).collect();
    let live = |c: &&Commit| c.undoes.is_none() && !undone.contains(&c.id);
    let pairs: Vec<(&Commit, &Commit)> = all
        .iter()
        .filter(|m| batches.contains(&m.batch))
        .filter_map(|m| all.iter().find(|t| Some(t.id) == m.undoes).map(|t| (m, t)))
        .collect();
    let Some(oldest) = pairs.iter().map(|(m, _)| m.id).min() else { return Err(Blocked::Nothing) };
    for c in all.iter().filter(live).filter(|c| c.id > oldest) {
        let restore = pairs.iter().any(|(_, t)| t.op == Op::ResetDict);
        if c.op == Op::ResetDict {
            return Err(Blocked::Restored { id: c.id, at: c.created_at });
        } else if restore || pairs.iter().any(|(_, t)| t.key == c.key) {
            return Err(Blocked::Later { key: c.key.clone(), id: c.id, at: c.created_at });
        }
    }
    let mut targets: Vec<&Commit> = pairs.into_iter().map(|(_, t)| t).collect();
    targets.sort_by_key(|t| t.id);
    Ok(targets
        .into_iter()
        .map(|t| {
            let base_now = if t.op == Op::ResetDict { None } else { base(&t.key) };
            NewCommit::new(&t.key, t.op, t.translation.as_deref(), base_now.as_deref()).note("redo")
        })
        .collect())
}

/// One commit as History shows it: the entry before and after it, as it was
/// at that time. `None` is "not there" (absent, or deleted).
/// `git-history.md` §6.1: a line is live, reverted (`undone`), dropped, or
/// an undo / revert line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub before: Option<String>,
    pub after: Option<String>,
    /// It counts now, and can be reverted.
    pub live: bool,
    /// Nobody undid it, but a "Restore file" still in force drops it:
    /// undoing that restore brings it back.
    pub dropped: bool,
    /// An undo or revert line whose edits can be done again (Redo).
    pub redoable: bool,
}

/// The [`Step`] of every commit, in the order of `all`.
pub fn steps(all: &[Commit]) -> Vec<Step> {
    let undone: HashSet<i64> = all.iter().filter_map(|c| c.undoes).collect();
    let kept = |c: &Commit| c.undoes.is_none() && !undone.contains(&c.id);
    // The restore in force: what is before it is dropped.
    let start = all.iter().rev().filter(|c| kept(c)).find(|c| c.op == Op::ResetDict).map_or(0, |c| c.id);
    let redoable = redoable_batches(all);
    // The overrides at each point in time: `Some(None)` deleted, missing the base.
    let mut now: HashMap<String, Option<String>> = HashMap::new();
    let mut out = Vec::with_capacity(all.len());
    for (i, c) in all.iter().enumerate() {
        let dropped = kept(c) && c.id < start;
        let live = kept(c) && !dropped;
        let redoable = c.undoes.is_some() && redoable.contains(&c.batch);
        if c.op == Op::ResetDict {
            out.push(Step { before: None, after: None, live, dropped, redoable });
            // A restore empties the overrides; undoing one brings back what it dropped.
            if c.undoes.is_none() {
                now.clear();
            } else {
                now = changes(&all[..=i]).into_iter().map(|c| (c.key, c.value)).collect();
            }
            continue;
        }
        let before = now.get(&c.key).cloned().unwrap_or_else(|| c.base_before.clone());
        let value = match c.op {
            Op::Set => Some(Some(c.translation.clone().unwrap_or_default())),
            Op::Delete => Some(None),
            _ => None,
        };
        let after = value.clone().unwrap_or_else(|| c.base_before.clone());
        match value {
            Some(v) => now.insert(c.key.clone(), v),
            None => now.remove(&c.key),
        };
        out.push(Step { before, after, live, dropped, redoable });
    }
    out
}

/// The batches of undo and revert lines that [`revert`] would redo: what
/// they took back wasn't edited again since. One pass, as [`redo`] checks.
fn redoable_batches(all: &[Commit]) -> HashSet<i64> {
    let undone: HashSet<i64> = all.iter().filter_map(|c| c.undoes).collect();
    let live = |c: &Commit| c.undoes.is_none() && !undone.contains(&c.id);
    let by_id: HashMap<i64, &Commit> = all.iter().map(|c| (c.id, c)).collect();
    // The newest live commit of each key, and the newest live ones at all.
    let mut last: HashMap<&str, i64> = HashMap::new();
    let (mut newest, mut restore) = (0, 0);
    for c in all.iter().filter(|c| live(c)) {
        newest = c.id;
        if c.op == Op::ResetDict {
            restore = c.id;
        } else {
            last.insert(&c.key, c.id);
        }
    }
    // Each batch of undo commits: its oldest, and what it took back.
    let mut batches: HashMap<i64, (i64, Vec<&Commit>)> = HashMap::new();
    for m in all.iter().filter(|m| m.undoes.is_some()) {
        if let Some(t) = m.undoes.and_then(|id| by_id.get(&id)) {
            let entry = batches.entry(m.batch).or_insert((m.id, Vec::new()));
            entry.0 = entry.0.min(m.id);
            entry.1.push(t);
        }
    }
    batches
        .into_iter()
        .filter(|(_, (oldest, targets))| {
            let restores = targets.iter().any(|t| t.op == Op::ResetDict);
            restore <= *oldest && !(restores && newest > *oldest) && targets.iter().all(|t| last.get(t.key.as_str()).is_none_or(|&id| id <= *oldest))
        })
        .map(|(batch, _)| batch)
        .collect()
}

/// Groups of commits made close together: a new group starts after `gap_ms`
/// with no edit. Returns each commit's group number, oldest group 0.
pub fn sessions(all: &[Commit], gap_ms: i64) -> Vec<usize> {
    let mut group = 0;
    all.iter()
        .enumerate()
        .map(|(i, c)| {
            if i > 0 && c.created_at - all[i - 1].created_at > gap_ms {
                group += 1;
            }
            group
        })
        .collect()
}

/// Overrides whose base changed since they were made, and whose value isn't
/// what the base says now (those are only redundant: see [`redundant`]).
pub fn updates(changes: &[Change], base: impl Fn(&str) -> Option<String>) -> Vec<Update> {
    changes
        .iter()
        .filter_map(|c| {
            let now = base(&c.key);
            (now != c.base_before && now != c.value).then(|| Update { key: c.key.clone(), base_before: c.base_before.clone(), base_now: now, mine: c.value.clone() })
        })
        .collect()
}

/// Overrides that say what the base says anyway.
pub fn redundant(changes: &[Change], base: impl Fn(&str) -> Option<String>) -> Vec<String> {
    changes.iter().filter(|c| base(&c.key) == c.value).map(|c| c.key.clone()).collect()
}

/// The key a commit uses for an entry: its outline as `outline_text` writes
/// it, or the key as written when it is not steno.
pub fn key_of(entry: &Entry) -> String {
    entry.outline.as_deref().map_or_else(|| entry.key.clone(), outline_text)
}

/// How an entry of the merged view differs from the base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Base,
    Changed,
    Added,
}

impl Status {
    pub fn id(self) -> &'static str {
        match self {
            Status::Base => "",
            Status::Changed => "changed",
            Status::Added => "added",
        }
    }
}

/// A file's entries with the overrides applied, in file order; added
/// entries first, where the manager shows new ones. Deleted ones are left out.
pub fn merge(base: Vec<Entry>, changes: &[Change], notation: Notation) -> Vec<(Entry, Status)> {
    let by_key: HashMap<&str, &Change> = changes.iter().map(|c| (c.key.as_str(), c)).collect();
    // A key that isn't steno can be in a file twice; an edit takes the last
    // one's place, as an edit of the file did.
    let keys: Vec<String> = base.iter().map(key_of).collect();
    let mut last: HashMap<&str, usize> = HashMap::new();
    for (i, key) in keys.iter().enumerate() {
        if by_key.contains_key(key.as_str()) {
            last.insert(key, i);
        }
    }
    let mut seen = HashSet::new();
    let mut kept = Vec::with_capacity(base.len());
    for (i, mut entry) in base.into_iter().enumerate() {
        let key = &keys[i];
        match by_key.get(key.as_str()) {
            None => kept.push((entry, Status::Base)),
            Some(_) if last.get(key.as_str()) != Some(&i) => {}
            Some(change) => {
                seen.insert(key.clone());
                if let Some(text) = &change.value {
                    let status = if *text == entry.translation { Status::Base } else { Status::Changed };
                    entry.translation = text.clone();
                    kept.push((entry, status));
                }
            }
        }
    }
    // Table edits of a rule module are not entries (`lapwing::table_key`).
    let added = changes.iter().filter(|c| c.value.is_some() && !seen.contains(&c.key) && !crate::lapwing::is_table_key(&c.key)).map(|c| {
        let entry = Entry { key: c.key.clone(), outline: notation.parse(&c.key), translation: c.value.clone().unwrap_or_default() };
        (entry, Status::Added)
    });
    let mut merged: Vec<(Entry, Status)> = added.collect();
    merged.reverse(); // newest first
    merged.extend(kept);
    merged
}

/// Applies the overrides to a loaded dictionary (a `.json` file or a rule
/// module). Keys that aren't steno are not in it, so they are skipped. A
/// rule module's table edits change its tables; one its tables can't take
/// (made by an older version) is skipped.
pub fn apply(dictionary: &mut dyn Dictionary, changes: &[Change], notation: Notation) {
    for change in changes {
        if crate::lapwing::is_table_key(&change.key) {
            if let Some(rule) = dictionary.as_rule_mut() {
                let _ = rule.set_table(&change.key, change.value.as_deref());
            }
        } else if let Some(outline) = notation.parse(&change.key) {
            dictionary.set_entry(outline, change.value.clone());
        }
    }
}
