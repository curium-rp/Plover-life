//! Hold-to-Move (`search-engine.md` §9): which translations may be sent
//! while keys are still held, and which repeat while held. Words,
//! punctuation and commands wait for every key to come up, as always.

use crate::labels::{parts, Part};

/// What holding a stroke may do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Motion {
    /// Sent only when every key is up.
    None,
    /// A key combo: sent when its right-hand keys are tapped while a
    /// starter stays held. Never repeats (`Ctrl+W`, `Alt+F4`, `Ctrl+V`).
    Tap,
    /// A safe editing key (arrows, Backspace, Delete, undo...): also
    /// repeats while held.
    Repeat,
}

/// Keys that repeat, as Plover names them, any case.
const SAFE: [&str; 13] =
    ["Left", "Right", "Up", "Down", "Page_Up", "Page_Down", "Prior", "Next", "BackSpace", "Delete", "space", "Tab", "Return"];

/// Modifiers a repeating key may carry.
const MODIFIERS: [&str; 9] = ["shift", "shift_l", "shift_r", "control", "control_l", "control_r", "alt", "alt_l", "alt_r"];

/// `{#Left}{^}` repeats, `{#control(w)}` is a tap, `cat` and
/// `{PLOVER:TOGGLE}` are neither.
pub fn motion(translation: &str) -> Motion {
    let trimmed = translation.trim();
    if trimmed.eq_ignore_ascii_case("=undo") || trimmed.eq_ignore_ascii_case("=undo:") {
        return Motion::Repeat;
    }
    let Some(parts) = parts(translation) else { return Motion::None };
    let mut combos = Vec::new();
    for part in parts {
        match part {
            Part::Meta(body) => {
                if let Some(combo) = body.strip_prefix('#').or_else(|| {
                    body.get(..11).filter(|p| p.eq_ignore_ascii_case(":key_combo:")).map(|_| &body[11..])
                }) {
                    combos.push(combo);
                } else if matches!(body, "^" | "^^" | "") {
                    // Attach marks around the combo: `{^}`, `{^^}`, and `{}`.
                } else {
                    return Motion::None;
                }
            }
            // Spaces around a combo are dropped when typed (Emily's
            // `{^} {#Up} {^}`).
            Part::Text(text) if text.chars().all(|c| c == ' ') => {}
            Part::Text(_) => return Motion::None,
        }
    }
    if combos.is_empty() {
        Motion::None
    } else if combos.iter().all(|c| repeats(c)) {
        Motion::Repeat
    } else {
        Motion::Tap
    }
}

/// `Left`, `shift(Left)` or `Control_L(BackSpace)`: safe keys, with only
/// Shift, Ctrl or Alt.
fn repeats(combo: &str) -> bool {
    let names: Vec<&str> = combo.split(|c: char| c == '(' || c == ')' || c.is_whitespace()).filter(|n| !n.is_empty()).collect();
    let is = |list: &[&str], name: &str| list.iter().any(|k| k.eq_ignore_ascii_case(name));
    names.iter().any(|n| is(&SAFE, n)) && names.iter().all(|n| is(&SAFE, n) || is(&MODIFIERS, n))
}
