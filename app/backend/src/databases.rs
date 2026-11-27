//! Where `userdata/` keeps its two databases (`search-engine.md` §4):
//! `settings.db` for the settings and `dict_edits.db` for the dictionary
//! edits. Before step 2.1 both were in `plover.db`; [`split_old`] moves them
//! once, and renames `plover.db` only after both new files read back right.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

pub const SETTINGS: &str = "settings.db";
pub const EDITS: &str = "dict_edits.db";
/// The single database of earlier builds.
pub const OLD: &str = "plover.db";

/// The two files to read. Until [`split_old`] has run, a reader that may
/// not change anything reads `plover.db` for whichever is missing.
pub struct Files {
    pub settings: PathBuf,
    pub edits: PathBuf,
}

impl Files {
    pub fn in_folder(userdata: &Path) -> Files {
        let old = userdata.join(OLD);
        let pick = |name: &str| {
            let new = userdata.join(name);
            if !new.exists() && old.exists() { old.clone() } else { new }
        };
        Files { settings: pick(SETTINGS), edits: pick(EDITS) }
    }
}

/// Splits `plover.db` into `settings.db` and `dict_edits.db` if it is there
/// and neither new file is. `plover.db` becomes `plover.db.old` only once
/// both are written and hold what it held; on any error it is left as it is
/// and the half-written new files are removed, so the next start tries again.
pub fn split_old(userdata: &Path) -> Result<bool, String> {
    let old = userdata.join(OLD);
    let (settings, edits) = (userdata.join(SETTINGS), userdata.join(EDITS));
    if !old.exists() || settings.exists() || edits.exists() {
        return Ok(false);
    }
    let result = copy_split(&old, &settings, &edits);
    if let Err(e) = result {
        let _ = std::fs::remove_file(&settings);
        let _ = std::fs::remove_file(&edits);
        return Err(format!("Could not move {} to {SETTINGS} and {EDITS}: {e}", old.display()));
    }
    // Every connection is closed, so SQLite has folded its -wal file in.
    // If the old file can't be moved (still open elsewhere), the new ones go
    // too: nothing may write to them while the old one is still the one used.
    let backup = userdata.join(format!("{OLD}.old"));
    if let Err(e) = std::fs::rename(&old, &backup) {
        let _ = std::fs::remove_file(&settings);
        let _ = std::fs::remove_file(&edits);
        return Err(format!("Could not move {} aside, so it is still used: {e}", old.display()));
    }
    for side in ["-wal", "-shm"] {
        let from = userdata.join(format!("{OLD}{side}"));
        if from.exists() {
            let _ = std::fs::rename(&from, userdata.join(format!("{OLD}.old{side}")));
        }
    }
    Ok(true)
}

fn copy_split(old: &Path, settings: &Path, edits: &Path) -> Result<(), String> {
    let e = |e: rusqlite::Error| e.to_string();
    let (settings_rows, edit_rows) = {
        let db = Connection::open_with_flags(old, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(e)?;
        let counts = (count(&db, "settings"), count(&db, "dict_commits"));
        // A whole copy keeps the schema and `user_version` as they were.
        for to in [settings, edits] {
            db.execute("VACUUM INTO ?1", [to.to_string_lossy()]).map_err(e)?;
        }
        counts
    };
    drop_table(settings, "dict_commits")?;
    drop_table(edits, "settings")?;
    // Read back before the old file goes.
    let read = |path: &Path| Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(e);
    if count(&read(settings)?, "settings") != settings_rows || count(&read(edits)?, "dict_commits") != edit_rows {
        return Err("the new files don't hold what the old one did".into());
    }
    Ok(())
}

/// Rows in `table`, or `None` when there is no such table.
fn count(db: &Connection, table: &str) -> Option<i64> {
    db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).ok()
}

fn drop_table(path: &Path, table: &str) -> Result<(), String> {
    let db = Connection::open(path).map_err(|e| e.to_string())?;
    db.execute_batch(&format!("DROP TABLE IF EXISTS {table}; VACUUM;")).map_err(|e| e.to_string())
}
