//! The dictionary manager: each theory's stack, and the entries in its files.
//!
//! Changes are saved first, then swapped into the running engine, so the next
//! stroke uses them. Nothing here empties the engine: strokes keep working
//! while a file loads, and the undo history stays.
//!
//! The screens can only name files that are in a stack, in the theory's
//! folder, built in, or picked in the native file dialog.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use plover_api::files::path_key;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use plover_backend::dictionary::{DictionaryFile, Edit, Entry, JsonDictionary, ModalDictionary, Notation, Role};
use plover_backend::search::describe;
use plover_backend::overlay::{self, key_of, Change, NewCommit, Op, Status};
use plover_backend::json as reader;
use plover_backend::{lapwing, StackItem, Theory};

use crate::json::Object;
use crate::store::Store;
use crate::translator::Translator;

/// History groups edits into sittings: a new one after this long with no edit.
pub const SITTING_GAP_MS: i64 = 10 * 60 * 1000;

/// A dictionary's name in the edit history: `lapwing/lapwing-base.json`.
pub(crate) fn dict_id(theory: Theory, file: &str) -> String {
    format!("{}/{}", theory.id(), file)
}

/// The entries last listed. One file is kept, as they can be 150,000 rows.
struct Listed {
    path: PathBuf,
    /// The file's time and size, and the newest edit commit.
    stamp: (Option<(SystemTime, u64)>, i64),
    notation: Notation,
    /// Each entry, its status, its translation in lower case, and a
    /// command's or shortcut's label in lower case ("" for a word).
    entries: Vec<(Entry, Status, String, String)>,
}

/// History rows as JSON (`Library::history`).
struct HistoryRows {
    total: usize,
    rows: String,
    groups: String,
}

/// What [`Library::edit_commits`] works out: the commits, the revision
/// they belong after, and the last edit's key and mark (as `edit` returns).
struct EditPlan {
    at: i64,
    commits: Vec<NewCommit>,
    key: String,
    status: &'static str,
}

/// A file's entries with its edits on top (`backend::overlay`).
struct Merged {
    file: DictionaryFile,
    /// The file's own entries, by commit key.
    base: HashMap<String, String>,
    changes: Vec<Change>,
    rows: Vec<(Entry, Status)>,
}

/// An entry as it is in its file.
#[derive(Clone, Debug)]
pub struct Found {
    pub file: String,
    pub key: String,
    pub translation: String,
}

/// A change to a stack, with the stack on either side of it.
pub(crate) struct Altered<T> {
    pub(crate) value: T,
    pub(crate) before: Vec<StackItem>,
    pub(crate) after: Vec<StackItem>,
}

/// An error if `stack` is not the one the caller expected.
pub(crate) fn unchanged(stack: &[StackItem], expected: Option<&str>) -> Result<(), String> {
    let Some(expected) = expected else { return Ok(()) };
    match reader::parse(expected).ok().as_ref().and_then(StackItem::list_from_json) {
        Some(expected) if expected == stack => Ok(()),
        _ => Err("The stack changed since, so it was left as it is.".into()),
    }
}

pub struct Library {
    store: Arc<Store>,
    translator: Arc<Translator>,
    /// Files the user picked or removed this session, so Undo can put them back.
    known: Mutex<HashSet<(Theory, String)>>,
    /// Extra files removed from the stack this session, so folder scanning does not re-add them.
    dismissed: Mutex<HashSet<(Theory, String)>>,
    listed: Mutex<Option<Listed>>,
}

impl Library {
    pub fn new(store: Arc<Store>, translator: Arc<Translator>) -> Library {
        Library { store, translator, known: Mutex::new(HashSet::new()), dismissed: Mutex::new(HashSet::new()), listed: Mutex::new(None) }
    }

    /// Drops the cached entry list for the Dictionaries view so leaving the
    /// screen releases its memory immediately.
    pub fn clear_cache(&self) {
        *self.listed.lock().unwrap() = None;
    }

    fn folder(&self, theory: Theory) -> Result<PathBuf, String> {
        self.translator.folder().map(|root| root.join(theory.id())).ok_or_else(|| "No dictionaries folder found.".to_owned())
    }

    /// Scans direct child `.json` and `.modal` files in `folder` (`dicts/<theory>/`),
    /// appending newly discovered non-default files as disabled (`enabled: false`).
    fn sync_folder_extras(&self, theory: Theory, folder: &Path) -> Vec<StackItem> {
        let _files = self.translator.lock_files();
        let mut items = self.store.stack(theory);
        let dismissed = self.dismissed.lock().unwrap();
        let mut found = Vec::new();
        if let Ok(read) = std::fs::read_dir(folder) {
            for entry in read.flatten() {
                if !entry.path().is_file() {
                    continue;
                }
                let Ok(name) = entry.file_name().into_string() else { continue };
                if !matches!(kind_of(&name), "json" | "modal") {
                    continue;
                }
                if theory.default_dictionaries().iter().any(|d| d.eq_ignore_ascii_case(&name))
                    || items.iter().any(|i| i.file.eq_ignore_ascii_case(&name))
                    || dismissed.contains(&(theory, name.to_lowercase()))
                {
                    continue;
                }
                found.push(name);
            }
        }
        drop(dismissed);
        if !found.is_empty() {
            found.sort();
            for file in found {
                items.push(StackItem { file, enabled: false });
            }
            let _ = self.store.set_stack(theory, &items);
        }
        items
    }

    /// `{ theory, folder, custom, items: [{ file, name, kind, role, enabled, path, editable, own, count, error }], available: [file], defaults: [file], commands: [{ translation, label }] }`
    pub fn list(&self, theory: Theory) -> Result<String, String> {
        let folder = self.folder(theory)?;
        let items = self.sync_folder_extras(theory, &folder);
        let loaded = self.translator.loaded(theory);
        let rows: Vec<String> = items
            .iter()
            .map(|item| {
                let kind = kind_of(&item.file);
                let path = folder.join(&item.file);
                let builtin = lapwing::is_builtin(&item.file);
                let exists = builtin || path.exists();
                let starts_empty = item.file == "user.json" && !exists;
                let error = if !exists && !starts_empty { "File not found".to_owned() } else { loaded.note(&item.file) };
                // A user.json that is only edits has no file, but is loaded.
                let count = loaded.count(&item.file).or(starts_empty.then_some(0));
                Object::new()
                    .str("file", &item.file)
                    .str("name", &display_name(&item.file))
                    .str("kind", kind)
                    .str("role", Role::of(&item.file).id())
                    .bool("enabled", item.enabled)
                    .str("path", &if builtin { "Built in".to_owned() } else { path.display().to_string() })
                    .bool("editable", builtin || kind == "json" && (exists || starts_empty))
                    .bool("own", is_plain_name(&item.file) && !builtin && exists)
                    .raw("count", &count.map_or("null".to_owned(), |n| n.to_string()))
                    .str("error", &error)
                    .build()
            })
            .collect();
        let available = self.in_folder(theory, &folder).into_iter().filter(|f| !items.iter().any(|i| i.file.eq_ignore_ascii_case(f)));
        Ok(Object::new()
            .str("theory", theory.id())
            .str("folder", &folder.display().to_string())
            .bool("custom", items != theory.default_stack())
            .raw("items", &format!("[{}]", rows.join(",")))
            .raw("available", &crate::json::strings(available))
            .raw("defaults", &crate::json::strings(theory.default_dictionaries()))
            .raw("commands", &commands_json())
            .build())
    }

    /// Defaults, the built-in modules and the dictionaries lying in the
    /// theory's folder. Plover's stack has no modules by default: each can
    /// be added on its own (`search-engine.md` §5.2).
    fn in_folder(&self, theory: Theory, folder: &Path) -> Vec<String> {
        let mut files: Vec<String> = theory.default_dictionaries().iter().map(|&f| f.to_owned()).collect();
        files.extend(lapwing::BUILTINS.iter().filter(|b| !files.iter().any(|f| f == *b)).map(|b| (*b).to_owned()).collect::<Vec<_>>());
        if let Ok(read) = std::fs::read_dir(folder) {
            let mut found: Vec<String> = read
                .flatten()
                .filter(|e| e.path().is_file())
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|name| matches!(kind_of(name), "json" | "modal"))
                .filter(|name| !files.iter().any(|f| f.eq_ignore_ascii_case(name)))
                .collect();
            found.sort();
            files.extend(found);
        }
        files
    }

    /// Reads, changes and saves the stack under one lock, so changes made at
    /// the same time follow each other and none is lost. Every change to
    /// order, on/off or membership by a caller comes through here.
    pub(crate) fn alter_stack<T>(&self, theory: Theory, alter: impl FnOnce(&mut Vec<StackItem>) -> Result<T, String>) -> Result<Altered<T>, String> {
        let _files = self.translator.lock_files();
        let before = self.store.stack(theory);
        let mut after = before.clone();
        let value = alter(&mut after)?;
        let mut seen = HashSet::new();
        if let Some(item) = after.iter().find(|i| !seen.insert(i.file.to_lowercase())) {
            return Err(format!("{} is in the stack twice.", item.file));
        }
        self.store.set_stack(theory, &after)?;
        self.known.lock().unwrap().extend(before.iter().chain(&after).map(|i| (theory, i.file.clone())));
        {
            let mut dismissed = self.dismissed.lock().unwrap();
            for item in &before {
                if !after.iter().any(|a| a.file.eq_ignore_ascii_case(&item.file)) {
                    dismissed.insert((theory, item.file.to_lowercase()));
                }
            }
            for item in &after {
                dismissed.remove(&(theory, item.file.to_lowercase()));
            }
        }
        self.translator.sync_stack(theory, None, None);
        Ok(Altered { value, before, after })
    }

    /// Saves order, on/off and membership: `[{file, enabled}]`, top first.
    /// `expected` is the stack the caller was showing: if it isn't that any
    /// more, nothing is saved.
    pub fn set_stack(&self, theory: Theory, json: &str, expected: Option<&str>) -> Result<String, String> {
        let value = reader::parse(json).map_err(|e| e.to_string())?;
        let items = StackItem::list_from_json(&value).ok_or("Bad dictionary stack.")?;
        let folder = self.folder(theory)?;
        self.alter_stack(theory, |stack| {
            unchanged(stack, expected)?;
            let in_folder = self.in_folder(theory, &folder);
            let known = self.known.lock().unwrap();
            for item in &items {
                let allowed = stack.iter().any(|c| c.file == item.file)
                    || in_folder.contains(&item.file)
                    || known.contains(&(theory, item.file.clone()));
                if !allowed {
                    return Err(format!("{} has to be added with Add file first.", item.file));
                }
            }
            *stack = items;
            Ok(())
        })?;
        self.list(theory)
    }

    /// Puts a file from the native dialog at the top. Returns `{ file, list }`.
    pub fn add_picked(&self, theory: Theory, path: &Path) -> Result<String, String> {
        let added = self.include(theory, path)?;
        self.changed(theory, &added.value)
    }

    /// Puts a .json or .modal file at the top. Its value is the file as saved.
    pub(crate) fn include(&self, theory: Theory, path: &Path) -> Result<Altered<String>, String> {
        let folder = self.folder(theory)?;
        match kind_of(&path.to_string_lossy()) {
            "json" => JsonDictionary::load(path, theory.notation()).map(|_| ()).map_err(|e| e.to_string())?,
            "modal" => ModalDictionary::load(path, theory.notation()).map(|_| ()).map_err(|e| e.to_string())?,
            _ => return Err("Only .json and .modal dictionaries can be added.".into()),
        }
        // A file that is in the theory's folder is saved by name, so the stack
        // still works when the app's folder moves.
        let inside = match (path.parent().and_then(|p| p.canonicalize().ok()), folder.canonicalize().ok()) {
            (Some(parent), Some(folder)) => parent == folder,
            _ => false,
        };
        let file = if inside { display_name(&path.to_string_lossy()) } else { path.display().to_string() };
        self.alter_stack(theory, |stack| {
            if stack.iter().any(|i| i.file.eq_ignore_ascii_case(&file)) {
                return Err(format!("{} is already in the stack.", display_name(&file)));
            }
            stack.insert(0, StackItem { file: file.clone(), enabled: true });
            Ok(file)
        })
    }

    /// An empty dictionary in the theory's folder, at the top of the stack.
    pub fn create(&self, theory: Theory) -> Result<String, String> {
        let folder = self.folder(theory)?;
        let file;
        {
            let _files = self.translator.lock_files();
            let mut items = self.store.stack(theory);
            file = unused_name(&folder, &items, "new-dictionary", "json");
            let path = folder.join(&file);
            std::fs::create_dir_all(&folder).map_err(|e| cant("create", &file, e))?;
            DictionaryFile::default().save(&path).map_err(|e| cant("create", &file, e))?;
            items.insert(0, StackItem { file: file.clone(), enabled: true });
            if let Err(e) = self.store.set_stack(theory, &items) {
                let _ = std::fs::remove_file(&path); // made just above, still empty
                return Err(e);
            }
            self.translator.sync_stack(theory, None, None);
        }
        self.changed(theory, &file)
    }

    /// A copy in the theory's folder, just below the original.
    pub fn duplicate(&self, theory: Theory, file: &str) -> Result<String, String> {
        let folder = self.folder(theory)?;
        let copy;
        {
            let _files = self.translator.lock_files();
            let mut items = self.store.stack(theory);
            let i = position(&items, file)?;
            if lapwing::is_builtin(file) {
                return Err("Built-in dictionaries can't be copied.".into());
            }
            let name = display_name(file);
            let (stem, extension) = name.rsplit_once('.').unwrap_or((&name, "json"));
            copy = unused_name(&folder, &items, &format!("{stem}-copy"), extension);
            let path = folder.join(&copy);
            // A dictionary with edits is copied as it is used: the file with its
            // edits. So is a user.json with no file yet (empty).
            let source = folder.join(file);
            match self.merged(theory, file).ok().filter(|m| !m.changes.is_empty() || !source.exists()) {
                Some(m) => DictionaryFile::with_entries(&m.file, m.rows.into_iter().map(|(e, _)| (e.key, e.translation)))
                    .save(&path)
                    .map_err(|e| cant("copy", &name, e))?,
                None => {
                    std::fs::copy(&source, &path).map_err(|e| cant("copy", &name, e))?;
                }
            }
            items.insert(i + 1, StackItem { file: copy.clone(), enabled: items[i].enabled });
            if let Err(e) = self.store.set_stack(theory, &items) {
                let _ = std::fs::remove_file(&path); // the copy made just above
                return Err(e);
            }
            self.translator.sync_stack(theory, None, None);
        }
        self.changed(theory, &copy)
    }

    /// Renames a file that is in the theory's folder.
    pub fn rename(&self, theory: Theory, file: &str, to: &str) -> Result<String, String> {
        let folder = self.folder(theory)?;
        let mut to = to.trim().to_owned();
        if to.is_empty() || to.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']) || to.chars().any(char::is_control) {
            return Err("A file name can't be empty or contain < > : \" / \\ | ? *".into());
        }
        let extension = kind_of(file);
        if !matches!(extension, "json" | "modal") || !is_plain_name(file) {
            return Err("Only files in the theory's folder can be renamed here.".into());
        }
        if kind_of(&to) != extension {
            to = format!("{to}.{extension}");
        }
        {
            let _files = self.translator.lock_files();
            let mut items = self.store.stack(theory);
            let i = position(&items, file)?;
            let (from_path, to_path) = (folder.join(file), folder.join(&to));
            let taken = items.iter().enumerate().any(|(n, item)| n != i && item.file.eq_ignore_ascii_case(&to));
            // Only changing capitals finds the file itself, where capitals don't count.
            let itself = to.eq_ignore_ascii_case(file) && path_key(&to_path) == path_key(&from_path);
            if taken || (to_path.exists() && !itself) {
                return Err(format!("There is already a {to}."));
            }
            std::fs::rename(&from_path, &to_path).map_err(|e| cant("rename", file, e))?;
            items[i].file = to.clone();
            if let Err(e) = self.store.set_stack(theory, &items) {
                let _ = std::fs::rename(&to_path, &from_path);
                return Err(e);
            }
            self.dismissed.lock().unwrap().remove(&(theory, to.to_lowercase()));
            // The edits follow the file.
            if let Err(e) = self.store.overlay().rename_dict(&dict_id(theory, file), &dict_id(theory, &to)) {
                let _ = std::fs::rename(&to_path, &from_path);
                items[i].file = file.to_owned();
                let _ = self.store.set_stack(theory, &items);
                return Err(e);
            }
            self.translator.sync_stack(theory, None, None);
        }
        self.changed(theory, &to)
    }

    fn changed(&self, theory: Theory, file: &str) -> Result<String, String> {
        Ok(Object::new().str("file", file).raw("list", &self.list(theory)?).build())
    }

    /// The path of a file in the stack, for "Reveal in file manager".
    pub fn path_of(&self, theory: Theory, file: &str) -> Result<PathBuf, String> {
        position(&self.store.stack(theory), file)?;
        let path = self.folder(theory)?.join(file);
        // A built-in module reads its upstream .py file when it is there.
        if lapwing::is_builtin(file) && !path.exists() {
            return Err(format!("{file} has no file here: the copy in the stock pack (packs/lapwing.db) is used."));
        }
        Ok(path)
    }

    /// The path of a file in the stack, for "Reveal in file manager".
    /// Creates an empty `user.json` on disk if it is in the stack and missing.
    pub fn reveal_path(&self, theory: Theory, file: &str) -> Result<PathBuf, String> {
        let path = self.path_of(theory, file)?;
        if file == "user.json" && !path.exists() {
            let _files = self.translator.lock_files();
            if !path.exists() {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| cant("create", file, e))?;
                }
                DictionaryFile::default().save(&path).map_err(|e| cant("create", file, e))?;
            }
        }
        Ok(path)
    }

    /// The entry for `stroke`: in `file`, else in the highest loaded
    /// dictionary that has one. A key that isn't steno is only itself, and
    /// needs `file`: the engine doesn't load those.
    pub fn find(&self, theory: Theory, file: Option<&str>, stroke: &str) -> Result<Found, String> {
        let outline = (!stroke.is_empty()).then(|| theory.notation().parse(&stroke.to_uppercase())).flatten();
        let file = match file {
            Some(file) => file.to_owned(),
            None => {
                let outline = outline.as_ref().ok_or_else(|| {
                    format!("{stroke} is not valid steno. To change or delete a key like that, name its dictionary with --in <dict>.")
                })?;
                self.translator.holder(theory, outline).ok_or_else(|| format!("{stroke} is not an entry in the dictionaries that are on."))?
            }
        };
        if !editable(&file) {
            return Err(format!("{} is read-only.", display_name(&file)));
        }
        let missing = || format!("{stroke} is not in {}.", display_name(&file));
        let merged = self.merged(theory, &file).map_err(|_| missing())?;
        let asked = |e: &Entry| if outline.is_some() { e.outline == outline } else { e.key == stroke };
        let (entry, _) = merged.rows.into_iter().rev().find(|(e, _)| asked(e)).ok_or_else(missing)?;
        Ok(Found { file, key: entry.key, translation: entry.translation })
    }

    /// One page of entries, best matches first when filtering:
    /// `{ total, matched, rows: [{ key, translation, valid, shadowedBy, status, kind, label, note }] }`.
    pub fn entries(&self, theory: Theory, file: &str, query: &str, offset: usize, limit: usize) -> Result<String, String> {
        if !editable(file) {
            return Err("Only .json dictionaries and built-in modules have entries to list.".into());
        }
        let builtin = lapwing::is_builtin(file);
        // A built-in module has no file: its entries change only with its edits.
        let path = if builtin { position(&self.store.stack(theory), file).map(|_| PathBuf::from(file))? } else { self.path_of(theory, file)? };
        let mut slot = self.listed.lock().unwrap();
        let commits = self.store.overlay().revision(&dict_id(theory, file));
        if file == "user.json" && !path.exists() && commits == 0 {
            return Ok(Object::new().num("total", 0).num("matched", 0).raw("rows", "[]").build());
        }
        let on_disk = if !builtin && path.exists() {
            Some(std::fs::metadata(&path).and_then(|m| Ok((m.modified()?, m.len()))).map_err(|e| cant("read", file, e))?)
        } else {
            None
        };
        let stamp = (on_disk, commits);
        let notation = theory.notation();
        if !slot.as_ref().is_some_and(|l| l.path == path && l.stamp == stamp && l.notation == notation) {
            *slot = None; // free the last one before reading the next
            let entries = self
                .merged(theory, file)?
                .rows
                .into_iter()
                .map(|(e, status)| {
                    let lower = e.translation.to_lowercase();
                    // The table shows a command or shortcut by its label: find it by that too.
                    let (kind, label) = describe(&e.translation);
                    let label = if matches!(kind, plover_backend::search::Kind::Command | plover_backend::search::Kind::Shortcut) { label.to_lowercase() } else { String::new() };
                    (e, status, lower, label)
                })
                .collect();
            *slot = Some(Listed { path, stamp, notation, entries });
        }
        let all = &slot.as_ref().ok_or("No entries.")?.entries;

        let typed = query.trim();
        let (word, stroke) = (typed.to_lowercase(), typed.to_uppercase());
        // Capitals are steno; small letters are a word, but still find strokes.
        let steno_first = !typed.chars().any(char::is_lowercase);
        let mut matches: Vec<(u8, usize)> = all
            .iter()
            .enumerate()
            .filter_map(|(i, (entry, _, lower, label))| {
                if typed.is_empty() {
                    return Some((0, i));
                }
                let by_key = if entry.key == stroke {
                    Some(if steno_first { 0 } else { 2 })
                } else if entry.key.starts_with(&stroke) {
                    Some(if steno_first { 1 } else { 4 })
                } else if entry.key.contains(&stroke) {
                    Some(5)
                } else {
                    None
                };
                let text_rank = |text: &str| {
                    if text == word {
                        Some(1)
                    } else if text.starts_with(&word) {
                        Some(2)
                    } else if text.contains(&word) {
                        Some(3)
                    } else {
                        None
                    }
                };
                let by_word = text_rank(lower);
                let by_label = if label.is_empty() { None } else { text_rank(label) };
                by_key.into_iter().chain(by_word).chain(by_label).min().map(|rank| (rank, i))
            })
            .collect();
        if !typed.is_empty() {
            matches.sort_unstable();
        }
        let page: Vec<&(Entry, Status, String, String)> = matches.iter().skip(offset).take(limit).map(|&(_, i)| &all[i]).collect();
        let outlines: Vec<_> = page.iter().map(|(e, ..)| e.outline.as_deref()).collect();
        let shadows = self.translator.shadows(theory, file, &outlines);
        // The note of each entry's newest edit, shown beside the row like a
        // comment. The app's own (undo, keep mine) are left to History.
        let commits = self.store.overlay().all(&dict_id(theory, file));
        let mut notes: HashMap<&str, &str> = HashMap::new();
        for c in overlay::active(&commits).into_iter().rev() {
            notes.entry(c.key.as_str()).or_insert(c.note.as_str());
        }
        let note_of = |e: &Entry| notes.get(key_of(e).as_str()).copied().filter(|n| !matches!(*n, "" | "undo" | "undo restore" | "keep mine")).unwrap_or("");
        let rows: Vec<String> = page
            .iter()
            .zip(shadows)
            .map(|((entry, status, ..), shadow)| {
                let (kind, label) = describe(&entry.translation);
                Object::new()
                    .str("key", &entry.key)
                    .str("translation", &entry.translation)
                    .bool("valid", entry.outline.is_some())
                    .str("shadowedBy", &shadow)
                    .str("status", status.id())
                    .str("kind", kind.id())
                    .str("label", &label)
                    .str("note", note_of(entry))
                    .build()
            })
            .collect();
        Ok(Object::new().num("total", all.len()).num("matched", matches.len()).raw("rows", &format!("[{}]", rows.join(","))).build())
    }

    /// Adds, changes or deletes one entry. The file is never written: the
    /// edit is a commit (`backend::overlay`). When this returns, it is saved
    /// and the next stroke uses it. Returns `{ key, shadowedBy, status, batch }`:
    /// `status` is the entry's mark now (`changed`, `added`, or "" when it is
    /// as the file says, as after editing it back); `batch` the edit's own
    /// batch, for a revert (0: nothing changed).
    pub fn edit(&self, theory: Theory, file: &str, edit: Edit<'_>) -> Result<String, String> {
        let _files = self.translator.lock_files();
        let plan = self.edit_commits(theory, file, &[edit])?;
        let batch = if plan.commits.is_empty() { 0 } else { self.commit(theory, file, &plan.commits)?.first().copied().unwrap_or(0) };
        let outline = if plan.key.is_empty() { None } else { theory.notation().parse(&plan.key) };
        let shadow = self.translator.shadows(theory, file, &[outline.as_deref()]).pop().unwrap_or_default();
        Ok(Object::new().str("key", &plan.key).str("shadowedBy", &shadow).str("status", plan.status).num("batch", batch).build())
    }

    /// The commits that make `edits` in `file`, one after another, worked
    /// out on the merged entries with the file's edit rules (taken, stale,
    /// not steno), and the revision they were worked out at. Nothing is
    /// written. The caller holds the files lock.
    fn edit_commits(&self, theory: Theory, file: &str, edits: &[Edit<'_>]) -> Result<EditPlan, String> {
        if !editable(file) {
            return Err("This dictionary is read-only.".into());
        }
        let notation = theory.notation();
        let merged = self.merged(theory, file)?;
        let at = self.store.overlay().revision(&dict_id(theory, file));
        let before: HashMap<String, &str> = merged.rows.iter().map(|(e, _)| (key_of(e), e.translation.as_str())).collect();
        let mut work = DictionaryFile::with_entries(&merged.file, merged.rows.iter().map(|(e, _)| (e.key.clone(), e.translation.clone())));
        let mut key = None;
        for edit in edits {
            key = work.apply(*edit, notation).map_err(|e| e.to_string())?;
        }
        let after_entries = work.entries(notation);
        let after: HashMap<String, &str> = after_entries.iter().map(|e| (key_of(e), e.translation.as_str())).collect();
        let mut keys: Vec<&String> = before.keys().chain(after.keys()).filter(|k| before.get(*k) != after.get(*k)).collect();
        keys.sort();
        keys.dedup();
        let commits: Vec<NewCommit> = keys
            .into_iter()
            .map(|k| {
                let (now, base) = (after.get(k).copied(), merged.base.get(k).map(String::as_str));
                let op = if now == base { Op::Reset } else if now.is_some() { Op::Set } else { Op::Delete };
                NewCommit::new(k, op, now.filter(|_| op == Op::Set), base)
            })
            .collect();
        let key = key.unwrap_or_default();
        let commit_key = Library::key_for(theory, &key);
        let status = match (after.get(&commit_key).copied(), merged.base.get(&commit_key).map(String::as_str)) {
            (now, base) if now == base => "",
            (_, None) => "added",
            _ => "changed",
        };
        Ok(EditPlan { at, commits, key, status })
    }

    /// **Change everywhere** (the Advanced editor): every outline that writes
    /// `from` exactly, in each dictionary of the stack that can be edited,
    /// writes `to`. The outlines are the engine's, as the editor lists them
    /// (`Translator::word_files`). Every dictionary is checked before any is
    /// written: one refused, none changed. One batch per dictionary.
    /// Returns `{ changed, files: [{ file, batch }] }`.
    pub fn change_everywhere(&self, theory: Theory, from: &str, to: &str) -> Result<String, String> {
        if to.trim().is_empty() {
            return Err("Type what the outlines should write.".into());
        }
        if from == to {
            return Err(format!("Its outlines write {to} already."));
        }
        let _files = self.translator.lock_files();
        let mut by_file: Vec<(String, Vec<String>)> = Vec::new();
        for (file, outline) in self.translator.word_files(theory, from)?.into_iter().filter(|(f, _)| editable(f)) {
            match by_file.iter_mut().find(|(f, _)| *f == file) {
                Some((_, outlines)) => outlines.push(outline),
                None => by_file.push((file, vec![outline])),
            }
        }
        if by_file.is_empty() {
            return Err(format!("No outline that can be edited writes {from}."));
        }
        // Every file first: one refused, none written.
        let planned: Vec<(String, i64, Vec<NewCommit>)> = by_file
            .iter()
            .map(|(f, outlines)| {
                let edits: Vec<Edit<'_>> = outlines.iter().map(|o| Edit::Change { key: o, expected: from, stroke: o, translation: to }).collect();
                self.edit_commits(theory, f, &edits).map(|p| (f.clone(), p.at, p.commits)).map_err(|e| format!("{}: {e}", display_name(f)))
            })
            .collect::<Result<_, _>>()?;
        let (changed, files) = self.write_planned(theory, planned)?;
        Ok(Object::new().num("changed", changed).raw("files", &files).build())
    }

    /// Writes commits worked out for several dictionaries, each at the
    /// revision it was worked out at; a dictionary with none is skipped.
    /// In one transaction: every dictionary written, or none. How many
    /// commits, and `[{ file, batch }]` for a revert of each. The caller
    /// holds the files lock.
    fn write_planned(&self, theory: Theory, planned: Vec<(String, i64, Vec<NewCommit>)>) -> Result<(usize, String), String> {
        let planned: Vec<_> = planned.into_iter().filter(|(_, _, c)| !c.is_empty()).collect();
        let ids: Vec<String> = planned.iter().map(|(f, _, _)| dict_id(theory, f)).collect();
        let each: Vec<(&str, Option<i64>, &[NewCommit])> = planned.iter().zip(&ids).map(|((_, at, c), id)| (id.as_str(), Some(*at), c.as_slice())).collect();
        let written = self.store.overlay().append_many(&each)?;
        let mut done = Vec::new();
        for ((f, _, commits), ids) in planned.iter().zip(written) {
            self.committed(theory, f, commits);
            done.push(Object::new().str("file", f).num("batch", ids.first().copied().unwrap_or(0)).build());
        }
        let count = planned.iter().map(|(_, _, c)| c.len()).sum();
        Ok((count, format!("[{}]", done.join(","))))
    }

    /// A file's entries with its edits on top. A missing `user.json` is empty.
    /// A built-in module's base is everything its rules write.
    fn merged(&self, theory: Theory, file: &str) -> Result<Merged, String> {
        if !editable(file) {
            return Err(format!("{} is read-only.", display_name(file)));
        }
        let changes = overlay::changes(&self.store.overlay().all(&dict_id(theory, file)));
        let data = if let Some(rule) = self.rule_with_tables(theory, file, &changes)? {
            let written = rule.entries().map(|(o, t)| (plover_backend::dictionary::outline_text(o), t.to_owned()));
            DictionaryFile::with_entries(&DictionaryFile::default(), written)
        } else {
            self.file_data(theory, file)?
        };
        let notation = theory.notation();
        let mut entries = data.entries(notation);
        // As the engine reads it: on a Mac, the files' editing keys in the Mac form.
        if plover_backend::mac_keys::ON_MAC && kind_of(file) == "json" {
            for e in entries.iter_mut() {
                if let Some(mac) = plover_backend::mac_keys::mac_form(&e.translation) {
                    e.translation = mac;
                }
            }
        }
        let mut base: HashMap<String, String> = entries.iter().map(|e| (key_of(e), e.translation.clone())).collect();
        // A table edit's base is its value in the tables read from the .py file.
        for c in changes.iter().filter(|c| lapwing::is_table_key(&c.key)) {
            if let Some(value) = lapwing::table_base(file, &c.key) {
                base.insert(c.key.clone(), value);
            }
        }
        let rows = overlay::merge(entries, &changes, notation);
        Ok(Merged { file: data, base, changes, rows })
    }

    /// A built-in module in the stack with its table edits on (its rules
    /// write from those tables), or `None` for a file.
    fn rule_with_tables(&self, theory: Theory, file: &str, changes: &[Change]) -> Result<Option<lapwing::RuleDictionary>, String> {
        let Some(mut rule) = lapwing::builtin(file) else { return Ok(None) };
        position(&self.store.stack(theory), file)?;
        for c in changes.iter().filter(|c| lapwing::is_table_key(&c.key)) {
            let _ = rule.set_table(&c.key, c.value.as_deref());
        }
        Ok(Some(rule))
    }

    /// A built-in module's tables for its editor (`search-engine.md` §7.3):
    /// `{ file, about, editor, base, now, edits: [key] }`. `base` is the
    /// tables as built in, `now` with the table edits, `edits` the commit
    /// keys of the table edits in force (`@["symbols","FR",1]`).
    pub fn tables(&self, theory: Theory, file: &str) -> Result<String, String> {
        let changes = overlay::changes(&self.store.overlay().all(&dict_id(theory, file)));
        let rule = self.rule_with_tables(theory, file, &changes)?.ok_or_else(|| format!("{} has no tables: only built-in modules do.", display_name(file)))?;
        let (base, now) = rule.table_values();
        let about = base.get("about").and_then(|v| v.as_str()).unwrap_or("").to_owned();
        let edits = changes.iter().filter(|c| lapwing::is_table_key(&c.key)).map(|c| c.key.as_str());
        Ok(Object::new()
            .str("file", file)
            .str("about", &about)
            .raw("editor", lapwing::editor_json(file).unwrap_or("{}"))
            .raw("base", &base.to_json())
            .raw("now", &now.to_json())
            .raw("edits", &crate::json::strings(edits))
            .build())
    }

    /// Changes a built-in module's tables. `edits` is
    /// `[{ path: [...], value: <json> }]`, or `{ path, remove: true }` to
    /// take a row out (a row moved to other keys is one removed and one
    /// set). One commit each, undone together; a value as built in resets
    /// it. Refused if the tables can't take it, or if it changes the text
    /// of a symbol or command (`search-engine.md` §6.2). Returns `{ edits }`.
    pub fn set_tables(&self, theory: Theory, file: &str, edits: &str) -> Result<String, String> {
        let parsed = reader::parse(edits).map_err(|e| format!("Table edits: {e}"))?;
        let reader::Value::Array(list) = parsed else { return Err("Table edits are a list.".into()) };
        let _files = self.translator.lock_files();
        let changes = overlay::changes(&self.store.overlay().all(&dict_id(theory, file)));
        let mut rule = self.rule_with_tables(theory, file, &changes)?.ok_or_else(|| format!("{} has no tables.", display_name(file)))?;
        let mut made = Vec::new();
        for edit in &list {
            let Some(reader::Value::Array(path)) = edit.get("path") else { return Err("A table edit has a path.".into()) };
            let key = lapwing::table_key(path);
            let value = if edit.get("remove").and_then(|v| v.as_bool()) == Some(true) {
                None
            } else {
                Some(edit.get("value").ok_or("A table edit has a value or remove.")?.to_json())
            };
            rule.set_table(&key, value.as_deref())?;
            let base = lapwing::table_base(file, &key);
            let op = if value == base { Op::Reset } else if value.is_some() { Op::Set } else { Op::Delete };
            made.push((key, op, value, base));
        }
        let commits: Vec<NewCommit> = made.iter().map(|(k, op, v, b)| NewCommit::new(k, *op, v.as_deref().filter(|_| *op == Op::Set), b.as_deref())).collect();
        if !commits.is_empty() {
            self.commit(theory, file, &commits)?;
        }
        Ok(Object::new().raw("edits", &crate::json::strings(made.iter().map(|(k, ..)| k.as_str()))).build())
    }

    /// A `.json` file as it is on disk. A missing `user.json` is empty.
    fn file_data(&self, theory: Theory, file: &str) -> Result<DictionaryFile, String> {
        let path = self.path_of(theory, file)?;
        let data = if path.exists() {
            DictionaryFile::read(&path).map_err(|e| e.to_string())?
        } else if file == "user.json" {
            DictionaryFile::default()
        } else {
            return Err(format!("{} is not there any more.", display_name(file)));
        };
        Ok(data)
    }

    /// The commit key for a typed stroke, or the key itself if it isn't steno.
    fn key_for(theory: Theory, stroke: &str) -> String {
        let typed = stroke.split_whitespace().collect::<Vec<_>>().join("/");
        theory.notation().parse(&typed.to_uppercase()).map_or(typed, |o| plover_backend::dictionary::outline_text(&o))
    }

    /// Appends commits; the next stroke uses them. The caller holds the files lock.
    fn commit(&self, theory: Theory, file: &str, commits: &[NewCommit]) -> Result<Vec<i64>, String> {
        self.commit_at(theory, file, None, commits)
    }

    /// [`Library::commit`], refused when the history moved since revision `at`.
    fn commit_at(&self, theory: Theory, file: &str, at: Option<i64>, commits: &[NewCommit]) -> Result<Vec<i64>, String> {
        let ids = self.store.overlay().append_at(&dict_id(theory, file), at, commits)?;
        self.committed(theory, file, commits);
        Ok(ids)
    }

    /// After `commits` of `file` are written: the list and the engine follow.
    fn committed(&self, theory: Theory, file: &str, commits: &[NewCommit]) {
        *self.listed.lock().unwrap() = None;
        // The outlines changed, for Advanced Search to patch its index. A
        // whole-file restore changes everything: it is built again.
        let notation = theory.notation();
        let edited: Option<Vec<_>> = commits.iter().map(|c| (c.op != Op::ResetDict).then(|| notation.parse(&c.key)).flatten()).collect();
        self.translator.sync_stack(theory, Some(file), edited.as_deref());
    }

    /// The edit history, newest first:
    /// `{ file, total, rows: [{ id, batch, group, key, op, translation, before, after,
    /// baseBefore, at, note, undoes, undone, live, dropped, redoable }], groups }`.
    /// `before` and `after` are the entry as it was then (null: not there).
    /// `group` numbers sittings, a new one after [`SITTING_GAP_MS`] with no
    /// edit, oldest 0. A line is live, `undone` (reverted), `dropped` (by a
    /// restore in force) or an undo line (`undoes`), `redoable` or not
    /// (`git-history.md` §6.1). `groups`: each sitting shown, counted over
    /// the whole history: `[{ group, edits, files, live }]`.
    pub fn history(&self, theory: Theory, file: &str, limit: usize) -> Result<String, String> {
        position(&self.store.stack(theory), file)?;
        let h = self.history_rows(theory, &[file.to_owned()], limit);
        Ok(Object::new().str("file", file).num("total", h.total).raw("rows", &h.rows).raw("groups", &h.groups).build())
    }

    /// Every dictionary's edits of the theory on one timeline, newest first,
    /// grouped by sitting across them: `{ total, rows, files: [{ file, total }] }`,
    /// rows as in [`Library::history`] with the `file` of each; `files` counts
    /// each dictionary's commits, in stack order. `stock`: the stock updates
    /// of the theory's pack and the shared one (`stock::notices`).
    pub fn history_all(&self, theory: Theory, limit: usize) -> Result<String, String> {
        let files: Vec<String> = self.store.stack(theory).iter().filter(|i| editable(&i.file)).map(|i| i.file.clone()).collect();
        let h = self.history_rows(theory, &files, limit);
        let counts: Vec<String> = files
            .iter()
            .map(|f| Object::new().str("file", f).num("total", self.store.overlay().all(&dict_id(theory, f)).len()).build())
            .collect();
        let stock = crate::stock::notices(&self.store.overlay(), theory.id());
        let removed = self.removed_histories(theory).len();
        Ok(Object::new()
            .num("total", h.total)
            .raw("rows", &h.rows)
            .raw("groups", &h.groups)
            .raw("files", &format!("[{}]", counts.join(",")))
            .raw("stock", &stock)
            .num("removed", removed)
            .build())
    }

    // ---------- stock updates (git-history.md §7.5) ----------

    fn stock_folders(&self) -> Result<(PathBuf, PathBuf), String> {
        let packs = crate::stock::packs_folder().ok_or("No packs folder found: the stock dictionaries ship in packs/.")?;
        let dicts = self.translator.folder().ok_or("No dictionaries folder found.")?;
        Ok((packs, dicts))
    }

    /// A pack's update: `accept`, `reject` or `rollback` (`stock`). The
    /// dictionaries load again after a file changed. Returns `{ pack, decision, files }`.
    pub fn stock_decide(&self, pack: &str, decision: &str) -> Result<String, String> {
        let _files = self.translator.lock_files();
        let (packs, dicts) = self.stock_folders()?;
        let overlay = self.store.overlay();
        let files = match decision {
            "accept" => crate::stock::accept(&packs, &dicts, &overlay, pack)?,
            "reject" => crate::stock::reject(&packs, &overlay, pack)?,
            "rollback" => crate::stock::rollback(&dicts, &overlay, pack)?,
            _ => return Err(format!("{decision}: accept, reject or rollback.")),
        };
        *self.listed.lock().unwrap() = None;
        if decision != "reject" {
            // Nothing loaded yet (standalone): the next command loads it.
            let _ = self.translator.reload();
        }
        Ok(Object::new().str("pack", pack).str("decision", decision).num("files", files).build())
    }

    /// Unpacks now, as on start (`stock::unpack`): missing stock files are
    /// written, updates offered. Returns what went wrong.
    pub fn stock_unpack(&self) -> Result<Vec<String>, String> {
        let _files = self.translator.lock_files();
        let (packs, dicts) = self.stock_folders()?;
        crate::stock::prune_excluded(&self.store, &dicts);
        let mut problems = crate::stock::unpack(&packs, &dicts, &self.store.overlay());
        problems.extend(crate::stock::ensure_user_dicts(&self.store, &dicts));
        *self.listed.lock().unwrap() = None;
        let _ = self.translator.reload();
        Ok(problems)
    }

    /// One stock file's update, entry by entry (`stock::diff`).
    pub fn stock_diff(&self, dict_id: &str, limit: usize) -> Result<String, String> {
        let (packs, dicts) = self.stock_folders()?;
        crate::stock::diff(&packs, &dicts, &self.store.overlay(), dict_id, limit)
    }

    /// Each pack and its files (`stock::status`).
    pub fn stock_status(&self) -> String {
        crate::stock::status(crate::stock::packs_folder().as_deref(), self.translator.folder().as_deref(), &self.store.overlay())
    }

    /// The commits of `files` on one timeline, oldest first, each with its
    /// step and whether it was undone, and each one's sitting.
    fn timeline<'a>(&self, theory: Theory, files: &'a [String]) -> (Vec<(&'a str, overlay::Commit, overlay::Step, bool)>, Vec<usize>) {
        // Steps are worked out per dictionary.
        let mut merged = Vec::new();
        for file in files {
            let all = self.store.overlay().all(&dict_id(theory, file));
            let undone: HashSet<i64> = all.iter().filter_map(|c| c.undoes).collect();
            for (c, step) in all.iter().zip(overlay::steps(&all)) {
                let was_undone = undone.contains(&c.id);
                merged.push((file.as_str(), c.clone(), step, was_undone));
            }
        }
        merged.sort_by_key(|(_, c, ..)| c.id); // ids grow across every dictionary
        let commits: Vec<_> = merged.iter().map(|(_, c, ..)| c.clone()).collect();
        let groups = overlay::sessions(&commits, SITTING_GAP_MS);
        (merged, groups)
    }

    /// The commits of `files` as History rows (a JSON array), newest first,
    /// how many there are in all, and the sittings shown.
    fn history_rows(&self, theory: Theory, files: &[String], limit: usize) -> HistoryRows {
        let (merged, groups) = self.timeline(theory, files);
        let rows: Vec<String> = (0..merged.len())
            .rev()
            .take(limit)
            .map(|i| {
                let (file, c, step, undone) = &merged[i];
                Object::new()
                    .str("file", file)
                    .num("id", c.id)
                    .num("batch", c.batch)
                    .num("group", groups[i])
                    .str("key", &c.key)
                    .str("op", c.op.id())
                    .raw("translation", &json_opt(c.translation.as_deref()))
                    .raw("before", &json_opt(step.before.as_deref()))
                    .raw("after", &json_opt(step.after.as_deref()))
                    .raw("baseBefore", &json_opt(c.base_before.as_deref()))
                    .num("at", c.created_at)
                    .str("note", &c.note)
                    .raw("undoes", &c.undoes.map_or("null".to_owned(), |i| i.to_string()))
                    .bool("undone", *undone)
                    .bool("live", step.live)
                    .bool("dropped", step.dropped)
                    .bool("redoable", step.redoable)
                    .build()
            })
            .collect();
        // The sittings shown, counted over all their lines, shown or not.
        let shown: HashSet<usize> = (0..merged.len()).rev().take(limit).map(|i| groups[i]).collect();
        let mut summary: Vec<(usize, HashSet<(&str, i64)>, HashSet<&str>, usize)> = Vec::new();
        for (i, (file, c, step, _)) in merged.iter().enumerate().filter(|(i, _)| shown.contains(&groups[*i])) {
            if summary.last().is_none_or(|s| s.0 != groups[i]) {
                summary.push((groups[i], HashSet::new(), HashSet::new(), 0));
            }
            let s = summary.last_mut().unwrap();
            s.1.insert((file, c.batch));
            s.2.insert(file);
            s.3 += usize::from(step.live);
        }
        let groups_json: Vec<String> = summary
            .iter()
            .rev()
            .map(|(g, edits, files, live)| Object::new().num("group", *g).num("edits", edits.len()).num("files", files.len()).num("live", *live).build())
            .collect();
        HistoryRows { total: merged.len(), rows: format!("[{}]", rows.join(",")), groups: format!("[{}]", groups_json.join(",")) }
    }

    /// Takes back the edits of `batches` (any, not only the newest): each
    /// entry goes back to what it would be without them. Reverting an undo or
    /// a revert does its edits again. Refused when an entry was edited again
    /// since. Returns `{ reverted, batch }`: how many entries, and the
    /// revert's own batch (reverting it takes the revert back).
    pub fn revert(&self, theory: Theory, file: &str, batches: &[i64]) -> Result<String, String> {
        let _files = self.translator.lock_files();
        self.revert_with(theory, file, batches, "revert")
    }

    /// [`Library::revert`] with its history note. The caller holds the files lock.
    fn revert_with(&self, theory: Theory, file: &str, batches: &[i64], note: &str) -> Result<String, String> {
        let (at, commits) = self.revert_commits(theory, file, batches, note)?;
        let n = commits.len();
        let ids = self.commit_at(theory, file, Some(at), &commits)?;
        Ok(Object::new().num("reverted", n).num("batch", ids.first().copied().unwrap_or(0)).build())
    }

    /// The commits that revert `batches` of `file`, and the revision they were worked out at.
    fn revert_commits(&self, theory: Theory, file: &str, batches: &[i64], note: &str) -> Result<(i64, Vec<NewCommit>), String> {
        let merged = self.merged(theory, file)?;
        let id = dict_id(theory, file);
        let at = self.store.overlay().revision(&id);
        let all = self.store.overlay().all(&id);
        let commits = overlay::revert(&all, batches, |k| merged.base.get(k).cloned(), note).map_err(|b| match b {
            overlay::Blocked::Nothing => "Nothing to revert: those edits are undone or done again already.".to_owned(),
            overlay::Blocked::Later { key, id, .. } => format!("{key} was edited again since (edit #{id}): revert that first."),
            overlay::Blocked::Restored { id, .. } => format!("{} was restored to its file since (edit #{id}): undo that first.", display_name(file)),
        })?;
        Ok((at, commits))
    }

    /// Reverts every edit of a sitting that still counts (`group` as History
    /// numbers them over `file`, or over every dictionary for `None`), found
    /// over the whole history, not only the rows shown. Every dictionary is
    /// checked before any is written. Returns `{ reverted, files: [{ file, batch }] }`.
    pub fn revert_group(&self, theory: Theory, file: Option<&str>, group: usize) -> Result<String, String> {
        let _files = self.translator.lock_files();
        let files = self.tidy_files(theory, file)?;
        let (merged, groups) = self.timeline(theory, &files);
        let mut by_file: Vec<(&str, Vec<i64>)> = Vec::new();
        for (i, (f, c, step, _)) in merged.iter().enumerate() {
            if groups[i] != group || !step.live {
                continue;
            }
            match by_file.iter_mut().find(|(g, _)| g == f) {
                Some((_, batches)) if !batches.contains(&c.batch) => batches.push(c.batch),
                Some(_) => {}
                None => by_file.push((f, vec![c.batch])),
            }
        }
        if by_file.is_empty() {
            return Err("Nothing in that sitting still counts: it is reverted already.".into());
        }
        let by_file: Vec<(String, Vec<i64>)> = by_file.into_iter().map(|(f, b)| (f.to_owned(), b)).collect();
        self.revert_planned(theory, &by_file)
    }

    /// Takes back edits in several dictionaries at once (History's chosen
    /// lines, or the Undo of a change made in several): `(file, batches)`
    /// each. Every dictionary is checked before any is written: one refused,
    /// none written. Returns `{ reverted, files: [{ file, batch }] }`; the
    /// `files` reverted the same way take it back.
    pub fn revert_many(&self, theory: Theory, by_file: &[(String, Vec<i64>)]) -> Result<String, String> {
        let _files = self.translator.lock_files();
        if by_file.iter().all(|(_, b)| b.is_empty()) {
            return Err("Nothing to revert.".into());
        }
        // A dictionary named twice is one revert, worked out once.
        let mut merged: Vec<(String, Vec<i64>)> = Vec::new();
        for (file, batches) in by_file {
            match merged.iter_mut().find(|(f, _)| f == file) {
                Some((_, all)) => all.extend(batches.iter().filter(|b| !all.contains(b)).collect::<Vec<_>>()),
                None => merged.push((file.clone(), batches.clone())),
            }
        }
        self.revert_planned(theory, &merged)
    }

    /// [`Library::revert_many`] once the caller holds the files lock.
    fn revert_planned(&self, theory: Theory, by_file: &[(String, Vec<i64>)]) -> Result<String, String> {
        // Every file first: one refused, none written.
        let planned: Vec<(String, i64, Vec<NewCommit>)> = by_file
            .iter()
            .filter(|(_, batches)| !batches.is_empty())
            .map(|(f, batches)| self.revert_commits(theory, f, batches, "revert").map(|(at, c)| (f.clone(), at, c)).map_err(|e| format!("{}: {e}", display_name(f))))
            .collect::<Result<_, _>>()?;
        let (reverted, files) = self.write_planned(theory, planned)?;
        Ok(Object::new().num("reverted", reverted).raw("files", &files).build())
    }

    /// **Go back to here** (`git-history.md` §6.2): every edit of `file` after
    /// line `id` that still counts is reverted, as one revert (one Undo takes
    /// it back). Returns `{ reverted, batch }`.
    pub fn go_back(&self, theory: Theory, file: &str, id: i64) -> Result<String, String> {
        let _files = self.translator.lock_files();
        position(&self.store.stack(theory), file)?;
        let all = self.store.overlay().all(&dict_id(theory, file));
        let batches = overlay::goto_batches(&all, id).ok_or_else(|| format!("#{id} is not a line of {}'s history.", display_name(file)))?;
        if batches.is_empty() {
            return Err(format!("Nothing after #{id} still counts: {} is as it was there.", display_name(file)));
        }
        self.revert_with(theory, file, &batches, "go back")
    }

    // ---------- taking lines out (git-history.md §6.3, §6.4) ----------

    /// The dictionaries to work on: `file`, or every editable one of the theory.
    fn tidy_files(&self, theory: Theory, file: Option<&str>) -> Result<Vec<String>, String> {
        match file {
            Some(f) => {
                position(&self.store.stack(theory), f)?;
                Ok(vec![f.to_owned()])
            }
            None => Ok(self.store.stack(theory).iter().filter(|i| editable(&i.file)).map(|i| i.file.clone()).collect()),
        }
    }

    /// Backs up `dict_edits.db` before lines are deleted. Its file name, "" for none.
    fn backup_first(&self) -> Result<String, String> {
        let made = self.store.overlay().backup()?;
        Ok(made.and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default())
    }

    /// **Clean up**: deletes the lines that no longer change anything
    /// (`overlay::cleanup`) from `file`, or every dictionary of the theory.
    /// `dry` only counts them. A backup is made first. Returns
    /// `{ lines, files: [{ file, lines }], backup, problems: [text] }`.
    pub fn cleanup(&self, theory: Theory, file: Option<&str>, dry: bool) -> Result<String, String> {
        let _files = self.translator.lock_files();
        let overlay = self.store.overlay();
        let mut plans = Vec::new();
        let mut problems = Vec::new();
        for f in self.tidy_files(theory, file)? {
            let id = dict_id(theory, &f);
            let at = overlay.revision(&id);
            if at == 0 {
                continue;
            }
            match self.merged(theory, &f) {
                Ok(merged) => {
                    let ids = overlay::cleanup(&overlay.all(&id), |k| merged.base.get(k).cloned());
                    if !ids.is_empty() {
                        plans.push((f, at, ids, merged.base));
                    }
                }
                Err(e) => problems.push(format!("{}: {e}", display_name(&f))),
            }
        }
        let lines: usize = plans.iter().map(|(_, _, ids, _)| ids.len()).sum();
        let mut backup = String::new();
        let mut done = Vec::new();
        for (f, at, ids, base) in &plans {
            if !dry {
                if done.is_empty() {
                    backup = self.backup_first()?;
                }
                // The counts shown change with each file done, even if a later one fails.
                *self.listed.lock().unwrap() = None;
                overlay.rewrite(&dict_id(theory, f), *at, ids, &[], &|k| base.get(k).cloned()).map_err(|e| format!("{}: {e}", display_name(f)))?;
            }
            done.push(Object::new().str("file", f).num("lines", ids.len()).build());
        }
        Ok(Object::new()
            .num("lines", lines)
            .raw("files", &format!("[{}]", done.join(",")))
            .str("backup", &backup)
            .raw("problems", &crate::json::strings(problems.iter().map(String::as_str)))
            .build())
    }

    /// **Squash before here**: the lines of `file` up to and including `id`
    /// become one per entry (`overlay::squash`). A backup is made first.
    /// Returns `{ lines, kept, backup }`: the lines there were, and the lines written.
    pub fn squash(&self, theory: Theory, file: &str, id: i64) -> Result<String, String> {
        let _files = self.translator.lock_files();
        let merged = self.merged(theory, file)?;
        let overlay = self.store.overlay();
        let dict = dict_id(theory, file);
        let at = overlay.revision(&dict);
        let all = overlay.all(&dict);
        if !all.iter().any(|c| c.id == id) {
            return Err(format!("#{id} is not a line of {}'s history.", display_name(file)));
        }
        let plan = overlay::squash(&all, id).map_err(|u| match u.nearest {
            Some(n) => format!("Can't squash up to #{id}: a later line undoes one before it. The nearest line it can squash up to is #{n}."),
            None => format!("Can't squash up to #{id}: a later line undoes one before it, back to the first."),
        })?;
        let backup = self.backup_first()?;
        overlay.rewrite(&dict, at, &plan.delete, &plan.insert, &|k| merged.base.get(k).cloned())?;
        *self.listed.lock().unwrap() = None;
        Ok(Object::new().num("lines", plan.delete.len()).num("kept", plan.insert.len()).str("backup", &backup).build())
    }

    /// Dictionaries of the theory no longer in the stack that still have
    /// history: `(file, lines)`.
    fn removed_histories(&self, theory: Theory) -> Vec<(String, usize)> {
        let prefix = format!("{}/", theory.id());
        let stack = self.store.stack(theory);
        self.store
            .overlay()
            .histories()
            .into_iter()
            .filter_map(|(id, n)| Some((id.strip_prefix(&prefix)?.to_owned(), n)))
            .filter(|(f, _)| !stack.iter().any(|i| i.file == *f))
            .collect()
    }

    /// `[{ file, lines }]`: see [`Library::forget`].
    pub fn removed(&self, theory: Theory) -> String {
        let rows: Vec<String> = self.removed_histories(theory).iter().map(|(f, n)| Object::new().str("file", f).num("lines", *n).build()).collect();
        format!("[{}]", rows.join(","))
    }

    /// **Forget**: deletes every line of a dictionary no longer in the stack.
    /// A backup is made first. Returns `{ file, lines, backup }`.
    pub fn forget(&self, theory: Theory, file: &str) -> Result<String, String> {
        let _files = self.translator.lock_files();
        if self.store.stack(theory).iter().any(|i| i.file == file) {
            return Err(format!("{} is in the stack: use Restore file, then Clean up.", display_name(file)));
        }
        let dict = dict_id(theory, file);
        if self.store.overlay().revision(&dict) == 0 {
            return Err(format!("{} has no history to forget.", display_name(file)));
        }
        let backup = self.backup_first()?;
        let lines = self.store.overlay().forget(&dict)?;
        Ok(Object::new().str("file", file).num("lines", lines).str("backup", &backup).build())
    }

    /// The backups of `dict_edits.db`, newest first: `[{ file, size, at }]`.
    pub fn backups(&self) -> String {
        let rows: Vec<String> = self.store.overlay().backups().iter().map(|b| Object::new().str("file", &b.file).num("size", b.size).num("at", b.at).build()).collect();
        format!("[{}]", rows.join(","))
    }

    /// Puts a backup's edits back; the history as it was is backed up first.
    /// The dictionaries load again. Returns `{ file, lines }`.
    pub fn restore_backup(&self, file: &str) -> Result<String, String> {
        let _files = self.translator.lock_files();
        let lines = self.store.overlay().restore_backup(file)?;
        *self.listed.lock().unwrap() = None;
        let _ = self.translator.reload();
        Ok(Object::new().str("file", file).num("lines", lines).build())
    }

    /// What differs from the file: `{ file, rows: [{ key, base, now, status }] }`,
    /// `now` null for a deleted entry.
    pub fn diff(&self, theory: Theory, file: &str) -> Result<String, String> {
        let merged = self.merged(theory, file)?;
        let rows: Vec<String> = merged
            .changes
            .iter()
            .filter(|c| merged.base.get(&c.key) != c.value.as_ref())
            .map(|c| {
                let base = merged.base.get(&c.key);
                let status = match (base, &c.value) {
                    (None, _) => "added",
                    (Some(_), None) => "deleted",
                    _ => "changed",
                };
                Object::new()
                    .str("key", &c.key)
                    .raw("base", &json_opt(base.map(String::as_str)))
                    .raw("now", &json_opt(c.value.as_deref()))
                    .str("status", status)
                    .build()
            })
            .collect();
        Ok(Object::new().str("file", file).raw("rows", &format!("[{}]", rows.join(","))).build())
    }

    /// Drops the edit of one entry: the file's entry, if any, is back.
    /// Returns `{ key, now, batch }`, `now` null when the entry is gone.
    pub fn reset_entry(&self, theory: Theory, file: &str, stroke: &str) -> Result<String, String> {
        let _files = self.translator.lock_files();
        let merged = self.merged(theory, file)?;
        let key = Library::key_for(theory, stroke);
        if !merged.changes.iter().any(|c| c.key == key) {
            return Err(format!("{key} has no edit in {} to reset.", display_name(file)));
        }
        let base = merged.base.get(&key).map(String::as_str);
        let batch = self.commit(theory, file, &[NewCommit::new(&key, Op::Reset, None, base)])?.first().copied().unwrap_or(0);
        Ok(Object::new().str("key", &key).raw("now", &json_opt(base)).num("batch", batch).build())
    }

    /// Several entries back to their files' values (Search's row Reset):
    /// `(file, stroke)` each. Every one is checked before any is written;
    /// one batch per dictionary. Returns `{ reset, files: [{ file, batch }] }`.
    pub fn reset_entries(&self, theory: Theory, entries: &[(String, String)]) -> Result<String, String> {
        let _files = self.translator.lock_files();
        let mut by_file: Vec<(&str, Vec<String>)> = Vec::new();
        for (file, stroke) in entries {
            let key = Library::key_for(theory, stroke);
            match by_file.iter_mut().find(|(f, _)| f == file) {
                Some((_, keys)) if keys.contains(&key) => {}
                Some((_, keys)) => keys.push(key),
                None => by_file.push((file, vec![key])),
            }
        }
        if by_file.is_empty() {
            return Err("Nothing to reset.".into());
        }
        let planned: Vec<(String, i64, Vec<NewCommit>)> = by_file
            .iter()
            .map(|(f, keys)| {
                let merged = self.merged(theory, f)?;
                let at = self.store.overlay().revision(&dict_id(theory, f));
                let commits = keys
                    .iter()
                    .map(|key| match merged.changes.iter().any(|c| &c.key == key) {
                        true => Ok(NewCommit::new(key, Op::Reset, None, merged.base.get(key).map(String::as_str))),
                        false => Err(format!("{key} has no edit in {} to reset.", display_name(f))),
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok((f.to_string(), at, commits))
            })
            .collect::<Result<_, String>>()?;
        let (reset, files) = self.write_planned(theory, planned)?;
        Ok(Object::new().num("reset", reset).raw("files", &files).build())
    }

    /// Undoes the newest edit of `file` not undone yet: all its commits (a
    /// changed stroke is two). Returns `{ key, op }` of its first commit
    /// (`key` is `*` for a whole-dictionary restore).
    pub fn undo(&self, theory: Theory, file: &str) -> Result<String, String> {
        let _files = self.translator.lock_files();
        let merged = self.merged(theory, file)?;
        let at = self.store.overlay().revision(&dict_id(theory, file));
        let all = self.store.overlay().all(&dict_id(theory, file));
        let commits = overlay::undo(&all, |k| merged.base.get(k).cloned());
        let first = commits.last().ok_or_else(|| format!("No edits in {} to undo.", display_name(file)))?;
        let undone = all.iter().find(|c| Some(c.id) == first.undoes).map_or(Op::Set, |c| c.op);
        let key = first.key.clone();
        self.commit_at(theory, file, Some(at), &commits)?;
        Ok(Object::new().str("key", &key).str("op", undone.id()).build())
    }

    /// Every edit of `file` dropped at once: the file as it is. Undo brings them back.
    pub fn restore_dict(&self, theory: Theory, file: &str) -> Result<String, String> {
        let _files = self.translator.lock_files();
        let merged = self.merged(theory, file)?;
        if merged.changes.is_empty() {
            return Err(format!("{} has no edits; it is already as its file is.", display_name(file)));
        }
        let batch = self.commit(theory, file, &[NewCommit::new("*", Op::ResetDict, None, None)])?.first().copied().unwrap_or(0);
        Ok(Object::new().str("file", file).num("dropped", merged.changes.len()).num("batch", batch).build())
    }

    /// Keeps the user's edit after the file changed under it: the new base is
    /// recorded, so it is not asked about again until the next change.
    pub fn keep_mine(&self, theory: Theory, file: &str, stroke: &str) -> Result<String, String> {
        let _files = self.translator.lock_files();
        let merged = self.merged(theory, file)?;
        let key = Library::key_for(theory, stroke);
        let change = merged.changes.iter().find(|c| c.key == key).ok_or_else(|| format!("{key} has no edit in {}.", display_name(file)))?;
        let base = merged.base.get(&key).map(String::as_str);
        let op = if change.value.is_some() { Op::Set } else { Op::Delete };
        self.commit(theory, file, &[NewCommit::new(&key, op, change.value.as_deref(), base).note("keep mine")])?;
        Ok(Object::new().str("key", &key).build())
    }

    /// Edits whose file entry changed since (an update, or the file edited
    /// outside): `{ rows: [{ file, key, baseBefore, baseNow, mine }], redundant }`.
    pub fn updates(&self, theory: Theory) -> Result<String, String> {
        let mut rows = Vec::new();
        let mut redundant = 0;
        for item in self.store.stack(theory).iter().filter(|i| editable(&i.file)) {
            // Only edits can be redundant or meet a new base: a file with
            // none is not read (all of a rule module's entries otherwise).
            if self.store.overlay().revision(&dict_id(theory, &item.file)) == 0 {
                continue;
            }
            let Ok(merged) = self.merged(theory, &item.file) else { continue };
            let base = |k: &str| merged.base.get(k).cloned();
            redundant += overlay::redundant(&merged.changes, base).len();
            for u in overlay::updates(&merged.changes, base) {
                rows.push(
                    Object::new()
                        .str("file", &item.file)
                        .str("key", &u.key)
                        .raw("baseBefore", &json_opt(u.base_before.as_deref()))
                        .raw("baseNow", &json_opt(u.base_now.as_deref()))
                        .raw("mine", &json_opt(u.mine.as_deref()))
                        .build(),
                );
            }
        }
        Ok(Object::new().raw("rows", &format!("[{}]", rows.join(","))).num("redundant", redundant).build())
    }

    /// Writes the file with its edits as one plain `.json` (for classic
    /// Plover, or to share). Never over the dictionary's own file.
    pub fn export(&self, theory: Theory, file: &str, to: &Path) -> Result<String, String> {
        let merged = self.merged(theory, file)?;
        let own = if lapwing::is_builtin(file) { None } else { Some(self.path_of(theory, file)?) };
        let same = |a: &Path, b: &Path| std::fs::canonicalize(a).ok().zip(std::fs::canonicalize(b).ok()).is_some_and(|(a, b)| a == b);
        if own.is_some_and(|own| path_key(to) == path_key(&own) || same(to, &own)) {
            return Err("Export to another file: the dictionary's own file stays as it is.".into());
        }
        let data = DictionaryFile::with_entries(&merged.file, merged.rows.iter().map(|(e, _)| (e.key.clone(), e.translation.clone())));
        data.save(to).map_err(|e| cant("write", &to.display().to_string(), e))?;
        Ok(Object::new().str("path", &to.display().to_string()).num("entries", merged.rows.len()).build())
    }
}

/// A JSON string, or `null`.
fn json_opt(value: Option<&str>) -> String {
    value.map_or("null".to_owned(), crate::json::string)
}

fn cant(action: &str, name: &str, error: std::io::Error) -> String {
    format!("Could not {action} {name}: {error}")
}

fn position(items: &[StackItem], file: &str) -> Result<usize, String> {
    items.iter().position(|i| i.file == file).ok_or_else(|| format!("{file} is not in the stack."))
}

fn kind_of(file: &str) -> &'static str {
    let file = file.to_ascii_lowercase();
    if file.ends_with(".json") {
        "json"
    } else if file.ends_with(".modal") {
        "modal"
    } else if file.ends_with(".py") {
        "py"
    } else {
        ""
    }
}

/// "Add command" in a command dictionary: `[{ translation, label }]`.
fn commands_json() -> String {
    let rows: Vec<String> = plover_backend::labels::COMMON_COMMANDS
        .iter()
        .map(|t| Object::new().str("translation", t).str("label", &describe(t).1).build())
        .collect();
    format!("[{}]", rows.join(","))
}

/// `.json` files and the built-in modules take edits (overlay commits).
fn editable(file: &str) -> bool {
    kind_of(file) == "json" || lapwing::is_builtin(file)
}

fn is_plain_name(file: &str) -> bool {
    !file.contains(['/', '\\', ':'])
}

fn display_name(file: &str) -> String {
    Path::new(file).file_name().map_or_else(|| file.to_owned(), |n| n.to_string_lossy().into_owned())
}

fn unused_name(folder: &Path, items: &[StackItem], stem: &str, extension: &str) -> String {
    (1u32..)
        .map(|n| if n == 1 { format!("{stem}.{extension}") } else { format!("{stem}-{n}.{extension}") })
        .find(|name| !folder.join(name).exists() && !items.iter().any(|i| i.file.eq_ignore_ascii_case(name)))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use plover_backend::Output;

    struct Bench {
        dir: PathBuf,
        library: Library,
        translator: Arc<Translator>,
    }

    impl Bench {
        fn new(name: &str) -> Bench {
            let dir = std::env::temp_dir().join(format!("ploverrs-library-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("plover")).unwrap();
            std::fs::write(dir.join("plover/main.json"), "{\n\"KAT\": \"cat\",\n\"TKOG\": \"dog\"\n}\n").unwrap();
            std::fs::write(dir.join("plover/commands.json"), "{\n\"TP-PL\": \"{.}\"\n}\n").unwrap();
            let translator = Arc::new(Translator::with_output(Some(dir.clone()), Arc::new(|_: &Output| Ok(()))));
            let store = Arc::new(Store::in_memory());
            translator.use_store(store.clone());
            translator.set_theory_blocking(Theory::Plover);
            let library = Library::new(store, translator.clone());
            Bench { dir, library, translator }
        }

        fn edit(&self, file: &str, edit: Edit<'_>) -> Result<String, String> {
            self.library.edit(Theory::Plover, file, edit)
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn edits_patch_advanced_search_and_a_restore_builds_it_again() {
        let b = Bench::new("advanced");
        let search = |text: &str| b.translator.advanced_search(text, "short").unwrap();
        assert!(search("cat").contains(r#""outline":"KAT""#));
        let built = b.translator.advanced_built().expect("built by the search");
        b.edit("main.json", Edit::Add { stroke: "HAOEU", translation: "hi" }).unwrap();
        b.edit("main.json", Edit::Delete { key: "KAT", expected: "cat" }).unwrap();
        assert_eq!(b.translator.advanced_built(), Some(built), "patched where it is, not built again");
        assert!(search("hi").contains(r#""outline":"HAOEU""#));
        assert!(search("cat").contains(r#""status":"none""#));
        b.library.undo(Theory::Plover, "main.json").unwrap();
        assert!(search("cat").contains(r#""outline":"KAT""#), "the undo is patched too");
        assert_eq!(b.translator.advanced_built(), Some(built));

        b.library.restore_dict(Theory::Plover, "main.json").unwrap();
        assert_eq!(b.translator.advanced_built(), None, "a restore changes every entry");
        assert!(search("hi").contains(r#""status":"none""#));
        assert!(b.translator.advanced_built().is_some());
    }
}
