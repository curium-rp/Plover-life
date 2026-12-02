//! Editing a Plover `.json` dictionary file.
//!
//! The file is read again for every edit and only the edited outline changes:
//! the order, and entries the engine can't use (bad keys, values that are not
//! strings), are written back as they were. Lines look like Plover's own
//! (one entry per line, UTF-8), keeping the file's indent and line endings.

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::{fmt, fs, io};

use super::{read_text, LoadError, Notation, Outline};
use crate::json::{self, Value};

/// What to change. Outlines are compared as strokes, so `1` and `#S` are the
/// same entry in Plover notation.
#[derive(Clone, Copy, Debug)]
pub enum Edit<'a> {
    Add { stroke: &'a str, translation: &'a str },
    /// `key` is the entry as written in the file; `expected` is what the
    /// user was looking at, so a change made meanwhile is never overwritten.
    Change { key: &'a str, expected: &'a str, stroke: &'a str, translation: &'a str },
    Delete { key: &'a str, expected: &'a str },
    /// Puts back a deleted entry. `key` is as it was written, steno or not.
    Restore { key: &'a str, translation: &'a str },
}

#[derive(Debug, PartialEq, Eq)]
pub enum EditError {
    NotSteno(String),
    /// Another entry in this file has the outline.
    Taken { key: String, translation: String },
    /// The entry is not what the caller saw.
    Stale,
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::NotSteno(text) if text.trim().is_empty() => f.write_str("Type a stroke."),
            EditError::NotSteno(text) => write!(f, "{text} is not valid steno. Keys go in steno order: #STKPWHRAO*EUFRPBLGTSDZ."),
            EditError::Taken { key, translation } => write!(f, "{key} already writes \u{201c}{translation}\u{201d} in this dictionary. Edit that entry instead."),
            EditError::Stale => f.write_str("This entry changed in the file. Filter again to see its current value."),
        }
    }
}

/// One entry as lookups see it: the last of any duplicates.
#[derive(Clone, Debug)]
pub struct Entry {
    pub key: String,
    /// `None` if the key is not valid steno (the engine skips it).
    pub outline: Option<Outline>,
    pub translation: String,
}

/// A dictionary file's entries in file order.
#[derive(Clone, Debug)]
pub struct DictionaryFile {
    pairs: Vec<(String, Value)>,
    indent: String,
    newline: &'static str,
}

impl Default for DictionaryFile {
    fn default() -> Self {
        DictionaryFile { pairs: Vec::new(), indent: String::new(), newline: "\n" }
    }
}

impl DictionaryFile {
    pub fn parse(text: &str) -> Result<DictionaryFile, json::Error> {
        let Value::Object(pairs) = json::parse(text)? else {
            return Err(json::Error { line: 1, column: 1, message: "a dictionary must be a JSON object" });
        };
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let indent = text
            .lines()
            .nth(1)
            .filter(|line| line.trim_start_matches([' ', '\t']).starts_with('"'))
            .map(|line| line[..line.len() - line.trim_start_matches([' ', '\t']).len()].to_owned())
            .unwrap_or_default();
        Ok(DictionaryFile { pairs, indent, newline })
    }

    /// A file holding `entries` (key, translation), laid out like `like`.
    pub fn with_entries(like: &DictionaryFile, entries: impl IntoIterator<Item = (String, String)>) -> DictionaryFile {
        let pairs = entries.into_iter().map(|(k, v)| (k, Value::String(v))).collect();
        DictionaryFile { pairs, indent: like.indent.clone(), newline: like.newline }
    }

    pub fn read(path: &Path) -> Result<DictionaryFile, LoadError> {
        DictionaryFile::parse(&read_text(path)?).map_err(|e| LoadError::Json(path.to_owned(), e))
    }

    pub fn to_text(&self) -> String {
        let nl = self.newline;
        let lines: Vec<String> =
            self.pairs.iter().map(|(key, value)| format!("{}{}: {}", self.indent, json::quote(key), value.to_json())).collect();
        if lines.is_empty() {
            return format!("{{{nl}}}{nl}");
        }
        format!("{{{nl}{}{nl}}}{nl}", lines.join(&format!(",{nl}")))
    }

    /// Every key and value as written, duplicates included.
    pub fn pairs(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.pairs.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// Sets a key exactly as written (no steno reading): the value replaces
    /// the last one and repeats of the key go, or it is added after the key
    /// `after` ("" first; missing or `None`: at the end). `None` drops the
    /// key. For stock patches (`backend::pack`).
    pub fn set_raw(&mut self, key: &str, value: Option<Value>, after: Option<&str>) {
        let last = self.pairs.iter().rposition(|(k, _)| k == key);
        match (value, last) {
            (Some(value), Some(at)) => {
                self.pairs[at].1 = value;
                let mut i = 0;
                self.pairs.retain(|(k, _)| {
                    i += 1;
                    k != key || i - 1 == at
                });
            }
            (Some(value), None) => {
                let at = match after {
                    Some("") => 0,
                    Some(after) => self.pairs.iter().rposition(|(k, _)| k == after).map_or(self.pairs.len(), |i| i + 1),
                    None => self.pairs.len(),
                };
                self.pairs.insert(at, (key.to_owned(), value));
            }
            (None, _) => self.pairs.retain(|(k, _)| k != key),
        }
    }

    /// The entries with string values, one per outline, in file order.
    pub fn entries(&self, notation: Notation) -> Vec<Entry> {
        let mut entries: Vec<Option<Entry>> = Vec::with_capacity(self.pairs.len());
        let mut seen: HashMap<Outline, usize> = HashMap::with_capacity(self.pairs.len());
        for (key, value) in &self.pairs {
            let Some(text) = value.as_str() else { continue };
            let outline = notation.parse(key);
            if let Some(outline) = &outline
                && let Some(earlier) = seen.insert(outline.clone(), entries.len())
            {
                entries[earlier] = None;
            }
            entries.push(Some(Entry { key: key.clone(), outline, translation: text.to_owned() }));
        }
        entries.into_iter().flatten().collect()
    }

    /// Applies one edit. Returns the key as written, or `None` after a
    /// delete. Nothing changes on an error.
    pub fn apply(&mut self, edit: Edit<'_>, notation: Notation) -> Result<Option<String>, EditError> {
        match edit {
            Edit::Add { stroke, translation } => {
                let (key, outline) = read_stroke(stroke, notation)?;
                self.check_free(&self.matching_outline(&outline, notation))?;
                // New entries go first, where the manager shows them.
                self.pairs.insert(0, (key.clone(), Value::String(translation.to_owned())));
                Ok(Some(key))
            }
            Edit::Restore { key, translation } => {
                self.check_free(&self.matching_key(key, notation))?;
                self.pairs.insert(0, (key.to_owned(), Value::String(translation.to_owned())));
                Ok(Some(key.to_owned()))
            }
            Edit::Delete { key, expected } => {
                let found = self.current(key, expected, notation)?;
                // Every duplicate goes: one left behind would take its place.
                self.remove(&found);
                Ok(None)
            }
            Edit::Change { key, expected, stroke, translation } => {
                let found = self.current(key, expected, notation)?;
                let last = found[found.len() - 1];
                let old = notation.parse(key);
                let new_key = if stroke == key {
                    key.to_owned() // also lets a key that isn't steno keep its spelling
                } else {
                    let (typed, outline) = read_stroke(stroke, notation)?;
                    if old.as_ref() == Some(&outline) {
                        key.to_owned()
                    } else {
                        self.check_free(&self.matching_outline(&outline, notation))?;
                        typed
                    }
                };
                self.pairs[last] = (new_key.clone(), Value::String(translation.to_owned()));
                self.remove(&found[..found.len() - 1]);
                Ok(Some(new_key))
            }
        }
    }

    fn matching_outline(&self, outline: &Outline, notation: Notation) -> Vec<usize> {
        (0..self.pairs.len()).filter(|&i| notation.parse(&self.pairs[i].0).as_ref() == Some(outline)).collect()
    }

    /// The lines of `key`'s entry. A key that isn't steno is only itself.
    fn matching_key(&self, key: &str, notation: Notation) -> Vec<usize> {
        match notation.parse(key) {
            Some(outline) => self.matching_outline(&outline, notation),
            None => (0..self.pairs.len()).filter(|&i| self.pairs[i].0 == key).collect(),
        }
    }

    /// Where `key`'s entry is, if it still says `expected`.
    fn current(&self, key: &str, expected: &str, notation: Notation) -> Result<Vec<usize>, EditError> {
        let found = self.matching_key(key, notation);
        let shown = found.iter().rev().find_map(|&i| self.pairs[i].1.as_str());
        if shown == Some(expected) { Ok(found) } else { Err(EditError::Stale) }
    }

    fn check_free(&self, found: &[usize]) -> Result<(), EditError> {
        match found.last() {
            Some(&i) => Err(EditError::Taken { key: self.pairs[i].0.clone(), translation: self.pairs[i].1.as_str().unwrap_or("").to_owned() }),
            None => Ok(()),
        }
    }

    fn remove(&mut self, sorted: &[usize]) {
        for &i in sorted.iter().rev() {
            self.pairs.remove(i);
        }
    }

    /// Replaces the file in one step: a crash leaves the old one or the new
    /// one, never half of one.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        // Write through a link, not over it.
        let target = if path.exists() { fs::canonicalize(path)? } else { path.to_owned() };
        if target.exists() && fs::metadata(&target)?.permissions().readonly() {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the file is read-only"));
        }
        let mut name = target.file_name().unwrap_or_default().to_owned();
        name.push(format!(".{}-{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let temp = target.with_file_name(name);
        let written = (|| {
            let mut file = fs::File::create(&temp)?;
            file.write_all(self.to_text().as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, &target)
        })();
        if written.is_err() {
            let _ = fs::remove_file(&temp);
        }
        written
    }
}

/// A typed stroke as a key: spaces separate strokes, case doesn't matter, and
/// only a leading empty stroke (`/TEFT`, start of a word) is allowed.
fn read_stroke(text: &str, notation: Notation) -> Result<(String, Outline), EditError> {
    let key = text.split_whitespace().collect::<Vec<_>>().join("/").to_uppercase();
    let bad = || EditError::NotSteno(key.clone());
    if key.is_empty() || key == "/" || key.split('/').skip(1).any(str::is_empty) {
        return Err(bad());
    }
    let outline = notation.parse(&key).ok_or_else(bad)?;
    Ok((key, outline))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(text: &str) -> DictionaryFile {
        DictionaryFile::parse(text).unwrap()
    }

    #[test]
    #[ignore = "retired: reads the real dictionaries, run when the engine changes"]
    fn rewrites_the_real_dictionaries_without_changing_them() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"));
        let root = std::env::var_os("PLOVERRS_DICTS")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| Some(base.join("../../userdata/dicts")).filter(|p| p.is_dir()))
            .unwrap_or_else(|| base.join("../../dicts"));
        for theory in ["plover", "lapwing"] {
            let Ok(files) = fs::read_dir(root.join(theory)) else { continue };
            for path in files.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "json")) {
                let text = read_text(&path).unwrap();
                let before = json::parse(&text).unwrap();
                let after = file(&text).to_text();
                assert_eq!(json::parse(&after).unwrap(), before, "{}", path.display());
                // Same lines, so an edit shows as a one-line change.
                assert_eq!(after.lines().count(), file(&after).to_text().lines().count(), "{}", path.display());
            }
        }
    }
}
