//! Advanced Search results as recipes (`search-engine.md` §8.4): one row per
//! way to write the text, each split into its pieces, each piece with its
//! kind, its dictionary and all the outlines that write the same entry.
//! A route the same as an earlier one but for which of a piece's outlines
//! it uses (KAT/-Z, KAT/-S) is not a row of its own: the piece lists them.

use std::sync::Arc;

use super::{describe, parse_outline_query, QueryMode};
use super::index::{Index, Piece};
use super::phrase;
use super::punctuation::canonical;
use super::rank::{order, Preference};
use super::route::{Limits, Part, Path, Reason, Resolved, Resolver, Retired};
use crate::dictionary::{DictionaryStack, FastBuildHasher, FastMap};
use crate::formatting::Output;
use crate::json::quote;
use crate::stroke::Stroke;
use crate::translation::Translator;

/// Rows shown for one search.
pub const MAX_ROWS: usize = 24;
/// Rows of joined words and marks added.
const JOINED_ROWS: usize = 3;

/// How a search ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Rows found.
    Ok,
    /// No way found.
    None,
    /// None found before the budget ran out.
    Limit,
    /// Over the target limit (128 graphemes in one run of text).
    Long,
}

impl Status {
    pub fn id(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::None => "none",
            Status::Limit => "limit",
            Status::Long => "long",
        }
    }
}

/// What a row is, checked in this order (§8.3), but a phrasing brief is a
/// phrase first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// One entry writes the text.
    Entry,
    /// A phrasing brief.
    Phrase,
    /// Fingerspelled.
    Spelled,
    /// Each word of a phrase on its own, joined.
    Words,
    /// Built from pieces.
    Built,
}

impl RowKind {
    pub fn id(self) -> &'static str {
        match self {
            RowKind::Entry => "entry",
            RowKind::Phrase => "phrase",
            RowKind::Spelled => "spelled",
            RowKind::Words => "words",
            RowKind::Built => "built",
        }
    }
}

/// One piece of a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecipePart {
    pub outline: String,
    pub strokes: Vec<String>,
    /// `prefix`, `root`, `suffix`, `folded`, `command` or `spelled`.
    pub kind: &'static str,
    /// What it writes; empty for a command.
    pub text: String,
    /// A command's plain name ("Capitalize the next word (no space)").
    pub note: String,
    /// The entry as written (`{#Control_L(c)}`): a shortcut's keycaps.
    pub translation: String,
    pub source: String,
    /// Every outline that writes the same entry, this one first.
    pub choices: Vec<String>,
    /// The dictionary or module each choice comes from, in step with `choices`.
    pub sources: Vec<String>,
    /// Mutually exclusive alternatives in one card share a group name (`"join"`).
    pub group: Option<&'static str>,
    /// Whether this piece is part of the card's active outline by default.
    pub active: bool,
}

/// One way to write the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub outline: String,
    pub kind: RowKind,
    pub strokes: usize,
    pub case_command: bool,
    pub parts: Vec<RecipePart>,
}

/// An Advanced Search result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Advanced {
    pub text: String,
    pub status: Status,
    /// When the query was an outline that translated via the index:
    /// that outline (in the theory's notation) and what it writes.
    pub from_outline: Option<(String, String)>,
    pub rows: Vec<Row>,
}

impl Advanced {
    /// `{ text, status, fromOutline: { outline, translation } | null, rows: [{ outline, kind, strokes, caseCommand, parts: [{ outline, strokes, kind, text, note, translation, source, choices, sources, group, active }] }] }`
    pub fn to_json(&self) -> String {
        let strings = |items: &[String]| format!("[{}]", items.iter().map(|s| quote(s)).collect::<Vec<_>>().join(","));
        let rows: Vec<String> = self
            .rows
            .iter()
            .map(|row| {
                let parts: Vec<String> = row
                    .parts
                    .iter()
                    .map(|p| {
                        let group = p.group.map_or_else(|| "null".to_owned(), quote);
                        format!(
                            r#"{{"outline":{},"strokes":{},"kind":{},"text":{},"note":{},"translation":{},"source":{},"choices":{},"sources":{},"group":{},"active":{}}}"#,
                            quote(&p.outline),
                            strings(&p.strokes),
                            quote(p.kind),
                            quote(&p.text),
                            quote(&p.note),
                            quote(&p.translation),
                            quote(&p.source),
                            strings(&p.choices),
                            strings(&p.sources),
                            group,
                            p.active
                        )
                    })
                    .collect();
                format!(
                    r#"{{"outline":{},"kind":{},"strokes":{},"caseCommand":{},"parts":[{}]}}"#,
                    quote(&row.outline),
                    quote(row.kind.id()),
                    row.strokes,
                    row.case_command,
                    parts.join(",")
                )
            })
            .collect();
        let from_outline = self
            .from_outline
            .as_ref()
            .map(|(outline, translation)| format!(r#"{{"outline":{},"translation":{}}}"#, quote(outline), quote(translation)))
            .unwrap_or_else(|| "null".to_owned());
        format!(
            r#"{{"text":{},"status":{},"fromOutline":{},"rows":[{}]}}"#,
            quote(&self.text),
            quote(self.status.id()),
            from_outline,
            rows.join(",")
        )
    }
}

/// One lookup's rows, and why there are none.
struct Lookup {
    rows: Vec<Row>,
    reason: Option<Reason>,
    limited: bool,
}

/// Translates `strokes` through the index as a single-dictionary stack.
/// Returns `Some(text)` when every stroke matched a dictionary entry and
/// produced non-empty plain text without unhandled combos or commands.
fn translate_outline(index: &Arc<Index>, strokes: &[Stroke]) -> Option<String> {
    let mut stack = DictionaryStack::new();
    stack.push(index.dictionary());
    let mut translator = Translator::new(stack, index.orthography.clone(), index.notation);
    translator.set_min_undo_length(strokes.len() + 1);
    let mut typed = String::new();
    let mut ok = true;
    for &stroke in strokes {
        for output in translator.translate(stroke) {
            match output {
                Output::Backspaces(n) => {
                    for _ in 0..n {
                        typed.pop();
                    }
                }
                Output::Text(t) => typed.push_str(&t),
                Output::Combo(_) | Output::Command(_) => ok = false,
            }
        }
    }
    let translations = translator.state().translations();
    let all_matched = !translations.is_empty() && translations.iter().all(|t| t.english.is_some());
    let typed = canonical(&typed);
    (ok && all_matched && !typed.is_empty()).then_some(typed)
}

/// Every way the loaded dictionaries write `text`, best first. `cancel` is
/// asked between steps: a newer search stops this one.
pub fn advanced(index: &Arc<Index>, text: &str, preference: Preference, cancel: &dyn Fn() -> bool) -> Result<Advanced, Retired> {
    advanced_with_mode(index, text, preference, QueryMode::Auto, cancel)
}

/// Same as [`advanced`], with an explicit [`QueryMode`].
pub fn advanced_with_mode(
    index: &Arc<Index>,
    raw_text: &str,
    preference: Preference,
    mode: QueryMode,
    cancel: &dyn Fn() -> bool,
) -> Result<Advanced, Retired> {
    let mut from_outline: Option<(String, String)> = None;
    let text = if let Some(strokes) = parse_outline_query(index.notation, raw_text.trim(), mode) {
        if let Some(id) = index.get(&strokes) {
            let translation = index.translation(index.record(id)).to_owned();
            let target = canonical(&describe(&translation).1);
            from_outline = Some((index.write(&strokes), translation));
            target
        } else if let Some(typed) = translate_outline(index, &strokes) {
            from_outline = Some((index.write(&strokes), typed.clone()));
            typed
        } else if mode == QueryMode::Raw {
            return Ok(Advanced { text: index.write(&strokes), status: Status::None, from_outline: None, rows: Vec::new() });
        } else {
            canonical(raw_text)
        }
    } else {
        canonical(raw_text)
    };
    if text.is_empty() {
        return Ok(Advanced { text, status: Status::None, from_outline, rows: Vec::new() });
    }
    let whole = lookup(index, &text, preference, cancel)?;
    // Words and marks ("Hello, world!", "in the house"): each run looked up
    // on its own and joined, phrase briefs included. The resolver walks a
    // phrase itself only to two or three words, and refuses past its word
    // limit. A command's label ("suppress space") is no phrase.
    let joined = if phrase::tokens(&text).len() > 1 && index.labelled(&text).is_empty() {
        let resolved = phrase::walk(index, Limits::for_theory(index.lapwing), preference, cancel, &text)?;
        Some(rows_of(index, resolved, &text, preference))
    } else {
        None
    };
    // The joined rows go before any fingerspelled row.
    let mut rows = if whole.reason == Some(Reason::TargetLimit) { Vec::new() } else { whole.rows.clone() };
    if let Some(joined) = &joined {
        let mut at = rows.iter().position(|r| r.kind == RowKind::Spelled).unwrap_or(rows.len());
        for row in joined.rows.iter().take(JOINED_ROWS) {
            if !rows.iter().any(|r| r.outline == row.outline) {
                rows.insert(at, row.clone());
                at += 1;
            }
        }
    }
    rows.truncate(MAX_ROWS);
    if !rows.is_empty() {
        return Ok(Advanced { text, status: Status::Ok, from_outline, rows });
    }
    let last = joined.as_ref().unwrap_or(&whole);
    let status = if last.reason == Some(Reason::TargetLimit) {
        Status::Long
    } else if whole.limited || last.limited {
        Status::Limit
    } else {
        Status::None
    };
    Ok(Advanced { text, status, from_outline, rows })
}

fn lookup(index: &Arc<Index>, text: &str, preference: Preference, cancel: &dyn Fn() -> bool) -> Result<Lookup, Retired> {
    let resolved = Resolver::new(index, Limits::for_theory(index.lapwing), cancel, text).resolve()?;
    Ok(rows_of(index, resolved, text, preference))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JoinKind {
    Forward,
    Retro,
}

struct JoinSlot {
    row: usize,
    left: usize,
    has_forward: bool,
    has_retro: bool,
}

/// Identifies a joined compound route so its forward (`{^}`) and retroactive
/// (`{*!}`) forms fold into one card. Returns `(kind, join_idx, left_idx, base_key)`.
fn join_shape(index: &Index, path: &Path) -> Option<(JoinKind, usize, usize, (usize, String))> {
    if !path.joined {
        return None;
    }
    let is_word = |part: &Part| !matches!(index.record(part.record).piece, Piece::Command | Piece::Other);
    let found: Vec<(JoinKind, usize, usize)> = path
        .parts
        .iter()
        .enumerate()
        .filter_map(|(i, part)| {
            if part.fold.is_some() {
                return None;
            }
            let r = index.record(part.record);
            if r.piece != Piece::Command {
                return None;
            }
            let e = r.effect;
            if e.retro_join() && i >= 2 && is_word(&path.parts[i - 2]) && is_word(&path.parts[i - 1]) {
                Some((JoinKind::Retro, i, i - 2))
            } else if e.attach() && !e.cap() && !e.upper() && !e.newline() && !e.retro_join() && i >= 1 && i + 1 < path.parts.len() && is_word(&path.parts[i - 1]) && is_word(&path.parts[i + 1]) {
                Some((JoinKind::Forward, i, i - 1))
            } else {
                None
            }
        })
        .collect();
    let &[(kind, join_idx, left_idx)] = found.as_slice() else { return None };
    let mut base_key = String::new();
    for (i, part) in path.parts.iter().enumerate() {
        if i == join_idx {
            continue;
        }
        base_key.push_str(index.translation(index.record(part.record)));
        if let Some(fold) = part.fold {
            base_key.push('\u{1}');
            base_key.push_str(index.translation(index.record(fold)));
        }
        base_key.push('\0');
    }
    Some((kind, join_idx, left_idx, (left_idx, base_key)))
}

fn merge_choices(dst: &mut RecipePart, src: &RecipePart) {
    for (choice, source) in src.choices.iter().zip(&src.sources) {
        if !dst.choices.contains(choice) {
            dst.choices.push(choice.clone());
            dst.sources.push(source.clone());
        }
    }
}

/// Which side of the word a case command sits on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CaseSide {
    /// In front (`{-|}`, `{^}{-|}`, `{<}`, `{>}`).
    Lead,
    /// After it (`{*-|}`).
    Retro,
}

/// A cased card's layout: `leads` case commands in front, the word's pieces,
/// then the retro one last when `retro`.
struct CaseSlot {
    row: usize,
    leads: usize,
    retro: bool,
}

/// A word with one case command in front or a retro one after, so `KPA*/T`
/// and `T/KPA*D` fold into one card. Returns the side and the word's pieces
/// as a key.
fn case_shape(index: &Index, path: &Path) -> Option<(CaseSide, String)> {
    let parts = &path.parts;
    let (first, last) = (parts.first()?, parts.last()?);
    if parts.len() < 2 {
        return None;
    }
    let command = |part: &Part| part.fold.is_none() && index.record(part.record).piece == Piece::Command;
    let lead = index.record(first.record).effect;
    if path.lead.is_some() && command(first) && (lead.cap() || lead.upper() || lead.lower()) && !lead.retro_cap() {
        return Some((CaseSide::Lead, parts_key(index, &parts[1..])));
    }
    if path.repair && command(last) && index.record(last.record).effect.retro_cap() {
        return Some((CaseSide::Retro, parts_key(index, &parts[..parts.len() - 1])));
    }
    None
}

fn rows_of(index: &Index, resolved: Resolved, text: &str, preference: Preference) -> Lookup {
    let mut paths = resolved.paths;
    // A word needs no case command when a route writes it as it is (a
    // command found by its label writes nothing).
    let cased = |p: &Path| p.lead.is_some() || p.repair;
    if paths.iter().any(|p| !cased(p) && !p.labelled) {
        paths.retain(|p| !cased(p));
    }
    order(index, &mut paths, preference);
    let phrase = text.contains(' ');
    let mut seen: FastMap<String, usize> = FastMap::with_hasher(FastBuildHasher);
    let mut join_rows: FastMap<(usize, String), JoinSlot> = FastMap::with_hasher(FastBuildHasher);
    let mut case_rows: FastMap<String, CaseSlot> = FastMap::with_hasher(FastBuildHasher);
    let mut rows: Vec<Row> = Vec::new();
    for path in &paths {
        let rk = recipe_key(index, path);
        if let Some(&existing_row) = seen.get(&rk) {
            if path.folded {
                let mut at = 0usize;
                let mut active_parts = rows[existing_row].parts.iter_mut().filter(|p| p.active);
                for part in &path.parts {
                    let steps = &path.steps[at..at + part.len];
                    at += part.len;
                    let Some(dst) = active_parts.next() else { break };
                    if part.fold.is_some() && dst.kind == "folded" {
                        let written = index.write(steps);
                        if !dst.choices.contains(&written) {
                            dst.choices.push(written);
                            dst.sources.push(index.source_name(index.record(part.record)).to_owned());
                        }
                    }
                }
            }
            continue;
        }
        if let Some((kind, join_idx, left_idx, key)) = join_shape(index, path) {
            if let Some(slot) = join_rows.get_mut(&key) {
                let target_row = slot.row;
                match kind {
                    JoinKind::Retro => {
                        let retro_idx = if slot.has_forward { slot.left + 3 } else { slot.left + 2 };
                        let retro_part = part_at(index, path, join_idx);
                        if !slot.has_retro {
                            rows[target_row].parts[slot.left + 1].group = Some("join");
                            let mut inactive = retro_part;
                            inactive.group = Some("join");
                            inactive.active = false;
                            rows[target_row].parts.insert(slot.left + 3, inactive);
                            slot.has_retro = true;
                        } else {
                            merge_choices(&mut rows[target_row].parts[retro_idx], &retro_part);
                        }
                    }
                    JoinKind::Forward => {
                        if !slot.has_forward {
                            let mut merged = row(index, path, phrase);
                            let mut retro = rows[target_row].parts[slot.left + 2].clone();
                            retro.group = Some("join");
                            retro.active = false;
                            merged.parts[slot.left + 1].group = Some("join");
                            merged.parts.insert(slot.left + 3, retro);
                            rows[target_row] = merged;
                            slot.has_forward = true;
                        } else {
                            let fwd = part_at(index, path, join_idx);
                            merge_choices(&mut rows[target_row].parts[slot.left + 1], &fwd);
                        }
                    }
                }
                seen.insert(rk, target_row);
                continue;
            }
            if rows.len() >= MAX_ROWS {
                continue;
            }
            let row_idx = rows.len();
            rows.push(row(index, path, phrase));
            seen.insert(rk, row_idx);
            join_rows.insert(
                key,
                JoinSlot { row: row_idx, left: left_idx, has_forward: kind == JoinKind::Forward, has_retro: kind == JoinKind::Retro },
            );
            continue;
        }
        // The best side stays on; the other case commands are dimmed
        // alternatives in one group. Same entries are one route already, so
        // each command here is new.
        if let Some((side, key)) = case_shape(index, path) {
            if let Some(slot) = case_rows.get_mut(&key) {
                let target_row = slot.row;
                let r = &mut rows[target_row];
                let at = if side == CaseSide::Lead { 0 } else { path.parts.len() - 1 };
                let mut alt = part_at(index, path, at);
                alt.active = false;
                match side {
                    CaseSide::Lead => {
                        r.parts.insert(slot.leads, alt);
                        slot.leads += 1;
                    }
                    CaseSide::Retro if !slot.retro => {
                        r.parts.push(alt);
                        slot.retro = true;
                    }
                    CaseSide::Retro => {}
                }
                let n = r.parts.len();
                for (i, p) in r.parts.iter_mut().enumerate() {
                    if i < slot.leads || (slot.retro && i == n - 1) {
                        p.group = Some("case");
                    }
                }
                seen.insert(rk, target_row);
                continue;
            }
            if rows.len() >= MAX_ROWS {
                continue;
            }
            let row_idx = rows.len();
            let lead = usize::from(side == CaseSide::Lead);
            case_rows.insert(key, CaseSlot { row: row_idx, leads: lead, retro: lead == 0 });
            rows.push(row(index, path, phrase));
            seen.insert(rk, row_idx);
            continue;
        }
        if rows.len() >= MAX_ROWS {
            continue;
        }
        let row_idx = rows.len();
        rows.push(row(index, path, phrase));
        seen.insert(rk, row_idx);
    }
    Lookup { rows, reason: resolved.reason, limited: resolved.limited }
}

/// Routes with the same entries in the same order are one row. One mark
/// on its own is one row per dictionary however it is spaced: Emily's `!`
/// attached, spaced or capitalizing the next word are choices of one row.
fn recipe_key(index: &Index, path: &Path) -> String {
    if let Some(record) = lone_mark(index, path) {
        return format!("\u{2}{}\0{}", index.source_name(record), index.text(record));
    }
    parts_key(index, &path.parts)
}

/// The entries of `parts` in order, as a key.
fn parts_key(index: &Index, parts: &[Part]) -> String {
    let mut key = String::new();
    for part in parts {
        key.push_str(index.translation(index.record(part.record)));
        if let Some(fold) = part.fold {
            key.push('\u{1}');
            key.push_str(index.translation(index.record(fold)));
        }
        key.push('\0');
    }
    key
}

/// The punctuation entry a route is, when it is one on its own.
fn lone_mark<'a>(index: &'a Index, path: &Path) -> Option<&'a crate::search::index::Record> {
    let [part] = path.parts.as_slice() else { return None };
    let record = index.record(part.record);
    (part.fold.is_none() && path.lead.is_none() && !path.repair && record.piece == Piece::Mark).then_some(record)
}

fn part_at(index: &Index, path: &Path, part_idx: usize) -> RecipePart {
    let at: usize = path.parts[..part_idx].iter().map(|p| p.len).sum();
    let part = path.parts[part_idx];
    let steps = &path.steps[at..at + part.len];
    build_part(index, part, steps, lone_mark(index, path).is_some())
}

fn build_part(index: &Index, part: Part, steps: &[Stroke], mark: bool) -> RecipePart {
    let record = index.record(part.record);
    let rec_text = index.text(record);
    let rec_trans = index.translation(record);
    let outline = index.write(steps);
    let (kind, text, note) = match (record.piece, part.fold) {
        (_, Some(fold)) => ("folded", format!("{}{}", rec_text, index.text(index.record(fold))), String::new()),
        (Piece::Command | Piece::Other, None) => {
            let (what, label) = describe(rec_trans);
            (if what == super::Kind::Shortcut { "shortcut" } else { "command" }, String::new(), label.into_owned())
        }
        (Piece::Prefix, None) => ("prefix", rec_text.to_owned(), String::new()),
        (Piece::Suffix | Piece::Infix, None) => ("suffix", rec_text.to_owned(), String::new()),
        (Piece::Spelled, None) => ("spelled", rec_text.to_owned(), String::new()),
        (Piece::Root | Piece::Mark, None) => ("root", rec_text.to_owned(), String::new()),
    };
    let source = index.source_name(record).to_owned();
    let mut choices = vec![outline.clone()];
    let mut sources = vec![source.clone()];
    if part.fold.is_none() {
        // A command or shortcut writes no text: its other outlines
        // have its label.
        let same: &[u32] = match record.piece {
            Piece::Command | Piece::Other => index.labelled(&describe(rec_trans).1),
            _ => index.lexeme(rec_text),
        };
        for &id in same {
            let other = index.record(id);
            let same_mark = mark && other.piece == Piece::Mark && index.text(other) == rec_text && other.source == record.source;
            if index.translation(other) == rec_trans || same_mark {
                let written = index.write(&other.outline);
                if !choices.contains(&written) {
                    choices.push(written);
                    sources.push(index.source_name(other).to_owned());
                }
            }
        }
    }
    RecipePart {
        strokes: steps.iter().map(|s| index.write(std::slice::from_ref(s))).collect(),
        outline,
        kind,
        text,
        note,
        translation: rec_trans.to_owned(),
        source,
        choices,
        sources,
        group: None,
        active: true,
    }
}

fn row(index: &Index, path: &Path, phrase: bool) -> Row {
    let mark = lone_mark(index, path).is_some();
    let mut at = 0;
    let parts: Vec<RecipePart> = path
        .parts
        .iter()
        .map(|&part| {
            let steps = &path.steps[at..at + part.len];
            at += part.len;
            build_part(index, part, steps, mark)
        })
        .collect();
    let single = path.parts.len() == 1 && path.parts[0].fold.is_none();
    let case_command = path.lead.is_some() || path.repair;
    // A phrasing stroke is a phrase brief even on its own.
    let kind = if path.phrasing {
        RowKind::Phrase
    } else if !case_command && (path.direct || single) {
        RowKind::Entry
    } else if path.spelled {
        RowKind::Spelled
    } else if phrase {
        RowKind::Words
    } else {
        RowKind::Built
    };
    Row { outline: index.write(&path.steps), kind, strokes: path.steps.len(), case_command, parts }
}
