//! Jeff's phrasing dictionary (`jeff-phrasing.py`), run over its tables
//! (`jeff-phrasing.json`).
//!
//! One stroke writes a phrase: starter (who), middle (do/can/shall/will),
//! structure (be/have/still/never/just...) and ender (the verb), e.g.
//! `SWR-RPBGT` is "I become a". This file is the lookup rules.


use super::{letters, list, pairs, Stroke};
use crate::json::Value;

/// A value in the tables: a text, a (word, verb form) pair, or a map keyed
/// by tense / verb form (`None` is the default entry, `"default"` in JSON).
#[derive(Debug)]
enum Node {
    Text(String),
    Pair(String, Option<String>),
    Map(Vec<(Option<String>, Node)>),
}

#[derive(Debug)]
struct Starter {
    word: String,
    form: Option<String>,
    valid_enders: Option<Vec<String>>,
}

#[derive(Debug)]
struct Structure {
    format: Node,
    use_middle_form: bool,
    verb_update: Option<String>,
}

pub(crate) struct Tables {
    /// Sorted `Stroke::bits()` of `non_phrase_strokes` for zero-alloc binary search.
    non_phrase_bits: Vec<u32>,
    /// Any `non_phrase_strokes` entry that did not parse as a canonical stroke.
    non_phrase_raw: Vec<String>,
    starters: Vec<(String, Starter)>,
    /// Short-form starters: they become the middle word.
    simple_starters: Vec<(String, Node)>,
    simple_pronouns: Vec<(String, Starter)>,
    simple_structures: Vec<(String, Structure)>,
    structure_exceptions: Vec<(String, Structure)>,
    structures: Vec<(String, Structure)>,
    middles: Vec<(String, Node)>,
    /// Ender stroke → (tense, verb forms).
    enders: Vec<(String, (String, Node))>,
    /// Sorted `(ender_bits, index in enders)` for zero-alloc binary search.
    ender_bits: Vec<(u32, usize)>,
}

const BIT_HASH: u32 = 1 << 0;
const BIT_STAR: u32 = 1 << 10;
const BIT_F: u32 = 1 << 13;
const MASK_ENDER: u32 = 0b1_1111_1111 << 14; // -R -P -B -L -G -T -S -D -Z

fn side_stroke(text: &str, side: &[&'static str]) -> Option<Stroke> {
    let mut rest = text;
    let mut s = Stroke::EMPTY;
    for key in side {
        let letter = key.trim_matches('-');
        if let Some(after) = rest.strip_prefix(letter) {
            s = s.with(key);
            rest = after;
        }
    }
    rest.is_empty().then_some(s)
}

pub(crate) fn read(v: &Value) -> Result<Tables, String> {
    let texts = |key: &str| -> Result<Vec<String>, String> {
        list(&v, key)?.iter().map(|s| s.as_str().map(str::to_owned).ok_or_else(|| format!("{key}: text"))).collect()
    };
    let starter = |s: &Value| -> Result<Starter, String> {
        let text = |k: &str| s.get(k).and_then(Value::as_str).map(str::to_owned);
        let valid_enders = match s.get("valid_enders") {
            None | Some(Value::Null) => None,
            // The name of a list in the tables.
            Some(Value::String(name)) => Some(texts(name)?),
            Some(Value::Array(items)) => Some(items.iter().filter_map(|i| i.as_str().map(str::to_owned)).collect()),
            Some(_) => return Err("valid_enders: a list or its name".into()),
        };
        Ok(Starter { word: text("word").ok_or("a starter has a word")?, form: text("form"), valid_enders })
    };
    let structure = |s: &Value| -> Result<Structure, String> {
        Ok(Structure {
            format: node(s.get("format").ok_or("a structure has a format")?)?,
            use_middle_form: s.get("use_middle_form").and_then(Value::as_bool).unwrap_or(false),
            verb_update: s.get("verb_update").and_then(Value::as_str).map(str::to_owned),
        })
    };
    let enders = pairs(&v, "enders")?
        .iter()
        .map(|(k, e)| match e {
            Value::Array(p) if p.len() == 2 => Ok((k.clone(), (p[0].as_str().ok_or("an ender's tense is text")?.to_owned(), node(&p[1])?))),
            _ => Err("an ender is [tense, verb]".to_owned()),
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut non_phrase_bits = Vec::new();
    let mut non_phrase_raw = Vec::new();
    for s in texts("non_phrase_strokes")? {
        match Stroke::parse(&s) {
            Some(parsed) if parsed.to_outline() == s => non_phrase_bits.push(parsed.bits()),
            _ => non_phrase_raw.push(s),
        }
    }
    non_phrase_bits.sort_unstable();
    non_phrase_bits.dedup();
    let mut ender_bits: Vec<(u32, usize)> = enders
        .iter()
        .enumerate()
        .filter_map(|(i, (k, _))| side_stroke(k, &ENDER).map(|s| (s.bits(), i)))
        .collect();
    ender_bits.sort_unstable_by_key(|&(b, _)| b);
    Ok(Tables {
        non_phrase_bits,
        non_phrase_raw,
        starters: rows(&v, "starters", starter)?,
        simple_starters: rows(&v, "simple_starters", node)?,
        simple_pronouns: rows(&v, "simple_pronouns", starter)?,
        simple_structures: rows(&v, "simple_structures", structure)?,
        structure_exceptions: rows(&v, "structure_exceptions", structure)?,
        structures: rows(&v, "structures", structure)?,
        middles: rows(&v, "middles", node)?,
        enders,
        ender_bits,
    })
}

fn rows<T>(v: &Value, key: &str, f: impl Fn(&Value) -> Result<T, String>) -> Result<Vec<(String, T)>, String> {
    pairs(v, key)?.iter().map(|(k, v)| Ok((k.clone(), f(v)?))).collect()
}

fn node(v: &Value) -> Result<Node, String> {
    Ok(match v {
        Value::String(t) => Node::Text(t.clone()),
        Value::Array(p) if p.len() == 2 => Node::Pair(p[0].as_str().ok_or("a pair starts with a word")?.to_owned(), p[1].as_str().map(str::to_owned)),
        Value::Object(map) => Node::Map(map.iter().map(|(k, v)| Ok(((k != "default").then(|| k.clone()), node(v)?))).collect::<Result<_, String>>()?),
        _ => return Err("a node is a text, a [word, form] pair or an object".into()),
    })
}

fn find<'a, T>(table: &'a [(String, T)], key: &str) -> Option<&'a T> {
    table.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn map_get<'a>(map: &'a [(Option<String>, Node)], key: Option<&str>) -> Option<&'a Node> {
    map.iter().find(|(k, _)| k.as_deref() == key).map(|(_, v)| v)
}

/// Python's `_lookup_data`: the exact key, else the part after a `-`, else
/// without a leading `b`, else the default (`None`) entry.
fn lookup_one<'a>(node: Option<&'a Node>, key: &str) -> Option<&'a Node> {
    let Some(Node::Map(map)) = node else { return node };
    if let Some(found) = map_get(map, Some(key)) {
        return Some(found);
    }
    let mut key = key;
    if let Some((_, after)) = key.split_once('-') {
        // Python's split('-')[1]: the text up to the next '-'.
        key = after.split('-').next().unwrap_or(after);
        if let Some(found) = map_get(map, Some(key)) {
            return Some(found);
        }
    }
    if let Some(rest) = key.strip_prefix('b')
        && let Some(found) = map_get(map, Some(rest))
    {
        return Some(found);
    }
    map_get(map, None)
}

fn lookup_data<'a>(node: &'a Node, keys: &[&str]) -> Option<&'a Node> {
    keys.iter().try_fold(node, |node, key| lookup_one(Some(node), key))
}

const LEFT: [&str; 7] = ["S-", "T-", "K-", "P-", "W-", "H-", "R-"];
const ENDER: [&str; 9] = ["-R", "-P", "-B", "-L", "-G", "-T", "-S", "-D", "-Z"];

pub(crate) fn lookup_in(t: &Tables, stroke: Stroke) -> Option<String> {
    let bits = stroke.bits();
    // The Python regex only matches from the start, so a stroke with `#`
    // splits into empty parts and finds no starter.
    if bits & BIT_HASH != 0 {
        return None;
    }
    if t.non_phrase_bits.binary_search(&bits).is_ok() {
        return None;
    }
    let ender_pos = t.ender_bits.binary_search_by_key(&(bits & MASK_ENDER), |&(b, _)| b).ok()?;
    if !t.non_phrase_raw.is_empty() && t.non_phrase_raw.contains(&stroke.to_outline()) {
        return None;
    }
    let (ender_key, (tense, verb)) = &t.enders[t.ender_bits[ender_pos].1];

    let starter_key = letters(stroke, &LEFT);
    let v1 = letters(stroke, &["A-", "O-"]);
    let star = if bits & BIT_STAR != 0 { "*" } else { "" };
    let v2 = letters(stroke, &["-E", "-U"]);
    let f = if bits & BIT_F != 0 { "F" } else { "" };

    // Short form first: a simple starter with a pronoun on the vowels.
    let simple = find(&t.simple_starters, &format!("{starter_key}{v1}")).zip(find(&t.simple_pronouns, &format!("{star}{v2}")));
    let (starter, middle, structure) = match simple {
        Some((middle, pronoun)) => (pronoun, middle, find(&t.simple_structures, f)?),
        None => {
            let starter = find(&t.starters, &starter_key)?;
            if let Some(valid) = &starter.valid_enders
                && !valid.contains(ender_key)
            {
                return None;
            }
            let middle = find(&t.middles, &format!("{v1}{star}"))?;
            let structure = find(&t.structure_exceptions, &format!("{starter_key}{v1}{star}{v2}{f}"))
                .or_else(|| find(&t.structure_exceptions, &format!("{v1}{star}{v2}{f}")))
                .or_else(|| find(&t.structures, &format!("{star}{v2}{f}")))?;
            (starter, middle, structure)
        }
    };

    let mut verb_form = starter.form.as_deref()?;
    let Some(Node::Pair(middle_word, middle_form)) = lookup_data(middle, &[tense, verb_form]) else { return None };

    let original_form = verb_form;
    if structure.use_middle_form
        && let Some(form) = middle_form
    {
        verb_form = form;
    }
    let Some(Node::Text(format)) = lookup_data(&structure.format, &[tense, &format!("{original_form}-{verb_form}")]) else {
        return None;
    };
    let middle_phrase = format.replacen('*', middle_word, 1).replace('!', &starter.word);

    if let Some(form) = &structure.verb_update {
        verb_form = form;
    }
    let Some(Node::Text(ending)) = lookup_data(verb, &[verb_form]) else { return None };
    Some(middle_phrase + ending)
}

/// Every stroke that can write something: each starter (or short-form
/// starter) with any vowels, star and `-F`, and each ender.
pub(super) fn strokes(t: &Tables) -> Vec<Stroke> {
    let keys = |text: &str, side: &[&'static str]| -> Option<Stroke> {
        let mut rest = text;
        let mut s = Stroke::EMPTY;
        for key in side {
            let letter = key.trim_matches('-');
            if let Some(after) = rest.strip_prefix(letter) {
                s = s.with(key);
                rest = after;
            }
        }
        rest.is_empty().then_some(s)
    };
    const SHORT: [&str; 9] = ["S-", "T-", "K-", "P-", "W-", "H-", "R-", "A-", "O-"];
    let enders: Vec<Stroke> = t.enders.iter().filter_map(|(k, _)| keys(k, &ENDER)).collect();
    let mut all = Vec::new();
    let mut each = |first: Stroke, middle: &[&'static str]| {
        for bits in 0u32..1 << middle.len() {
            let s = first.union(Stroke::from_keys(middle.iter().enumerate().filter(|(i, _)| bits & 1 << i != 0).map(|(_, k)| *k)));
            all.extend(enders.iter().map(|e| s.union(*e)));
        }
    };
    for first in t.starters.iter().filter_map(|(k, _)| keys(k, &LEFT)) {
        each(first, &["A-", "O-", "*", "-E", "-U", "-F"]);
    }
    for first in t.simple_starters.iter().filter_map(|(k, _)| keys(k, &SHORT)) {
        each(first, &["*", "-E", "-U", "-F"]);
    }
    all.sort_by_key(|s| s.bits());
    all.dedup();
    all
}
