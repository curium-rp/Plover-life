//! The macOS form of the command dictionaries' word-editing and movement
//! keys (`search-engine.md` §7.1).
//!
//! The dictionaries are written for Windows and Linux: `PW*FP` is
//! `Ctrl+Backspace`, `STPH-RB` is `Ctrl+Left`. On a Mac those are
//! `⌥ Option+Backspace` and `⌥ Option+Left`. The files stay as they are;
//! on macOS the engine reads their entries in the Mac form, before the
//! user's own edits go on top, so a binding the user records is never
//! changed. Rule modules are left alone: their modifiers are picked on
//! purpose.

/// One press: its modifiers (lowercase, no `_l`/`_r`) and key.
type Press = (&'static [&'static str], &'static str);

/// Windows/Linux press → Mac press. Modifiers match as a set.
const MAP: &[(Press, Press)] = &[
    ((&["control"], "left"), (&["alt"], "Left")),
    ((&["control"], "right"), (&["alt"], "Right")),
    ((&["control", "shift"], "left"), (&["alt", "shift"], "Left")),
    ((&["control", "shift"], "right"), (&["alt", "shift"], "Right")),
    ((&["control"], "backspace"), (&["alt"], "BackSpace")),
    ((&["control"], "delete"), (&["alt"], "Delete")),
    ((&["control"], "home"), (&["super"], "Up")),
    ((&["control"], "end"), (&["super"], "Down")),
    ((&["control", "shift"], "home"), (&["super", "shift"], "Up")),
    ((&["control", "shift"], "end"), (&["super", "shift"], "Down")),
    ((&[], "home"), (&["super"], "Left")),
    ((&[], "end"), (&["super"], "Right")),
    ((&["shift"], "home"), (&["super", "shift"], "Left")),
    ((&["shift"], "end"), (&["super", "shift"], "Right")),
];

/// Whether the running OS is macOS, where [`mac_form`] applies.
pub const ON_MAC: bool = cfg!(target_os = "macos");

fn is_escaped(s: &str, pos: usize) -> bool {
    s[..pos].bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1
}

/// A translation with its key combos in the Mac form, or `None` when it
/// has none to change: `{#Control_L(Left)}{^}` → `{#Alt_L(Left)}{^}`.
pub fn mac_form(translation: &str) -> Option<String> {
    if !translation.contains("{#") {
        return None;
    }
    let mut out = String::with_capacity(translation.len());
    let mut rest = translation;
    let mut changed = false;
    while let Some(start) = rest.find("{#") {
        if is_escaped(rest, start) {
            out.push_str(&rest[..start + 2]);
            rest = &rest[start + 2..];
            continue;
        }
        let Some(len) = rest[start..].find('}') else { break };
        out.push_str(&rest[..start + 2]);
        let combo = &rest[start + 2..start + len];
        match map_combo(combo) {
            Some(mac) => {
                out.push_str(&mac);
                changed = true;
            }
            None => out.push_str(combo),
        }
        out.push('}');
        rest = &rest[start + len + 1..];
    }
    out.push_str(rest);
    changed.then_some(out)
}

/// A loaded `.json` dictionary's entries in the Mac form (see [`mac_form`]).
pub fn to_mac(dictionary: &mut crate::dictionary::JsonDictionary) {
    let changed: Vec<(crate::dictionary::Outline, String)> = dictionary.iter().filter_map(|(o, t)| Some((o.into(), mac_form(t)?))).collect();
    for (outline, text) in changed {
        dictionary.set(outline, Some(text));
    }
}

/// A loaded `.modal` dictionary's entries in the Mac form (see [`mac_form`]).
pub fn to_mac_modal(dictionary: &mut crate::dictionary::ModalDictionary) {
    dictionary.map_translations(mac_form);
}

/// A combo's parts: a key, or a modifier holding other parts.
enum Part {
    Key(String),
    Held(String, Vec<Part>),
}

fn parse(text: &str) -> Option<Vec<Part>> {
    let mut stack: Vec<(String, Vec<Part>)> = vec![(String::new(), Vec::new())];
    let mut word = String::new();
    for c in text.chars() {
        match c {
            '(' => {
                stack.push((std::mem::take(&mut word), Vec::new()));
            }
            ')' => {
                if !word.is_empty() {
                    stack.last_mut()?.1.push(Part::Key(std::mem::take(&mut word)));
                }
                let (name, parts) = stack.pop()?;
                if stack.is_empty() || name.is_empty() {
                    return None;
                }
                stack.last_mut()?.1.push(Part::Held(name, parts));
            }
            c if c.is_whitespace() => {
                if !word.is_empty() {
                    stack.last_mut()?.1.push(Part::Key(std::mem::take(&mut word)));
                }
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() {
        stack.last_mut()?.1.push(Part::Key(word));
    }
    (stack.len() == 1).then(|| stack.pop().map(|(_, parts)| parts)).flatten()
}

fn write(parts: &[Part]) -> String {
    parts
        .iter()
        .map(|p| match p {
            Part::Key(k) => k.clone(),
            Part::Held(m, inner) => format!("{m}({})", write(inner)),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn modifier(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    let base = lower.strip_suffix("_l").or_else(|| lower.strip_suffix("_r")).unwrap_or(&lower);
    Some(match base {
        "control" | "ctrl" => "control",
        "alt" | "option" => "alt",
        "shift" => "shift",
        "super" | "command" | "windows" | "meta" => "super",
        _ => return None,
    })
}

/// A chain of modifiers down to one key (`Control_L(Shift_L(Left))`), as
/// its modifiers and key.
fn single(part: &Part) -> Option<(Vec<&'static str>, &str)> {
    match part {
        Part::Key(k) => Some((Vec::new(), k)),
        Part::Held(m, inner) => match inner.as_slice() {
            [one] => {
                let (mut mods, key) = single(one)?;
                mods.insert(0, modifier(m)?);
                Some((mods, key))
            }
            _ => None,
        },
    }
}

fn mac_part(part: &Part) -> Option<Part> {
    if let Some((mods, key)) = single(part) {
        let found = MAP.iter().find(|((from_mods, from_key), _)| {
            key.eq_ignore_ascii_case(from_key) && from_mods.len() == mods.len() && from_mods.iter().all(|m| mods.contains(m))
        });
        if let Some((_, (to_mods, to_key))) = found {
            let name = |m: &str| match m {
                "control" => "Control_L",
                "alt" => "Alt_L",
                "shift" => "Shift_L",
                _ => "Super_L",
            };
            return Some(to_mods.iter().rev().fold(Part::Key((*to_key).to_owned()), |inner, m| Part::Held(name(m).to_owned(), vec![inner])));
        }
        return None;
    }
    None
}

fn map_combo(combo: &str) -> Option<String> {
    let parts = parse(combo)?;
    let mut changed = false;
    let mapped: Vec<Part> = parts
        .into_iter()
        .map(|p| match mac_part(&p) {
            Some(mac) => {
                changed = true;
                mac
            }
            None => p,
        })
        .collect();
    changed.then(|| write(&mapped))
}
