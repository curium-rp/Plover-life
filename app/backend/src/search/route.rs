//! Route search (`search-engine.md` §8.1): every way the loaded stack writes
//! a word or phrase on its own, in FalcoType's order (`helper.md`, Path
//! search). Dictionary entries first, then routes built from pieces for a
//! word no entry writes whole, and fingerspelling when nothing else works.
//!
//! No route is invented: each one is typed through the real translator
//! ([`crate::translation::Translator`]) over the index, orthography and
//! retro commands included, and kept only if it writes the text.

use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use super::index::{Index, Piece};
use super::punctuation::{all_caps, canonical, capital_first, graphemes, is_letters, lower_first};
use crate::dictionary::{DictionaryStack, FastBuildHasher, FastMap, FastSet};
use crate::formatting::Output;
use crate::stroke::Stroke;
use crate::translation::Translator;

/// How far a search may go (FalcoType's `HELPER_LIMITS`, §8.6).
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Graphemes in the text.
    pub target: usize,
    /// Words in a text looked up whole (4 Plover, 7 Lapwing).
    pub words: usize,
    /// Strokes in a route.
    pub steps: usize,
    /// Routes typed through the translator.
    pub evaluations: usize,
    /// Built routes kept.
    pub candidates: usize,
    /// Entries tried for each piece.
    pub alternatives: usize,
}

impl Limits {
    pub fn for_theory(lapwing: bool) -> Limits {
        Limits { target: 128, words: if lapwing { 7 } else { 4 }, steps: 64, evaluations: 12_000, candidates: 32, alternatives: 8 }
    }
}

/// A case command in front of a word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lead {
    /// `{^}{-|}` (KPA*): the preferred capital.
    CapAttach,
    /// `{-|}` (KPA).
    Cap,
    /// `{<}`: the word in capitals.
    Upper,
    /// `{>}` (HRO*ER): the word's first letter in lower case.
    Lower,
}

/// One piece of a route: an entry, or a root with an ending key folded in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub record: u32,
    /// The ending folded into the root's last stroke (`KATZ`: cat + `{^s}`).
    pub fold: Option<u32>,
    /// Strokes in this piece.
    pub len: usize,
}

/// A route that writes the text.
#[derive(Clone, Debug)]
pub struct Path {
    pub steps: Vec<Stroke>,
    pub parts: Vec<Part>,
    /// One dictionary entry writes the text, with nothing added.
    pub direct: bool,
    pub lead: Option<Lead>,
    /// A retro command fixes the word after it (`{*-|}`).
    pub repair: bool,
    pub spelled: bool,
    /// More than one piece with text, or a folded ending.
    pub composed: bool,
    /// Two words joined by a join command.
    pub joined: bool,
    pub folded: bool,
    /// A phrasing system's stroke (Jeff phrasing).
    pub phrasing: bool,
    /// Found by a command's or shortcut's label, not by what it writes:
    /// listed after every route that writes the text.
    pub labelled: bool,
    pub keys: u16,
}

/// Why a search found nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// Over the target's grapheme or word limit.
    TargetLimit,
    /// The budget ran out first.
    SearchLimit,
    /// No way found.
    NoPath,
}

/// What one lookup found.
pub struct Resolved {
    pub paths: Vec<Path>,
    /// The budget ran out: there may be more.
    pub limited: bool,
    pub reason: Option<Reason>,
}

/// A newer search replaced this one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retired;

/// What typing a route wrote.
struct Played {
    /// No key combo or command: only text.
    ok: bool,
    /// The text after each stroke, as compared ([`canonical`]).
    texts: Vec<String>,
    /// The last translation leaves the next word attached.
    attach_next: bool,
    /// Strokes in each translation, when they are the route's own in order
    /// (a retro command merges them).
    bounds: Option<Vec<usize>>,
}

impl Played {
    fn text(&self) -> &str {
        self.texts.last().map_or("", String::as_str)
    }
}

/// A route being built: its strokes and pieces.
#[derive(Clone, Debug, Default)]
struct Route {
    steps: Vec<Stroke>,
    parts: Vec<Part>,
}

impl Route {
    fn then(&self, index: &Index, record: u32) -> Route {
        let mut route = self.clone();
        let outline = &index.record(record).outline;
        route.steps.extend_from_slice(outline);
        route.parts.push(Part { record, fold: None, len: outline.len() });
        route
    }
}

const SUFFIX_FOLD_STROKES: [Stroke; 4] = [Stroke::SUFFIX_Z, Stroke::SUFFIX_D, Stroke::SUFFIX_S, Stroke::SUFFIX_G];

/// Character byte boundaries `[0, ..., s.len()]` so char-index slices borrow
/// `&s[b[i]..b[j]]` with zero heap allocations.
fn char_bounds(s: &str) -> Vec<usize> {
    let mut b: Vec<usize> = s.char_indices().map(|(i, _)| i).collect();
    b.push(s.len());
    b
}

/// One search over one text.
pub struct Resolver<'a> {
    index: &'a Arc<Index>,
    limits: Limits,
    cancel: &'a dyn Fn() -> bool,
    goal: String,
    goal_lower: String,
    /// Single reusable translator for `play()`, avoiding thousands of stack/Arc allocations.
    translator: Translator,
    play_out: Vec<Output>,
    play_typed: String,
    cached_leads: Vec<(Lead, u32)>,
    cached_retro_cap: Option<u32>,
    cached_attach: Vec<u32>,
    cached_retro_join: Vec<u32>,
    played: FastMap<Vec<Stroke>, Rc<Played>>,
    evaluations: usize,
    limited: bool,
    paths: Vec<Path>,
    seen: FastSet<Vec<Stroke>>,
    routes: usize,
    /// Commands and shortcuts are looked up by their label too.
    labels: bool,
    /// Only the dictionary's entries for the text, with a case command:
    /// no built routes, no fingerspelling (a phrase brief inside a phrase).
    direct_only: bool,
}

impl<'a> Resolver<'a> {
    pub fn new(index: &'a Arc<Index>, limits: Limits, cancel: &'a dyn Fn() -> bool, text: &str) -> Resolver<'a> {
        let goal = canonical(text);
        let goal_lower = goal.to_lowercase();
        let mut stack = DictionaryStack::new();
        stack.push(index.dictionary());
        let translator = Translator::new(stack, index.orthography.clone(), index.notation);
        let cached_leads = compute_leads(index, &goal);
        let cached_retro_cap = compute_retro_cap(index, &goal);
        let (cached_attach, cached_retro_join) = compute_joins(index);
        Resolver {
            index,
            limits,
            cancel,
            goal,
            goal_lower,
            translator,
            play_out: Vec::new(),
            play_typed: String::new(),
            cached_leads,
            cached_retro_cap,
            cached_attach,
            cached_retro_join,
            played: FastMap::with_hasher(FastBuildHasher),
            evaluations: 0,
            limited: false,
            paths: Vec::new(),
            seen: FastSet::with_hasher(FastBuildHasher),
            routes: 0,
            labels: true,
            direct_only: false,
        }
    }

    /// A word inside a phrase: "enter the room" is no Enter key.
    pub fn without_labels(mut self) -> Self {
        self.labels = false;
        self
    }

    /// Entries only ([`Resolver::direct_only`]).
    pub fn direct_only(mut self) -> Self {
        self.direct_only = true;
        self.labels = false;
        self
    }

    pub fn resolve(mut self) -> Result<Resolved, Retired> {
        let goal = self.goal.clone();
        if goal.is_empty() {
            return Ok(Resolved { paths: Vec::new(), limited: false, reason: Some(Reason::TargetLimit) });
        }
        // A command or shortcut by its label: "ctrl+c", "suppress space".
        // It types keys or changes formatting, so there is no text to check.
        // Looked up before the limits: a label may be longer than a phrase
        // ("New paragraph (capitalize next word)"). A word of a label finds
        // it too ("toggle"), as in Normal search.
        if self.labels {
            let mut labelled = self.index.labelled(&goal).to_vec();
            if labelled.is_empty() && graphemes(&goal) >= 3 && goal.chars().any(char::is_alphabetic) {
                labelled = self.index.labels_containing(&goal, self.limits.alternatives);
            }
            for id in labelled {
                let route = Route::default().then(self.index, id);
                if self.seen.insert(route.steps.clone()) {
                    let mut path = self.path(&route, None, true);
                    path.labelled = true;
                    self.paths.push(path);
                }
            }
        }
        if graphemes(&goal) > self.limits.target || goal.split(' ').count() > self.limits.words {
            let reason = self.paths.is_empty().then_some(Reason::TargetLimit);
            return Ok(Resolved { paths: self.paths, limited: false, reason });
        }
        let awaiting = self.entries()?;
        // Off only by case: a case command in front, or a retro one after.
        for &id in awaiting.iter().take(self.limits.alternatives) {
            self.cased(&Route::default().then(self.index, id), true)?;
        }
        if self.direct_only {
            let limited = self.limited;
            let reason = self.paths.is_empty().then_some(if limited { Reason::SearchLimit } else { Reason::NoPath });
            return Ok(Resolved { paths: self.paths, limited, reason });
        }
        // A number is written with its own glued digits (#S-T/#HEUL for 1984).
        let has_writable = |r: &Resolver| r.paths.iter().any(|p| !p.labelled);
        if goal.chars().all(|c| c.is_ascii_digit()) && !has_writable(&self) {
            self.spell()?;
        }
        let worded = |r: &Resolver| r.paths.iter().any(|p| !p.spelled && !p.labelled);
        if !worded(&self) && !goal.contains(' ') && !self.symbols_only() {
            let word = self.goal_lower.clone();
            let bounds = char_bounds(&word);
            // Try both stem+ending and prefix+word before checking worded(),
            // so a weak 1-letter suffix never hides a valid prefix+word route.
            self.stem_and_ending(&word, &bounds)?;
            self.prefix_and_word(&word, &bounds)?;
            if !worded(&self) {
                self.chain(&word, &bounds, false)?;
            }
            if !worded(&self) {
                let goal_bounds = char_bounds(&goal);
                self.joins(&goal, &goal_bounds)?;
            }
            // Fallback: a joined word followed by endings (bed + SP + stave + {^s}).
            if !worded(&self) {
                self.chain(&word, &bounds, true)?;
            }
        }
        if !has_writable(&self) && !goal.contains(' ') {
            self.spell()?;
        }
        self.drop_beaten_phrasing();
        let reason = match (self.paths.is_empty(), self.limited) {
            (false, _) => None,
            (true, true) => Some(Reason::SearchLimit),
            (true, false) => Some(Reason::NoPath),
        };
        Ok(Resolved { paths: self.paths, limited: self.limited, reason })
    }

    // ---------- typing a route ----------

    /// The budget ran out somewhere.
    pub(super) fn limited(&self) -> bool {
        self.limited
    }

    /// What typing `steps` writes, and the strokes in each translation, when
    /// it is only text.
    pub(super) fn play_text(&mut self, steps: &[Stroke]) -> Result<Option<(String, Option<Vec<usize>>)>, Retired> {
        Ok(self.play(steps)?.filter(|p| p.ok).map(|p| (p.text().to_owned(), p.bounds.clone())))
    }

    fn play(&mut self, steps: &[Stroke]) -> Result<Option<Rc<Played>>, Retired> {
        if (self.cancel)() {
            return Err(Retired);
        }
        if let Some(played) = self.played.get(steps) {
            return Ok(Some(played.clone()));
        }
        if self.evaluations >= self.limits.evaluations {
            self.limited = true;
            return Ok(None);
        }
        self.evaluations += 1;
        self.translator.clear_state();
        self.translator.formatter.set_last_output_spaces_after(false);
        self.translator.set_min_undo_length(steps.len() + 1);
        self.play_typed.clear();
        let mut ok = true;
        let mut texts = Vec::with_capacity(steps.len());
        for &stroke in steps {
            self.translator.translate_as_into(0, stroke, &mut self.play_out);
            for output in self.play_out.drain(..) {
                match output {
                    Output::Backspaces(n) => {
                        for _ in 0..n {
                            self.play_typed.pop();
                        }
                    }
                    Output::Text(text) => self.play_typed.push_str(&text),
                    Output::Combo(_) | Output::Command(_) => ok = false,
                }
            }
            texts.push(canonical(&self.play_typed));
        }
        let translations = self.translator.state().translations();
        let attach_next = translations.last().and_then(|t| t.formatting.last()).is_some_and(|a| a.data().next_attach);
        let matches_steps = {
            let mut idx = 0usize;
            let mut same = true;
            'cmp: for t in translations {
                for &s in t.strokes.as_slice() {
                    if steps.get(idx) != Some(&s) {
                        same = false;
                        break 'cmp;
                    }
                    idx += 1;
                }
            }
            same && idx == steps.len()
        };
        let bounds = matches_steps.then(|| translations.iter().map(|t| t.strokes.len()).collect());
        let played = Rc::new(Played { ok, texts, attach_next, bounds });
        self.played.insert(steps.to_vec(), played.clone());
        Ok(Some(played))
    }

    /// Keeps the route if it writes the text, and says whether it does.
    fn accept(&mut self, route: &Route, lead: Option<Lead>, direct: bool) -> Result<bool, Retired> {
        if route.steps.is_empty() || route.steps.len() > self.limits.steps {
            return Ok(false);
        }
        if self.seen.contains(&route.steps) {
            return Ok(self.paths.iter().any(|p| p.steps == route.steps));
        }
        let Some(played) = self.play(&route.steps)? else { return Ok(false) };
        if !played.ok || played.text() != self.goal {
            return Ok(false);
        }
        // A word on its own can't glue the next one on.
        if played.attach_next && self.goal.chars().last().is_some_and(char::is_alphanumeric) {
            return Ok(false);
        }
        if !direct {
            // Done before its last stroke: the rest is padding.
            if played.texts[..played.texts.len() - 1].iter().any(|t| *t == self.goal) {
                return Ok(false);
            }
            // The translator reads the strokes as other entries: not this route.
            let retro = route.parts.iter().any(|p| {
                let e = self.index.record(p.record).effect;
                e.retro_join() || e.retro_cap()
            });
            if !retro && let Some(b) = played.bounds.as_ref() {
                if b.len() != route.parts.len() || b.iter().zip(&route.parts).any(|(&bl, p)| bl != p.len) {
                    return Ok(false);
                }
            }
            // Guards for multi-piece built routes (FalcoType's `letter_root` and `mixed_join`).
            if route.parts.len() > 1 {
                let mut letter_parts = 0usize;
                let mut has_lone_letter_root = false;
                let mut worded_parts = 0usize;
                let mut has_join_cmd = false;
                let mut has_inner_case = false;
                let nparts = route.parts.len();
                for (pi, part) in route.parts.iter().enumerate() {
                    let r = self.index.record(part.record);
                    match r.piece {
                        Piece::Command => {
                            let e = r.effect;
                            if (e.attach() && !e.cap() && !e.upper()) || e.retro_join() {
                                has_join_cmd = true;
                            }
                            let is_fwd_case = e.cap() || e.upper() || e.lower();
                            if is_fwd_case && pi != 0 {
                                has_inner_case = true;
                            }
                            if e.retro_cap() && pi + 1 != nparts {
                                has_inner_case = true;
                            }
                        }
                        Piece::Other => {}
                        _ => {
                            worded_parts += 1;
                            let t = self.index.text(r).trim();
                            if t.chars().any(char::is_alphabetic) {
                                letter_parts += 1;
                                if r.piece == Piece::Root && part.fold.is_none() && is_lone_letter(t) {
                                    has_lone_letter_root = true;
                                }
                            }
                        }
                    }
                }
                if letter_parts > 1 && has_lone_letter_root {
                    return Ok(false);
                }
                if worded_parts > 1 && has_join_cmd && (has_inner_case || lead == Some(Lead::Lower)) {
                    return Ok(false);
                }
            }
            if self.routes >= self.limits.candidates {
                self.limited = true;
                return Ok(false);
            }
            self.routes += 1;
        }
        self.seen.insert(route.steps.clone());
        let path = self.path(route, lead, direct);
        self.paths.push(path);
        Ok(true)
    }

    fn path(&self, route: &Route, lead: Option<Lead>, direct: bool) -> Path {
        let index = self.index;
        let mut worded = 0usize;
        let mut repair = false;
        let mut spelled = false;
        let mut has_join = false;
        let mut phrasing = false;
        let mut folded = false;
        for part in &route.parts {
            if part.fold.is_some() {
                folded = true;
            }
            let r = index.record(part.record);
            if !matches!(r.piece, Piece::Command | Piece::Other) {
                worded += 1;
            }
            if r.effect.retro_cap() {
                repair = true;
            }
            if r.piece == Piece::Spelled && index.text(r).chars().any(char::is_alphabetic) {
                spelled = true;
            }
            if r.piece == Piece::Command && (r.effect.attach() || r.effect.retro_join()) && !r.effect.cap() {
                has_join = true;
            }
            if index.is_phrasing(r) {
                phrasing = true;
            }
        }
        Path {
            steps: route.steps.clone(),
            parts: route.parts.clone(),
            direct,
            lead,
            repair,
            spelled,
            composed: worded > 1 || folded,
            joined: worded > 1 && has_join,
            folded,
            phrasing,
            labelled: false,
            keys: route.steps.iter().map(|s| s.bits().count_ones() as u16).sum(),
        }
    }

    // ---------- dictionary entries ----------

    /// Lists the entries for the text. Returns the ones off only by case.
    fn entries(&mut self) -> Result<Vec<u32>, Retired> {
        let letters = is_letters(&self.goal);
        let mut awaiting = Vec::new();
        let ids: Vec<u32> = self.index.lexeme(&self.goal).to_vec();
        for id in ids {
            let record = self.index.record(id);
            if record.piece == Piece::Other {
                continue;
            }
            // A plain word's own outlines write plain text in a case one
            // command away: never `{^it}`, `{&i}` or "IT" for "It".
            if letters && (record.piece != Piece::Root || !case_near(self.index.text(record), &self.goal)) {
                continue;
            }
            let route = Route::default().then(self.index, id);
            if !self.accept(&route, None, true)? {
                let near = self.played.get(&route.steps).is_some_and(|p| p.ok && p.text().to_lowercase() == self.goal_lower);
                if near {
                    awaiting.push(id);
                }
            }
        }
        Ok(awaiting)
    }

    /// The route as it is, else with a case command in front or a retro one
    /// after when it is off only by case. Whether any of them writes the text.
    fn cased(&mut self, route: &Route, known_near: bool) -> Result<bool, Retired> {
        if !known_near {
            if self.accept(route, None, false)? {
                return Ok(true);
            }
            let near = self.played.get(&route.steps).is_some_and(|p| p.ok && p.text().to_lowercase() == self.goal_lower);
            if !near {
                return Ok(false);
            }
        }
        let mut found = false;
        let leads_len = self.cached_leads.len();
        for idx in 0..leads_len {
            let (lead, id) = self.cached_leads[idx];
            let mut led = Route::default().then(self.index, id);
            led.steps.extend_from_slice(&route.steps);
            led.parts.extend_from_slice(&route.parts);
            found |= self.accept(&led, Some(lead), false)?;
        }
        if let Some(id) = self.cached_retro_cap {
            found |= self.accept(&route.then(self.index, id), None, false)?;
        }
        Ok(found)
    }

    // ---------- built routes ----------

    /// Records for `text` that stand alone as a word: plain letters/digits,
    /// lowercase entries first so proper nouns never crowd out plain roots.
    fn roots(&self, text: &str) -> Vec<u32> {
        let index = self.index;
        let limit = self.limits.alternatives;
        let mut lower = Vec::with_capacity(limit);
        let mut other = Vec::new();
        for &id in index.lexeme(text) {
            let r = index.record(id);
            if r.piece != Piece::Root || index.is_symbols(r) {
                continue;
            }
            let t = index.text(r);
            if !t.chars().all(char::is_alphanumeric) {
                continue;
            }
            if t.chars().all(|c| !c.is_uppercase()) {
                lower.push(id);
                if lower.len() >= limit {
                    return lower;
                }
            } else if other.len() < limit {
                other.push(id);
            }
        }
        lower.extend(other.into_iter().take(limit - lower.len()));
        lower
    }

    /// Standalone alphabetic roots matching `part` in the target's case for
    /// `joins()`: rejects proper nouns inside lowercase targets and lone-letter roots.
    fn join_words(&self, part: &str, first: bool, goal_all_caps: bool) -> Vec<u32> {
        let index = self.index;
        let first_cap = first && capital_first(part) && !all_caps(part);
        let lower_part = if first_cap {
            Some(lower_first(part))
        } else if goal_all_caps {
            Some(part.to_lowercase())
        } else {
            None
        };
        let mut out = Vec::with_capacity(2);
        for &id in index.lexeme(part) {
            let r = index.record(id);
            if r.piece != Piece::Root || index.is_symbols(r) {
                continue;
            }
            let t = index.text(r);
            if t.is_empty() || !t.chars().all(char::is_alphabetic) || is_lone_letter(t) {
                continue;
            }
            let case_ok = t == part || lower_part.as_deref() == Some(t);
            if !case_ok {
                continue;
            }
            out.push(id);
            if out.len() >= 2 {
                break;
            }
        }
        out
    }

    fn pieces(&self, text: &str, piece: Piece) -> Vec<u32> {
        let index = self.index;
        index.lexeme(text).iter().copied().filter(|&id| index.record(id).piece == piece).take(self.limits.alternatives).collect()
    }

    /// The root's last stroke with the ending's one key folded in:
    /// `KAT` + `-Z` is `KATZ`.
    fn fold(&self, root: &Route, ending: u32) -> Option<Route> {
        let suffix = &self.index.record(ending).outline;
        let last = *root.steps.last()?;
        let [key] = **suffix else { return None };
        if !SUFFIX_FOLD_STROKES.contains(&key) || (last.bits() & key.bits() != 0) {
            return None;
        }
        let mut route = root.clone();
        *route.steps.last_mut()? = last.union(key);
        route.parts.last_mut()?.fold = Some(ending);
        Some(route)
    }

    /// Stem + ending at the longest root the dictionary has, in FalcoType's
    /// 3-tier order:
    /// 0. The word's own letters, joined as the orthography rules spell it.
    /// 1. A respelled root (`mak + ing` -> `make + {^ing}`, `hop + ed` -> `hope + {^ed}`).
    /// 2. Own letters where the rules spell otherwise and only the word list wins.
    fn stem_and_ending(&mut self, word: &str, bounds: &[usize]) -> Result<(), Retired> {
        let n = bounds.len() - 1;
        let mut seen_roots: FastSet<u32> = FastSet::with_hasher(FastBuildHasher);
        let mut pairs: Vec<(u32, u32, u8)> = Vec::new();
        for split in (1..n).rev() {
            let ending = &word[bounds[split]..];
            let suffixes = self.pieces(ending, Piece::Suffix);
            if suffixes.is_empty() {
                continue;
            }
            let stem = &word[..bounds[split]];
            seen_roots.clear();
            pairs.clear();
            for variant in stem_variants(stem) {
                let is_respelled = variant != stem;
                for root in self.roots(&variant) {
                    if !seen_roots.insert(root) {
                        continue;
                    }
                    let root_text = self.index.text(self.index.record(root)).to_lowercase();
                    for &suffix in &suffixes {
                        let suf_text = self.index.text(self.index.record(suffix)).to_lowercase();
                        let spellings = self.index.orthography.rule_spellings(&root_text, &suf_text);
                        let ruled = spellings.is_empty() || spellings.iter().any(|s| s.eq_ignore_ascii_case(word));
                        let tier = if !ruled {
                            2
                        } else if is_respelled {
                            1
                        } else {
                            0
                        };
                        pairs.push((root, suffix, tier));
                    }
                }
            }
            let mut found = false;
            for tier in 0u8..=2 {
                for &(root, suffix, t) in &pairs {
                    if t != tier {
                        continue;
                    }
                    let base = Route::default().then(self.index, root);
                    found |= self.cased(&base.then(self.index, suffix), false)?;
                    if let Some(folded) = self.fold(&base, suffix) {
                        found |= self.cased(&folded, false)?;
                    }
                }
                if found {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    /// A prefix entry then a whole word: `{re^}` + assess.
    fn prefix_and_word(&mut self, word: &str, bounds: &[usize]) -> Result<(), Retired> {
        let n = bounds.len() - 1;
        for split in 1..n {
            let start = &word[..bounds[split]];
            let prefixes = self.pieces(start, Piece::Prefix);
            if prefixes.is_empty() {
                continue;
            }
            let rest = &word[bounds[split]..];
            let roots = self.roots(rest);
            for &prefix in &prefixes {
                let base = Route::default().then(self.index, prefix);
                for &root in &roots {
                    self.cased(&base.then(self.index, root), false)?;
                }
            }
        }
        Ok(())
    }

    /// Prefixes, one whole word, then any endings (including folded endings):
    /// `un + help + ful + ness`, `draughts + man + ship`.
    /// When `allow_join` is true (fallback after `joins()`), also allows a
    /// joined whole word followed by endings (`bed + SP + stave + {^s}`).
    fn chain(&mut self, word: &str, bounds: &[usize], allow_join: bool) -> Result<(), Retired> {
        #[derive(Clone)]
        struct State {
            route: Route,
            rooted: bool,
            foldable: bool,
            joinable: bool,
            open: bool,
            pieces: usize,
            respelled: usize,
            same: usize,
            off: usize,
            cased: bool,
            text: String,
        }
        const KEEP: usize = 3;
        let n = bounds.len() - 1;
        let word_chars: Vec<char> = word.chars().collect();
        let budget = (self.evaluations + 512).min(self.limits.evaluations);
        let mut states: Vec<Vec<State>> = vec![Vec::new(); n + 1];
        states[0].push(State {
            route: Route::default(),
            rooted: false,
            foldable: false,
            joinable: false,
            open: false,
            pieces: 0,
            respelled: 0,
            same: 0,
            off: 0,
            cased: false,
            text: String::new(),
        });
        let mut finished: Vec<State> = Vec::new();
        let add = |states: &mut Vec<Vec<State>>, at: usize, state: State| {
            let rows = &mut states[at];
            let rank = |r: &State| (r.same < at, r.cased, r.off, r.route.steps.len());
            if rows.iter().any(|r| r.route.steps == state.route.steps) {
                return;
            }
            if let Some(existing) = rows.iter_mut().find(|r| r.rooted == state.rooted && r.open == state.open && r.text == state.text) {
                if rank(&state) < rank(existing) {
                    *existing = state;
                } else {
                    return;
                }
            } else {
                rows.push(state);
            }
            rows.sort_by_key(rank);
            let (exact, off): (Vec<State>, Vec<State>) = rows.drain(..).partition(|r| r.off == 0);
            rows.extend(exact.into_iter().take(KEEP));
            rows.extend(off.into_iter().take(2));
        };
        let attach_cmds = self.cached_attach.clone();
        let retro_cmds = self.cached_retro_join.clone();
        'scan: for at in 0..n {
            let current = std::mem::take(&mut states[at]);
            for state in current {
                for len in 1..=(n - at).min(12) {
                    if self.evaluations >= budget {
                        break 'scan;
                    }
                    let part = &word[bounds[at]..bounds[at + len]];
                    // (route, is_root, foldable, joinable, open, extra_pieces, respelled)
                    let mut next: Vec<(Route, bool, bool, bool, bool, usize, usize)> = Vec::new();
                    if state.rooted {
                        for id in self.pieces(part, Piece::Suffix).into_iter().take(4) {
                            next.push((state.route.then(self.index, id), false, true, false, false, 1, 0));
                            if state.foldable
                                && let Some(folded) = self.fold(&state.route, id)
                            {
                                next.push((folded, false, true, false, false, 1, 0));
                            }
                        }
                        if allow_join && state.joinable {
                            let mut added_joins = 0usize;
                            for id in self.roots(part).into_iter().take(2) {
                                let r = self.index.record(id);
                                if !self.index.text(r).chars().all(char::is_alphabetic) {
                                    continue;
                                }
                                for &join in &attach_cmds {
                                    if added_joins >= 4 {
                                        break;
                                    }
                                    next.push((state.route.then(self.index, join).then(self.index, id), true, true, false, true, 2, 0));
                                    added_joins += 1;
                                }
                                for &join in &retro_cmds {
                                    if added_joins >= 4 {
                                        break;
                                    }
                                    next.push((state.route.then(self.index, id).then(self.index, join), true, false, false, true, 2, 0));
                                    added_joins += 1;
                                }
                            }
                        }
                    } else {
                        // Prefixes match exact letters (they never respell).
                        for id in self.pieces(part, Piece::Prefix).into_iter().take(2) {
                            next.push((state.route.then(self.index, id), false, false, false, false, 1, 0));
                        }
                        // Roots check stem variants, capped per variant.
                        for variant in stem_variants(part) {
                            let respelled = usize::from(variant != part);
                            for id in self.roots(&variant).into_iter().take(2) {
                                let r = self.index.record(id);
                                let joinable = respelled == 0 && self.index.text(r).chars().all(char::is_alphabetic);
                                next.push((state.route.then(self.index, id), true, true, joinable, false, 1, respelled));
                            }
                        }
                    }
                    for (route, root, foldable, joinable, open, extra_pieces, respelled) in next {
                        if route.steps.len() > self.limits.steps {
                            continue;
                        }
                        let Some(played) = self.play(&route.steps)? else { continue };
                        if !played.ok {
                            continue;
                        }
                        let lower = played.text().to_lowercase();
                        // A joined word stands in the target's letters as itself:
                        // no ending after it may respell it (bed + SP + stave + {^s} ok,
                        // cyan + SP + ochre + {^oic} -> "cyanochroic" rejected).
                        if state.open && !lower.starts_with(&state.text) {
                            continue;
                        }
                        let out_len = lower.chars().count();
                        let same = lower.chars().zip(&word_chars).take_while(|&(a, &b)| a == b).count();
                        if out_len - same > 2 {
                            continue;
                        }
                        let rooted = state.rooted || root;
                        let cased = played.text() != lower;
                        let next_state = State {
                            route,
                            rooted,
                            foldable,
                            joinable,
                            open,
                            pieces: state.pieces + extra_pieces,
                            respelled: state.respelled + respelled,
                            same,
                            off: out_len - same,
                            cased,
                            text: lower,
                        };
                        if same == n && out_len == n && rooted && !open {
                            finished.push(next_state);
                            continue;
                        }
                        for to in [same, out_len] {
                            if to > at && to < n {
                                add(&mut states, to, next_state.clone());
                            }
                        }
                        // An ending may take the last letter back: out + rage + {^ed}.
                        if rooted && !open && next_state.off == 0 && same > at + 1 {
                            let mut back_state = next_state;
                            back_state.joinable = false;
                            add(&mut states, same - 1, back_state);
                        }
                    }
                }
            }
        }
        // Only the fewest pieces, then the fewest respelled roots: un + helpful
        // + ness, never un + helpful + n + ess.
        finished.sort_by_key(|s| (s.pieces, s.respelled));
        let mut i = 0;
        while i < finished.len() {
            let group = (finished[i].pieces, finished[i].respelled);
            let mut found = false;
            while i < finished.len() && (finished[i].pieces, finished[i].respelled) == group {
                let route = finished[i].route.clone();
                found |= self.cased(&route, false)?;
                i += 1;
            }
            if found {
                break;
            }
        }
        Ok(())
    }

    /// Two whole words joined with no space: a forward join command between
    /// them (`{^}`, `{^^}`), and any retroactive one after (`{*!}`). Both
    /// routes are verified here so `recipe.rs` can fold them into one card.
    fn joins(&mut self, goal: &str, bounds: &[usize]) -> Result<(), Retired> {
        if self.cached_attach.is_empty() && self.cached_retro_join.is_empty() {
            return Ok(());
        }
        let n = bounds.len() - 1;
        let goal_all_caps = all_caps(goal);
        let attach = self.cached_attach.clone();
        let retro = self.cached_retro_join.clone();
        let budget = (self.evaluations + 256).min(self.limits.evaluations);
        for split in 1..n {
            if self.evaluations >= budget {
                self.limited = true;
                break;
            }
            let left = &goal[..bounds[split]];
            let right = &goal[bounds[split]..];
            let lefts = self.join_words(left, true, goal_all_caps);
            if lefts.is_empty() {
                continue;
            }
            let rights = self.join_words(right, false, goal_all_caps);
            if rights.is_empty() {
                continue;
            }
            for &a in &lefts {
                for &b in &rights {
                    let first = Route::default().then(self.index, a);
                    for &join in &attach {
                        self.cased(&first.then(self.index, join).then(self.index, b), false)?;
                    }
                    for &join in &retro {
                        self.cased(&first.then(self.index, b).then(self.index, join), false)?;
                    }
                }
            }
        }
        Ok(())
    }

    // ---------- fingerspelling ----------

    /// Glued letters and digits, fewest strokes then keys, each step typed:
    /// the fallback that always gives a word an outline. Endings joined on
    /// the left (`{^'s}`, `{^s}`) may continue a spelled word.
    fn spell(&mut self) -> Result<(), Retired> {
        let goal = self.goal.clone();
        if self.spell_text(&goal, None)? {
            return Ok(());
        }
        // No capital letter strokes: spell it in lower case, then a capital.
        if capital_first(&goal) {
            let lower = lower_first(&goal);
            self.spell_text(&lower, Some(()))?;
        }
        Ok(())
    }

    fn spell_text(&mut self, text: &str, cased: Option<()>) -> Result<bool, Retired> {
        let bounds = char_bounds(text);
        let n = bounds.len() - 1;
        let index = self.index;
        // A piece: glued letters or digits (open: anything may follow), or an
        // ending joined on the left ({^s}, {^'s}), after which a glued letter
        // would start a new word, so only another joined piece may follow.
        let mut pieces: Vec<Vec<(u32, usize, bool)>> = vec![Vec::new(); n];
        for (at, list) in pieces.iter_mut().enumerate() {
            for len in 1..=(n - at).min(4) {
                let s = &text[bounds[at]..bounds[at + len]];
                for &id in index.lexeme(s) {
                    let r = index.record(id);
                    if index.text(r) != s {
                        continue;
                    }
                    match r.piece {
                        Piece::Spelled | Piece::Infix => list.push((id, len, true)),
                        Piece::Suffix => list.push((id, len, false)),
                        _ => {}
                    }
                }
            }
        }
        // The cheapest finish (strokes, keys) from each letter: [after an open
        // piece, after a joined one].
        let mut best: Vec<[Option<(usize, usize)>; 2]> = vec![[None, None]; n + 1];
        best[n] = [Some((0, 0)), Some((0, 0))];
        for at in (0..n).rev() {
            for &(id, len, open) in &pieces[at] {
                let Some((steps, keys)) = best[at + len][usize::from(!open)] else { continue };
                let r = index.record(id);
                let cost = (steps + r.outline.len(), keys + r.keys as usize);
                for after in [0, 1] {
                    // After a joined piece, a glued one would start a new word.
                    if after == 1 && r.piece == Piece::Spelled {
                        continue;
                    }
                    if best[at][after].is_none_or(|b| cost < b) {
                        best[at][after] = Some(cost);
                    }
                }
            }
        }
        if best[0][0].is_none() {
            return Ok(false);
        }
        // Typed a piece at a time, cheapest first, backing up when the text
        // stops matching: the translator decides each step.
        let budget = (self.evaluations + 1024).min(self.limits.evaluations);
        let alternatives = self.limits.alternatives;
        let mut stack: Vec<(Route, usize, bool, Vec<(u32, usize, bool)>)> = Vec::new();
        let options = |at: usize, after_open: bool| {
            let mut list: Vec<(u32, usize, bool)> = pieces[at]
                .iter()
                .copied()
                .filter(|&(id, len, open)| (after_open || index.record(id).piece != Piece::Spelled) && best[at + len][usize::from(!open)].is_some())
                .collect();
            let cost = |&(id, len, open): &(u32, usize, bool)| {
                let r = index.record(id);
                best[at + len][usize::from(!open)].map(|(s, k)| (s + r.outline.len(), k + r.keys as usize, std::cmp::Reverse(len)))
            };
            list.sort_by_key(cost);
            list.truncate(alternatives);
            list.reverse(); // popped from the end, cheapest first
            list
        };
        stack.push((Route::default(), 0, true, options(0, true)));
        while let Some((route, written, _, list)) = stack.last_mut() {
            if self.evaluations >= budget {
                self.limited = true;
                return Ok(false);
            }
            let Some((id, _, open)) = list.pop() else {
                stack.pop();
                continue;
            };
            let (route, written) = (route.clone(), *written);
            let next = route.then(index, id);
            let Some(played) = self.play(&next.steps)? else { return Ok(false) };
            let out_str = played.text();
            let out_chars = out_str.chars().count();
            if !played.ok || out_chars <= written || !text.starts_with(out_str) {
                continue;
            }
            if out_chars == n {
                let found = match cased {
                    None => self.accept(&next, None, false)?,
                    Some(()) => self.cased(&next, true)?,
                };
                if found {
                    return Ok(true);
                }
                continue;
            }
            let more = options(out_chars, open);
            stack.push((next, out_chars, open, more));
        }
        Ok(false)
    }

    // ---------- finishing ----------

    /// A target of marks only: built word routes can't write it.
    fn symbols_only(&self) -> bool {
        !self.goal.chars().any(char::is_alphanumeric)
    }

    /// A phrasing stroke is offered only where no dictionary outline for the
    /// same text is as short: TO beats STWRU for "to".
    fn drop_beaten_phrasing(&mut self) {
        let size = |p: &Path| (p.steps.len(), p.keys);
        let best: Option<(usize, u16)> = self.paths.iter().filter(|p| p.direct && !p.phrasing && !p.labelled).map(size).min();
        if let Some(best) = best {
            self.paths.retain(|p| !(p.direct && p.phrasing) || size(p) < best);
        }
    }
}

/// The case commands a word may take, one per effect: the lesson's when it
/// taught one, else the fewest keys. Emily's symbol strokes are left out.
fn compute_leads(index: &Index, goal: &str) -> Vec<(Lead, u32)> {
    let wanted: &[Lead] = if all_caps(goal) {
        &[Lead::Upper]
    } else if capital_first(goal) {
        &[Lead::CapAttach, Lead::Cap]
    } else if goal.chars().next().is_some_and(char::is_lowercase) {
        &[Lead::Lower]
    } else {
        &[]
    };
    wanted
        .iter()
        .filter_map(|&lead| {
            let fits = |id: &&u32| {
                let r = index.record(**id);
                let e = r.effect;
                !e.newline()
                    && !e.retro_cap()
                    && !e.retro_join()
                    && !index.is_symbols(r)
                    && match lead {
                        Lead::CapAttach => e.cap() && e.attach(),
                        Lead::Cap => e.cap() && !e.attach(),
                        Lead::Upper => e.upper(),
                        Lead::Lower => e.lower() && !e.cap() && !e.upper(),
                    }
            };
            let mut found = index.commands.iter().filter(fits);
            let first = found.clone().next().copied();
            let taught_id = found.find(|id| taught(index, &index.record(**id).outline)).copied();
            taught_id.or(first).map(|id| (lead, id))
        })
        .collect()
}

/// The retro capital, after the word (`{*-|}`).
fn compute_retro_cap(index: &Index, goal: &str) -> Option<u32> {
    (capital_first(goal) && !all_caps(goal))
        .then(|| {
            index
                .commands
                .iter()
                .copied()
                .find(|&id| index.record(id).effect.retro_cap() && index.record(id).outline.len() == 1 && !index.is_symbols(index.record(id)))
        })
        .flatten()
}

/// Forward (`{^}`, `{^^}`) and retro (`{*!}`) join commands.
fn compute_joins(index: &Index) -> (Vec<u32>, Vec<u32>) {
    let usable = |id: &&u32| !index.is_symbols(index.record(**id)) && index.record(**id).outline.len() == 1;
    let attach: Vec<u32> = index
        .commands
        .iter()
        .filter(usable)
        .filter(|&&id| {
            let e = index.record(id).effect;
            e.attach() && !e.cap() && !e.upper() && !e.newline()
        })
        .take(2)
        .copied()
        .collect();
    let retro: Vec<u32> = index.commands.iter().filter(usable).filter(|&&id| index.record(id).effect.retro_join()).take(2).copied().collect();
    (attach, retro)
}

/// A standalone single-letter word other than "a", "A", or "I" (Plover's
/// `PW*/SP-S` `"b"`): blocked from combining into multi-piece routes.
#[inline]
fn is_lone_letter(t: &str) -> bool {
    let mut chars = t.chars();
    let Some(c) = chars.next() else { return false };
    chars.next().is_none() && c.is_alphabetic() && !matches!(c, 'a' | 'A' | 'I')
}

/// Whether an entry's text can be the word's own outline: the same, or one
/// case command away ("it" for "It", never "IT").
fn case_near(text: &str, goal: &str) -> bool {
    if text == goal {
        return true;
    }
    let mut chars = text.chars();
    let upper_first: String = chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default();
    let first_word_upper = match text.split_once(' ') {
        Some((first, rest)) => format!("{} {rest}", first.to_uppercase()),
        None => text.to_uppercase(),
    };
    upper_first == goal || lower_first(text) == goal || first_word_upper == goal
}

/// The roots a piece of a word may be before an ending respells it: make
/// (mak + ing), city (citi + es, citie + s), box (boxe + s), stop (stopp + ing).
fn stem_variants(part: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(7);
    let mut push = |v: String| {
        if !v.is_empty() && !out.contains(&v) {
            out.push(v);
        }
    };
    push(part.to_owned());
    let mut with_e = String::with_capacity(part.len() + 1);
    with_e.push_str(part);
    with_e.push('e');
    push(with_e);
    if let Some(s) = part.strip_suffix('i') {
        push(format!("{s}y"));
    }
    if let Some(s) = part.strip_suffix("ie") {
        push(format!("{s}y"));
    }
    if let Some(s) = part.strip_suffix('e') {
        push(s.to_owned());
    }
    let mut rev = part.char_indices().rev();
    if let (Some((last_i, c1)), Some((_, c2))) = (rev.next(), rev.next())
        && c1 == c2
    {
        push(part[..last_i].to_owned());
    }
    if let Some(s) = part.strip_suffix('y') {
        push(format!("{s}ie"));
    }
    out
}

/// Strokes Lapwing's lessons teach, which win ties between strokes that do
/// the same (FalcoType's `lesson-outlines.js`). Plover has none.
pub fn taught(index: &Index, outline: &[Stroke]) -> bool {
    if !index.lapwing || outline.len() != 1 {
        return false;
    }
    static TAUGHT: OnceLock<[Stroke; 9]> = OnceLock::new();
    let strokes = TAUGHT.get_or_init(|| {
        ["KW-PL", "KHR-PB", "#TPH-FPLT", "#TPH*FPLT", "KPA", "KPA*", "HRO*ER", "R*R", "-Z"]
            .map(|t| Stroke::parse(t).unwrap())
    });
    strokes.contains(&outline[0])
}
