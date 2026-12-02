//! Route search (`search-engine.md` §8.1): every way the loaded stack writes
//! a word or phrase on its own, in FalcoType's order (`helper.md`, Path
//! search). Dictionary entries first, then routes built from pieces for a
//! word no entry writes whole, and fingerspelling when nothing else works.
//!
//! No route is invented: each one is typed through the real translator
//! ([`crate::translation::Translator`]) over the index, orthography and
//! retro commands included, and kept only if it writes the text.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use super::index::{Index, Piece};
use super::punctuation::{all_caps, canonical, capital_first, graphemes, is_letters, lower_first};
use crate::dictionary::DictionaryStack;
use crate::formatting::Output;
use crate::stroke::Stroke;
use crate::translation::{Translator, SUFFIX_KEYS};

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

/// One search over one text.
pub struct Resolver<'a> {
    index: &'a Arc<Index>,
    limits: Limits,
    cancel: &'a dyn Fn() -> bool,
    goal: String,
    played: HashMap<Vec<Stroke>, Rc<Played>>,
    evaluations: usize,
    limited: bool,
    paths: Vec<Path>,
    seen: HashSet<Vec<Stroke>>,
    routes: usize,
    /// Commands and shortcuts are looked up by their label too.
    labels: bool,
    /// Only the dictionary's entries for the text, with a case command:
    /// no built routes, no fingerspelling (a phrase brief inside a phrase).
    direct_only: bool,
}

impl<'a> Resolver<'a> {
    pub fn new(index: &'a Arc<Index>, limits: Limits, cancel: &'a dyn Fn() -> bool, text: &str) -> Resolver<'a> {
        Resolver {
            index,
            limits,
            cancel,
            goal: canonical(text),
            played: HashMap::new(),
            evaluations: 0,
            limited: false,
            paths: Vec::new(),
            seen: HashSet::new(),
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
        if goal.chars().all(|c| c.is_ascii_digit()) && self.paths.is_empty() {
            self.spell()?;
        }
        let worded = |r: &Resolver| r.paths.iter().any(|p| !p.spelled);
        if !worded(&self) && !goal.contains(' ') && !self.symbols_only() {
            let base = if capital_first(&goal) && !all_caps(&goal) { lower_first(&goal) } else { goal.clone() };
            let word: Vec<char> = base.to_lowercase().chars().collect();
            self.stem_and_ending(&word)?;
            if !worded(&self) {
                self.prefix_and_word(&word)?;
            }
            if !worded(&self) {
                self.chain(&word)?;
            }
            if !worded(&self) {
                self.joins(&word)?;
            }
        }
        if self.paths.is_empty() && !goal.contains(' ') {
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
        let mut stack = DictionaryStack::new();
        stack.push(self.index.dictionary());
        let mut translator = Translator::new(stack, self.index.orthography.clone(), self.index.notation);
        translator.set_min_undo_length(steps.len() + 1);
        let mut typed = String::new();
        let mut ok = true;
        let mut texts = Vec::with_capacity(steps.len());
        for &stroke in steps {
            for output in translator.translate(stroke) {
                match output {
                    Output::Backspaces(n) => {
                        for _ in 0..n {
                            typed.pop();
                        }
                    }
                    Output::Text(text) => typed.push_str(&text),
                    Output::Combo(_) | Output::Command(_) => ok = false,
                }
            }
            texts.push(canonical(&typed));
        }
        let translations = &translator.state().translations;
        let attach_next = translations.last().and_then(|t| t.formatting.last()).is_some_and(|a| a.data().next_attach);
        let flat: Vec<Stroke> = translations.iter().flat_map(|t| t.strokes.iter().copied()).collect();
        let bounds = (flat == steps).then(|| translations.iter().map(|t| t.strokes.len()).collect());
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
            let retro = route.parts.iter().any(|p| self.index.record(p.record).effect.retro_join() || self.index.record(p.record).effect.retro_cap());
            let lens: Vec<usize> = route.parts.iter().map(|p| p.len).collect();
            if !retro && played.bounds.as_ref().is_some_and(|b| *b != lens) {
                return Ok(false);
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
        let records: Vec<_> = route.parts.iter().map(|p| index.record(p.record)).collect();
        let worded = records.iter().filter(|r| !matches!(r.piece, Piece::Command | Piece::Other)).count();
        let folded = route.parts.iter().any(|p| p.fold.is_some());
        Path {
            steps: route.steps.clone(),
            parts: route.parts.clone(),
            direct,
            lead,
            repair: records.iter().any(|r| r.effect.retro_cap()),
            spelled: records.iter().any(|r| r.piece == Piece::Spelled && index.text(r).chars().any(char::is_alphabetic)),
            composed: worded > 1 || folded,
            joined: worded > 1 && records.iter().any(|r| r.piece == Piece::Command && (r.effect.attach() || r.effect.retro_join()) && !r.effect.cap()),
            folded,
            phrasing: records.iter().any(|r| index.is_phrasing(r)),
            labelled: false,
            keys: route.steps.iter().map(|s| s.bits().count_ones() as u16).sum(),
        }
    }

    // ---------- dictionary entries ----------

    /// Lists the entries for the text. Returns the ones off only by case.
    fn entries(&mut self) -> Result<Vec<u32>, Retired> {
        let goal = self.goal.clone();
        let letters = is_letters(&goal);
        let mut awaiting = Vec::new();
        for &id in self.index.lexeme(&goal) {
            let record = self.index.record(id);
            if record.piece == Piece::Other {
                continue;
            }
            // A plain word's own outlines write plain text in a case one
            // command away: never `{^it}`, `{&i}` or "IT" for "It".
            if letters && (record.piece != Piece::Root || !case_near(self.index.text(record), &goal)) {
                continue;
            }
            let route = Route::default().then(self.index, id);
            if !self.accept(&route, None, true)? {
                let near = self.played.get(&route.steps).is_some_and(|p| p.ok && p.text().to_lowercase() == goal.to_lowercase());
                if near {
                    awaiting.push(id);
                }
            }
        }
        Ok(awaiting)
    }

    /// The case commands a word may take, one per effect: the lesson's when it
    /// taught one, else the fewest keys. Emily's symbol strokes are left out.
    fn leads(&self) -> Vec<(Lead, u32)> {
        let goal = &self.goal;
        let wanted: &[Lead] = if all_caps(goal) {
            &[Lead::Upper]
        } else if capital_first(goal) {
            &[Lead::CapAttach, Lead::Cap]
        } else if goal.chars().next().is_some_and(char::is_lowercase) {
            &[Lead::Lower]
        } else {
            &[]
        };
        let index = self.index;
        wanted
            .iter()
            .filter_map(|&lead| {
                let fits = |id: &&u32| {
                    let r = index.record(**id);
                    let e = r.effect;
                    !e.newline() && !e.retro_cap() && !e.retro_join() && !index.is_symbols(r) && match lead {
                        Lead::CapAttach => e.cap() && e.attach(),
                        Lead::Cap => e.cap() && !e.attach(),
                        Lead::Upper => e.upper(),
                        Lead::Lower => e.lower() && !e.cap() && !e.upper(),
                    }
                };
                let mut found = index.commands.iter().filter(fits);
                let first = found.clone().next().copied();
                let taught = found.find(|id| taught(index, &index.record(**id).outline)).copied();
                taught.or(first).map(|id| (lead, id))
            })
            .collect()
    }

    /// The retro capital, after the word (`{*-|}`).
    fn retro_cap(&self) -> Option<u32> {
        let index = self.index;
        (capital_first(&self.goal) && !all_caps(&self.goal))
            .then(|| index.commands.iter().copied().find(|&id| index.record(id).effect.retro_cap() && index.record(id).outline.len() == 1 && !index.is_symbols(index.record(id))))
            .flatten()
    }

    /// The route as it is, else with a case command in front or a retro one
    /// after when it is off only by case. Whether any of them writes the text.
    fn cased(&mut self, route: &Route, known_near: bool) -> Result<bool, Retired> {
        if !known_near {
            if self.accept(route, None, false)? {
                return Ok(true);
            }
            let near = self.played.get(&route.steps).is_some_and(|p| p.ok && p.text().to_lowercase() == self.goal.to_lowercase());
            if !near {
                return Ok(false);
            }
        }
        let mut found = false;
        for (lead, id) in self.leads() {
            let mut led = Route::default().then(self.index, id);
            led.steps.extend_from_slice(&route.steps);
            led.parts.extend_from_slice(&route.parts);
            found |= self.accept(&led, Some(lead), false)?;
        }
        if let Some(id) = self.retro_cap() {
            found |= self.accept(&route.then(self.index, id), None, false)?;
        }
        Ok(found)
    }

    // ---------- built routes ----------

    /// Records for `text` that stand alone as a word: plain letters, any case.
    fn roots(&self, text: &str) -> Vec<u32> {
        let index = self.index;
        index
            .lexeme(text)
            .iter()
            .copied()
            .filter(|&id| {
                let r = index.record(id);
                r.piece == Piece::Root && index.text(r).chars().all(char::is_alphanumeric) && !index.is_symbols(r)
            })
            .take(self.limits.alternatives)
            .collect()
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
        let single = SUFFIX_KEYS.iter().find(|k| key == Stroke::from_keys([**k]))?;
        if last.contains(single) {
            return None;
        }
        let mut route = root.clone();
        *route.steps.last_mut()? = last.union(key);
        route.parts.last_mut()?.fold = Some(ending);
        Some(route)
    }

    /// Stem + ending at the longest root the dictionary has: the word's own
    /// letters first (teas + el), then a respelled root (make + ing, city +
    /// s). The first split that writes the word is the only one.
    fn stem_and_ending(&mut self, word: &[char]) -> Result<(), Retired> {
        for split in (1..word.len()).rev() {
            let ending: String = word[split..].iter().collect();
            let suffixes = self.pieces(&ending, Piece::Suffix);
            if suffixes.is_empty() {
                continue;
            }
            let stem: String = word[..split].iter().collect();
            let mut found = false;
            for own in [true, false] {
                let variants: Vec<String> = stem_variants(&stem).into_iter().filter(|v| (*v == stem) == own).collect();
                for variant in variants {
                    for root in self.roots(&variant) {
                        let base = Route::default().then(self.index, root);
                        for &suffix in &suffixes {
                            found |= self.cased(&base.then(self.index, suffix), false)?;
                            if let Some(folded) = self.fold(&base, suffix) {
                                found |= self.cased(&folded, false)?;
                            }
                        }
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
    fn prefix_and_word(&mut self, word: &[char]) -> Result<(), Retired> {
        for split in 1..word.len() {
            let start: String = word[..split].iter().collect();
            let prefixes = self.pieces(&start, Piece::Prefix);
            if prefixes.is_empty() {
                continue;
            }
            let rest: String = word[split..].iter().collect();
            let roots = self.roots(&rest);
            for &prefix in &prefixes {
                let base = Route::default().then(self.index, prefix);
                for &root in &roots {
                    self.cased(&base.then(self.index, root), false)?;
                }
            }
        }
        Ok(())
    }

    /// Prefixes, one whole word, then any endings: un + help + ful + ness.
    /// Scanned left to right, keeping the fewest-stroke few partial routes at
    /// each letter; the translator writes every step, so a spelling change
    /// (happy + ness) is checked.
    fn chain(&mut self, word: &[char]) -> Result<(), Retired> {
        #[derive(Clone)]
        struct State {
            route: Route,
            rooted: bool,
            pieces: usize,
            respelled: usize,
            same: usize,
            off: usize,
            cased: bool,
            text: String,
        }
        const KEEP: usize = 3;
        let n = word.len();
        let budget = (self.evaluations + 512).min(self.limits.evaluations);
        let mut states: Vec<Vec<State>> = vec![Vec::new(); n + 1];
        states[0].push(State { route: Route::default(), rooted: false, pieces: 0, respelled: 0, same: 0, off: 0, cased: false, text: String::new() });
        let mut finished: Vec<State> = Vec::new();
        let add = |states: &mut Vec<Vec<State>>, at: usize, state: State| {
            let rows = &mut states[at];
            let rank = |r: &State| (r.same < at, r.route.steps.len(), r.off, r.cased);
            if rows.iter().any(|r| r.route.steps == state.route.steps) {
                return;
            }
            if let Some(existing) = rows.iter_mut().find(|r| r.rooted == state.rooted && r.text == state.text) {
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
        'scan: for at in 0..n {
            let current = states[at].clone();
            for state in current {
                for len in 1..=(n - at).min(12) {
                    if self.evaluations >= budget {
                        break 'scan;
                    }
                    let part: String = word[at..at + len].iter().collect();
                    let mut next: Vec<(u32, bool, usize)> = Vec::new(); // record, is root, respelled
                    if state.rooted {
                        next.extend(self.pieces(&part, Piece::Suffix).into_iter().take(4).map(|id| (id, false, 0)));
                    } else {
                        for variant in stem_variants(&part) {
                            let respelled = usize::from(variant != part);
                            next.extend(self.pieces(&variant, Piece::Prefix).into_iter().take(2).map(|id| (id, false, respelled)));
                            next.extend(self.roots(&variant).into_iter().take(2).map(|id| (id, true, respelled)));
                        }
                    }
                    for (id, root, respelled) in next {
                        let route = state.route.then(self.index, id);
                        if route.steps.len() > self.limits.steps {
                            continue;
                        }
                        let Some(played) = self.play(&route.steps)? else { continue };
                        if !played.ok {
                            continue;
                        }
                        let lower = played.text().to_lowercase();
                        let out: Vec<char> = lower.chars().collect();
                        let same = out.iter().zip(word).take_while(|(a, b)| a == b).count();
                        if out.len() - same > 2 {
                            continue;
                        }
                        let rooted = state.rooted || root;
                        let cased = played.text() != lower;
                        let next = State { route, rooted, pieces: state.pieces + 1, respelled: state.respelled + respelled, same, off: out.len() - same, cased, text: lower };
                        if same == n && out.len() == n && rooted {
                            finished.push(next);
                            continue;
                        }
                        for to in [same, out.len()] {
                            if to > at && to < n {
                                add(&mut states, to, next.clone());
                            }
                        }
                        // An ending may take the last letter back: out + rage + {^ed}.
                        if rooted && next.off == 0 && same > at + 1 {
                            add(&mut states, same - 1, next.clone());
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
    fn joins(&mut self, word: &[char]) -> Result<(), Retired> {
        let index = self.index;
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
        if attach.is_empty() && retro.is_empty() {
            return Ok(());
        }
        let budget = (self.evaluations + 256).min(self.limits.evaluations);
        for split in 1..word.len() {
            if self.evaluations >= budget {
                self.limited = true;
                break;
            }
            let left: String = word[..split].iter().collect();
            let right: String = word[split..].iter().collect();
            let (lefts, rights) = (self.roots(&left), self.roots(&right));
            for &a in lefts.iter().take(2) {
                for &b in rights.iter().take(2) {
                    let first = Route::default().then(index, a);
                    for &join in &attach {
                        self.cased(&first.then(index, join).then(index, b), false)?;
                    }
                    for &join in &retro {
                        self.cased(&first.then(index, b).then(index, join), false)?;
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
        let chars: Vec<char> = text.chars().collect();
        let n = chars.len();
        let index = self.index;
        // A piece: glued letters or digits (open: anything may follow), or an
        // ending joined on the left ({^s}, {^'s}), after which a glued letter
        // would start a new word, so only another joined piece may follow.
        let mut pieces: Vec<Vec<(u32, usize, bool)>> = vec![Vec::new(); n];
        for (at, list) in pieces.iter_mut().enumerate() {
            for len in 1..=(n - at).min(4) {
                let s: String = chars[at..at + len].iter().collect();
                for &id in index.lexeme(&s) {
                    let r = index.record(id);
                    if index.text(r) != s.as_str() {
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
            let out: Vec<char> = played.text().chars().collect();
            if !played.ok || out.len() <= written || !chars.starts_with(&out) {
                continue;
            }
            if out.len() == n {
                let found = match cased {
                    None => self.accept(&next, None, false)?,
                    Some(()) => self.cased(&next, true)?,
                };
                if found {
                    return Ok(true);
                }
                continue;
            }
            let more = options(out.len(), open);
            stack.push((next, out.len(), open, more));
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
        let best: Option<(usize, u16)> = self.paths.iter().filter(|p| p.direct && !p.phrasing).map(size).min();
        if let Some(best) = best {
            self.paths.retain(|p| !(p.direct && p.phrasing) || size(p) < best);
        }
    }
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
    let mut out: Vec<String> = vec![part.to_owned(), format!("{part}e")];
    if let Some(s) = part.strip_suffix('i') {
        out.push(format!("{s}y"));
    }
    if let Some(s) = part.strip_suffix("ie") {
        out.push(format!("{s}y"));
    }
    if let Some(s) = part.strip_suffix('e') {
        out.push(s.to_owned());
    }
    let chars: Vec<char> = part.chars().collect();
    if chars.len() > 1 && chars[chars.len() - 1] == chars[chars.len() - 2] {
        out.push(chars[..chars.len() - 1].iter().collect());
    }
    if let Some(s) = part.strip_suffix('y') {
        out.push(format!("{s}ie"));
    }
    let mut seen = HashSet::new();
    out.retain(|v| !v.is_empty() && seen.insert(v.clone()));
    out
}

/// Strokes Lapwing's lessons teach, which win ties between strokes that do
/// the same (FalcoType's `lesson-outlines.js`). Plover has none.
pub fn taught(index: &Index, outline: &[Stroke]) -> bool {
    const TAUGHT: [&str; 9] = ["KW-PL", "KHR-PB", "#TPH-FPLT", "#TPH*FPLT", "KPA", "KPA*", "HRO*ER", "R*R", "-Z"];
    index.lapwing && outline.len() == 1 && TAUGHT.iter().any(|t| Stroke::parse(t) == Some(outline[0]))
}
