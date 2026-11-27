//! Emily's symbol dictionary (`emily-symbols.py`), run over its tables
//! (`emily-symbols.json`).
//!
//! `SKWH` starts every stroke. `-FRPBLG` picks the symbol, `-E`/`-U` the
//! variant, `A`/`O` attach to the left/right, `*` capitalises the next word
//! and `-S`/`-T` repeat the symbol 2 to 4 times.


use super::emily_modifiers::four;
use super::{letters, pairs, text, Stroke};
use crate::json::Value;

pub(crate) struct Tables {
    starter: String,
    /// Pattern → symbol for the variants `""`, `E`, `U`, `EU`.
    symbols: Vec<(String, Vec<String>)>,
}

pub(crate) fn read(v: &Value) -> Result<Tables, String> {
    let symbols: Vec<(String, Vec<String>)> = pairs(&v, "symbols")?.iter().map(|(k, v)| Ok((k.clone(), four(v)?))).collect::<Result<_, String>>()?;
    let starter = text(&v, "starter")?.to_owned();
    super::keys_in(&starter, "#STKPWHR").map_err(|k| format!("starter: {k} is not left-hand keys"))?;
    // An empty starter would take every stroke with no left hand.
    if starter.trim_start_matches('#').is_empty() {
        return Err("starter: one left-hand key at least".into());
    }
    for (k, _) in &symbols {
        super::keys_in(k, "FRPBLG").map_err(|k| format!("symbols: {k} is not in -FRPBLG"))?;
    }
    Ok(Tables { starter, symbols })
}

const LEFT: [&str; 7] = ["S-", "T-", "K-", "P-", "W-", "H-", "R-"];
const PATTERN: [&str; 6] = ["-F", "-R", "-P", "-B", "-L", "-G"];

pub(crate) fn lookup_in(t: &Tables, stroke: Stroke) -> Option<String> {
    if stroke.contains("-D") || stroke.contains("-Z") {
        return None;
    }
    let starter = format!("{}{}", if stroke.contains("#") { "#" } else { "" }, letters(stroke, &LEFT));
    if starter != t.starter {
        return None;
    }
    let pattern = letters(stroke, &PATTERN);
    let row = &t.symbols.iter().find(|(k, _)| *k == pattern)?.1;

    // Attachment method "space": A / O remove the space on the left / right.
    let attach_left = !stroke.contains("A-");
    let attach_right = !stroke.contains("O-");
    let capital = stroke.contains("*");
    let variant = usize::from(stroke.contains("-E")) + 2 * usize::from(stroke.contains("-U"));
    let repeat = 1 + usize::from(stroke.contains("-S")) + 2 * usize::from(stroke.contains("-T"));

    let selection = row[variant].as_str();
    let mut output = selection.repeat(repeat);
    // Retro space commands are left bare so the spaces do not upset them.
    let retro = matches!(selection, "{*!}" | "{*?}");
    if !retro {
        output = format!(" {output} ");
        if attach_left {
            output = format!("{{^}}{output}");
        }
        if attach_right {
            output.push_str("{^}");
        }
    }
    if !attach_left {
        output = format!("{{}}{output}");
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
