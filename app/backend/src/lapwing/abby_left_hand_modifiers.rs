//! Abby's left-hand modifiers (`abby-left-hand-modifiers.py`), run over its
//! tables (`abby-left-hand-modifiers.json`).
//!
//! Two strokes: the first picks the modifiers (ctrl, alt, shift, super as a
//! left-hand shape), the second the key. The first stroke alone writes
//! nothing (`{#}`), so the pair can be stroked without side effects.


use super::{list, pairs, text, Stroke};
use crate::json::Value;

pub(crate) struct Tables {
    cancel: String,
    /// First strokes. The index is the modifier bits: ctrl 1, alt 2, shift 4, super 8.
    modifiers: Vec<String>,
    /// Second strokes.
    keys: Vec<(String, String)>,
}

pub(crate) fn read(v: &Value) -> Result<Tables, String> {
    let modifiers: Vec<String> = list(&v, "modifiers")?.iter().map(|m| m.as_str().map(str::to_owned).ok_or("modifiers: text")).collect::<Result<_, _>>()?;
    if modifiers.len() != 16 {
        return Err("16 modifier strokes, one per set of modifiers".into());
    }
    let keys: Vec<(String, String)> = pairs(&v, "keys")?.iter().map(|(k, v)| Ok((k.clone(), v.as_str().ok_or("keys: text")?.to_owned()))).collect::<Result<_, String>>()?;
    let cancel = text(&v, "cancel")?.to_owned();
    // Each is one stroke as Plover writes it, or it would never match.
    let stroke = |what: &str, s: &str| match Stroke::parse(s).filter(|p| !p.is_empty()) {
        Some(parsed) if parsed.to_outline() == s => Ok(()),
        _ => Err(format!("{what}: {s} is not one stroke as written (\"{}\")", Stroke::parse(s).map(|p| p.to_outline()).unwrap_or_default())),
    };
    stroke("cancel", &cancel)?;
    for m in &modifiers {
        stroke("modifiers", m)?;
    }
    for (k, _) in &keys {
        stroke("keys", k)?;
    }
    Ok(Tables { cancel, modifiers, keys })
}

pub(crate) fn lookup_in(t: &Tables, outline: &[Stroke]) -> Option<String> {
    let (first, second) = match outline {
        [first] => (first, None),
        [first, second] => (first, Some(second)),
        _ => return None,
    };
    let first = first.to_outline();
    let mods = t.modifiers.iter().position(|m| *m == first)?;
    let Some(second) = second else { return Some("{#}".into()) };
    let second = second.to_outline();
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
    for first in t.modifiers.iter().filter_map(|m| Stroke::parse(m)) {
        all.push(vec![first]);
        for second in t.keys.iter().map(|(k, _)| k).chain([&t.cancel]).filter_map(|k| Stroke::parse(k)) {
            all.push(vec![first, second]);
        }
    }
    all
}
