//! Emily's modifier dictionary (`emily-modifiers.py`), run over its tables
//! (`emily-modifiers.json`).
//!
//! One stroke presses a key with modifiers. The left hand spells the key
//! (fingerspelling, `AO` + binary for digits and F-keys, `*` for symbols),
//! `-FRPB` pick control/shift/super/alt, and the ender must be `-LGTS`.


use super::{letters, list, pairs, text, Stroke};
use crate::json::Value;

pub(crate) struct Tables {
    ender: String,
    ender_bits: u32,
    /// Right-hand key → modifier name, innermost first.
    modifiers: Vec<(char, String)>,
    spelling: Vec<(String, String)>,
    /// Left-hand shape → key names for the variants `""`, `A`, `O`, `AO`.
    symbols: Vec<(String, Vec<String>)>,
}

const BIT_HASH: u32 = 1 << 0;
const MASK_FRPB: u32 = 0b1111 << 13; // -F -R -P -B
const MASK_LGTSDZ: u32 = 0b11_1111 << 17; // -L -G -T -S -D -Z

pub(crate) fn read(v: &Value) -> Result<Tables, String> {
    let modifiers: Vec<(char, String)> = list(&v, "modifiers")?
        .iter()
        .map(|pair| match pair {
            Value::Array(p) => match (p.first().and_then(Value::as_str), p.get(1).and_then(Value::as_str)) {
                (Some(key), Some(name)) if key.chars().count() == 1 => Ok((key.chars().next().unwrap_or_default(), name.to_owned())),
                _ => Err("a modifier is [key, name]".to_owned()),
            },
            _ => Err("a modifier is [key, name]".to_owned()),
        })
        .collect::<Result<_, _>>()?;
    let spelling: Vec<(String, String)> = pairs(&v, "spelling")?.iter().map(|(k, v)| Ok((k.clone(), v.as_str().ok_or("spelling: text")?.to_owned()))).collect::<Result<_, String>>()?;
    let symbols: Vec<(String, Vec<String>)> = pairs(&v, "symbols")?.iter().map(|(k, v)| Ok((k.clone(), four(v)?))).collect::<Result<_, String>>()?;
    let ender = text(&v, "ender")?.to_owned();
    super::keys_in(&ender, "LGTSDZ").map_err(|k| format!("ender: {k} is not in -LGTSDZ"))?;
    // An empty ender would take every stroke with no -LGTSDZ.
    if ender.is_empty() {
        return Err("ender: one key of -LGTSDZ at least".into());
    }
    let ender_bits = Stroke::from_keys(ender.chars().map(right_key)).bits();
    let mut seen = String::new();
    for (key, name) in &modifiers {
        if !"FRPB".contains(*key) || seen.contains(*key) {
            return Err(format!("modifiers: {name} has {key}, not one of -FRPB of its own"));
        }
        seen.push(*key);
    }
    for (k, _) in &spelling {
        super::keys_in(k, "STKPWHRAOEU").map_err(|k| format!("spelling: {k} is not in STKPWHRAOEU"))?;
        if k.is_empty() {
            return Err("spelling: a letter has keys".into());
        }
    }
    for (k, _) in &symbols {
        super::keys_in(k, "STKPWHR").map_err(|k| format!("symbols: {k} is not left-hand keys"))?;
    }
    Ok(Tables { ender, ender_bits, modifiers, spelling, symbols })
}

/// Four texts, one per variant.
pub(super) fn four(v: &Value) -> Result<Vec<String>, String> {
    match v {
        Value::Array(items) if items.len() == 4 => items.iter().map(|i| i.as_str().map(str::to_owned).ok_or_else(|| "a variant is text".to_owned())).collect(),
        _ => Err("a symbol row has four variants".into()),
    }
}

const LEFT: [&str; 7] = ["S-", "T-", "K-", "P-", "W-", "H-", "R-"];

pub(crate) fn lookup_in(t: &Tables, stroke: Stroke) -> Option<String> {
    // With `#` the Python code fails to split the left hand, so no entry.
    let bits = stroke.bits();
    if bits & (BIT_HASH | MASK_LGTSDZ) != t.ender_bits || bits & MASK_FRPB == 0 {
        return None;
    }
    let modifiers = letters(stroke, &["-F", "-R", "-P", "-B"]);
    let shape = letters(stroke, &LEFT);
    let vowel1 = letters(stroke, &["A-", "O-"]);
    let vowel2 = letters(stroke, &["-E", "-U"]);

    let character: String = if shape.is_empty() && vowel1.is_empty() && vowel2.is_empty() {
        // Modifiers on their own.
        String::new()
    } else if stroke.contains("*") {
        // Symbols: the shape picks the key, A and O pick the variant.
        let row = &t.symbols.iter().find(|(k, _)| *k == shape)?.1;
        let variant = usize::from(vowel1.contains('A')) + 2 * usize::from(vowel1.contains('O'));
        let name = &row[variant];
        if name.is_empty() {
            return None;
        }
        name.clone()
    } else if vowel1 == "AO" && vowel2.is_empty() {
        // Digits: -R -W -K -S count 1 2 4 8. With T and P, an F-key.
        let count = [('R', 1), ('W', 2), ('K', 4), ('S', 8)].iter().filter(|(c, _)| shape.contains(*c)).map(|(_, n)| n).sum::<u32>();
        if shape.contains('T') && shape.contains('P') {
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
        let entry = format!("{shape}{vowel1}{vowel2}");
        t.spelling.iter().find(|(k, _)| *k == entry)?.1.clone()
    };

    if modifiers.is_empty() {
        return None;
    }
    let mut combo = character;
    for (key, name) in &t.modifiers {
        if modifiers.contains(*key) {
            combo = format!("{name}({combo})");
        }
    }
    Some(format!("{{^}}{{#{combo}}}{{^}}"))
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
