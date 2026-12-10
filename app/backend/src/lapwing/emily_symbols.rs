//! Emily's symbol dictionary (`emily-symbols.py`), run over its tables
//! (`emily-symbols.json`).
//!
//! `SKWH` starts every stroke. `-FRPBLG` picks the symbol, `-E`/`-U` the
//! variant, `A`/`O` attach to the left/right, `*` capitalises the next word
//! and `-S`/`-T` repeat the symbol 2 to 4 times.


use super::emily_modifiers::four;
use super::{pairs, text, Stroke};
use crate::json::Value;

pub(crate) struct Tables {
    starter: String,
    starter_bits: u32,
    /// Pattern bits (`-FRPBLG`) → symbol for the variants `""`, `E`, `U`, `EU`.
    symbols: Vec<(u32, Vec<String>)>,
}

const BIT_HASH: u32 = 1 << 0;
const MASK_HASH_LEFT: u32 = 0b1111_1111; // # S- T- K- P- W- H- R-
const BIT_A: u32 = 1 << 8;
const BIT_O: u32 = 1 << 9;
const BIT_STAR: u32 = 1 << 10;
const BIT_E: u32 = 1 << 11;
const BIT_U: u32 = 1 << 12;
const MASK_FRPBLG: u32 = 0b11_1111 << 13; // -F -R -P -B -L -G
const BIT_T: u32 = 1 << 19;
const BIT_S: u32 = 1 << 20;
const MASK_DZ: u32 = (1 << 21) | (1 << 22);

pub(crate) fn read(v: &Value) -> Result<Tables, String> {
    let raw_symbols: Vec<(String, Vec<String>)> = pairs(&v, "symbols")?.iter().map(|(k, v)| Ok((k.clone(), four(v)?))).collect::<Result<_, String>>()?;
    let starter = text(&v, "starter")?.to_owned();
    super::keys_in(&starter, "#STKPWHR").map_err(|k| format!("starter: {k} is not left-hand keys"))?;
    // An empty starter would take every stroke with no left hand.
    if starter.trim_start_matches('#').is_empty() {
        return Err("starter: one left-hand key at least".into());
    }
    let mut starter_bits = if starter.contains('#') { BIT_HASH } else { 0 };
    for key in LEFT {
        if starter.contains(key.trim_matches('-')) {
            starter_bits |= Stroke::from_keys([key]).bits();
        }
    }
    let mut symbols = Vec::with_capacity(raw_symbols.len());
    for (k, row) in raw_symbols {
        super::keys_in(&k, "FRPBLG").map_err(|k| format!("symbols: {k} is not in -FRPBLG"))?;
        let mut pat = 0u32;
        for key in PATTERN {
            if k.contains(key.trim_matches('-')) {
                pat |= Stroke::from_keys([key]).bits();
            }
        }
        symbols.push((pat, row));
    }
    Ok(Tables { starter, starter_bits, symbols })
}

const LEFT: [&str; 7] = ["S-", "T-", "K-", "P-", "W-", "H-", "R-"];
const PATTERN: [&str; 6] = ["-F", "-R", "-P", "-B", "-L", "-G"];

pub(crate) fn lookup_in(t: &Tables, stroke: Stroke) -> Option<String> {
    let bits = stroke.bits();
    if bits & (MASK_DZ | MASK_HASH_LEFT) != t.starter_bits {
        return None;
    }
    let pattern = bits & MASK_FRPBLG;
    let row = &t.symbols.iter().find(|(k, _)| *k == pattern)?.1;

    // Attachment method "space": A / O remove the space on the left / right.
    let attach_left = bits & BIT_A == 0;
    let attach_right = bits & BIT_O == 0;
    let capital = bits & BIT_STAR != 0;
    let variant = usize::from(bits & BIT_E != 0) + 2 * usize::from(bits & BIT_U != 0);
    let repeat = 1 + usize::from(bits & BIT_S != 0) + 2 * usize::from(bits & BIT_T != 0);

    let selection = row[variant].as_str();
    // Retro space commands are left bare so the spaces do not upset them.
    let retro = matches!(selection, "{*!}" | "{*?}");
    let mut output = String::with_capacity(selection.len() * repeat + 16);
    if !attach_left {
        output.push_str("{}");
    }
    if !retro {
        if attach_left {
            output.push_str("{^}");
        }
        output.push(' ');
    }
    for _ in 0..repeat {
        output.push_str(selection);
    }
    if !retro {
        output.push(' ');
        if attach_right {
            output.push_str("{^}");
        }
    }
    if !attach_right {
        output.push_str("{}");
    }
    if capital {
        output.push_str("{-|}");
    }
    Some(output)
}

/// Every stroke that can write something: the starter with any pattern,
/// vowels, star and repeat keys.
pub(super) fn strokes(t: &Tables) -> Vec<Stroke> {
    let starter = Stroke::parse(&t.starter).unwrap_or(Stroke::EMPTY);
    let rest = ["-F", "-R", "-P", "-B", "-L", "-G", "A-", "O-", "*", "-E", "-U", "-S", "-T"];
    (0u32..1 << rest.len())
        .map(|bits| starter.union(Stroke::from_keys(rest.iter().enumerate().filter(|(i, _)| bits & 1 << i != 0).map(|(_, k)| *k))))
        .collect()
}
