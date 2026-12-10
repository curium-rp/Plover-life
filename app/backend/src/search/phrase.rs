//! Text of more than one word or with marks (`search-engine.md` §8.3,
//! Phrases): "Hello, world!", "cat.", "(test)", "in the house".
//!
//! The text is cut into words and marks. Each run of them is looked up on
//! its own: one word or mark through the whole resolver, several only as a
//! dictionary entry (a phrase brief, "in the"). The runs are put back
//! together left to right, and every joined route is typed through the
//! translator and kept only if it writes the text so far: a mark's spacing
//! and the capital after a full stop are checked, never guessed.

use std::rc::Rc;
use std::sync::Arc;

use super::index::Index;
use super::punctuation::{all_caps, capital_first, lower_first};
use super::rank::{order, Preference};
use super::route::{Limits, Path, Reason, Resolved, Resolver, Retired};
use crate::dictionary::{FastBuildHasher, FastMap};
use crate::stroke::Stroke;

/// Partial routes kept at each point of the text.
const BEAM: usize = 4;
/// Most words and marks in one run looked up whole.
const SPAN: usize = 8;
/// Joined routes returned.
const KEEP: usize = 3;

/// A word or one mark of the text, by its byte range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub start: usize,
    pub end: usize,
    pub word: bool,
}

/// A mark is cut off the words around it: `Hello,` is `Hello` and `,`.
fn is_mark(c: char) -> bool {
    c.is_ascii_punctuation() || matches!(c, '“' | '”' | '—' | '–' | '…' | '«' | '»' | '¿' | '¡')
}

/// The text's words and marks. An apostrophe between letters stays in the
/// word (`don't`, `cat's`).
pub fn tokens(text: &str) -> Vec<Token> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let in_word = |k: usize| {
        let c = chars[k].1;
        if c == '\'' {
            let around = |at: Option<usize>| at.and_then(|a| chars.get(a)).is_some_and(|&(_, c)| !c.is_whitespace() && !is_mark(c));
            return around(k.checked_sub(1)) && around(Some(k + 1));
        }
        !c.is_whitespace() && !is_mark(c)
    };
    let mut out = Vec::new();
    let mut k = 0;
    while k < chars.len() {
        let (start, c) = chars[k];
        if c.is_whitespace() {
            k += 1;
        } else if in_word(k) {
            while k < chars.len() && in_word(k) {
                k += 1;
            }
            let end = chars.get(k).map_or(text.len(), |&(at, _)| at);
            out.push(Token { start, end, word: true });
        } else {
            k += 1;
            out.push(Token { start, end: start + c.len_utf8(), word: false });
        }
    }
    out
}

/// A route being joined: its pieces so far.
#[derive(Clone, Default)]
struct State {
    steps: Vec<Stroke>,
    pieces: Vec<Rc<Path>>,
    /// Fingerspelled pieces, strokes, keys: fewer first.
    cost: (usize, usize, u16),
}

/// What looking the runs up found, besides routes.
#[derive(Default)]
struct Found {
    limited: bool,
    too_long: bool,
}

/// Every way to write `text` by joining its words and marks, best first.
pub fn walk(index: &Arc<Index>, limits: Limits, preference: Preference, cancel: &dyn Fn() -> bool, text: &str) -> Result<Resolved, Retired> {
    let tokens = tokens(text);
    let n = tokens.len();
    let mut player = Resolver::new(index, limits, cancel, text);
    let mut found = Found::default();
    let mut options: FastMap<(usize, usize), Rc<Vec<Rc<Path>>>> = FastMap::with_hasher(FastBuildHasher);
    let mut states: Vec<Vec<State>> = vec![Vec::new(); n + 1];
    states[0].push(State::default());
    for i in 0..n {
        let current = std::mem::take(&mut states[i]);
        if current.is_empty() {
            continue;
        }
        let mut words = 0;
        for j in i + 1..=n.min(i + SPAN) {
            words += usize::from(tokens[j - 1].word);
            if words > limits.words {
                break;
            }
            let run = &text[tokens[i].start..tokens[j - 1].end];
            let several = j - i > 1;
            // Several words and marks only as one entry: skip the lookup
            // when no entry has the text.
            if several && index.lexeme(run).is_empty() {
                continue;
            }
            let list = match options.get(&(i, j)) {
                Some(list) => list.clone(),
                None => {
                    let list = Rc::new(lookup(index, limits, preference, cancel, run, several, &mut found)?);
                    options.insert((i, j), list.clone());
                    list
                }
            };
            let so_far = &text[..tokens[j - 1].end];
            for state in &current {
                for option in list.iter() {
                    let mut steps = state.steps.clone();
                    steps.extend_from_slice(&option.steps);
                    if steps.len() > limits.steps || states[j].iter().any(|s| s.steps == steps) {
                        continue;
                    }
                    let Some((written, bounds)) = player.play_text(&steps)? else { continue };
                    if written != so_far {
                        continue;
                    }
                    let mut pieces = state.pieces.clone();
                    pieces.push(option.clone());
                    // The translator read the strokes as other entries
                    // (TPH + -T as "in the"): not this route.
                    let retro = pieces.iter().flat_map(|p| &p.parts).any(|part| {
                        let effect = index.record(part.record).effect;
                        effect.retro_cap() || effect.retro_join()
                    });
                    if !retro
                        && let Some(b) = bounds.as_ref()
                    {
                        let mut bi = b.iter();
                        let mut mismatch = false;
                        for part_len in pieces.iter().flat_map(|p| p.parts.iter().map(|part| part.len)) {
                            if bi.next() != Some(&part_len) {
                                mismatch = true;
                                break;
                            }
                        }
                        if mismatch || bi.next().is_some() {
                            continue;
                        }
                    }
                    let cost = (state.cost.0 + usize::from(option.spelled), steps.len(), state.cost.2 + option.keys);
                    let next = &mut states[j];
                    next.push(State { steps, pieces, cost });
                    next.sort_by_key(|s| s.cost);
                    next.truncate(if j == n { KEEP * 2 } else { BEAM });
                }
            }
        }
    }
    found.limited |= player.limited();
    let mut paths: Vec<Path> = states[n].iter().map(|s| merge(&s.pieces)).collect();
    order(index, &mut paths, preference);
    paths.truncate(KEEP);
    let reason = paths.is_empty().then_some(if found.too_long {
        Reason::TargetLimit
    } else if found.limited {
        Reason::SearchLimit
    } else {
        Reason::NoPath
    });
    Ok(Resolved { paths, limited: found.limited, reason })
}

/// The best few ways to write one run on its own. A capital may come from
/// the full stop before it, so the word in lower case is tried as well.
fn lookup(index: &Arc<Index>, limits: Limits, preference: Preference, cancel: &dyn Fn() -> bool, run: &str, several: bool, found: &mut Found) -> Result<Vec<Rc<Path>>, Retired> {
    // A mark has several spacings ({.}, {^.}, {~|"^}, {^~|"}): the
    // translator picks the one that fits.
    let keep = if several || run.chars().any(char::is_alphanumeric) { 3 } else { 6 };
    let mut resolve = |text: &str, keep: usize| -> Result<Vec<Rc<Path>>, Retired> {
        let resolver = Resolver::new(index, limits, cancel, text);
        let resolved = if several { resolver.direct_only() } else { resolver.without_labels() }.resolve()?;
        found.limited |= resolved.limited;
        found.too_long |= resolved.reason == Some(Reason::TargetLimit);
        let mut paths = resolved.paths;
        let cased = |p: &Path| p.lead.is_some() || p.repair;
        if paths.iter().any(|p| !cased(p)) {
            paths.retain(|p| !cased(p));
        }
        order(index, &mut paths, preference);
        Ok(paths.into_iter().take(keep).map(Rc::new).collect())
    };
    let mut list = resolve(run, keep)?;
    if capital_first(run) && !all_caps(run) {
        list.extend(resolve(&lower_first(run), 2)?);
    }
    Ok(list)
}

/// The pieces as one route.
fn merge(pieces: &[Rc<Path>]) -> Path {
    let any = |f: fn(&Path) -> bool| pieces.iter().any(|p| f(p));
    Path {
        steps: pieces.iter().flat_map(|p| p.steps.iter().copied()).collect(),
        parts: pieces.iter().flat_map(|p| p.parts.iter().copied()).collect(),
        direct: false,
        lead: pieces.iter().find_map(|p| p.lead),
        repair: any(|p| p.repair),
        spelled: any(|p| p.spelled),
        composed: true,
        joined: any(|p| p.joined),
        folded: any(|p| p.folded),
        phrasing: any(|p| p.phrasing),
        labelled: false,
        keys: pieces.iter().map(|p| p.keys).sum(),
    }
}
