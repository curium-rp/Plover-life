//! Abby's left-hand modifiers (`abby-left-hand-modifiers.py`), run over its
//! tables (`abby-left-hand-modifiers.json`).
//!
//! Two strokes: the first picks the modifiers (ctrl, alt, shift, super as a
//! left-hand shape), the second the key. The first stroke alone writes
//! nothing (`{#}`), so the pair can be stroked without side effects.


use super::{list, pairs, text, Stroke};
use crate::json::Value;

pub(crate) struct Tables {
    cancel: Stroke,
    /// First strokes. The index is the modifier bits: ctrl 1, alt 2, shift 4, super 8.
    modifiers: Vec<Stroke>,
    /// 64-bit bloom mask over `modifiers` (8 bytes) for 1-cycle fast miss.
    mod_bloom: u64,
    /// Second strokes.
    keys: Vec<(Stroke, String)>,
}

#[inline]
fn mod_bloom_bit(s: Stroke) -> u64 {
    1u64 << (((s.bits() as u64).wrapping_mul(0x517c_c1b7_2722_0a95) >> 58) & 63)
}

pub(crate) fn read(v: &Value) -> Result<Tables, String> {
    let raw_modifiers: Vec<String> = list(&v, "modifiers")?.iter().map(|m| m.as_str().map(str::to_owned).ok_or("modifiers: text")).collect::<Result<_, _>>()?;
    if raw_modifiers.len() != 16 {
        return Err("16 modifier strokes, one per set of modifiers".into());
    }
    let raw_keys: Vec<(String, String)> = pairs(&v, "keys")?.iter().map(|(k, v)| Ok((k.clone(), v.as_str().ok_or("keys: text")?.to_owned()))).collect::<Result<_, String>>()?;
    let raw_cancel = text(&v, "cancel")?;
    // Each is one stroke as Plover writes it, or it would never match.
    let stroke = |what: &str, s: &str| match Stroke::parse(s).filter(|p| !p.is_empty()) {
        Some(parsed) if parsed.to_outline() == s => Ok(parsed),
        _ => Err(format!("{what}: {s} is not one stroke as written (\"{}\")", Stroke::parse(s).map(|p| p.to_outline()).unwrap_or_default())),
    };
    let cancel = stroke("cancel", raw_cancel)?;
    let modifiers: Vec<Stroke> = raw_modifiers.iter().map(|m| stroke("modifiers", m)).collect::<Result<_, _>>()?;
    let mod_bloom = modifiers.iter().fold(0u64, |acc, &s| acc | mod_bloom_bit(s));
    let keys: Vec<(Stroke, String)> = raw_keys.into_iter().map(|(k, v)| Ok((stroke("keys", &k)?, v))).collect::<Result<_, String>>()?;
    Ok(Tables { cancel, modifiers, mod_bloom, keys })
}

pub(crate) fn lookup_in(t: &Tables, outline: &[Stroke]) -> Option<String> {
    let (first, second) = match outline {
        [first] => (*first, None),
        [first, second] => (*first, Some(*second)),
        _ => return None,
    };
    if t.mod_bloom & mod_bloom_bit(first) == 0 {
        return None;
    }
    let mods = t.modifiers.iter().position(|&m| m == first)?;
    let Some(second) = second else { return Some("{#}".into()) };
    if second == t.cancel {
        return Some("{#}".into());
    }
    let mut key = t.keys.iter().find(|(k, _)| *k == second)?.1.clone();
    for (bit, name) in [(8, "super_l"), (4, "shift_l"), (2, "alt_l"), (1, "control_l")] {
        if mods & bit != 0 {
            key = format!("{name}({key})");
        }
    }
    Some(format!("{{#{key}}}").replace("()", ""))
}

/// Every outline that writes something: each modifier stroke alone, with
/// each key, and with the cancel stroke.
pub(super) fn outlines(t: &Tables) -> Vec<Vec<Stroke>> {
    let mut all = Vec::new();
    for &first in &t.modifiers {
        all.push(vec![first]);
        for second in t.keys.iter().map(|(k, _)| *k).chain([t.cancel]) {
            all.push(vec![first, second]);
        }
    }
    all
}
