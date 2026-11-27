//! Taking lines out of the history (`git-history.md` §6.3, §6.4): Clean up,
//! Squash before here, Go back to here, Forget, and the backup of
//! `dict_edits.db` made before anything is deleted.
//!
//! The pure functions work out what to delete over `&[Commit]`, so they are
//! tested like `revert`. [`Overlay::rewrite`] then deletes in one
//! transaction, and rolls back unless every entry answers as before.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use rusqlite::{params, Connection};

use super::{changes, check_revision, read_all, Commit, NewCommit, Op, Overlay};

/// How many `dict_edits.db` backups are kept.
pub const KEEP_BACKUPS: usize = 3;

/// Whether the commits not undone count: neither an undo line nor undone.
fn kept_by(all: &[Commit]) -> impl Fn(&Commit) -> bool {
    let undone: HashSet<i64> = all.iter().filter_map(|c| c.undoes).collect();
    move |c: &Commit| c.undoes.is_none() && !undone.contains(&c.id)
}

/// The restore in force: its id, 0 for none.
fn restore_in_force(all: &[Commit]) -> i64 {
    let kept = kept_by(all);
    all.iter().rev().filter(|c| kept(c)).find(|c| c.op == Op::ResetDict).map_or(0, |c| c.id)
}

/// What each entry the commits touch answers, with `base` where they leave
/// it to the file. `None`: not there.
fn answers(all: &[Commit], keys: &HashSet<String>, base: &dyn Fn(&str) -> Option<String>) -> HashMap<String, Option<String>> {
    let now: HashMap<String, Option<String>> = changes(all).into_iter().map(|c| (c.key, c.value)).collect();
    keys.iter().map(|k| (k.clone(), now.get(k).cloned().unwrap_or_else(|| base(k)))).collect()
}

/// Whether two histories of one dictionary make every entry answer the same.
pub fn same_result(a: &[Commit], b: &[Commit], base: &dyn Fn(&str) -> Option<String>) -> bool {
    let keys: HashSet<String> = a.iter().chain(b).filter(|c| c.op != Op::ResetDict).map(|c| c.key.clone()).collect();
    answers(a, &keys, base) == answers(b, &keys, base)
}

/// **Clean up**: the ids of the lines that no longer change anything, so
/// deleting them leaves every entry as it is:
/// - each reverted commit, with the undo or revert that took it back;
/// - everything before the restore in force, and that restore (it becomes
///   permanent: nothing before it is left to bring back);
/// - every line of an entry that ends as its file has it (an override equal
///   to the base, or reset).
pub fn cleanup(all: &[Commit], base: impl Fn(&str) -> Option<String>) -> Vec<i64> {
    let kept = kept_by(all);
    let start = restore_in_force(all);
    let mut gone: HashSet<i64> = all.iter().filter(|c| !kept(c) || c.id <= start).map(|c| c.id).collect();
    let now: HashMap<String, Option<String>> = changes(all).into_iter().map(|c| (c.key, c.value)).collect();
    let redundant: Vec<i64> = all
        .iter()
        .filter(|c| !gone.contains(&c.id))
        .filter(|c| match now.get(&c.key) {
            None => true, // reset: the file answers
            Some(value) => *value == base(&c.key),
        })
        .map(|c| c.id)
        .collect();
    gone.extend(redundant);
    let mut ids: Vec<i64> = gone.into_iter().collect();
    ids.sort_unstable();
    ids
}

/// What **Squash before here** writes: the lines to delete, and one line per
/// entry holding what they made it (`id`, `created_at`, commit).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Squash {
    pub delete: Vec<i64>,
    pub insert: Vec<(i64, i64, NewCommit)>,
}

/// Squash refused: a later line undoes one before it. `nearest` is the
/// newest line it can squash up to instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unsafe {
    pub nearest: Option<i64>,
}

/// **Squash before here**: the lines up to and including `upto` become one
/// `set` or `delete` per entry, as replay leaves it there (note `squash`).
/// They reuse the smallest ids of the lines deleted, so replay order stays
/// right for the lines after, and each the time of the line whose id it
/// takes. `upto` takes in the rest of its edit (a changed stroke is two
/// lines). Refused when a line after `upto` undoes one at or before it, or
/// belongs to an edit that began there: its batch would name a squashed line.
pub fn squash(all: &[Commit], upto: i64) -> Result<Squash, Unsafe> {
    let upto = all.iter().find(|c| c.id == upto).map_or(upto, |line| all.iter().filter(|c| c.batch == line.batch).map(|c| c.id).max().unwrap_or(line.id));
    let mut at = upto;
    loop {
        let cut = all
            .iter()
            .filter(|c| c.id > at)
            .flat_map(|c| [c.undoes.filter(|&u| u <= at), Some(c.batch).filter(|&b| b <= at)])
            .flatten()
            .min();
        let Some(first) = cut else { break };
        match all.iter().rev().find(|c| c.id < first) {
            Some(c) => at = c.id,
            None => return Err(Unsafe { nearest: None }),
        }
    }
    if at != upto {
        return Err(Unsafe { nearest: Some(at) });
    }
    let prefix: Vec<Commit> = all.iter().filter(|c| c.id <= upto).cloned().collect();
    let made = changes(&prefix);
    let times: HashMap<i64, i64> = prefix.iter().map(|c| (c.id, c.created_at)).collect();
    let delete: Vec<i64> = prefix.iter().map(|c| c.id).collect();
    let insert = made
        .into_iter()
        .zip(&delete)
        .map(|(change, &id)| {
            let op = if change.value.is_some() { Op::Set } else { Op::Delete };
            let commit = NewCommit::new(&change.key, op, change.value.as_deref(), change.base_before.as_deref()).note("squash");
            (id, times[&id], commit)
        })
        .collect();
    Ok(Squash { delete, insert })
}

/// **Go back to here**: the batches of every line after `id`'s edit that
/// still counts. Reverting them (one revert) leaves each entry as it was
/// right after that edit; undos made since stay.
pub fn goto_batches(all: &[Commit], id: i64) -> Option<Vec<i64>> {
    let here = all.iter().find(|c| c.id == id)?.batch;
    let kept = kept_by(all);
    let mut batches: Vec<i64> = all.iter().filter(|c| kept(c) && c.batch > here).map(|c| c.batch).collect();
    batches.dedup();
    Some(batches)
}

/// A backup of `dict_edits.db`, in `backups/` beside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backup {
    pub file: String,
    pub path: PathBuf,
    pub size: u64,
    /// When it was made, Unix ms.
    pub at: i64,
}

const BACKUP_PREFIX: &str = "dict_edits-";

impl Overlay {
    fn backup_dir(&self) -> Option<PathBuf> {
        Some(self.path.as_ref()?.parent()?.join("backups"))
    }

    /// Copies the whole database to `backups/dict_edits-<UTC time>.db` and
    /// keeps the newest [`KEEP_BACKUPS`]. `None` for a database with no file.
    pub fn backup(&self) -> Result<Option<PathBuf>, String> {
        let made = self.backup_unpruned()?;
        self.prune_backups(None);
        Ok(made)
    }

    fn backup_unpruned(&self) -> Result<Option<PathBuf>, String> {
        let db = self.writable()?;
        let Some(dir) = self.backup_dir() else { return Ok(None) };
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let stamp = utc_stamp(super::now_ms());
        let mut path = dir.join(format!("{BACKUP_PREFIX}{stamp}.db"));
        let mut n = 1;
        while path.exists() {
            n += 1;
            path = dir.join(format!("{BACKUP_PREFIX}{stamp}-{n}.db"));
        }
        let target = path.to_string_lossy().into_owned();
        db.lock().unwrap().execute("VACUUM INTO ?1", [&target]).map_err(|e| format!("Could not back up the edit history: {e}"))?;
        Ok(Some(path))
    }

    fn prune_backups(&self, keep: Option<&str>) {
        for old in self.backups().into_iter().skip(KEEP_BACKUPS).filter(|b| Some(b.file.as_str()) != keep) {
            let _ = std::fs::remove_file(old.path);
        }
    }

    /// The backups, newest first.
    pub fn backups(&self) -> Vec<Backup> {
        let Some(dir) = self.backup_dir() else { return Vec::new() };
        let Ok(read) = std::fs::read_dir(&dir) else { return Vec::new() };
        let mut found: Vec<Backup> = read
            .filter_map(Result::ok)
            .filter_map(|e| {
                let file = e.file_name().to_string_lossy().into_owned();
                if !file.starts_with(BACKUP_PREFIX) || !file.ends_with(".db") {
                    return None;
                }
                let meta = e.metadata().ok()?;
                let at = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
                Some(Backup { file, path: e.path(), size: meta.len(), at })
            })
            .collect();
        found.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.file.cmp(&a.file)));
        found
    }

    /// Puts the edits of a backup back (only `dict_commits`: the stock
    /// manifest follows the files on disk). The history as it is now is
    /// backed up first, so this can be taken back the same way. Returns how
    /// many lines the backup has.
    pub fn restore_backup(&self, file: &str) -> Result<usize, String> {
        let chosen = self.backups().into_iter().find(|b| b.file == file).ok_or_else(|| format!("There is no backup {file}: see `dict backups`."))?;
        self.backup_unpruned()?;
        let db = self.writable()?;
        let mut db = db.lock().unwrap();
        db.execute("ATTACH DATABASE ?1 AS backup", [chosen.path.to_string_lossy()]).map_err(|e| e.to_string())?;
        let copied = (|| -> Result<usize, String> {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
            let cols = "id, dict_id, outline, op, translation, base_before, created_at, note, undoes, batch";
            tx.execute("DELETE FROM main.dict_commits", []).map_err(|e| e.to_string())?;
            let n = tx
                .execute(&format!("INSERT INTO main.dict_commits ({cols}) SELECT {cols} FROM backup.dict_commits ORDER BY id"), [])
                .map_err(|e| format!("{file} is not a backup of the edit history: {e}"))?;
            tx.commit().map_err(|e| e.to_string())?;
            Ok(n)
        })();
        let _ = db.execute("DETACH DATABASE backup", []);
        drop(db);
        self.prune_backups(Some(file));
        copied
    }

    /// Every dictionary with history, and how many lines each has.
    pub fn histories(&self) -> Vec<(String, usize)> {
        let Some(db) = &self.db else { return Vec::new() };
        let db = db.lock().unwrap();
        let read = (|| -> rusqlite::Result<Vec<(String, usize)>> {
            let mut query = db.prepare("SELECT dict_id, count(*) FROM dict_commits GROUP BY dict_id ORDER BY dict_id")?;
            let rows = query.query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as usize)))?;
            rows.collect()
        })();
        read.unwrap_or_default()
    }

    /// Deletes the lines `delete` of `dict_id` and writes `insert` with the
    /// ids given, in one transaction: refused when the dictionary was edited
    /// since `at` (its revision), and rolled back unless every entry answers
    /// as before (`base`: the file's entry). Then the file is made smaller.
    /// Returns how many lines are gone.
    pub fn rewrite(&self, dict_id: &str, at: i64, delete: &[i64], insert: &[(i64, i64, NewCommit)], base: &dyn Fn(&str) -> Option<String>) -> Result<usize, String> {
        let db = self.writable()?;
        let mut db = db.lock().unwrap();
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        check_revision(&tx, dict_id, at)?;
        let before = read_all(&tx, dict_id).map_err(|e| e.to_string())?;
        for id in delete {
            tx.execute("DELETE FROM dict_commits WHERE id = ?1 AND dict_id = ?2", params![id, dict_id]).map_err(|e| e.to_string())?;
        }
        for (id, created_at, c) in insert {
            tx.execute(
                "INSERT INTO dict_commits (id, dict_id, outline, op, translation, base_before, created_at, note, undoes, batch) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?1)",
                params![id, dict_id, c.key, c.op.id(), c.translation, c.base_before, created_at, c.note, c.undoes],
            )
            .map_err(|e| e.to_string())?;
        }
        let after = read_all(&tx, dict_id).map_err(|e| e.to_string())?;
        if !same_result(&before, &after, base) {
            return Err("Stopped: the dictionary would have answered differently afterwards, so nothing was deleted. This is a bug; please report it.".into());
        }
        tx.commit().map_err(|e| e.to_string())?;
        let gone = before.len().saturating_sub(after.len());
        vacuum(&db);
        Ok(gone)
    }

    /// Deletes every line of `dict_id` (a dictionary no longer in the stack).
    pub fn forget(&self, dict_id: &str) -> Result<usize, String> {
        let db = self.writable()?;
        let db = db.lock().unwrap();
        let n = db.execute("DELETE FROM dict_commits WHERE dict_id = ?1", [dict_id]).map_err(|e| e.to_string())?;
        vacuum(&db);
        Ok(n)
    }
}

fn vacuum(db: &Connection) {
    let _ = db.execute_batch("VACUUM");
}

/// `20261125-143005` for a Unix ms time, in UTC.
fn utc_stamp(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Days to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}{m:02}{d:02}-{:02}{:02}{:02}", rest / 3600, rest % 3600 / 60, rest % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_stamps() {
        assert_eq!(utc_stamp(0), "19700101-000000");
        assert_eq!(utc_stamp(1_795_603_805_000), "20261125-105005");
    }
}
