//! Emily's modifier dictionary (`emily-modifiers.py`), run over its tables
//! (`emily-modifiers.json`).
//!
//! One stroke presses a key with modifiers. The left hand spells the key
//! (fingerspelling, `AO` + binary for digits and F-keys, `*` for symbols),
//! `-FRPB` pick control/shift/super/alt, and the ender must be `-LGTS`.


use super::{list, pairs, text, Stroke};
use crate::json::Value;

pub(crate) struct Tables {
    ender: String,
    ender_bits: u32,
    /// Right-hand key bit → modifier name, innermost first.
    modifiers: Vec<(u32, String)>,
    /// Sorted `(bits, key_name)` for `LEFT | V1 | V2`.
    spelling: Vec<(u32, String)>,
    /// Sorted `(bits, [v0, v1, v2, v3])` for `LEFT`.
    symbols: Vec<(u32, Vec<String>)>,
}

const BIT_HASH: u32 = 1 << 0;
const BIT_S: u32 = 1 << 1;
const BIT_T: u32 = 1 << 2;
const BIT_K: u32 = 1 << 3;
const BIT_P: u32 = 1 << 4;
const BIT_W: u32 = 1 << 5;
const BIT_R_L: u32 = 1 << 7;
const MASK_LEFT: u32 = 0b111_1111 << 1;
const BIT_A: u32 = 1 << 8;
const BIT_O: u32 = 1 << 9;
const MASK_V1: u32 = BIT_A | BIT_O;
const BIT_STAR: u32 = 1 << 10;
const MASK_V2: u32 = 0b11 << 11;
const MASK_FRPB: u32 = 0b1111 << 13; // -F -R -P -B
const MASK_LGTSDZ: u32 = 0b11_1111 << 17; // -L -G -T -S -D -Z

const LEFT: [&str; 7] = ["S-", "T-", "K-", "P-", "W-", "H-", "R-"];
const SPELLING_KEYS: [&str; 11] = ["S-", "T-", "K-", "P-", "W-", "H-", "R-", "A-", "O-", "-E", "-U"];

fn side_bits(text: &str, keys: &[&'static str]) -> u32 {
    let mut rest = text;
    let mut s = Stroke::EMPTY;
    for key in keys {
        let letter = key.trim_matches('-');
        if let Some(after) = rest.strip_prefix(letter) {
            s = s.with(key);
            rest = after;
        }
    }
    s.bits()
}

pub(crate) fn read(v: &Value) -> Result<Tables, String> {
    let raw_modifiers: Vec<(char, String)> = list(&v, "modifiers")?
        .iter()
        .map(|pair| match pair {
            Value::Array(p) => match (p.first().and_then(Value::as_str), p.get(1).and_then(Value::as_str)) {
                (Some(key), Some(name)) if key.chars().count() == 1 => Ok((key.chars().next().unwrap_or_default(), name.to_owned())),
                _ => Err("a modifier is [key, name]".to_owned()),
            },
            _ => Err("a modifier is [key, name]".to_owned()),
        })
        .collect::<Result<_, _>>()?;
    let raw_spelling: Vec<(String, String)> = pairs(&v, "spelling")?.iter().map(|(k, v)| Ok((k.clone(), v.as_str().ok_or("spelling: text")?.to_owned()))).collect::<Result<_, String>>()?;
    let raw_symbols: Vec<(String, Vec<String>)> = pairs(&v, "symbols")?.iter().map(|(k, v)| Ok((k.clone(), four(v)?))).collect::<Result<_, String>>()?;
    let ender = text(&v, "ender")?.to_owned();
    super::keys_in(&ender, "LGTSDZ").map_err(|k| format!("ender: {k} is not in -LGTSDZ"))?;
    // An empty ender would take every stroke with no -LGTSDZ.
    if ender.is_empty() {
        return Err("ender: one key of -LGTSDZ at least".into());
    }
    let ender_bits = Stroke::from_keys(ender.chars().map(right_key)).bits();
    let mut seen = String::new();
    let mut modifiers = Vec::with_capacity(raw_modifiers.len());
    for (key, name) in raw_modifiers {
        if !"FRPB".contains(key) || seen.contains(key) {
            return Err(format!("modifiers: {name} has {key}, not one of -FRPB of its own"));
        }
        seen.push(key);
        modifiers.push((Stroke::from_keys([right_key(key)]).bits(), name));
    }
    let mut spelling = Vec::with_capacity(raw_spelling.len());
    for (k, val) in raw_spelling {
        super::keys_in(&k, "STKPWHRAOEU").map_err(|k| format!("spelling: {k} is not in STKPWHRAOEU"))?;
        if k.is_empty() {
            return Err("spelling: a letter has keys".into());
        }
        let b = side_bits(&k, &SPELLING_KEYS);
        if !spelling.iter().any(|&(eb, _)| eb == b) {
            spelling.push((b, val));
        }
    }
    spelling.sort_unstable_by_key(|&(b, _)| b);
    let mut symbols = Vec::with_capacity(raw_symbols.len());
    for (k, row) in raw_symbols {
        super::keys_in(&k, "STKPWHR").map_err(|k| format!("symbols: {k} is not left-hand keys"))?;
        let b = side_bits(&k, &LEFT);
        if !symbols.iter().any(|&(eb, _)| eb == b) {
            symbols.push((b, row));
        }
    }
    symbols.sort_unstable_by_key(|&(b, _)| b);
    Ok(Tables { ender, ender_bits, modifiers, spelling, symbols })
}

/// Four texts, one per variant.
pub(super) fn four(v: &Value) -> Result<Vec<String>, String> {
    match v {
        Value::Array(items) if items.len() == 4 => items.iter().map(|i| i.as_str().map(str::to_owned).ok_or_else(|| "a variant is text".to_owned())).collect(),
        _ => Err("a symbol row has four variants".into()),
    }
}

pub(crate) fn lookup_in(t: &Tables, stroke: Stroke) -> Option<String> {
    // With `#` the Python code fails to split the left hand, so no entry.
    let bits = stroke.bits();
    if bits & (BIT_HASH | MASK_LGTSDZ) != t.ender_bits || bits & MASK_FRPB == 0 {
        return None;
    }
    let left_bits = bits & MASK_LEFT;
    let v1_bits = bits & MASK_V1;
    let v2_bits = bits & MASK_V2;

    let character: String = if (left_bits | v1_bits | v2_bits) == 0 {
        // Modifiers on their own.
        String::new()
    } else if bits & BIT_STAR != 0 {
        // Symbols: the shape picks the key, A and O pick the variant.
        let pos = t.symbols.binary_search_by_key(&left_bits, |&(b, _)| b).ok()?;
        let row = &t.symbols[pos].1;
        let variant = usize::from(bits & BIT_A != 0) + 2 * usize::from(bits & BIT_O != 0);
        let name = &row[variant];
        if name.is_empty() {
            return None;
        }
        name.clone()
    } else if v1_bits == MASK_V1 && v2_bits == 0 {
        // Digits: -R -W -K -S count 1 2 4 8. With T and P, an F-key.
        let count = u32::from(bits & BIT_R_L != 0)
            + 2 * u32::from(bits & BIT_W != 0)
            + 4 * u32::from(bits & BIT_K != 0)
            + 8 * u32::from(bits & BIT_S != 0);
        if (bits & (BIT_T | BIT_P)) == (BIT_T | BIT_P) {
            if count > 12 {
                return None;
            }
            format!("F{count}")
        } else {
            if count > 9 {
                return None;
            }
            count.to_string()
        }
    } else {
        let key = left_bits | v1_bits | v2_bits;
        let pos = t.spelling.binary_search_by_key(&key, |&(b, _)| b).ok()?;
        t.spelling[pos].1.clone()
    };

    let mut combo = character;
    for (mod_bit, name) in &t.modifiers {
        if bits & *mod_bit != 0 {
            let mut next = String::with_capacity(name.len() + combo.len() + 2);
            next.push_str(name);
            next.push('(');
            next.push_str(&combo);
            next.push(')');
            combo = next;
        }
    }
    let mut out = String::with_capacity(combo.len() + 9);
    out.push_str("{^}{#");
    out.push_str(&combo);
    out.push_str("}{^}");
    Some(out)
}

/// Every stroke that can write something: any left hand, vowels and star,
/// with the ender and some modifiers.
pub(super) fn strokes(t: &Tables) -> Vec<Stroke> {
    let ender = Stroke::from_keys(t.ender.chars().map(|c| right_key(c)));
    let mut all = Vec::new();
    for left in 0u32..1 << 7 {
        for middle in 0u32..1 << 5 {
            for modifiers in 1u32..1 << 4 {
                let mut s = ender;
                s = s.union(Stroke::from_keys(LEFT.iter().enumerate().filter(|(i, _)| left & 1 << i != 0).map(|(_, k)| *k)));
                s = s.union(Stroke::from_keys(["A-", "O-", "*", "-E", "-U"].iter().enumerate().filter(|(i, _)| middle & 1 << i != 0).map(|(_, k)| *k)));
                s = s.union(Stroke::from_keys(["-F", "-R", "-P", "-B"].iter().enumerate().filter(|(i, _)| modifiers & 1 << i != 0).map(|(_, k)| *k)));
                all.push(s);
            }
        }
    }
    all
}

fn right_key(c: char) -> &'static str {
    ["-F", "-R", "-P", "-B", "-L", "-G", "-T", "-S", "-D", "-Z"].into_iter().find(|k| k.ends_with(c)).unwrap_or("")
}
