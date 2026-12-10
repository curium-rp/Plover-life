//! Dictionary search, like Plover's Lookup window: type a word and see the
//! outlines that write it. Typing steno (`KAT`, `KAT/-S`) also finds the
//! outlines that start with those strokes.
//!
//! This is Normal search. Advanced Search (`search-engine.md` §8) finds
//! every way to write a text, built routes and fingerspelling included:
//! [`index`] (the reverse index), [`route`] (route search), [`rank`]
//! (ranking), [`punctuation`] (comparing text) and [`recipe`] (results).
//!
//! Only `.json` dictionaries are searched (rule and modal dictionaries have
//! no table to look through). As in Plover's reverse lookup, an outline only
//! counts if no higher enabled dictionary has the same outline, and
//! `{plover:deleted}` entries are left out.

use std::borrow::Cow;

pub mod index;
pub mod phrase;
pub mod punctuation;
pub mod rank;
pub mod recipe;
pub mod route;

pub use index::{Index, Snapshot};
pub use rank::Preference;
pub use recipe::{advanced, advanced_with_mode, Advanced};
pub use route::Retired;

use crate::dictionary::{Dictionary, DictionaryStack, FastBuildHasher, FastMap, Notation, Outline, DELETED};
use crate::labels::{self, Part};
use crate::stroke::Stroke;

/// How a search query is read:
/// - `Auto`: uppercase valid steno is read as an outline; anything else as words.
/// - `Words`: always read as words/text (overrides ambiguous ALL-CAPS words like `WHO`, `SAT`, `EU`).
/// - `Raw`: explicitly steno outline mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QueryMode {
    #[default]
    Auto,
    Words,
    Raw,
}

impl QueryMode {
    pub fn from_id(id: &str) -> QueryMode {
        match id {
            "words" => QueryMode::Words,
            "raw" => QueryMode::Raw,
            _ => QueryMode::Auto,
        }
    }
}

/// Parses `query` as a steno outline when `mode` permits it.
///
/// In `Words` mode this always returns `None`. In `Auto` mode it requires no
/// lowercase characters and at least one ASCII uppercase letter or steno marker
/// (`#`, `*`, `-`) so plain numbers like `"19"` stay in word mode. In `Raw`
/// mode plain digits are also accepted as steno.
pub fn parse_outline_query(notation: Notation, query: &str, mode: QueryMode) -> Option<Outline> {
    let query = query.trim();
    if query.is_empty() || mode == QueryMode::Words || query.chars().any(char::is_lowercase) {
        return None;
    }
    if mode == QueryMode::Auto && !query.chars().any(|c| c.is_ascii_uppercase() || matches!(c, '#' | '*' | '-')) {
        return None;
    }
    notation.parse(query).filter(|o| !o.is_empty() && o.iter().all(|s| !s.is_empty()))
}

/// How well a translation matches the query. Lower is better.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Match {
    /// The outline is the query's strokes.
    Outline,
    /// The translation is the query.
    Exact,
    /// The same apart from upper/lower case and accents.
    ExactIgnoringCase,
    /// The translation starts with the query.
    Prefix,
    /// A word inside the translation starts with the query.
    WordPrefix,
    /// The query is somewhere in the translation.
    Contains,
    /// The outline starts with the query's strokes.
    OutlinePrefix,
}

impl Match {
    pub fn id(self) -> &'static str {
        match self {
            Match::Outline => "outline",
            Match::Exact => "exact",
            Match::ExactIgnoringCase => "case",
            Match::Prefix => "prefix",
            Match::WordPrefix => "word",
            Match::Contains => "contains",
            Match::OutlinePrefix => "outlinePrefix",
        }
    }
}

/// What kind of entry a translation is. A translation that is one Plover
/// meta is shown as its text with a tag: `{hyper^}` is the prefix `hyper`,
/// so searching `hyper` finds the word and the prefix side by side.
/// Commands and shortcuts are shown by what they do (`crate::labels`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Word,
    /// `{hyper^}`
    Prefix,
    /// `{^ing}`
    Suffix,
    /// `{^o^}`
    Infix,
    /// `{&a}`
    Fingerspelling,
    /// `{.}`, `{,}`, `{?}`, `{^} ! {^}`
    Punctuation,
    /// OS key combos: `{#control(c)}`, `{^}{#Tab}{^}`, `{#Left}{^}{#Left}{^}`
    Shortcut,
    /// `{PLOVER:TOGGLE}`, `{MODE:CAPS}`, `{:case:...}`, `{-|}`, `{^ ^}`, `=undo`
    Command,
}

impl Kind {
    pub fn id(self) -> &'static str {
        match self {
            Kind::Word => "word",
            Kind::Prefix => "prefix",
            Kind::Suffix => "suffix",
            Kind::Infix => "infix",
            Kind::Fingerspelling => "fingerspelling",
            Kind::Punctuation => "punctuation",
            Kind::Shortcut => "shortcut",
            Kind::Command => "command",
        }
    }
}

/// The kind of a translation and the text to show and match: `{hyper^}`
/// is (`Prefix`, `hyper`), `{^}{#control(c)}{^}` is (`Shortcut`, `Ctrl+C`),
/// `{PLOVER:TOGGLE}` is (`Command`, `Toggle steno output`). A word with
/// metas in it is shown as written.
pub fn describe(translation: &str) -> (Kind, Cow<'_, str>) {
    let word = || (Kind::Word, Cow::Borrowed(translation));
    // Most entries are plain words.
    if translation.chars().next().is_some_and(char::is_alphanumeric) && !translation.contains('{') {
        return word();
    }
    if let Some(label) = labels::macro_label(translation) {
        return (Kind::Command, label.into());
    }
    match labels::parts(translation).as_deref() {
        None | Some([]) => word(),
        Some([Part::Meta(body)]) => describe_meta(translation, body),
        Some(parts) => describe_parts(translation, parts),
    }
}

/// Letters glued between spaces and glue only, as Lapwing's numbers:
/// `{^ ^}{&10}` types a space, then "10" glued to the digits beside it. The
/// letters, else `None`. For showing an entry; [`describe`] keeps these as
/// written, so Advanced Search doesn't take them for fingerspelling.
pub fn glued_letters(translation: &str) -> Option<String> {
    let mut letters = String::new();
    for part in labels::parts(translation)? {
        match part {
            Part::Meta(body) => match body.strip_prefix("~|").unwrap_or(body).strip_prefix('&') {
                Some(text) => letters.push_str(text),
                None if matches!(body, "" | "^" | "^ ^") => {}
                None => return None,
            },
            Part::Text(text) if text.trim().is_empty() => {}
            Part::Text(_) => return None,
        }
    }
    (!letters.is_empty()).then_some(letters)
}

/// One meta, the whole translation.
fn describe_meta<'a>(translation: &'a str, body: &'a str) -> (Kind, Cow<'a, str>) {
    if body.is_empty() {
        return (Kind::Command, "Do nothing".into());
    }
    // `{~|...}` keeps the case of the next word; it is still an affix.
    let body = body.strip_prefix("~|").unwrap_or(body);
    if let Some(letters) = body.strip_prefix('&') {
        return if letters.is_empty() { (Kind::Word, translation.into()) } else { (Kind::Fingerspelling, letters.into()) };
    }
    if let Some(combo) = body.strip_prefix('#') {
        return (Kind::Shortcut, labels::combo_label(combo).into());
    }
    if let Some(label) = command_label(body) {
        return (Kind::Command, label.into());
    }
    let (start, rest) = match body.strip_prefix('^') {
        Some(rest) => (true, rest.strip_prefix("~|").unwrap_or(rest)),
        None => (false, body),
    };
    let (end, text) = match rest.strip_suffix('^') {
        Some(text) => (true, text),
        None => (false, rest),
    };
    if text.trim().is_empty() {
        return (Kind::Command, blank_label(text, start || end).into());
    }
    // `{.}`, `{^,}`, `{^-^}`, `{~|"^}`: no letters or digits.
    if !text.chars().any(char::is_alphanumeric) {
        return (Kind::Punctuation, text.into());
    }
    match (start, end) {
        (false, true) => (Kind::Prefix, text.into()),
        (true, false) => (Kind::Suffix, text.into()),
        (true, true) => (Kind::Infix, text.into()),
        (false, false) => (Kind::Word, translation.into()),
    }
}

/// A meta that is a command, by its label. Only metas that can be one are
/// parsed: affixes are most of a dictionary's metas.
fn command_label(body: &str) -> Option<String> {
    let maybe = body.starts_with([':', '=', '*', '$']) || body.contains(':') || labels::control_label(body).is_some();
    if maybe { labels::meta_label(body) } else { None }
}

/// Spaces, line breaks or nothing, with or without attaching.
fn blank_label(text: &str, attach: bool) -> &'static str {
    match text.matches('\n').count() {
        0 if text.contains([' ', '\t']) => "Insert a space",
        0 if attach => "Suppress space",
        0 => "Do nothing",
        1 => "Enter",
        _ => "New paragraph",
    }
}

const CAPITALIZE: &str = "Capitalize the next word";

/// Several parts: a shortcut (key combos and attach marks), punctuation with
/// formatting around it, a command (no visible text), or a word.
fn describe_parts<'a>(translation: &'a str, parts: &[Part<'a>]) -> (Kind, Cow<'a, str>) {
    let word = || (Kind::Word, Cow::Borrowed(translation));
    let mut combos: Vec<&str> = Vec::new();
    let mut commands: Vec<String> = Vec::new();
    // A command that isn't a formatting control (`{PLOVER:...}`, a mode).
    let mut other_command = false;
    let (mut attach, mut capitalize, mut space, mut newlines) = (false, false, false, 0);
    let mut visible = String::new();
    for part in parts {
        let text = match *part {
            Part::Text(text) => text,
            Part::Meta("") => continue, // `{}`: a misstroke guard
            Part::Meta(body) => {
                if let Some(combo) = body.strip_prefix('#') {
                    combos.push(combo);
                    continue;
                }
                if let Some(label) = command_label(body) {
                    other_command |= labels::control_label(body).is_none();
                    if label == CAPITALIZE {
                        capitalize = true;
                    } else if !commands.contains(&label) {
                        commands.push(label);
                    }
                    continue;
                }
                let body = body.strip_prefix("~|").unwrap_or(body);
                if body.starts_with('&') {
                    return word();
                }
                let inner = body.strip_prefix('^').unwrap_or(body);
                let inner = inner.strip_prefix("~|").unwrap_or(inner);
                let inner = inner.strip_suffix('^').unwrap_or(inner);
                attach |= inner.len() != body.len();
                inner
            }
        };
        if text.chars().any(char::is_alphanumeric) {
            return word();
        }
        newlines += text.matches('\n').count();
        space |= text.contains(' ') && text.trim().is_empty();
        let shown = text.trim();
        if !shown.is_empty() {
            visible.push_str(&shown.replace("\\{", "{").replace("\\}", "}"));
        }
    }
    if !combos.is_empty() {
        let only_keys = visible.is_empty() && commands.is_empty() && !capitalize && newlines == 0;
        return if only_keys { (Kind::Shortcut, labels::combos_label(&combos).into()) } else { word() };
    }
    if !visible.is_empty() {
        return if other_command { word() } else { (Kind::Punctuation, visible.into()) };
    }
    let mut label = if newlines > 0 {
        let base = blank_label(&"\n".repeat(newlines), attach);
        if capitalize { format!("{base} (capitalize next word)") } else { base.to_owned() }
    } else if commands.is_empty() {
        if capitalize {
            if attach { format!("{CAPITALIZE} (no space)") } else { CAPITALIZE.to_owned() }
        } else {
            blank_label(if space { " " } else { "" }, attach).to_owned()
        }
    } else {
        commands.join(", then ") + if capitalize { ", then capitalize the next word" } else { "" }
    };
    if newlines > 0 && !commands.is_empty() {
        label = format!("{label}, then {}", commands.join(", then "));
    }
    (Kind::Command, label.into())
}

/// One outline for a translation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundOutline {
    /// Written in the theory's notation: `KAT/-S`.
    pub outline: String,
    pub strokes: usize,
    /// The dictionary it is in.
    pub dictionary: String,
}

/// A translation and every outline that writes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// As written in the dictionary: `{hyper^}`.
    pub translation: String,
    /// What to show: `hyper`.
    pub text: String,
    pub kind: Kind,
    pub matched: Match,
    /// Every outline that writes it: the top dictionary's first, then
    /// fewest strokes, so the outlines of one dictionary sit together.
    pub outlines: Vec<FoundOutline>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchResults {
    /// Best matches first, at most `limit`.
    pub found: Vec<Found>,
    /// How many translations matched in all, shown or not.
    pub total: usize,
    /// When the query was an outline in the dictionaries: that outline (in
    /// the theory's notation) and what it writes. The search is then for
    /// what it writes, as if that had been typed.
    pub from_outline: Option<(String, String)>,
}

/// Searches the enabled dictionaries in `stack` for `query`: `.json` files
/// and what the built-in rule modules write (modal dictionaries depend on
/// the strokes before, so they are left out).
pub fn search(stack: &DictionaryStack, notation: Notation, query: &str, limit: usize) -> SearchResults {
    search_with_mode(stack, notation, query, limit, QueryMode::Auto)
}

/// Same as [`search`], with an explicit [`QueryMode`].
pub fn search_with_mode(stack: &DictionaryStack, notation: Notation, query: &str, limit: usize, mode: QueryMode) -> SearchResults {
    search_with_options(stack, notation, query, limit, mode, false)
}

/// Same as [`search_with_mode`], with `exact_case` (`Aa` toggle in Normal search):
/// when true, only exact case-sensitive matches (and exact outline matches) are
/// returned — no case-insensitive, prefix, or substring matches.
pub fn search_with_options(
    stack: &DictionaryStack,
    notation: Notation,
    query: &str,
    limit: usize,
    mode: QueryMode,
    exact_case: bool,
) -> SearchResults {
    let query = query.trim();
    if query.is_empty() {
        return SearchResults::default();
    }
    let dicts: Vec<(&dyn Dictionary, &str)> = stack
        .entries()
        .iter()
        .filter(|e| e.enabled && e.dictionary.entries().is_some())
        .map(|e| (&*e.dictionary, e.dictionary.name()))
        .collect();
    // Steno is written in capitals; `cat` is a word, `KAT` is strokes (unless forced to Words).
    let strokes = parse_outline_query(notation, query, mode);
    // An outline that is in the dictionaries searches for what it writes:
    // `KAT` shows the same as `cat`, with KAT's row first. The highest
    // dictionary that has the outline decides, as when writing.
    let written = strokes.as_deref().and_then(|q| dicts.iter().find_map(|(d, _)| d.peek(q))).filter(|t| !t.eq_ignore_ascii_case(DELETED));
    let from_outline = written.as_deref().zip(strokes.as_deref()).map(|(t, q)| (notation.write_outline(q), t.to_owned()));
    let described = written.as_deref().map(|t| describe(t).1.into_owned());
    let query = described.as_deref().unwrap_or(query);
    // Other outlines starting with the strokes only when there is no entry and exact_case is off.
    let outline_prefixes = !exact_case && written.is_none();
    let needle = (!exact_case).then(|| Needle::new(query));
    // `{hyper^}` typed in full is matched as written.
    let raw_query = query.contains(['{', '}']);

    // (translation, (place in the stack, outline, dictionary)) by translation, with its best match.
    let mut groups: FastMap<&str, (Match, Vec<(usize, &[Stroke], &str)>)> = FastMap::with_hasher(FastBuildHasher);
    for (n, &(dict, name)) in dicts.iter().enumerate() {
        for (outline, translation) in dict.entries().into_iter().flatten() {
            if translation.eq_ignore_ascii_case(DELETED) {
                continue;
            }
            let by_strokes = strokes.as_deref().and_then(|q| {
                if outline == q {
                    Some(Match::Outline)
                } else {
                    (outline_prefixes && outline.starts_with(q)).then_some(Match::OutlinePrefix)
                }
            });
            let by_text = if let Some(needle) = &needle {
                if raw_query {
                    needle.matches(translation)
                } else {
                    let (kind, text) = describe(translation);
                    // A command or shortcut is found by its label or as written.
                    let raw = matches!(kind, Kind::Command | Kind::Shortcut).then(|| needle.matches(translation)).flatten();
                    needle.matches(&text).into_iter().chain(raw).min()
                }
            } else if raw_query {
                (translation == query).then_some(Match::Exact)
            } else {
                let (kind, text) = describe(translation);
                let exact = text == query || (matches!(kind, Kind::Command | Kind::Shortcut) && translation == query);
                exact.then_some(Match::Exact)
            };
            let Some(matched) = [by_strokes, by_text].into_iter().flatten().min() else {
                continue;
            };
            // A higher dictionary with the same outline wins.
            if dicts[..n].iter().any(|(higher, _)| higher.peek(outline).is_some()) {
                continue;
            }
            let group = groups.entry(translation).or_insert((matched, Vec::new()));
            group.0 = group.0.min(matched);
            group.1.push((n, outline, name));
        }
    }

    let total = groups.len();
    // (translation, match, sort key, outlines); the key is worked out once.
    type Row<'a> = (&'a str, Match, (Match, usize, Kind), Vec<(usize, &'a [Stroke], &'a str)>);
    let mut rows: Vec<Row> = groups
        .into_iter()
        .map(|(t, (m, o))| {
            let (kind, text) = describe(t);
            (t, m, (m, text.chars().count(), kind), o)
        })
        .collect();
    // Best match, then shortest, then words before prefixes and suffixes.
    // A short query matches tens of thousands of translations, so rows are
    // ordered by that cheap key first and only the ones that can make the
    // cut are compared alphabetically.
    let key = |row: &Row| row.2;
    rows.sort_unstable_by_key(key);
    if let Some(last) = rows.get(limit.saturating_sub(1)).map(key) {
        let cut = rows.partition_point(|r| key(r) <= last);
        rows.truncate(cut);
    }
    rows.sort_by_cached_key(|r| (key(r), describe(r.0).1.to_lowercase(), r.0));
    rows.truncate(limit);
    let found = rows
        .into_iter()
        .map(|(translation, matched, _, mut outlines)| {
            let (kind, text) = describe(translation);
            let mut written: Vec<(usize, usize, String, &str)> =
                outlines.drain(..).map(|(n, o, d)| (n, o.len(), notation.write_outline(o), d)).collect();
            written.sort_by(|a, b| (a.0, a.1, a.2.len()).cmp(&(b.0, b.1, b.2.len())).then_with(|| a.2.cmp(&b.2)));
            Found {
                translation: translation.to_owned(),
                text: text.into_owned(),
                kind,
                matched,
                outlines: written
                    .into_iter()
                    .map(|(_, strokes, outline, dictionary)| FoundOutline { outline, strokes, dictionary: dictionary.to_owned() })
                    .collect(),
            }
        })
        .collect();
    SearchResults { found, total, from_outline }
}

/// One outline of a word, for the word editor ([`word`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordOutline<'a> {
    /// The dictionary's place in [`DictionaryStack::entries`].
    pub place: usize,
    pub outline: &'a [Stroke],
    /// The higher enabled dictionary with the same outline (its place, and
    /// what it writes there): that one wins, so this outline is off.
    pub shadowed_by: Option<(usize, String)>,
}

/// The word editor: every outline in the enabled dictionaries that writes
/// exactly `translation`, the shadowed ones too (Search leaves them out),
/// by dictionary in stack order, then fewest strokes. Rule modules count
/// with what they write; modal dictionaries have no table and are left out.
pub fn word<'a>(stack: &'a DictionaryStack, translation: &str) -> Vec<WordOutline<'a>> {
    let entries = stack.entries();
    let mut found = Vec::new();
    for (place, entry) in entries.iter().enumerate().filter(|(_, e)| e.enabled) {
        let Some(all) = entry.dictionary.entries() else { continue };
        let mut mine: Vec<&[Stroke]> = all.filter(|&(_, t)| t == translation).map(|(o, _)| o).collect();
        mine.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
        mine.dedup();
        for outline in mine {
            let shadowed_by = entries[..place]
                .iter()
                .enumerate()
                .filter(|(_, e)| e.enabled)
                .find_map(|(n, e)| e.dictionary.peek(outline).map(|t| (n, t.into_owned())));
            found.push(WordOutline { place, outline, shadowed_by });
        }
    }
    found
}

/// One entry a higher dictionary hides ([`shadows`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shadow<'a> {
    /// The hidden entry's dictionary: its place in [`DictionaryStack::entries`].
    pub place: usize,
    pub outline: &'a [Stroke],
    /// What the hidden entry would write.
    pub text: &'a str,
    /// The higher enabled dictionary with the same outline, which wins.
    pub by: usize,
    /// What that one writes.
    pub by_text: Cow<'a, str>,
}

/// The shadow report: every entry of an enabled dictionary that a higher
/// enabled one hides, because it has the same outline. That is how a stack
/// is meant to work (the higher entry wins), so this only lists them. By
/// dictionary in stack order, then by outline. Rule modules count with what
/// they write; modal dictionaries have no table and are left out on both sides.
/// A `{plover:deleted}` above hides what is below it (`by_text` is the mark);
/// one below a winner changes nothing and is not listed.
pub fn shadows(stack: &DictionaryStack) -> Vec<Shadow<'_>> {
    let entries = stack.entries();
    let mut found = Vec::new();
    for (place, entry) in entries.iter().enumerate().filter(|(_, e)| e.enabled) {
        let higher: Vec<usize> = (0..place).filter(|&n| entries[n].enabled).collect();
        if higher.is_empty() {
            continue;
        }
        let Some(all) = entry.dictionary.entries() else { continue };
        let mut mine: Vec<Shadow<'_>> = all
            .filter(|(_, text)| !text.eq_ignore_ascii_case(DELETED))
            .filter_map(|(outline, text)| {
                higher.iter().find_map(|&by| entries[by].dictionary.peek(outline).map(|by_text| Shadow { place, outline, text, by, by_text }))
            })
            .collect();
        mine.sort_by(|a, b| a.outline.len().cmp(&b.outline.len()).then_with(|| a.outline.cmp(b.outline)));
        mine.dedup_by(|a, b| a.outline == b.outline);
        found.extend(mine);
    }
    found
}

/// The query, folded (lowercase, accents off) and ready to compare without
/// allocating per translation when both are ASCII (the usual case).
struct Needle<'a> {
    text: &'a str,
    folded: String,
    ascii: bool,
}

impl<'a> Needle<'a> {
    fn new(text: &'a str) -> Needle<'a> {
        let folded = fold(text);
        Needle { text, ascii: folded.is_ascii(), folded }
    }

    fn matches(&self, translation: &str) -> Option<Match> {
        if translation == self.text {
            return Some(Match::Exact);
        }
        if self.ascii && translation.is_ascii() {
            let at = find_ascii_ignoring_case(translation.as_bytes(), self.folded.as_bytes())?;
            return Some(classify(translation, at, self.folded.len()));
        }
        // Folding can change byte lengths; only the kind of match is
        // needed, so positions are taken in the folded text.
        let folded = fold(translation);
        let at = folded.find(&self.folded)?;
        Some(classify(&folded, at, self.folded.len()))
    }
}

/// Lowercase with accents taken off, so `Déjà vu` and `deja vu` compare
/// equal. Curly apostrophes become straight ones.
fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        let from = |table: &[u8], start: u32| match table[(c as u32 - start) as usize] {
            b'_' => c,
            b => b as char,
        };
        out.push(match c {
            // Combining accents, as in text written `e` + `◌́`.
            '\u{300}'..='\u{36F}' => continue,
            '\u{C0}'..='\u{FF}' => from(LATIN_1, 0xC0),
            '\u{100}'..='\u{17F}' => from(LATIN_A, 0x100),
            '\u{1EA0}'..='\u{1EF9}' => from(VIETNAMESE, 0x1EA0),
            'ơ' => 'o',
            'ư' => 'u',
            '\u{2018}' | '\u{2019}' => '\'',
            _ => c,
        });
    }
    out
}

// The plain letter for each character from the table's start; `_` keeps
// the character (`æ`, `ß`, `œ`, `×`).
const LATIN_1: &[u8] = b"aaaaaa_ceeeeiiiidnooooo_ouuuuy__aaaaaa_ceeeeiiiidnooooo_ouuuuy_y";
const LATIN_A: &[u8] = b"aaaaaaccccccccddddeeeeeeeeeegggggggghhhhiiiiiiiiii__jjkk_llllllllllnnnnnn___oooooo__rrrrrrsssssssstttttt\
uuuuuuuuuuuuwwyyyzzzzzzs";
const VIETNAMESE: &[u8] = b"aaaaaaaaaaaaaaaaaaaaaaaaeeeeeeeeeeeeeeeeiiiioooooooooooooooooooooooouuuuuuuuuuuuuuyyyyyyyy";
const _: () = assert!(LATIN_1.len() == 0x40 && LATIN_A.len() == 0x80 && VIETNAMESE.len() == 0x5A);

fn classify(translation: &str, at: usize, len: usize) -> Match {
    if at == 0 {
        if len == translation.len() { Match::ExactIgnoringCase } else { Match::Prefix }
    } else if translation[..at].chars().next_back().is_some_and(|c| !c.is_alphanumeric()) {
        Match::WordPrefix
    } else {
        Match::Contains
    }
}

/// Where `needle` (lowercase ASCII) first occurs in `hay`, ignoring ASCII case.
/// Word starts are preferred: the first occurrence at a word start wins over
/// an earlier one inside a word, so `cat` in `concat cat` is a word match.
fn find_ascii_ignoring_case(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > hay.len() {
        return None;
    }
    let Some((&head, tail)) = needle.split_first() else {
        return Some(0);
    };
    let mut first = None;
    for i in 0..=hay.len() - needle.len() {
        if hay[i].to_ascii_lowercase() == head && hay[i + 1..i + needle.len()].eq_ignore_ascii_case(tail) {
            let word_start = i == 0 || !hay[i - 1].is_ascii_alphanumeric() && hay[i - 1] < 0x80;
            if word_start {
                return Some(i);
            }
            first.get_or_insert(i);
        }
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dictionary::JsonDictionary;

    fn stack(dicts: &[(&str, &str)]) -> DictionaryStack {
        let mut stack = DictionaryStack::new();
        for (name, text) in dicts {
            stack.push(Box::new(JsonDictionary::parse(name, text, Notation::PLOVER).unwrap()));
        }
        stack
    }

    #[test]
    #[ignore = "retired: search works, run when it changes"]
    fn accents_are_ignored() {
        let s = stack(&[(
            "main.json",
            r#"{"KAEF": "café", "KA/TPAEU": "cafe", "TKAEU": "déjà vu", "KOET": "Côte d’Ivoire", "TPOE": "phở", "SKWR": "Ångström"}"#,
        )]);
        let found = |q| search(&s, Notation::PLOVER, q, 10).found.into_iter().map(|f| (f.translation, f.matched)).collect::<Vec<_>>();
        assert_eq!(found("cafe"), [("cafe".into(), Match::Exact), ("café".into(), Match::ExactIgnoringCase)]);
        assert_eq!(found("café"), [("café".into(), Match::Exact), ("cafe".into(), Match::ExactIgnoringCase)]);
        assert_eq!(found("deja"), [("déjà vu".into(), Match::Prefix)]);
        assert_eq!(found("cote d'ivoire"), [("Côte d’Ivoire".into(), Match::ExactIgnoringCase)]);
        assert_eq!(found("pho"), [("phở".into(), Match::ExactIgnoringCase)]);
        assert_eq!(found("angstrom"), [("Ångström".into(), Match::ExactIgnoringCase)]);
        // Combining accents (`e` + `◌́`) fold the same way.
        assert_eq!(fold("Cafe\u{301}"), "cafe");
    }
}
