//! Dictionary manager commands for the JS screens.
//!
//! All of them run off the UI thread: they read and write files. Results are
//! the JSON strings `frontend::Library` builds.

use std::sync::Arc;

use plover_frontend::{files, Edit, Library, Theory};
use tauri::{AppHandle, State};

fn theory_of(id: &str) -> Result<Theory, String> {
    Theory::from_id(id).ok_or_else(|| format!("Unknown theory: {id}"))
}

#[tauri::command(async)]
pub fn dict_list(library: State<'_, Arc<Library>>, theory: String) -> Result<String, String> {
    library.list(theory_of(&theory)?)
}

#[tauri::command(async)]
pub fn dict_set_stack(library: State<'_, Arc<Library>>, theory: String, items: String, expected: String) -> Result<String, String> {
    library.set_stack(theory_of(&theory)?, &items, Some(&expected))
}

/// Opens the native dialog. The path comes from there, never from the page.
#[tauri::command(async)]
pub fn dict_add_file(app: AppHandle, library: State<'_, Arc<Library>>, theory: String) -> Result<Option<String>, String> {
    let theory = theory_of(&theory)?;
    match files::pick_dictionary(main_window(&app))? {
        Some(path) => library.add_picked(theory, &path).map(Some),
        None => Ok(None),
    }
}

#[cfg(windows)]
fn main_window(app: &AppHandle) -> isize {
    use tauri::Manager;
    app.get_webview_window("main").and_then(|w| w.hwnd().ok()).map_or(0, |h| h.0 as isize)
}

#[cfg(not(windows))]
fn main_window(_app: &AppHandle) -> isize {
    0
}

#[tauri::command(async)]
pub fn dict_create(library: State<'_, Arc<Library>>, theory: String) -> Result<String, String> {
    library.create(theory_of(&theory)?)
}

#[tauri::command(async)]
pub fn dict_duplicate(library: State<'_, Arc<Library>>, theory: String, file: String) -> Result<String, String> {
    library.duplicate(theory_of(&theory)?, &file)
}

#[tauri::command(async)]
pub fn dict_rename(library: State<'_, Arc<Library>>, theory: String, file: String, name: String) -> Result<String, String> {
    library.rename(theory_of(&theory)?, &file, &name)
}

#[tauri::command(async)]
pub fn dict_reveal(library: State<'_, Arc<Library>>, theory: String, file: String) -> Result<(), String> {
    files::reveal(&library.reveal_path(theory_of(&theory)?, &file)?)
}

#[tauri::command(async)]
pub fn dict_entries(library: State<'_, Arc<Library>>, theory: String, file: String, query: String, offset: u32, limit: u32) -> Result<String, String> {
    library.entries(theory_of(&theory)?, &file, &query, offset as usize, limit.clamp(1, 1000) as usize)
}

#[tauri::command]
pub fn dict_clear_cache(library: State<'_, Arc<Library>>) {
    library.clear_cache();
}

/// No `key`: add. No `stroke`: delete. Both: change. `expected` is the
/// translation the screen was showing.
#[tauri::command(async)]
pub fn dict_edit(
    library: State<'_, Arc<Library>>,
    theory: String,
    file: String,
    key: Option<String>,
    expected: Option<String>,
    stroke: Option<String>,
    translation: Option<String>,
) -> Result<String, String> {
    let expected = expected.as_deref().unwrap_or("");
    let edit = match (key.as_deref(), stroke.as_deref(), translation.as_deref()) {
        (None, Some(stroke), Some(translation)) => Edit::Add { stroke, translation },
        (Some(key), Some(stroke), Some(translation)) => Edit::Change { key, expected, stroke, translation },
        (Some(key), None, None) => Edit::Delete { key, expected },
        _ => return Err("Incomplete dictionary edit.".into()),
    };
    library.edit(theory_of(&theory)?, &file, edit)
}

/// A built-in module's tables for its editor (`search-engine.md` §7.3):
/// `{ file, about, editor, base, now, edits }`.
#[tauri::command(async)]
pub fn dict_tables(library: State<'_, Arc<Library>>, theory: String, file: String) -> Result<String, String> {
    library.tables(theory_of(&theory)?, &file)
}

/// Changes a built-in module's tables: `edits` is
/// `[{ path, value } | { path, remove: true }]`. `{ edits }`
#[tauri::command(async)]
pub fn dict_set_tables(library: State<'_, Arc<Library>>, theory: String, file: String, edits: String) -> Result<String, String> {
    library.set_tables(theory_of(&theory)?, &file, &edits)
}

// ---------- edit history (backend::overlay, search-engine.md §3) ----------

/// `{ file, total, rows: [{ file, id, batch, group, key, op, translation, before, after, baseBefore, at, note, undoes, undone, live }] }`
#[tauri::command(async)]
pub fn dict_history(library: State<'_, Arc<Library>>, theory: String, file: String, limit: Option<u32>) -> Result<String, String> {
    library.history(theory_of(&theory)?, &file, limit.unwrap_or(200).clamp(1, 5000) as usize)
}

/// Every dictionary of the theory on one timeline: `{ total, rows }`, rows as in `dict_history`.
#[tauri::command(async)]
pub fn dict_history_all(library: State<'_, Arc<Library>>, theory: String, limit: Option<u32>) -> Result<String, String> {
    library.history_all(theory_of(&theory)?, limit.unwrap_or(300).clamp(1, 5000) as usize)
}

/// One entry back to its file's value. `{ key, now, batch }`
#[tauri::command(async)]
pub fn dict_reset_entry(library: State<'_, Arc<Library>>, theory: String, file: String, stroke: String) -> Result<String, String> {
    library.reset_entry(theory_of(&theory)?, &file, &stroke)
}

/// Several entries back to their files' values, `[[file, stroke], …]`, one
/// batch per dictionary; all checked before any is written. `{ reset, files: [{ file, batch }] }`
#[tauri::command(async)]
pub fn dict_reset_entries(library: State<'_, Arc<Library>>, theory: String, entries: Vec<(String, String)>) -> Result<String, String> {
    library.reset_entries(theory_of(&theory)?, &entries)
}

/// Change everywhere: every outline that writes `from` writes `to`, in each
/// dictionary that can be edited; all checked before any is written. `{ changed, files: [{ file, batch }] }`
#[tauri::command(async)]
pub fn dict_change_everywhere(library: State<'_, Arc<Library>>, theory: String, from: String, to: String) -> Result<String, String> {
    library.change_everywhere(theory_of(&theory)?, &from, &to)
}

/// Undoes the newest edit not undone yet. `{ key, op }`
#[tauri::command(async)]
pub fn dict_undo(library: State<'_, Arc<Library>>, theory: String, file: String) -> Result<String, String> {
    library.undo(theory_of(&theory)?, &file)
}

/// Takes back the edits of `batches` (any, not only the newest). `{ reverted, batch }`
#[tauri::command(async)]
pub fn dict_revert(library: State<'_, Arc<Library>>, theory: String, file: String, batches: Vec<i64>) -> Result<String, String> {
    library.revert(theory_of(&theory)?, &file, &batches)
}

/// Takes back edits in several dictionaries, `[[file, [batch, …]], …]`; all
/// checked before any is written. `{ reverted, files: [{ file, batch }] }`
#[tauri::command(async)]
pub fn dict_revert_many(library: State<'_, Arc<Library>>, theory: String, files: Vec<(String, Vec<i64>)>) -> Result<String, String> {
    library.revert_many(theory_of(&theory)?, &files)
}

/// Reverts a sitting, found over the whole history (`file` null: every dictionary). `{ reverted, files: [{ file, batch }] }`
#[tauri::command(async)]
pub fn dict_revert_group(library: State<'_, Arc<Library>>, theory: String, file: Option<String>, group: usize) -> Result<String, String> {
    library.revert_group(theory_of(&theory)?, file.as_deref(), group)
}

/// Go back to here: every edit after line `id` reverted. `{ reverted, batch }`
#[tauri::command(async)]
pub fn dict_go_back(library: State<'_, Arc<Library>>, theory: String, file: String, id: i64) -> Result<String, String> {
    library.go_back(theory_of(&theory)?, &file, id)
}

/// Clean up (`dry`: only count). `{ lines, files, backup, problems }`
#[tauri::command(async)]
pub fn dict_cleanup(library: State<'_, Arc<Library>>, theory: String, file: Option<String>, dry: bool) -> Result<String, String> {
    library.cleanup(theory_of(&theory)?, file.as_deref(), dry)
}

/// Squash before here. `{ lines, kept, backup }`
#[tauri::command(async)]
pub fn dict_squash(library: State<'_, Arc<Library>>, theory: String, file: String, id: i64) -> Result<String, String> {
    library.squash(theory_of(&theory)?, &file, id)
}

/// Removed dictionaries that still have history: `[{ file, lines }]`
#[tauri::command(async)]
pub fn dict_removed(library: State<'_, Arc<Library>>, theory: String) -> Result<String, String> {
    Ok(library.removed(theory_of(&theory)?))
}

/// Forget a removed dictionary's history. `{ file, lines, backup }`
#[tauri::command(async)]
pub fn dict_forget(library: State<'_, Arc<Library>>, theory: String, file: String) -> Result<String, String> {
    library.forget(theory_of(&theory)?, &file)
}

/// The edit history backups, newest first: `[{ file, size, at }]`
#[tauri::command(async)]
pub fn dict_backups(library: State<'_, Arc<Library>>) -> Result<String, String> {
    Ok(library.backups())
}

/// Puts a backup's edits back. `{ file, lines }`
#[tauri::command(async)]
pub fn dict_backup_restore(library: State<'_, Arc<Library>>, file: String) -> Result<String, String> {
    library.restore_backup(&file)
}

/// Every edit of the dictionary dropped (undo brings them back). `{ file, dropped, batch }`
#[tauri::command(async)]
pub fn dict_restore(library: State<'_, Arc<Library>>, theory: String, file: String) -> Result<String, String> {
    library.restore_dict(theory_of(&theory)?, &file)
}

/// "Keep mine" for an edit whose file entry changed. `{ key }`
#[tauri::command(async)]
pub fn dict_keep(library: State<'_, Arc<Library>>, theory: String, file: String, stroke: String) -> Result<String, String> {
    library.keep_mine(theory_of(&theory)?, &file, &stroke)
}

// ---------- stock updates (git-history.md §7.5) ----------

/// Accept, reject or roll back a theory pack's update: `{ pack, decision, files }`.
#[tauri::command(async)]
pub fn stock_decide(library: State<'_, Arc<Library>>, pack: String, decision: String) -> Result<String, String> {
    library.stock_decide(&pack, &decision)
}

/// One stock file's update, entry by entry: `{ file, total, rows: [{ key, before, after }] }`.
#[tauri::command(async)]
pub fn stock_diff(library: State<'_, Arc<Library>>, file: String, limit: Option<u32>) -> Result<String, String> {
    library.stock_diff(&file, limit.unwrap_or(200).clamp(1, 5000) as usize)
}

/// `{ rows: [{ file, key, baseBefore, baseNow, mine }], redundant }`
#[tauri::command(async)]
pub fn dict_updates(library: State<'_, Arc<Library>>, theory: String) -> Result<String, String> {
    library.updates(theory_of(&theory)?)
}

/// Writes the dictionary with its edits to `userdata/exports/` and shows it
/// in the file manager. The path is made here, never taken from the page.
#[tauri::command(async)]
pub fn dict_export(library: State<'_, Arc<Library>>, theory: String, file: String) -> Result<String, String> {
    let theory = theory_of(&theory)?;
    let name = std::path::Path::new(&file).file_name().map_or_else(|| file.clone(), |n| n.to_string_lossy().into_owned());
    let folder = plover_frontend::userdata_folder(plover_frontend::find_dicts_folder().as_deref()).join("exports");
    std::fs::create_dir_all(&folder).map_err(|e| format!("Could not make {}: {e}", folder.display()))?;
    let path = folder.join(format!("{}-{name}", theory.id()));
    let done = library.export(theory, &file, &path)?;
    let _ = files::reveal(&path);
    Ok(done)
}
