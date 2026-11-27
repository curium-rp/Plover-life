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

use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::sync::Arc;

use super::punctuation::fold_key;
use super::{describe, Kind};
use crate::dictionary::{Dictionary, DictionaryStack, Notation, Outline, DELETED};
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

/// What a formatting command does, for building routes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effect {
    /// `{-|}`: capitalize the next word.
    pub cap: bool,
    /// `{<}`: the next word in capitals.
    pub upper: bool,
    /// `{>}`: the next word's first letter in lower case.
    pub lower: bool,
    /// `{^}`: no space before the next word.
    pub attach: bool,
    /// `{*-|}`: capitalize the last word.
    pub retro_cap: bool,
    /// `{*!}`: join the last two words.
    pub retro_join: bool,
    /// A line break comes with it (Enter).
    pub newline: bool,
}

/// One outline and what it writes.
#[derive(Clone)]
pub struct Record {
    pub outline: Outline,
    pub translation: Box<str>,
    /// The text it writes, metas taken out; empty for commands.
    pub text: Box<str>,
    pub source: u16,
    pub piece: Piece,
    pub effect: Effect,
    /// Keys pressed over the whole outline.
    pub keys: u16,
}

const HIDDEN: u32 = u32::MAX;

/// Plover's number keys, 1 to 9 then 0.
const DIGITS: [&str; 10] = ["S-", "T-", "P-", "H-", "A-", "O-", "-F", "-P", "-L", "-T"];
const NUMBER_BAR: &str = "number-bar";

/// The entries of the dictionaries that are on, copied out of the stack, so
/// the index is built without holding the engine (strokes wait while it is
/// held). Rule modules should have worked out what they write first
/// (`lapwing::prepare_search`), or it is done here.
pub struct Snapshot {
    sources: Vec<(String, Vec<(Outline, Box<str>)>)>,
}

impl Snapshot {
    pub fn take(stack: &DictionaryStack) -> Snapshot {
        let sources = stack
            .entries()
            .iter()
            .filter(|e| e.enabled)
            .filter_map(|e| {
                let entries = e.dictionary.entries()?;
                Some((e.dictionary.name().to_owned(), entries.filter(|(o, _)| !o.is_empty()).map(|(o, t)| (o.into(), t.into())).collect()))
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
    pub records: Vec<Record>,
    forward: HashMap<Outline, u32>,
    pub longest: usize,
    /// Lower-case text (`fold_key`) → records, fewest strokes then keys first.
    lexemes: HashMap<Box<str>, Vec<u32>>,
    /// Formatting commands ([`Piece::Command`]), fewest strokes then keys first.
    pub commands: Vec<u32>,
    /// Commands and shortcuts by their label, lower case ("ctrl+c",
    /// "toggle steno output"), fewest strokes then keys first.
    labels: HashMap<Box<str>, Vec<u32>>,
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

    /// [`build`](Self::build) from entries already copied out.
    pub fn from_snapshot(snapshot: Snapshot, notation: Notation, lapwing: bool, orthography: Arc<Orthography>) -> Index {
        let mut index = Index {
            notation,
            lapwing,
            orthography,
            sources: Vec::new(),
            records: Vec::new(),
            forward: HashMap::new(),
            longest: 1,
            lexemes: HashMap::new(),
            commands: Vec::new(),
            labels: HashMap::new(),
            dead: 0,
        };
        for (name, entries) in snapshot.sources {
            let source = index.sources.len() as u16;
            index.sources.push(name);
            for (outline, translation) in entries {
                let Entry::Vacant(slot) = index.forward.entry(outline) else { continue };
                if translation.eq_ignore_ascii_case(DELETED) {
                    slot.insert(HIDDEN);
                    continue;
                }
                let id = index.records.len() as u32;
                index.longest = index.longest.max(slot.key().len());
                index.records.push(record(slot.key(), &translation, source));
                slot.insert(id);
            }
        }
        if notation.numbers {
            index.number_bar();
        }
        for id in 0..index.records.len() as u32 {
            for list in index.lists(id) {
                match list {
                    List::Lexeme(key) => index.lexemes.entry(key).or_default().push(id),
                    List::Label(key) => index.labels.entry(key).or_default().push(id),
                    List::Commands => index.commands.push(id),
                }
            }
        }
        let records = &index.records;
        let order = |id: &u32| order(&records[*id as usize]);
        for rows in index.lexemes.values_mut().chain(index.labels.values_mut()) {
            rows.sort_by_key(order);
        }
        index.commands.sort_by_key(order);
        index
    }

    /// Plover glues number strokes with no entry (`#S-T` is 19): they are
    /// spelled digits, written as such so routes can use them.
    fn number_bar(&mut self) {
        let source = self.source_id(NUMBER_BAR);
        for mask in 1u32..1 << DIGITS.len() {
            let keys = std::iter::once("#").chain(DIGITS.iter().enumerate().filter(|(i, _)| mask & 1 << i != 0).map(|(_, k)| *k));
            let outline: Outline = Box::new([Stroke::from_keys(keys)]);
            if self.forward.contains_key(&outline) {
                continue;
            }
            let Some(translation) = self.number(&outline) else { continue };
            let id = self.records.len() as u32;
            self.records.push(record(&outline, &translation, source));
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
                (self.sources.len() - 1) as u16
            }
        }
    }

    /// The lists a record belongs in, besides `forward`.
    fn lists(&self, id: u32) -> Vec<List> {
        let record = self.record(id);
        let mut lists = Vec::new();
        if !record.text.is_empty() {
            lists.push(List::Lexeme(fold_key(&record.text).into()));
        }
        if record.piece == Piece::Command {
            lists.push(List::Commands);
        }
        if matches!(record.piece, Piece::Command | Piece::Other) {
            let label = describe(&record.translation).1.to_lowercase();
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
            // As Snapshot::take: the ones with entries() (not modal ones).
            .filter(|e| e.enabled && (e.dictionary.as_json().is_some() || e.dictionary.as_rule().is_some()))
            .find_map(|e| e.dictionary.peek(outline).map(|t| (t.into_owned(), e.dictionary.name().to_owned())))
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
        self.records.push(record(outline, &translation, source));
        self.forward.insert(outline.into(), id);
        self.longest = self.longest.max(outline.len());
        let key = order(self.record(id));
        for list in self.lists(id) {
            let rows = match list {
                List::Lexeme(key) => self.lexemes.entry(key).or_default(),
                List::Label(key) => self.labels.entry(key).or_default(),
                List::Commands => &mut self.commands,
            };
            let records = &self.records;
            let place = rows.partition_point(|&other| order(&records[other as usize]) <= key);
            rows.insert(place, id);
        }
    }

    /// Takes a replaced record out of every list.
    fn unlink(&mut self, id: u32) {
        for list in self.lists(id) {
            let (map, key) = match list {
                List::Lexeme(key) => (&mut self.lexemes, key),
                List::Label(key) => (&mut self.labels, key),
                List::Commands => {
                    self.commands.retain(|&other| other != id);
                    continue;
                }
            };
            if let Some(rows) = map.get_mut(&key) {
                rows.retain(|&other| other != id);
                if rows.is_empty() {
                    map.remove(&key);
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
    pub fn lexeme(&self, text: &str) -> &[u32] {
        self.lexemes.get(fold_key(text).as_str()).map_or(&[], Vec::as_slice)
    }

    /// The commands and shortcuts whose label is `text`, any case.
    pub fn labelled(&self, text: &str) -> &[u32] {
        self.labels.get(text.trim().to_lowercase().as_str()).map_or(&[], Vec::as_slice)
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
        self.0.get(outline).map(|id| self.0.record(id).translation.to_string())
    }
}

fn keys(outline: &[Stroke]) -> u16 {
    outline.iter().map(|s| s.bits().count_ones() as u16).sum()
}

fn record(outline: &[Stroke], translation: &str, source: u16) -> Record {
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
    Record { outline: outline.into(), translation: translation.into(), text: text.into(), source, piece, effect, keys: keys(outline) }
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
            effect.retro_join = true;
            return Some(effect);
        }
        _ => {}
    }
    for part in labels::parts(translation)? {
        match part {
            Part::Text(text) if text.trim().is_empty() && text.contains('\n') => effect.newline = true,
            Part::Text(_) => return None,
            Part::Meta(body) => match short_case(body).unwrap_or(body) {
                "-|" => effect.cap = true,
                "<" => effect.upper = true,
                ">" => effect.lower = true,
                "^" => effect.attach = true,
                "*-|" => effect.retro_cap = true,
                "" => {}
                _ if body.chars().all(|c| c == '^') => effect.attach = true,
                _ => {
                    // `{^\n^}` and the like: an Enter that attaches.
                    let inner = body.trim_matches('^').trim_start_matches("~|");
                    if !inner.is_empty() && inner.trim().is_empty() && inner.contains('\n') {
                        effect.newline = true;
                        effect.attach |= body != inner;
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
