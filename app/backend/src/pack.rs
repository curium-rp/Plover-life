//! Theory packs (`git-history.md` §7): the stock dictionaries shipped with
//! the app, one SQLite file per theory, read-only. Upstream changes ship as
//! patches beside the pack (`<theory>-<version>.patch.json`), so a pack is
//! rarely built again.
//!
//! A pack holds `meta(key, value)` (theory, version, upstream, folder) and
//! `files(path, content, hash, size)`. Built the same way every time, so
//! packing unchanged files gives the same bytes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OpenFlags};

use crate::dictionary::DictionaryFile;
use crate::json::{self, Value};

/// 64-bit FNV-1a as 16 hex digits: stable between Rust versions, unlike
/// std's hasher, and a few lines of our own.
pub fn hash(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// What a pack says about itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    /// `plover`, `lapwing`, `shared`.
    pub theory: String,
    pub version: String,
    /// The upstream repository and commit it was taken from.
    pub upstream: String,
    /// Where its files go under `dicts/`: `lapwing`, or "" for the folder itself.
    pub folder: String,
}

/// One file in a pack, without its content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackFile {
    pub path: String,
    pub hash: String,
    pub size: u64,
}

/// An open pack, read-only.
pub struct Pack {
    db: Connection,
    pub meta: Meta,
    pub path: PathBuf,
}

fn err(path: &Path, e: impl std::fmt::Display) -> String {
    format!("{}: {e}", path.display())
}

impl Pack {
    pub fn open(path: &Path) -> Result<Pack, String> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let db = Connection::open_with_flags(path, flags).map_err(|e| err(path, e))?;
        let read = |key: &str| -> Result<String, String> {
            db.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get::<_, String>(0)).map_err(|e| err(path, format!("meta {key}: {e}")))
        };
        let meta = Meta { theory: read("theory")?, version: read("version")?, upstream: read("upstream").unwrap_or_default(), folder: read("folder")? };
        Ok(Pack { meta, path: path.to_owned(), db })
    }

    /// Every file, in path order, without content.
    pub fn files(&self) -> Result<Vec<PackFile>, String> {
        let mut query = self.db.prepare("SELECT path, hash, size FROM files ORDER BY path").map_err(|e| err(&self.path, e))?;
        let rows = query
            .query_map([], |r| Ok(PackFile { path: r.get(0)?, hash: r.get(1)?, size: r.get::<_, i64>(2)? as u64 }))
            .map_err(|e| err(&self.path, e))?;
        rows.collect::<rusqlite::Result<_>>().map_err(|e| err(&self.path, e))
    }

    pub fn read(&self, file: &str) -> Result<Vec<u8>, String> {
        self.db.query_row("SELECT content FROM files WHERE path = ?1", [file], |r| r.get(0)).map_err(|e| err(&self.path, format!("{file}: {e}")))
    }

    /// Every file with its content, by path.
    pub fn contents(&self) -> Result<BTreeMap<String, Vec<u8>>, String> {
        let mut query = self.db.prepare("SELECT path, content FROM files ORDER BY path").map_err(|e| err(&self.path, e))?;
        let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| err(&self.path, e))?;
        rows.collect::<rusqlite::Result<_>>().map_err(|e| err(&self.path, e))
    }

    /// Reads every file back and checks its hash and size.
    pub fn verify(&self) -> Result<usize, String> {
        let files = self.contents()?;
        let listed = self.files()?;
        for f in &listed {
            let content = &files[&f.path];
            if hash(content) != f.hash || content.len() as u64 != f.size {
                return Err(err(&self.path, format!("{} does not match its hash", f.path)));
            }
        }
        Ok(listed.len())
    }
}

/// Writes a pack of `files` (path → content). The same input gives the same
/// bytes: rows in path order, a fixed page size, `VACUUM`. Written beside
/// `out` and renamed over it.
pub fn build(out: &Path, meta: &Meta, files: &BTreeMap<String, Vec<u8>>) -> Result<(), String> {
    let temp = out.with_extension("db.building");
    let _ = std::fs::remove_file(&temp);
    let written = (|| -> rusqlite::Result<()> {
        let db = Connection::open(&temp)?;
        db.execute_batch(
            "PRAGMA page_size = 4096;
             PRAGMA journal_mode = OFF;
             CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE files (path TEXT PRIMARY KEY, content BLOB NOT NULL, hash TEXT NOT NULL, size INTEGER NOT NULL);",
        )?;
        db.execute_batch("BEGIN")?;
        let fields = [("folder", &meta.folder), ("theory", &meta.theory), ("upstream", &meta.upstream), ("version", &meta.version)];
        for (key, value) in fields {
            db.execute("INSERT INTO meta (key, value) VALUES (?1, ?2)", params![key, value])?;
        }
        for (path, content) in files {
            db.execute("INSERT INTO files (path, content, hash, size) VALUES (?1, ?2, ?3, ?4)", params![path, content, hash(content), content.len() as i64])?;
        }
        db.execute_batch("COMMIT; VACUUM;")?;
        db.close().map_err(|(_, e)| e)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&temp);
        return Err(err(out, e));
    }
    std::fs::rename(&temp, out).map_err(|e| err(out, e))
}

/// The files of a raw folder for [`build`]: every file in it, not in
/// subfolders, but `user.json` (the user's own) and dot files.
pub fn read_folder(folder: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut files = BTreeMap::new();
    for entry in std::fs::read_dir(folder).map_err(|e| err(folder, e))? {
        let entry = entry.map_err(|e| err(folder, e))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.file_type().map_err(|e| err(folder, e))?.is_file() || name == "user.json" || name.starts_with('.') || name.ends_with(".md") {
            continue;
        }
        files.insert(name, std::fs::read(entry.path()).map_err(|e| err(&entry.path(), e))?);
    }
    Ok(files)
}

// ---------- patches (§7.6) ----------

/// What a patch does to one file.
#[derive(Clone, Debug, PartialEq)]
pub enum FileChange {
    /// A dictionary's entries, applied in order.
    Entries(Vec<Row>),
    /// The whole file: new or replaced, or `None` removed.
    Whole(Option<String>),
}

/// One entry of a patch: `["KAT", "set", "cat"]`, `["KAT", "set", "cat",
/// "KA"]` (a new key, after `KA`; "" first) or `["KAT", "delete"]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: String,
    /// `None` deletes the key.
    pub value: Option<Value>,
    /// For a new key: the key it goes after, so the file comes out as
    /// upstream's. `None`: at the end.
    pub after: Option<String>,
}

impl Row {
    pub fn set(key: &str, value: Value) -> Row {
        Row { key: key.to_owned(), value: Some(value), after: None }
    }

    pub fn delete(key: &str) -> Row {
        Row { key: key.to_owned(), value: None, after: None }
    }
}

/// One upstream change: `from` version to `to`.
#[derive(Clone, Debug, PartialEq)]
pub struct Patch {
    pub theory: String,
    pub from: String,
    pub to: String,
    pub upstream: String,
    pub files: Vec<(String, FileChange)>,
}

impl Patch {
    pub fn parse(text: &str) -> Result<Patch, String> {
        let root = json::parse(text).map_err(|e| e.to_string())?;
        let text_of = |key: &str| root.get(key).and_then(Value::as_str).map(str::to_owned).ok_or_else(|| format!("a patch needs \"{key}\""));
        let mut files = Vec::new();
        for (file, change) in root.get("files").and_then(Value::as_object).ok_or("a patch needs \"files\"")? {
            let bad = |what: &str| format!("{file}: {what}");
            if !is_safe_path(file) {
                return Err(bad("the file name would be written outside dicts/"));
            }
            let change = match change {
                Value::Array(rows) => {
                    let mut entries = Vec::with_capacity(rows.len());
                    for row in rows {
                        let Value::Array(cells) = row else { return Err(bad("an entry is [key, op, value]")) };
                        let key = cells.first().and_then(Value::as_str).ok_or_else(|| bad("an entry's key is text"))?;
                        match (cells.get(1).and_then(Value::as_str), cells.get(2), cells.get(3)) {
                            (Some("set"), Some(value), None) => entries.push(Row::set(key, value.clone())),
                            (Some("set"), Some(value), Some(Value::String(after))) if cells.len() == 4 => {
                                entries.push(Row { after: Some(after.clone()), ..Row::set(key, value.clone()) })
                            }
                            (Some("delete"), None, None) => entries.push(Row::delete(key)),
                            _ => return Err(bad(&format!("{key}: the op is [key, \"set\", value, after?] or [key, \"delete\"]"))),
                        }
                    }
                    FileChange::Entries(entries)
                }
                Value::Object(_) if change.get("removed").and_then(Value::as_bool) == Some(true) => FileChange::Whole(None),
                Value::Object(_) => {
                    let Some(Value::Array(lines)) = change.get("lines") else { return Err(bad("a whole file is {\"lines\": [...]}")) };
                    let lines: Option<Vec<&str>> = lines.iter().map(Value::as_str).collect();
                    FileChange::Whole(Some(lines.ok_or_else(|| bad("lines are text"))?.join("\n")))
                }
                _ => return Err(bad("a change is a list of entries or a whole file")),
            };
            files.push((file.clone(), change));
        }
        Ok(Patch { theory: text_of("theory")?, from: text_of("from")?, to: text_of("to")?, upstream: text_of("upstream").unwrap_or_default(), files })
    }

    /// As text, one entry or line per line, so git shows it plainly.
    pub fn to_text(&self) -> String {
        let q = |s: &str| json::quote(s);
        let mut out = format!(
            "{{\n\"theory\": {},\n\"from\": {},\n\"to\": {},\n\"upstream\": {},\n\"files\": {{",
            q(&self.theory),
            q(&self.from),
            q(&self.to),
            q(&self.upstream)
        );
        let files: Vec<String> = self
            .files
            .iter()
            .map(|(file, change)| match change {
                FileChange::Entries(rows) => {
                    let rows: Vec<String> = rows
                        .iter()
                        .map(|r| match (&r.value, &r.after) {
                            (Some(v), None) => format!("  [{}, \"set\", {}]", q(&r.key), v.to_json()),
                            (Some(v), Some(after)) => format!("  [{}, \"set\", {}, {}]", q(&r.key), v.to_json(), q(after)),
                            (None, _) => format!("  [{}, \"delete\"]", q(&r.key)),
                        })
                        .collect();
                    format!("\n{}: [\n{}\n]", q(file), rows.join(",\n"))
                }
                FileChange::Whole(None) => format!("\n{}: {{\"removed\": true}}", q(file)),
                FileChange::Whole(Some(text)) => {
                    let lines: Vec<String> = text.split('\n').map(|l| format!("  {}", q(l))).collect();
                    format!("\n{}: {{\"lines\": [\n{}\n]}}", q(file), lines.join(",\n"))
                }
            })
            .collect();
        out.push_str(&files.join(","));
        out.push_str("\n}\n}\n");
        out
    }

    /// The patch on `files` (path → content).
    pub fn apply(&self, files: &mut BTreeMap<String, Vec<u8>>) -> Result<(), String> {
        for (file, change) in &self.files {
            match change {
                FileChange::Whole(None) => {
                    files.remove(file);
                }
                FileChange::Whole(Some(text)) => {
                    files.insert(file.clone(), text.as_bytes().to_vec());
                }
                FileChange::Entries(rows) => {
                    let old = files.get(file).ok_or_else(|| format!("{} {}: {file} is not there to patch", self.theory, self.to))?;
                    let patched = apply_entries(old, rows).map_err(|e| format!("{} {}: {file}: {e}", self.theory, self.to))?;
                    files.insert(file.clone(), patched);
                }
            }
        }
        Ok(())
    }

    /// The files it touches.
    pub fn touches(&self, file: &str) -> bool {
        self.files.iter().any(|(f, _)| f == file)
    }
}

/// `rows` on a dictionary file: a set replaces the key's value where it is
/// (dropping repeats of it), or a new key goes after its `after` key or at
/// the end; a delete drops it.
pub fn apply_entries(content: &[u8], rows: &[Row]) -> Result<Vec<u8>, String> {
    let text = std::str::from_utf8(content).map_err(|_| "not UTF-8".to_owned())?;
    let mut file = DictionaryFile::parse(text).map_err(|e| e.to_string())?;
    for r in rows {
        file.set_raw(&r.key, r.value.clone(), r.after.as_deref());
    }
    Ok(file.to_text().into_bytes())
}

/// The pairs of a dictionary file, the last of each key, in file order.
fn pairs(content: &[u8]) -> Option<Vec<(String, Value)>> {
    let file = DictionaryFile::parse(std::str::from_utf8(content).ok()?).ok()?;
    let mut order: Vec<String> = Vec::new();
    let mut last: BTreeMap<String, Value> = BTreeMap::new();
    for (k, v) in file.pairs() {
        if last.insert(k.to_owned(), v.clone()).is_none() {
            order.push(k.to_owned());
        }
    }
    Some(order.into_iter().map(|k| {
        let v = last.remove(&k).unwrap();
        (k, v)
    }).collect())
}

/// How a file changes from `old` to `new`, for a patch. A dictionary
/// (`.json`) by entry, any other file whole. `None`: no change.
pub fn file_change(file: &str, old: Option<&[u8]>, new: Option<&[u8]>) -> Result<Option<FileChange>, String> {
    if old == new {
        return Ok(None);
    }
    let text = |b: &[u8]| String::from_utf8(b.to_vec()).map_err(|_| format!("{file} is not UTF-8"));
    let (Some(old), Some(new)) = (old, new) else { return Ok(Some(FileChange::Whole(new.map(text).transpose()?))) };
    if file.ends_with(".json")
        && let (Some(a), Some(b)) = (pairs(old), pairs(new))
    {
        let rows = entry_rows(&a, &b);
        // The same entries laid out otherwise: the file whole, or a patch
        // that changes nothing would leave the old layout.
        if !rows.is_empty() && apply_entries(old, &rows)? == new {
            return Ok(Some(FileChange::Entries(rows)));
        }
    }
    Ok(Some(FileChange::Whole(Some(text(new)?))))
}

/// Deletes first, then sets in the new file's order, each new key after
/// the one before it there.
fn entry_rows(old: &[(String, Value)], new: &[(String, Value)]) -> Vec<Row> {
    let before: BTreeMap<&str, &Value> = old.iter().map(|(k, v)| (k.as_str(), v)).collect();
    let after: BTreeMap<&str, &Value> = new.iter().map(|(k, v)| (k.as_str(), v)).collect();
    let mut rows: Vec<Row> = old.iter().filter(|(k, _)| !after.contains_key(k.as_str())).map(|(k, _)| Row::delete(k)).collect();
    for (i, (k, v)) in new.iter().enumerate() {
        match before.get(k.as_str()) {
            None => rows.push(Row { after: Some(if i == 0 { String::new() } else { new[i - 1].0.clone() }), ..Row::set(k, v.clone()) }),
            Some(was) if *was != v => rows.push(Row::set(k, v.clone())),
            _ => {}
        }
    }
    rows
}

/// Entries added, changed and removed from `old` to `new`. A file that
/// isn't a dictionary counts as one change.
pub fn counts(old: Option<&[u8]>, new: Option<&[u8]>) -> (usize, usize, usize) {
    match (old.and_then(pairs), new.and_then(pairs)) {
        (Some(a), Some(b)) => {
            let before: BTreeMap<&str, &Value> = a.iter().map(|(k, v)| (k.as_str(), v)).collect();
            let after: BTreeMap<&str, &Value> = b.iter().map(|(k, v)| (k.as_str(), v)).collect();
            let added = after.keys().filter(|k| !before.contains_key(*k)).count();
            let removed = before.keys().filter(|k| !after.contains_key(*k)).count();
            let changed = after.iter().filter(|(k, v)| before.get(*k).is_some_and(|b| b != *v)).count();
            (added, changed, removed)
        }
        _ if old == new => (0, 0, 0),
        _ => match (old, new) {
            (None, Some(_)) => (1, 0, 0),
            (Some(_), None) => (0, 0, 1),
            _ => (0, 1, 0),
        },
    }
}

/// The entries that differ from `old` to `new`: (key, before, after), for
/// the update's diff. `None` if either isn't a dictionary.
pub fn entry_diff(old: Option<&[u8]>, new: Option<&[u8]>) -> Option<Vec<(String, Option<String>, Option<String>)>> {
    let a = match old { Some(b) => pairs(b)?, None => Vec::new() };
    let b = match new { Some(b) => pairs(b)?, None => Vec::new() };
    let before: BTreeMap<&str, &Value> = a.iter().map(|(k, v)| (k.as_str(), v)).collect();
    let shown = |v: &Value| v.as_str().map_or_else(|| v.to_json(), str::to_owned);
    Some(
        entry_rows(&a, &b)
            .into_iter()
            .map(|r| {
                let was = before.get(r.key.as_str()).map(|v| shown(v));
                (r.key, was, r.value.as_ref().map(shown))
            })
            .collect(),
    )
}

// ---------- packs and their patches, in a folder ----------

/// Whether a file name from a pack or a patch stays in its folder once
/// joined to it: relative, `/` between parts, no part empty, `.` or `..`, and
/// no `\`, `:` (a drive or a stream) or NUL.
pub fn is_safe_path(path: &str) -> bool {
    !path.is_empty() && !path.contains(['\\', ':', '\0']) && path.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

/// The packs in `folder`: every `*.db`, by name.
pub fn packs_in(folder: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> =
        std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "db")).collect();
    found.sort();
    found
}

/// `theory`'s patches in `folder`, in the order they apply from `version`.
/// An error names a patch that can't be read or doesn't follow on.
pub fn patches_for(folder: &Path, theory: &str, version: &str) -> Result<Vec<Patch>, String> {
    let prefix = format!("{theory}-");
    let mut all = Vec::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(&prefix) && name.ends_with(".patch.json") {
            let text = std::fs::read_to_string(entry.path()).map_err(|e| err(&entry.path(), e))?;
            let patch = Patch::parse(&text).map_err(|e| format!("{name}: {e}"))?;
            if patch.theory != theory {
                return Err(format!("{name}: it is for {}", patch.theory));
            }
            all.push((name, patch));
        }
    }
    let mut chain = Vec::new();
    let mut at = version.to_owned();
    while let Some(i) = all.iter().position(|(_, p)| p.from == at) {
        let (_, patch) = all.remove(i);
        at = patch.to.clone();
        chain.push(patch);
    }
    match all.first() {
        Some((name, p)) => Err(format!("{name}: it goes from {} but the pack and its patches reach {at}", p.from)),
        None => Ok(chain),
    }
}

/// A pack with its patches: what the stock files are now.
pub struct Stock {
    pub pack: Pack,
    pub patches: Vec<Patch>,
}

impl Stock {
    /// Refused when the theory or a file name would reach outside its folder
    /// under `dicts/` once unpacked.
    pub fn open(pack: &Path) -> Result<Stock, String> {
        let pack = Pack::open(pack)?;
        let theory = &pack.meta.theory;
        if !is_safe_path(theory) || theory.contains('/') {
            return Err(err(&pack.path, format!("the theory {theory:?} is not a folder name")));
        }
        if let Some(f) = pack.files()?.into_iter().find(|f| !is_safe_path(&f.path)) {
            return Err(err(&pack.path, format!("the file name {:?} would be written outside dicts/", f.path)));
        }
        let folder = pack.path.parent().unwrap_or(Path::new("."));
        let patches = patches_for(folder, theory, &pack.meta.version)?;
        Ok(Stock { pack, patches })
    }

    /// The version after every patch.
    pub fn version(&self) -> &str {
        self.patches.last().map_or(&self.pack.meta.version, |p| &p.to)
    }

    /// Every stock file now, by path, with its hash: the pack's hash for
    /// one no patch touches, so the content is read only for the others.
    pub fn hashes(&self) -> Result<BTreeMap<String, String>, String> {
        let mut out: BTreeMap<String, String> = self.pack.files()?.into_iter().map(|f| (f.path, f.hash)).collect();
        let touched: Vec<&str> = self.patches.iter().flat_map(|p| p.files.iter().map(|(f, _)| f.as_str())).collect();
        for file in touched {
            match self.content(file)? {
                Some(content) => out.insert(file.to_owned(), hash(&content)),
                None => out.remove(file),
            };
        }
        Ok(out)
    }

    /// One stock file now, `None` if a patch removed it.
    pub fn content(&self, file: &str) -> Result<Option<Vec<u8>>, String> {
        let mut files = BTreeMap::new();
        if self.pack.files()?.iter().any(|f| f.path == file) {
            files.insert(file.to_owned(), self.pack.read(file)?);
        }
        for patch in &self.patches {
            let only = Patch { files: patch.files.iter().filter(|(f, _)| f == file).cloned().collect(), ..patch.clone() };
            only.apply(&mut files)?;
        }
        Ok(files.remove(file))
    }

    /// Every stock file now.
    pub fn contents(&self) -> Result<BTreeMap<String, Vec<u8>>, String> {
        let mut files = self.pack.contents()?;
        for patch in &self.patches {
            patch.apply(&mut files)?;
        }
        Ok(files)
    }
}
