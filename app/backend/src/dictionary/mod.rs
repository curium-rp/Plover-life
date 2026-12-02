//! Steno dictionaries: outline → translation.
//!
//! Follows Plover's `StenoDictionary` and `StenoDictionaryCollection`:
//! a [`DictionaryStack`] asks each enabled dictionary in priority order and
//! the first one that has the outline wins.
//!
//! Kinds of dictionary:
//! - [`JsonDictionary`]: Plover's `.json` format.
//! - [`ModalDictionary`]: the `.modal` format of the `plover_modal_dictionary`
//!   plugin (Lapwing's movement keys).
//! - Rule dictionaries written in Rust, ported from Python dictionaries
//!   (Lapwing's phrasing and modifier dictionaries, see `crate::lapwing`).

mod edit;
mod modal;
pub mod role;

pub use edit::{DictionaryFile, Edit, EditError, Entry};
pub use modal::{ModalDictionary, ModalOptions};
pub use role::Role;

use std::borrow::{Borrow, Cow};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{fmt, fs, io};

use crate::json;
use crate::stroke::Stroke;

/// A byte range inside a shared translation text buffer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Span {
    pub start: u32,
    pub len: u32,
}

impl Span {
    #[inline]
    pub(crate) fn push(buf: &mut String, text: &str) -> Span {
        let start = u32::try_from(buf.len()).expect("dictionary text buffer exceeds 4 GiB");
        let len = u32::try_from(text.len()).expect("translation exceeds 4 GiB");
        buf.push_str(text);
        Span { start, len }
    }

    #[inline]
    pub(crate) fn slice<'a>(self, buf: &'a str) -> &'a str {
        let start = self.start as usize;
        &buf[start..start + self.len as usize]
    }
}

/// A sequence of strokes, as one dictionary key (`TKPWO/-G` is two strokes).
///
/// Up to 3 strokes are stored inline (zero heap allocations for >99% of entries);
/// longer outlines share a reference-counted buffer across Translation and Search.
#[derive(Clone)]
pub struct Outline(OutlineInner);

#[derive(Clone)]
enum OutlineInner {
    Inline([Stroke; 3], u8),
    Heap(Arc<Vec<Stroke>>),
}

const _: () = assert!(std::mem::size_of::<Outline>() == 16);

impl Outline {
    #[inline]
    pub fn as_slice(&self) -> &[Stroke] {
        match &self.0 {
            OutlineInner::Inline(s, len) => &s[..*len as usize],
            OutlineInner::Heap(v) => v.as_slice(),
        }
    }
}

impl Default for Outline {
    #[inline]
    fn default() -> Self {
        Outline(OutlineInner::Inline([Stroke::EMPTY; 3], 0))
    }
}

impl Deref for Outline {
    type Target = [Stroke];
    #[inline]
    fn deref(&self) -> &[Stroke] {
        self.as_slice()
    }
}

impl AsRef<[Stroke]> for Outline {
    #[inline]
    fn as_ref(&self) -> &[Stroke] {
        self.as_slice()
    }
}

impl Borrow<[Stroke]> for Outline {
    #[inline]
    fn borrow(&self) -> &[Stroke] {
        self.as_slice()
    }
}

impl PartialEq for Outline {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl Eq for Outline {}

impl PartialEq<[Stroke]> for Outline {
    #[inline]
    fn eq(&self, other: &[Stroke]) -> bool {
        self.as_slice() == other
    }
}

impl PartialOrd for Outline {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Outline {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        self.as_slice().cmp(other.as_slice())
    }
}

impl Hash for Outline {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_slice().hash(state);
    }
}

impl fmt::Debug for Outline {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_slice().fmt(f)
    }
}

impl From<&[Stroke]> for Outline {
    #[inline]
    fn from(strokes: &[Stroke]) -> Self {
        match strokes {
            [] => Outline::default(),
            [a] => Outline(OutlineInner::Inline([*a, Stroke::EMPTY, Stroke::EMPTY], 1)),
            [a, b] => Outline(OutlineInner::Inline([*a, *b, Stroke::EMPTY], 2)),
            [a, b, c] => Outline(OutlineInner::Inline([*a, *b, *c], 3)),
            many => Outline(OutlineInner::Heap(Arc::new(many.to_vec()))),
        }
    }
}

impl From<Vec<Stroke>> for Outline {
    #[inline]
    fn from(strokes: Vec<Stroke>) -> Self {
        if strokes.len() <= 3 {
            Outline::from(strokes.as_slice())
        } else {
            Outline(OutlineInner::Heap(Arc::new(strokes)))
        }
    }
}

impl From<Box<[Stroke]>> for Outline {
    #[inline]
    fn from(strokes: Box<[Stroke]>) -> Self {
        Outline::from(strokes.into_vec())
    }
}

impl From<[Stroke; 1]> for Outline {
    #[inline]
    fn from([a]: [Stroke; 1]) -> Self {
        Outline(OutlineInner::Inline([a, Stroke::EMPTY, Stroke::EMPTY], 1))
    }
}

impl From<[Stroke; 2]> for Outline {
    #[inline]
    fn from([a, b]: [Stroke; 2]) -> Self {
        Outline(OutlineInner::Inline([a, b, Stroke::EMPTY], 2))
    }
}

impl From<[Stroke; 3]> for Outline {
    #[inline]
    fn from(s: [Stroke; 3]) -> Self {
        Outline(OutlineInner::Inline(s, 3))
    }
}

impl FromIterator<Stroke> for Outline {
    fn from_iter<I: IntoIterator<Item = Stroke>>(iter: I) -> Self {
        let mut iter = iter.into_iter();
        let mut buf = [Stroke::EMPTY; 3];
        let mut len = 0usize;
        while len < 3 {
            match iter.next() {
                Some(s) => {
                    buf[len] = s;
                    len += 1;
                }
                None => return Outline(OutlineInner::Inline(buf, len as u8)),
            }
        }
        let Some(fourth) = iter.next() else {
            return Outline(OutlineInner::Inline(buf, 3));
        };
        let mut vec = Vec::with_capacity(4 + iter.size_hint().0);
        vec.extend_from_slice(&buf);
        vec.push(fourth);
        vec.extend(iter);
        Outline(OutlineInner::Heap(Arc::new(vec)))
    }
}

/// Plover's marker for an entry a higher dictionary deletes.
pub const DELETED: &str = "{plover:deleted}";

/// How outlines are written in a theory's dictionaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notation {
    /// Digits stand for the number key plus a key (`1` is `#S`). Plover
    /// theory has this; Lapwing has no number key, so a digit is an error.
    pub numbers: bool,
}

impl Notation {
    pub const PLOVER: Notation = Notation { numbers: true };
    pub const LAPWING: Notation = Notation { numbers: false };

    /// Parses `STKPW/-G` into strokes. `None` if any stroke is not valid steno.
    /// An empty part is Plover's prefix stroke: `/WORD` only matches at the
    /// start of a word.
    pub fn parse(self, text: &str) -> Option<Outline> {
        if text.is_empty() {
            return Some(Outline::default());
        }
        text.split('/')
            .enumerate()
            .map(|(i, part)| {
                if part.is_empty() {
                    return (i == 0).then_some(Stroke::EMPTY);
                }
                if !self.numbers && part.bytes().any(|b| b.is_ascii_digit()) {
                    return None;
                }
                Stroke::parse(part)
            })
            .collect()
    }

    /// One stroke as Plover writes it (RTF/CRE). With numbers, the number key
    /// and keys that have a digit become digits: `#S` is `1`, `#S-T` is
    /// `1-9`, `#W-S` stays as it is (ported from plover_stroke's
    /// `stroke_to_str`).
    pub fn write(self, stroke: Stroke) -> String {
        if self.numbers && stroke.contains("#") && DIGIT_KEYS.iter().any(|(k, _)| stroke.contains(k)) {
            digits_for(stroke)
        } else {
            stroke.to_outline()
        }
    }

    /// Strokes joined by `/`.
    pub fn write_outline(self, outline: &[Stroke]) -> String {
        outline.iter().map(|s| self.write(*s)).collect::<Vec<_>>().join("/")
    }
}

/// Keys that have a digit when the number key is down.
const DIGIT_KEYS: [(&str, char); 10] = [
    ("S-", '1'), ("T-", '2'), ("P-", '3'), ("H-", '4'), ("A-", '5'),
    ("O-", '0'), ("-F", '6'), ("-P", '7'), ("-L", '8'), ("-T", '9'),
];

fn digits_for(stroke: Stroke) -> String {
    let keys = stroke.keys();
    let implicit = keys.iter().any(|k| matches!(*k, "A-" | "O-" | "*" | "-E" | "-U"));
    let mut hyphen = !implicit;
    let mut out = String::new();
    for key in keys {
        if key == "#" {
            continue;
        }
        if hyphen && key.starts_with('-') {
            out.push('-');
            hyphen = false;
        }
        match DIGIT_KEYS.iter().find(|(k, _)| *k == key) {
            Some((_, d)) => out.push(*d),
            None => out.push_str(key.trim_matches('-')),
        }
    }
    out
}

/// Writes strokes as a dictionary key: `TKPWO/-G`.
pub fn outline_text(outline: &[Stroke]) -> String {
    outline.iter().map(|s| s.to_outline()).collect::<Vec<_>>().join("/")
}

/// One dictionary in a [`DictionaryStack`].
pub trait Dictionary: Send {
    /// Short name shown to the user, usually the file name.
    fn name(&self) -> &str;

    /// The most strokes any outline in this dictionary has.
    fn longest_key(&self) -> usize;

    /// The translation for an outline, or `None` if this dictionary does not
    /// have it. Takes `&mut self` because modal dictionaries track the
    /// strokes they have seen.
    fn lookup(&mut self, outline: &[Stroke]) -> Option<String>;

    /// Called once after every stroke has been translated (Plover's
    /// `stroked` hook). Only stateful dictionaries need it.
    fn stroke_done(&mut self) {}

    /// Resets per-stroke lookup state when a macro (`{*}`, `{*+}`) re-enters
    /// translation for another stroke inside the same `translate_as` call,
    /// without deactivating modal state.
    fn restart_stroke(&mut self) {}

    /// Resets any stateful dictionary (such as a modal dictionary) back to
    /// its initial inactive state.
    fn reset(&mut self) {}

    /// The translation for an outline without changing any state, for
    /// search and "who writes this". `None` for modal dictionaries, whose
    /// answer depends on the strokes before.
    fn peek(&self, outline: &[Stroke]) -> Option<Cow<'_, str>> {
        self.as_json()?.get(outline).map(Cow::Borrowed)
    }

    /// The translation an outline would produce right now without mutating
    /// state, including active modal dictionaries (used by Hold-to-Move).
    fn peek_live(&self, outline: &[Stroke]) -> Option<Cow<'_, str>> {
        self.peek(outline)
    }

    /// Every entry, for search's reverse lookup: a `.json` file's table, or
    /// everything a rule module writes. `None` for modal dictionaries.
    fn entries(&self) -> Option<Box<dyn Iterator<Item = (&[Stroke], &str)> + '_>> {
        let json = self.as_json()?;
        Some(Box::new(json.iter()))
    }

    /// Applies one overlay commit (`crate::overlay`): `Some` writes it,
    /// `None` deletes it. False when this kind of dictionary takes no edits.
    fn set_entry(&mut self, outline: Outline, translation: Option<String>) -> bool {
        match self.as_json_mut() {
            Some(json) => {
                json.set(outline, translation);
                true
            }
            None => false,
        }
    }

    /// The entries, for dictionaries that are a plain table.
    fn as_json(&self) -> Option<&JsonDictionary> {
        None
    }

    /// The same table, to apply overlay commits to (`crate::overlay`).
    fn as_json_mut(&mut self) -> Option<&mut JsonDictionary> {
        None
    }

    /// The modal dictionary, for `.modal` files.
    fn as_modal_mut(&mut self) -> Option<&mut ModalDictionary> {
        None
    }

    /// The rule module, for a built-in one (`crate::lapwing`).
    fn as_rule(&self) -> Option<&crate::lapwing::RuleDictionary> {
        None
    }

    /// The same, to put table edits on it.
    fn as_rule_mut(&mut self) -> Option<&mut crate::lapwing::RuleDictionary> {
        None
    }
}

/// Why a dictionary file could not be loaded.
#[derive(Debug)]
pub enum LoadError {
    Io(PathBuf, io::Error),
    Json(PathBuf, json::Error),
    /// The file is JSON but not the expected shape.
    Format(PathBuf, &'static str),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Io(p, e) => write!(f, "{}: {e}", p.display()),
            LoadError::Json(p, e) => write!(f, "{}: {e}", p.display()),
            LoadError::Format(p, e) => write!(f, "{}: {e}", p.display()),
        }
    }
}

impl std::error::Error for LoadError {}

/// Reads a dictionary file as text: UTF-8, else Latin-1 (as Plover does).
pub(crate) fn read_text(path: &Path) -> Result<String, LoadError> {
    let bytes = fs::read(path).map_err(|e| LoadError::Io(path.to_owned(), e))?;
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").map(<[u8]>::to_vec).unwrap_or(bytes);
    Ok(match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => e.into_bytes().iter().map(|&b| b as char).collect(),
    })
}

pub(crate) fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// Reads `"outline": "translation"` pairs into a table. Later duplicates win,
/// as in Python's `dict`. Returns the table and the count of keys or values
/// that were skipped because they are not valid.
pub(crate) fn read_entries(
    entries: &[(String, json::Value)],
    notation: Notation,
) -> (HashMap<Outline, String>, usize) {
    let mut table = HashMap::with_capacity(entries.len());
    let mut invalid = 0;
    for (key, value) in entries {
        match (notation.parse(key), value.as_str()) {
            (Some(outline), Some(text)) => {
                table.insert(outline, text.to_owned());
            }
            _ => invalid += 1,
        }
    }
    (table, invalid)
}

pub(crate) fn longest<V>(table: &HashMap<Outline, V>) -> usize {
    table.keys().map(|k| k.len()).max().unwrap_or(0)
}

/// A Plover `.json` dictionary.
#[derive(Clone, Debug, Default)]
pub struct JsonDictionary {
    name: String,
    text: Arc<String>,
    entries: HashMap<Outline, Span>,
    longest_key: usize,
    invalid: usize,
}

impl JsonDictionary {
    /// Parses dictionary text. `name` is what the user sees.
    pub fn parse(name: &str, source: &str, notation: Notation) -> Result<JsonDictionary, json::Error> {
        // Rough initial capacities avoid repeated reallocs without building an AST.
        let mut text = String::with_capacity(source.len() / 2);
        let mut entries = HashMap::with_capacity(source.len() / 28);
        let mut longest_key = 0usize;
        let mut invalid = 0usize;
        json::parse_object_strings(source, |key, value| match (notation.parse(key), value) {
            (Some(outline), Some(t)) => {
                longest_key = longest_key.max(outline.len());
                let span = Span::push(&mut text, t);
                entries.insert(outline, span);
            }
            _ => invalid += 1,
        })?;
        text.shrink_to_fit();
        entries.shrink_to_fit();
        Ok(JsonDictionary { name: name.to_owned(), text: Arc::new(text), entries, longest_key, invalid })
    }

    pub fn load(path: &Path, notation: Notation) -> Result<JsonDictionary, LoadError> {
        let text = read_text(path)?;
        JsonDictionary::parse(&file_name(path), &text, notation).map_err(|e| LoadError::Json(path.to_owned(), e))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Keys that were skipped because they are not valid steno.
    pub fn invalid_count(&self) -> usize {
        self.invalid
    }

    #[inline]
    pub fn get(&self, outline: &[Stroke]) -> Option<&str> {
        self.entries.get(outline).map(|s| s.slice(&self.text))
    }

    pub fn iter(&self) -> impl Iterator<Item = (&[Stroke], &str)> {
        let buf = self.text.as_str();
        self.entries.iter().map(move |(k, s)| (k.as_slice(), s.slice(buf)))
    }

    /// Shared translation text buffer for zero-copy search indexing.
    pub(crate) fn shared_text(&self) -> Arc<String> {
        self.text.clone()
    }

    /// Outlines and their byte spans inside [`shared_text`](Self::shared_text).
    pub(crate) fn iter_spans(&self) -> impl Iterator<Item = (&Outline, Span)> {
        self.entries.iter().map(|(k, &s)| (k, s))
    }

    /// A dictionary with no entries yet (`user.json` before its first edit).
    pub fn empty(name: &str) -> JsonDictionary {
        JsonDictionary { name: name.to_owned(), ..JsonDictionary::default() }
    }

    /// Sets one entry, or removes it with `None`: an overlay commit
    /// (`crate::overlay`) applied to the loaded file.
    pub fn set(&mut self, outline: Outline, translation: Option<String>) {
        match translation {
            Some(text) => {
                self.longest_key = self.longest_key.max(outline.len());
                let span = Span::push(Arc::make_mut(&mut self.text), &text);
                self.entries.insert(outline, span);
            }
            None => {
                let was = outline.len();
                if self.entries.remove(&outline).is_some() && was == self.longest_key {
                    self.longest_key = longest(&self.entries);
                }
            }
        }
    }
}

impl Dictionary for JsonDictionary {
    fn name(&self) -> &str {
        &self.name
    }
    fn longest_key(&self) -> usize {
        self.longest_key
    }
    fn lookup(&mut self, outline: &[Stroke]) -> Option<String> {
        self.get(outline).map(str::to_owned)
    }
    fn as_json(&self) -> Option<&JsonDictionary> {
        Some(self)
    }
    fn as_json_mut(&mut self) -> Option<&mut JsonDictionary> {
        Some(self)
    }
}

/// A dictionary in the stack, with its on/off switch.
pub struct StackEntry {
    pub dictionary: Box<dyn Dictionary>,
    pub enabled: bool,
    /// Where it came from: the stack item's file. Two files in different
    /// folders can share a name, never a source.
    pub source: String,
}

/// Dictionaries in priority order, highest first (Plover's
/// `StenoDictionaryCollection`).
#[derive(Default)]
pub struct DictionaryStack {
    entries: Vec<StackEntry>,
}

impl DictionaryStack {
    pub fn new() -> DictionaryStack {
        DictionaryStack::default()
    }

    /// Adds a dictionary below the ones already in the stack.
    pub fn push(&mut self, dictionary: Box<dyn Dictionary>) {
        let source = dictionary.name().to_owned();
        self.push_from(source, dictionary);
    }

    /// [`push`](Self::push), noting where the dictionary came from.
    pub fn push_from(&mut self, source: String, dictionary: Box<dyn Dictionary>) {
        self.entries.push(StackEntry { dictionary, enabled: true, source });
    }

    pub fn entries(&self) -> &[StackEntry] {
        &self.entries
    }

    pub fn entries_mut(&mut self) -> &mut Vec<StackEntry> {
        &mut self.entries
    }

    /// Turns a dictionary on or off by name. False if there is none.
    pub fn set_enabled(&mut self, name: &str, enabled: bool) -> bool {
        match self.entries.iter_mut().find(|e| e.dictionary.name() == name) {
            Some(e) => {
                e.enabled = enabled;
                true
            }
            None => false,
        }
    }

    /// The most strokes any enabled dictionary looks at.
    pub fn longest_key(&self) -> usize {
        self.entries.iter().filter(|e| e.enabled).map(|e| e.dictionary.longest_key()).max().unwrap_or(0)
    }

    /// The translation from the highest dictionary that has the outline.
    /// An entry of `{plover:deleted}` hides the outline from lower
    /// dictionaries and returns `None`.
    pub fn lookup(&mut self, outline: &[Stroke]) -> Option<String> {
        let found = self.lookup_keep_deleted(outline)?;
        (!found.eq_ignore_ascii_case(DELETED)).then_some(found)
    }

    /// Like [`lookup`](Self::lookup), but returns `{plover:deleted}` as is.
    pub fn lookup_keep_deleted(&mut self, outline: &[Stroke]) -> Option<String> {
        self.find(outline).map(|(_, text)| text)
    }

    /// The index of the dictionary that answered, and its translation
    /// (`{plover:deleted}` included).
    pub fn find(&mut self, outline: &[Stroke]) -> Option<(usize, String)> {
        let len = outline.len();
        if len == 0 || len > self.longest_key() {
            return None;
        }
        self.entries
            .iter_mut()
            .enumerate()
            .filter(|(_, e)| e.enabled && len <= e.dictionary.longest_key())
            .find_map(|(i, e)| e.dictionary.lookup(outline).map(|text| (i, text)))
    }

    /// Tells every dictionary a stroke has been translated.
    pub fn stroke_done(&mut self) {
        for e in &mut self.entries {
            e.dictionary.stroke_done();
        }
    }

    /// Resets per-stroke lookup state across dictionaries when a macro
    /// re-enters translation within the same stroke.
    pub fn restart_stroke(&mut self) {
        for e in &mut self.entries {
            e.dictionary.restart_stroke();
        }
    }

    /// Resets all stateful dictionaries in the stack.
    pub fn reset(&mut self) {
        for e in &mut self.entries {
            e.dictionary.reset();
        }
    }
}
