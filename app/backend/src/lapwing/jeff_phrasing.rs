//! Jeff's phrasing dictionary (`jeff-phrasing.py`), run over its tables
//! (`jeff-phrasing.json`).
//!
//! One stroke writes a phrase: starter (who), middle (do/can/shall/will),
//! structure (be/have/still/never/just...) and ender (the verb), e.g.
//! `SWR-RPBGT` is "I become a". This file is the lookup rules.


use super::{list, pairs, Stroke};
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
    /// Sorted `ender_bits` allowed for this starter (if restricted).
    valid_ender_bits: Option<Vec<u32>>,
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
    /// Sorted `(bits, Starter)` by `LEFT` mask.
    starters: Vec<(u32, Starter)>,
    /// Sorted `(bits, Node)` by `LEFT | V1` mask.
    simple_starters: Vec<(u32, Node)>,
    /// Sorted `(bits, Starter)` by `STAR | V2` mask.
    simple_pronouns: Vec<(u32, Starter)>,
    /// Sorted `(bits, Structure)` by `BIT_F` mask.
    simple_structures: Vec<(u32, Structure)>,
    /// Sorted `(bits, Structure)` by `LEFT | V1 | STAR | V2 | F` mask.
    structure_exceptions: Vec<(u32, Structure)>,
    /// Sorted `(bits, Structure)` by `STAR | V2 | F` mask.
    structures: Vec<(u32, Structure)>,
    /// Sorted `(bits, Node)` by `V1 | STAR` mask.
    middles: Vec<(u32, Node)>,
    /// Ender stroke → (tense, verb forms).
    enders: Vec<(String, (String, Node))>,
    /// Sorted `(ender_bits, index in enders)` for zero-alloc binary search.
    ender_bits: Vec<(u32, usize)>,
}

const BIT_HASH: u32 = 1 << 0;
const MASK_LEFT: u32 = 0b111_1111 << 1; // S- T- K- P- W- H- R-
const MASK_V1: u32 = 0b11 << 8; // A- O-
const BIT_STAR: u32 = 1 << 10;
const MASK_V2: u32 = 0b11 << 11; // -E -U
const BIT_F: u32 = 1 << 13;
const MASK_ENDER: u32 = 0b1_1111_1111 << 14; // -R -P -B -L -G -T -S -D -Z

const LEFT: [&str; 7] = ["S-", "T-", "K-", "P-", "W-", "H-", "R-"];
const SHORT_LEFT: [&str; 9] = ["S-", "T-", "K-", "P-", "W-", "H-", "R-", "A-", "O-"];
const SIMPLE_PRONOUN_KEYS: [&str; 3] = ["*", "-E", "-U"];
const SIMPLE_STRUCT_KEYS: [&str; 1] = ["-F"];
const MIDDLE_KEYS: [&str; 3] = ["A-", "O-", "*"];
const STRUCT_KEYS: [&str; 4] = ["*", "-E", "-U", "-F"];
const EXC_KEYS: [&str; 13] = ["S-", "T-", "K-", "P-", "W-", "H-", "R-", "A-", "O-", "*", "-E", "-U", "-F"];
const ENDER: [&str; 9] = ["-R", "-P", "-B", "-L", "-G", "-T", "-S", "-D", "-Z"];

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
        let valid_ender_bits = match s.get("valid_enders") {
            None | Some(Value::Null) => None,
            // The name of a list in the tables.
            Some(Value::String(name)) => {
                let mut bits: Vec<u32> = texts(name)?.iter().filter_map(|k| side_stroke(k, &ENDER).map(Stroke::bits)).collect();
                bits.sort_unstable();
                bits.dedup();
                Some(bits)
            }
            Some(Value::Array(items)) => {
                let mut bits: Vec<u32> = items.iter().filter_map(|i| i.as_str().and_then(|k| side_stroke(k, &ENDER)).map(Stroke::bits)).collect();
                bits.sort_unstable();
                bits.dedup();
                Some(bits)
            }
            Some(_) => return Err("valid_enders: a list or its name".into()),
        };
        Ok(Starter { word: text("word").ok_or("a starter has a word")?, form: text("form"), valid_ender_bits })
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
        starters: bit_rows(&v, "starters", &LEFT, starter)?,
        simple_starters: bit_rows(&v, "simple_starters", &SHORT_LEFT, node)?,
        simple_pronouns: bit_rows(&v, "simple_pronouns", &SIMPLE_PRONOUN_KEYS, starter)?,
        simple_structures: bit_rows(&v, "simple_structures", &SIMPLE_STRUCT_KEYS, structure)?,
        structure_exceptions: bit_rows(&v, "structure_exceptions", &EXC_KEYS, structure)?,
        structures: bit_rows(&v, "structures", &STRUCT_KEYS, structure)?,
        middles: bit_rows(&v, "middles", &MIDDLE_KEYS, node)?,
        enders,
        ender_bits,
    })
}

fn bit_rows<T>(v: &Value, key: &str, keys: &[&'static str], f: impl Fn(&Value) -> Result<T, String>) -> Result<Vec<(u32, T)>, String> {
    let mut out = Vec::new();
    for (k, val) in pairs(v, key)? {
        let parsed = f(val)?;
        if let Some(stroke) = side_stroke(k, keys) {
            let b = stroke.bits();
            // Keep first entry on duplicate bitmask, matching `Vec::iter().find`.
            if !out.iter().any(|&(eb, _)| eb == b) {
                out.push((b, parsed));
            }
        }
    }
    out.sort_unstable_by_key(|&(b, _)| b);
    Ok(out)
}

fn node(v: &Value) -> Result<Node, String> {
    Ok(match v {
        Value::String(t) => Node::Text(t.clone()),
        Value::Array(p) if p.len() == 2 => Node::Pair(p[0].as_str().ok_or("a pair starts with a word")?.to_owned(), p[1].as_str().map(str::to_owned)),
        Value::Object(map) => Node::Map(map.iter().map(|(k, v)| Ok(((k != "default").then(|| k.clone()), node(v)?))).collect::<Result<_, String>>()?),
        _ => return Err("a node is a text, a [word, form] pair or an object".into()),
    })
}

#[inline]
fn find_bits<T>(table: &[(u32, T)], bits: u32) -> Option<&T> {
    table.binary_search_by_key(&bits, |&(b, _)| b).ok().map(|i| &table[i].1)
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
    let ender_mask = bits & MASK_ENDER;
    let ender_pos = t.ender_bits.binary_search_by_key(&ender_mask, |&(b, _)| b).ok()?;
    if !t.non_phrase_raw.is_empty() && t.non_phrase_raw.contains(&stroke.to_outline()) {
        return None;
    }
    let (_, (tense, verb)) = &t.enders[t.ender_bits[ender_pos].1];

    // Short form first: a simple starter with a pronoun on the vowels.
    let simple = find_bits(&t.simple_starters, bits & (MASK_LEFT | MASK_V1))
        .zip(find_bits(&t.simple_pronouns, bits & (BIT_STAR | MASK_V2)));
    let (starter, middle, structure) = match simple {
        Some((middle, pronoun)) => (pronoun, middle, find_bits(&t.simple_structures, bits & BIT_F)?),
        None => {
            let starter = find_bits(&t.starters, bits & MASK_LEFT)?;
            if let Some(valid) = &starter.valid_ender_bits
                && valid.binary_search(&ender_mask).is_err()
            {
                return None;
            }
            let middle = find_bits(&t.middles, bits & (MASK_V1 | BIT_STAR))?;
            let structure = find_bits(&t.structure_exceptions, bits & (MASK_LEFT | MASK_V1 | BIT_STAR | MASK_V2 | BIT_F))
                .or_else(|| find_bits(&t.structure_exceptions, bits & (MASK_V1 | BIT_STAR | MASK_V2 | BIT_F)))
                .or_else(|| find_bits(&t.structures, bits & (BIT_STAR | MASK_V2 | BIT_F)))?;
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
    let form_pair_len = original_form.len() + 1 + verb_form.len();
    let mut pair_buf = [0u8; 64];
    let form_pair_owned: String;
    let form_pair: &str = if form_pair_len <= pair_buf.len() {
        pair_buf[..original_form.len()].copy_from_slice(original_form.as_bytes());
        pair_buf[original_form.len()] = b'-';
        pair_buf[original_form.len() + 1..form_pair_len].copy_from_slice(verb_form.as_bytes());
        std::str::from_utf8(&pair_buf[..form_pair_len]).unwrap()
    } else {
        form_pair_owned = format!("{original_form}-{verb_form}");
        &form_pair_owned
    };
    let Some(Node::Text(format)) = lookup_data(&structure.format, &[tense, form_pair]) else {
        return None;
    };

    if let Some(form) = &structure.verb_update {
        verb_form = form;
    }
    let Some(Node::Text(ending)) = lookup_data(verb, &[verb_form]) else { return None };

    // Build `format.replacen('*', middle_word, 1).replace('!', &starter.word) + ending` in one pass.
    let mut out = String::with_capacity(format.len() + middle_word.len() + starter.word.len() + ending.len());
    let mut replaced_star = false;
    for ch in format.chars() {
        if ch == '*' && !replaced_star {
            replaced_star = true;
            for mc in middle_word.chars() {
                if mc == '!' {
                    out.push_str(&starter.word);
                } else {
                    out.push(mc);
                }
            }
        } else if ch == '!' {
            out.push_str(&starter.word);
        } else {
            out.push(ch);
        }
    }
    out.push_str(ending);
    Some(out)
}

/// Every stroke that can write something: each starter (or short-form
/// starter) with any vowels, star and `-F`, and each ender.
pub(super) fn strokes(t: &Tables) -> Vec<Stroke> {
    let enders: Vec<Stroke> = t.ender_bits.iter().map(|&(b, _)| Stroke::from_bits(b)).collect();
    let mut all = Vec::new();
    let mut each = |first: Stroke, middle: &[&'static str]| {
        for bits in 0u32..1 << middle.len() {
            let s = first.union(Stroke::from_keys(middle.iter().enumerate().filter(|(i, _)| bits & 1 << i != 0).map(|(_, k)| *k)));
            all.extend(enders.iter().map(|e| s.union(*e)));
        }
    };
    for &(first, _) in &t.starters {
        each(Stroke::from_bits(first), &["A-", "O-", "*", "-E", "-U", "-F"]);
    }
    for &(first, _) in &t.simple_starters {
        each(Stroke::from_bits(first), &["*", "-E", "-U", "-F"]);
    }
    all.sort_by_key(|s| s.bits());
    all.dedup();
    all
}
