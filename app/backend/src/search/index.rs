//! The reverse index for Advanced Search (`search-engine.md` §8.6): every
//! outline the loaded stack writes, by the text it writes.
//!
//! Built from what the engine loaded: each dictionary that is on, highest
//! first, overlays applied, the rule modules through their own list of what
//! they write. An outline belongs to the highest dictionary that has it, as
//! when typing; `{plover:deleted}` hides it. `.modal` dictionaries depend on
//! the strokes before them, so they are left out (§11).
//!
//! The index is also a [`Dictionary`]: routes are checked by typing them
//! through the real translator over it ([`super::route`]).
//!
//! Building it holds the engine only to copy the entries ([`Snapshot`]);
//! the rest runs while strokes go on. An edit patches the outlines it
//! changed ([`Index::patch`]) instead of building it again.

use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::sync::Arc;

use super::punctuation::fold_key;
use super::{describe, Kind};
use crate::dictionary::{Dictionary, DictionaryStack, FastBuildHasher, FastMap, Notation, Outline, Span, DELETED};
use crate::labels::{self, Part};
use crate::orthography::Orthography;
use crate::stroke::Stroke;

/// What an entry is, as a piece of a route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    /// Plain text: a word, a phrase or a number.
    Root,
    /// `{un^}`
    Prefix,
    /// `{^ing}`
    Suffix,
    /// `{^-^}`
    Infix,
    /// `{&a}`: glued letters or digits.
    Spelled,
    /// Punctuation: `{.}`, `{^,}`.
    Mark,
    /// Formatting only: capitalize, attach, retro capitalize or join.
    Command,
    /// Anything else: shortcuts, Plover commands, modes, `{}`.
    Other,
}

/// What a formatting command does, for building routes (packed into 1 byte).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effect(u8);

impl Effect {
    const CAP: u8 = 1 << 0;
    const UPPER: u8 = 1 << 1;
    const LOWER: u8 = 1 << 2;
    const ATTACH: u8 = 1 << 3;
    const RETRO_CAP: u8 = 1 << 4;
    const RETRO_JOIN: u8 = 1 << 5;
    const NEWLINE: u8 = 1 << 6;

    /// `{-|}`: capitalize the next word.
    #[inline]
    pub fn cap(self) -> bool { self.0 & Self::CAP != 0 }
    /// `{<}`: the next word in capitals.
    #[inline]
    pub fn upper(self) -> bool { self.0 & Self::UPPER != 0 }
    /// `{>}`: the next word's first letter in lower case.
    #[inline]
    pub fn lower(self) -> bool { self.0 & Self::LOWER != 0 }
    /// `{^}`: no space before the next word.
    #[inline]
    pub fn attach(self) -> bool { self.0 & Self::ATTACH != 0 }
    /// `{*-|}`: capitalize the last word.
    #[inline]
    pub fn retro_cap(self) -> bool { self.0 & Self::RETRO_CAP != 0 }
    /// `{*!}`: join the last two words.
    #[inline]
    pub fn retro_join(self) -> bool { self.0 & Self::RETRO_JOIN != 0 }
    /// A line break comes with it (Enter).
    #[inline]
    pub fn newline(self) -> bool { self.0 & Self::NEWLINE != 0 }
}

/// Where a record's stripped text lives: usually the same as its translation
/// (0 extra bytes), empty, or a byte span inside `Index::extra`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TextRef {
    start: u32,
    len: u32,
}

impl TextRef {
    const SAME: TextRef = TextRef { start: u32::MAX, len: 0 };
    const EMPTY: TextRef = TextRef { start: u32::MAX, len: 1 };

    #[inline]
    fn from_span(span: Span) -> TextRef {
        TextRef { start: span.start, len: span.len }
    }
}

/// One outline and what it writes (40 bytes inline, zero per-record heap allocs).
#[derive(Clone)]
pub struct Record {
    pub outline: Outline,
    translation: Span,
    text: TextRef,
    pub source: u16,
    /// Keys pressed over the whole outline.
    pub keys: u16,
    pub piece: Piece,
    pub effect: Effect,
    /// `true` when `translation` indexes `Index::extra` instead of `Index::source_texts[source]`.
    in_extra: bool,
}

const _: () = assert!(std::mem::size_of::<Record>() == 40);

const HIDDEN: u32 = u32::MAX;

/// Plover's number keys, 1 to 9 then 0.
const DIGITS: [&str; 10] = ["S-", "T-", "P-", "H-", "A-", "O-", "-F", "-P", "-L", "-T"];
const NUMBER_BAR: &str = "number-bar";

struct SourceSnap {
    name: String,
    text: Option<Arc<String>>,
    pooled: Vec<(Outline, Span)>,
    extra_text: String,
    extra: Vec<(Outline, Span)>,
}

/// The entries of the dictionaries that are on, sharing their `Arc<String>`
/// text buffers so the index is built off the engine lock without copying strings.
pub struct Snapshot {
    sources: Vec<SourceSnap>,
}

impl Snapshot {
    pub fn take(stack: &DictionaryStack) -> Snapshot {
        let sources = stack
            .entries()
            .iter()
            .filter(|e| e.enabled)
            .filter_map(|e| {
                let name = e.dictionary.name().to_owned();
                if let Some(json) = e.dictionary.as_json() {
                    let pooled = json.iter_spans().filter(|(o, _)| !o.is_empty()).map(|(o, s)| (o.clone(), s)).collect();
                    return Some(SourceSnap { name, text: Some(json.shared_text()), pooled, extra_text: String::new(), extra: Vec::new() });
                }
                if let Some(rule) = e.dictionary.as_rule() {
                    let (text, base, edits) = rule.shared_written();
                    let pooled = base
                        .iter()
                        .filter(|(o, _)| !o.is_empty() && !edits.contains_key(o))
                        .map(|(o, s)| (o.clone(), *s))
                        .collect();
                    let mut extra_text = String::new();
                    let mut extra = Vec::new();
                    for (o, t) in edits {
                        if let Some(t) = t.as_deref()
                            && !o.is_empty()
                        {
                            let span = Span::push(&mut extra_text, t);
                            extra.push((o.clone(), span));
                        }
                    }
                    return Some(SourceSnap { name, text: Some(text), pooled, extra_text, extra });
                }
                let entries = e.dictionary.entries()?;
                let mut extra_text = String::new();
                let mut extra = Vec::new();
                for (o, t) in entries {
                    if !o.is_empty() {
                        let span = Span::push(&mut extra_text, t);
                        extra.push((Outline::from(o), span));
                    }
                }
                Some(SourceSnap { name, text: None, pooled: Vec::new(), extra_text, extra })
            })
            .collect();
        Snapshot { sources }
    }
}

/// The reverse index of one loaded stack.
#[derive(Clone)]
pub struct Index {
    pub notation: Notation,
    pub lapwing: bool,
    pub orthography: Arc<Orthography>,
    /// Dictionary names, by `Record::source`.
    pub sources: Vec<String>,
    /// Shared translation text buffers, parallel to `sources`.
    source_texts: Vec<Option<Arc<String>>>,
    /// Contiguous buffer for stripped texts (when `text != translation`),
    /// number-bar translations, rule overlay edits, and live `patch()` entries.
    extra: String,
    pub records: Vec<Record>,
    forward: FastMap<Outline, u32>,
    pub longest: usize,
    has_prefix: bool,
    /// Flat CSR record-id list for `lexemes` (eliminates ~220k `Vec<u32>` allocs).
    lexeme_ids: Vec<u32>,
    /// Lower-case text (`fold_key`) → `(start, len)` in `lexeme_ids`, fewest strokes then keys first.
    lexemes: FastMap<Box<str>, (u32, u32)>,
    /// Live `patch()` overrides on top of `lexemes` (empty until edited).
    lexeme_overrides: FastMap<Box<str>, Vec<u32>>,
    /// Formatting commands ([`Piece::Command`]), fewest strokes then keys first.
    pub commands: Vec<u32>,
    /// Commands and shortcuts by their label, lower case ("ctrl+c",
    /// "toggle steno output"), fewest strokes then keys first.
    labels: FastMap<Box<str>, Vec<u32>>,
    /// Records an edit replaced: still in `records`, so ids stay, but
    /// nothing points at them.
    dead: usize,
}

impl Index {
    /// Indexes the dictionaries that are on. A few hundred milliseconds for
    /// Plover, about a second for Lapwing with its rule modules.
    pub fn build(stack: &DictionaryStack, notation: Notation, lapwing: bool, orthography: Arc<Orthography>) -> Index {
        Index::from_snapshot(Snapshot::take(stack), notation, lapwing, orthography)
    }

    /// [`build`](Self::build) from entries already snapshotted.
    pub fn from_snapshot(snapshot: Snapshot, notation: Notation, lapwing: bool, orthography: Arc<Orthography>) -> Index {
        let est: usize = snapshot.sources.iter().map(|s| s.pooled.len() + s.extra.len()).sum();
        let mut index = Index {
            notation,
            lapwing,
            orthography,
            sources: Vec::with_capacity(snapshot.sources.len()),
            source_texts: Vec::with_capacity(snapshot.sources.len()),
            extra: String::new(),
            records: Vec::with_capacity(est),
            forward: FastMap::with_capacity_and_hasher(est, FastBuildHasher),
            longest: 1,
            has_prefix: false,
            lexeme_ids: Vec::new(),
            lexemes: FastMap::with_hasher(FastBuildHasher),
            lexeme_overrides: FastMap::with_hasher(FastBuildHasher),
            commands: Vec::new(),
            labels: FastMap::with_hasher(FastBuildHasher),
            dead: 0,
        };
        for snap in snapshot.sources {
            let source = index.sources.len() as u16;
            index.sources.push(snap.name);
            index.source_texts.push(snap.text);
            // Entries backed by the dictionary's shared `Arc<String>` buffer.
            if let Some(buf) = index.source_texts[source as usize].clone() {
                let buf = buf.as_str();
                for (outline, span) in snap.pooled {
                    let Entry::Vacant(slot) = index.forward.entry(outline) else { continue };
                    let translation = span.slice(buf);
                    if translation.eq_ignore_ascii_case(DELETED) {
                        slot.insert(HIDDEN);
                        continue;
                    }
                    let id = index.records.len() as u32;
                    index.longest = index.longest.max(slot.key().len());
                    if slot.key().first().is_some_and(|s| s.is_empty()) {
                        index.has_prefix = true;
                    }
                    let rec = make_record(slot.key(), translation, span, false, source, &mut index.extra);
                    index.records.push(rec);
                    slot.insert(id);
                }
            }
            // Extra entries (rule overlay edits or custom Dictionary impls).
            for (outline, span) in snap.extra {
                let Entry::Vacant(slot) = index.forward.entry(outline) else { continue };
                let translation = span.slice(&snap.extra_text);
                if translation.eq_ignore_ascii_case(DELETED) {
                    slot.insert(HIDDEN);
                    continue;
                }
                let id = index.records.len() as u32;
                index.longest = index.longest.max(slot.key().len());
                if slot.key().first().is_some_and(|s| s.is_empty()) {
                    index.has_prefix = true;
                }
                let extra_span = Span::push(&mut index.extra, translation);
                let rec = make_record(slot.key(), translation, extra_span, true, source, &mut index.extra);
                index.records.push(rec);
                slot.insert(id);
            }
        }
        if notation.numbers {
            index.number_bar();
        }
        let mut temp_lexemes: FastMap<Box<str>, Vec<u32>> = FastMap::with_capacity_and_hasher(index.records.len() / 2, FastBuildHasher);
        for id in 0..index.records.len() as u32 {
            let record = &index.records[id as usize];
            let text = index.text(record);
            if !text.is_empty() {
                temp_lexemes.entry(fold_key(text).into()).or_default().push(id);
            }
            if record.piece == Piece::Command {
                index.commands.push(id);
            }
            if matches!(record.piece, Piece::Command | Piece::Other) {
                let label = describe(index.translation(record)).1.to_lowercase();
                if !label.is_empty() {
                    index.labels.entry(label.into()).or_default().push(id);
                }
            }
        }
        let records = &index.records;
        let ord = |id: &u32| order(&records[*id as usize]);
        for rows in index.labels.values_mut() {
            rows.sort_by_key(ord);
        }
        index.commands.sort_by_key(ord);
        let total_ids: usize = temp_lexemes.values().map(Vec::len).sum();
        let mut lexeme_ids = Vec::with_capacity(total_ids);
        let mut lexemes = FastMap::with_capacity_and_hasher(temp_lexemes.len(), FastBuildHasher);
        for (key, mut rows) in temp_lexemes {
            rows.sort_by_key(ord);
            let start = u32::try_from(lexeme_ids.len()).expect("lexeme index exceeds u32");
            let len = u32::try_from(rows.len()).expect("lexeme list exceeds u32");
            lexeme_ids.extend_from_slice(&rows);
            lexemes.insert(key, (start, len));
        }
        index.lexeme_ids = lexeme_ids;
        index.lexemes = lexemes;
        index.extra.shrink_to_fit();
        index.records.shrink_to_fit();
        index.forward.shrink_to_fit();
        index.lexeme_ids.shrink_to_fit();
        index.lexemes.shrink_to_fit();
        index
    }

    /// Plover glues number strokes with no entry (`#S-T` is 19): they are
    /// spelled digits, written as such so routes can use them.
    fn number_bar(&mut self) {
        let source = self.source_id(NUMBER_BAR);
        for mask in 1u32..1 << DIGITS.len() {
            let keys = std::iter::once("#").chain(DIGITS.iter().enumerate().filter(|(i, _)| mask & 1 << i != 0).map(|(_, k)| *k));
            let outline = Outline::from([Stroke::from_keys(keys)]);
            if self.forward.contains_key(&outline) {
                continue;
            }
            let Some(translation) = self.number(&outline) else { continue };
            let id = self.records.len() as u32;
            let span = Span::push(&mut self.extra, &translation);
            let rec = make_record(&outline, &translation, span, true, source, &mut self.extra);
            self.records.push(rec);
            self.forward.insert(outline, id);
        }
    }

    /// What a number stroke with no entry writes (`{&19}`), if `outline` is one.
    fn number(&self, outline: &[Stroke]) -> Option<String> {
        let [stroke] = outline else { return None };
        if !self.notation.numbers {
            return None;
        }
        let hash = Stroke::from_keys(["#"]).bits();
        let bar = Stroke::from_keys(std::iter::once("#").chain(DIGITS)).bits();
        let bits = stroke.bits();
        if bits & hash == 0 || bits == hash || bits & !bar != 0 {
            return None;
        }
        let digits: String = self.notation.write(*stroke).chars().filter(char::is_ascii_digit).collect();
        Some(format!("{{&{digits}}}"))
    }

    fn source_id(&mut self, name: &str) -> u16 {
        match self.sources.iter().position(|s| s == name) {
            Some(at) => at as u16,
            None => {
                self.sources.push(name.to_owned());
                self.source_texts.push(None);
                (self.sources.len() - 1) as u16
            }
        }
    }

    /// The translation string of `record` (borrowed from the shared dictionary
    /// buffer or `self.extra`).
    #[inline]
    pub fn translation<'a>(&'a self, record: &Record) -> &'a str {
        if record.in_extra {
            record.translation.slice(&self.extra)
        } else {
            let buf = self.source_texts[record.source as usize].as_deref().map_or("", String::as_str);
            record.translation.slice(buf)
        }
    }

    /// The stripped text of `record` (empty for commands).
    #[inline]
    pub fn text<'a>(&'a self, record: &Record) -> &'a str {
        if record.text == TextRef::SAME {
            self.translation(record)
        } else if record.text == TextRef::EMPTY {
            ""
        } else {
            Span { start: record.text.start, len: record.text.len }.slice(&self.extra)
        }
    }

    /// The lists a record belongs in, besides `forward`.
    fn lists(&self, id: u32) -> Vec<List> {
        let record = self.record(id);
        let mut lists = Vec::new();
        let text = self.text(record);
        if !text.is_empty() {
            lists.push(List::Lexeme(fold_key(text).into()));
        }
        if record.piece == Piece::Command {
            lists.push(List::Commands);
        }
        if matches!(record.piece, Piece::Command | Piece::Other) {
            let label = describe(self.translation(record)).1.to_lowercase();
            if !label.is_empty() {
                lists.push(List::Label(label.into()));
            }
        }
        lists
    }

    /// What answers for `outline` in `stack` now, for [`patch`](Self::patch):
    /// the translation (`{plover:deleted}` included) and the dictionary's
    /// name, or `None` when no dictionary the index reads has it.
    pub fn claim(stack: &DictionaryStack, outline: &[Stroke]) -> Option<(String, String)> {
        stack
            .entries()
            .iter()
            // Match Snapshot::take: every dictionary with entries() (not modal ones).
            .filter(|e| e.enabled && (e.dictionary.as_json().is_some() || e.dictionary.as_rule().is_some() || e.dictionary.entries().is_some()))
            .find_map(|e| e.dictionary.peek(outline).map(|t| (t.into_owned(), e.dictionary.name().to_owned())))
    }

    /// Mutable lexeme id list for `key`, promoting from the flat CSR table into
    /// `lexeme_overrides` on first edit.
    fn lexeme_mut(&mut self, key: Box<str>) -> &mut Vec<u32> {
        if !self.lexeme_overrides.contains_key(&key) {
            let initial = self
                .lexemes
                .get(&key)
                .map(|&(start, len)| self.lexeme_ids[start as usize..(start + len) as usize].to_vec())
                .unwrap_or_default();
            self.lexeme_overrides.insert(key.clone(), initial);
        }
        self.lexeme_overrides.get_mut(&key).unwrap()
    }

    /// Makes `outline` answer as `claim` says ([`claim`](Self::claim)) after
    /// an edit: the same as building again, for one outline.
    pub fn patch(&mut self, outline: &[Stroke], claim: Option<(String, String)>) {
        if outline.is_empty() {
            return;
        }
        if let Some(old) = self.forward.remove(outline)
            && old != HIDDEN
        {
            self.unlink(old);
            self.dead += 1;
        }
        let (translation, source) = match claim {
            Some((translation, _)) if translation.eq_ignore_ascii_case(DELETED) => {
                self.forward.insert(outline.into(), HIDDEN);
                return;
            }
            Some((translation, name)) => (translation, self.source_id(&name)),
            None => match self.number(outline) {
                Some(translation) => (translation, self.source_id(NUMBER_BAR)),
                None => return,
            },
        };
        let id = self.records.len() as u32;
        let span = Span::push(&mut self.extra, &translation);
        let rec = make_record(outline, &translation, span, true, source, &mut self.extra);
        self.records.push(rec);
        self.forward.insert(outline.into(), id);
        self.longest = self.longest.max(outline.len());
        if outline.first().is_some_and(|s| s.is_empty()) {
            self.has_prefix = true;
        }
        let key = order(self.record(id));
        for list in self.lists(id) {
            match list {
                List::Lexeme(lex) => {
                    if !self.lexeme_overrides.contains_key(&lex) {
                        let initial = self
                            .lexemes
                            .get(&lex)
                            .map(|&(start, len)| self.lexeme_ids[start as usize..(start + len) as usize].to_vec())
                            .unwrap_or_default();
                        self.lexeme_overrides.insert(lex.clone(), initial);
                    }
                    let rows = self.lexeme_overrides.get_mut(&lex).unwrap();
                    let records = &self.records;
                    let place = rows.partition_point(|&other| order(&records[other as usize]) <= key);
                    rows.insert(place, id);
                }
                List::Label(lbl) => {
                    let rows = self.labels.entry(lbl).or_default();
                    let records = &self.records;
                    let place = rows.partition_point(|&other| order(&records[other as usize]) <= key);
                    rows.insert(place, id);
                }
                List::Commands => {
                    let records = &self.records;
                    let place = self.commands.partition_point(|&other| order(&records[other as usize]) <= key);
                    self.commands.insert(place, id);
                }
            }
        }
    }

    /// Takes a replaced record out of every list.
    fn unlink(&mut self, id: u32) {
        for list in self.lists(id) {
            match list {
                List::Lexeme(key) => {
                    let rows = self.lexeme_mut(key.clone());
                    rows.retain(|&other| other != id);
                    if rows.is_empty() {
                        self.lexeme_overrides.remove(&key);
                        self.lexemes.remove(&key);
                    }
                }
                List::Label(key) => {
                    if let Some(rows) = self.labels.get_mut(&key) {
                        rows.retain(|&other| other != id);
                        if rows.is_empty() {
                            self.labels.remove(&key);
                        }
                    }
                }
                List::Commands => {
                    self.commands.retain(|&other| other != id);
                }
            }
        }
    }

    pub fn record(&self, id: u32) -> &Record {
        &self.records[id as usize]
    }

    /// The record that writes `outline` when typed alone, if any.
    pub fn get(&self, outline: &[Stroke]) -> Option<u32> {
        self.forward.get(outline).copied().filter(|&id| id != HIDDEN)
    }

    /// The records whose text is `text`, any case.
    #[inline]
    pub fn lexeme(&self, text: &str) -> &[u32] {
        let fast = is_already_folded_ascii(text);
        let owned: String;
        let key: &str = if fast {
            text
        } else {
            owned = fold_key(text);
            owned.as_str()
        };
        if !self.lexeme_overrides.is_empty()
            && let Some(ids) = self.lexeme_overrides.get(key)
        {
            return ids.as_slice();
        }
        match self.lexemes.get(key) {
            Some(&(start, len)) => &self.lexeme_ids[start as usize..(start + len) as usize],
            None => &[],
        }
    }

    /// The commands and shortcuts whose label is `text`, any case.
    pub fn labelled(&self, text: &str) -> &[u32] {
        let trimmed = text.trim();
        if trimmed.bytes().all(|b| b.is_ascii() && !b.is_ascii_uppercase()) {
            return self.labels.get(trimmed).map_or(&[], Vec::as_slice);
        }
        self.labels.get(trimmed.to_lowercase().as_str()).map_or(&[], Vec::as_slice)
    }

    /// The commands and shortcuts with `text` as whole words in their label
    /// ("toggle" finds "Toggle steno output"), fewest strokes first.
    pub fn labels_containing(&self, text: &str, most: usize) -> Vec<u32> {
        let text = text.trim().to_lowercase();
        if text.is_empty() {
            return Vec::new();
        }
        let whole_word = |label: &str| {
            label.match_indices(text.as_str()).any(|(at, found)| {
                let before = label[..at].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
                let after = label[at + found.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric());
                before && after
            })
        };
        let mut found: Vec<u32> = self.labels.iter().filter(|(label, _)| whole_word(label)).flat_map(|(_, ids)| ids.iter().copied()).collect();
        found.sort_by_key(|&id| order(self.record(id)));
        found.truncate(most);
        found
    }

    pub fn source_name(&self, record: &Record) -> &str {
        &self.sources[record.source as usize]
    }

    /// Jeff phrasing's strokes: phrase briefs.
    pub fn is_phrasing(&self, record: &Record) -> bool {
        self.source_name(record) == "jeff-phrasing.py"
    }

    /// Emily's symbols: their strokes write marks, never part of a word.
    pub fn is_symbols(&self, record: &Record) -> bool {
        self.source_name(record) == "emily-symbols.py"
    }

    /// The outline as the theory writes it (`KAT/-Z`; Plover writes `1-9`).
    pub fn write(&self, outline: &[Stroke]) -> String {
        self.notation.write_outline(outline)
    }

    /// A dictionary over this index, for the translator that checks routes.
    pub fn dictionary(self: &Arc<Self>) -> Box<dyn Dictionary> {
        Box::new(IndexDictionary(self.clone()))
    }

    /// How many outlines are indexed.
    pub fn len(&self) -> usize {
        self.records.len() - self.dead
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A list [`Index::lists`] names.
enum List {
    Lexeme(Box<str>),
    Label(Box<str>),
    Commands,
}

/// Fewest strokes, then fewest keys, then the higher dictionary first.
fn order(record: &Record) -> (usize, u16, u16) {
    (record.outline.len(), record.keys, record.source)
}

struct IndexDictionary(Arc<Index>);

impl Dictionary for IndexDictionary {
    fn name(&self) -> &str {
        "advanced-search"
    }
    fn longest_key(&self) -> usize {
        self.0.longest
    }
    fn lookup(&mut self, outline: &[Stroke]) -> Option<String> {
        self.0.get(outline).map(|id| self.0.translation(self.0.record(id)).to_owned())
    }
    #[inline]
    fn lookup_str(&mut self, outline: &[Stroke]) -> Option<Cow<'_, str>> {
        self.0.get(outline).map(|id| Cow::Borrowed(self.0.translation(self.0.record(id))))
    }
    #[inline]
    fn has_prefix(&self) -> bool {
        self.0.has_prefix
    }
}

/// True when `text` is already in [`fold_key`] form (pure ASCII, no uppercase,
/// no leading/trailing whitespace, no tabs/newlines/double spaces), so
/// [`Index::lexeme`] can look it up with zero allocations.
#[inline]
fn is_already_folded_ascii(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return true;
    }
    let mut prev_space = true; // also rejects leading space
    for &b in bytes {
        if !b.is_ascii() || b.is_ascii_uppercase() {
            return false;
        }
        if b == b' ' {
            if prev_space {
                return false;
            }
            prev_space = true;
        } else if b.is_ascii_whitespace() {
            return false;
        } else {
            prev_space = false;
        }
    }
    !prev_space // rejects trailing space
}

fn keys(outline: &[Stroke]) -> u16 {
    outline.iter().map(|s| s.bits().count_ones() as u16).sum()
}

fn make_record(outline: &[Stroke], translation: &str, trans_span: Span, in_extra: bool, source: u16, extra: &mut String) -> Record {
    let (kind, label) = describe(translation);
    let (piece, text, effect) = match kind {
        Kind::Word => match glued(translation) {
            Some(letters) => (Piece::Spelled, letters, Effect::default()),
            None => (Piece::Root, written_text(translation), Effect::default()),
        },
        Kind::Prefix => (Piece::Prefix, label.into_owned(), Effect::default()),
        Kind::Suffix => (Piece::Suffix, label.into_owned(), Effect::default()),
        Kind::Infix => (Piece::Infix, label.into_owned(), Effect::default()),
        Kind::Fingerspelling => (Piece::Spelled, label.into_owned(), Effect::default()),
        Kind::Punctuation => (Piece::Mark, label.into_owned(), Effect::default()),
        Kind::Command => match effect_of(translation) {
            Some(effect) => (Piece::Command, String::new(), effect),
            None => (Piece::Other, String::new(), Effect::default()),
        },
        Kind::Shortcut => (Piece::Other, String::new(), Effect::default()),
    };
    // A word that is only metas the formatter doesn't write ("{}") is nothing.
    let piece = if piece == Piece::Root && text.is_empty() { Piece::Other } else { piece };
    let text_ref = if text.is_empty() {
        TextRef::EMPTY
    } else if text == translation {
        TextRef::SAME
    } else {
        TextRef::from_span(Span::push(extra, &text))
    };
    Record { outline: outline.into(), translation: trans_span, text: text_ref, source, keys: keys(outline), piece, effect, in_extra }
}

/// The letters of a glued entry with a case command around it: Plover's
/// `{>}{&z}` is `z`.
fn glued(translation: &str) -> Option<String> {
    let mut letters = None;
    for part in labels::parts(translation)? {
        match part {
            Part::Meta(body) => match body.strip_prefix("~|").unwrap_or(body).strip_prefix('&') {
                Some(glue) if letters.is_none() && !glue.is_empty() => letters = Some(glue.to_owned()),
                None if matches!(body, ">" | "<" | "-|" | "") => {}
                _ => return None,
            },
            Part::Text(_) => return None,
        }
    }
    letters
}

/// The text of a word entry with its metas taken out: `{>}{&a}` is `a`,
/// `word{^}` is `word`. Commands inside are dropped; the translator decides
/// what the entry really writes.
fn written_text(translation: &str) -> String {
    let Some(parts) = labels::parts(translation) else { return translation.trim().to_owned() };
    let mut out = String::new();
    for part in parts {
        match part {
            Part::Text(text) => out.push_str(text),
            Part::Meta(body) => {
                let body = body.strip_prefix("~|").unwrap_or(body);
                if let Some(glued) = body.strip_prefix('&') {
                    out.push_str(glued);
                    continue;
                }
                // `{:}` and `{-}` are the marks themselves.
                if matches!(body, ":" | "-") {
                    out.push_str(body);
                    continue;
                }
                if body.starts_with(['#', ':', '=', '*', '$', '-', '<', '>']) || body.contains(':') {
                    continue;
                }
                let inner = body.strip_prefix('^').unwrap_or(body);
                let inner = inner.strip_prefix("~|").unwrap_or(inner);
                out.push_str(inner.strip_suffix('^').unwrap_or(inner));
            }
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a formatting command does, or `None` for any other command.
fn effect_of(translation: &str) -> Option<Effect> {
    let mut effect = Effect::default();
    match translation.trim() {
        "{*!}" | "=retro_delete_space" | "=retrospective_delete_space" => {
            effect.0 |= Effect::RETRO_JOIN;
            return Some(effect);
        }
        _ => {}
    }
    for part in labels::parts(translation)? {
        match part {
            Part::Text(text) if text.trim().is_empty() && text.contains('\n') => effect.0 |= Effect::NEWLINE,
            Part::Text(_) => return None,
            Part::Meta(body) => match short_case(body).unwrap_or(body) {
                "-|" => effect.0 |= Effect::CAP,
                "<" => effect.0 |= Effect::UPPER,
                ">" => effect.0 |= Effect::LOWER,
                "^" => effect.0 |= Effect::ATTACH,
                "*-|" => effect.0 |= Effect::RETRO_CAP,
                "" => {}
                _ if body.chars().all(|c| c == '^') => effect.0 |= Effect::ATTACH,
                _ => {
                    // `{^\n^}` and the like: an Enter that attaches.
                    let inner = body.trim_matches('^').trim_start_matches("~|");
                    if !inner.is_empty() && inner.trim().is_empty() && inner.contains('\n') {
                        effect.0 |= Effect::NEWLINE;
                        if body != inner {
                            effect.0 |= Effect::ATTACH;
                        }
                    } else {
                        return None;
                    }
                }
            },
        }
    }
    (effect != Effect::default()).then_some(effect)
}

/// The long form of a case command as its short one: Lapwing's
/// `{:case:cap_first_word}` is `{-|}`.
fn short_case(body: &str) -> Option<&'static str> {
    let (name, arg) = body.strip_prefix(':')?.split_once(':')?;
    Some(match (name.to_ascii_lowercase().as_str(), arg) {
        ("case", "cap_first_word") => "-|",
        ("case", "upper_first_word") => "<",
        ("case", "lower_first_char") => ">",
        ("retro_case", "cap_first_word") => "*-|",
        _ => return None,
    })
}
