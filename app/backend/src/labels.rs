//! What a command or shortcut does, in words (`search-engine.md` §5.3):
//! `{PLOVER:TOGGLE}` is "Toggle steno output", `{^}{#control(c)}{^}` is
//! "Ctrl+C". Normal search, Dictionaries and Advanced Search show and find
//! commands by these labels. The names follow FalcoType's `command-notes.js`.

use crate::formatting::meta::parse_meta;
use crate::key_combo::key_name_to_char;

/// One piece of a translation: a `{meta}` (its body) or text between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part<'a> {
    Meta(&'a str),
    Text(&'a str),
}

/// Splits a translation into metas and text, as Plover's formatter does
/// (`\{` and `\}` are braces in text). `None` when a brace isn't closed.
pub fn parts(translation: &str) -> Option<Vec<Part<'_>>> {
    let bytes = translation.as_bytes();
    let mut parts = Vec::new();
    let (mut i, mut start) = (0, 0);
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if matches!(bytes.get(i + 1), Some(b'{' | b'}')) => i += 2,
            b'{' => {
                if start < i {
                    parts.push(Part::Text(&translation[start..i]));
                }
                let mut j = i + 1;
                loop {
                    match bytes.get(j)? {
                        b'\\' if matches!(bytes.get(j + 1), Some(b'{' | b'}')) => j += 2,
                        b'}' => break,
                        b'{' => return None,
                        _ => j += 1,
                    }
                }
                parts.push(Part::Meta(&translation[i + 1..j]));
                i = j + 1;
                start = i;
            }
            b'}' => return None,
            _ => i += 1,
        }
    }
    if start < bytes.len() {
        parts.push(Part::Text(&translation[start..]));
    }
    Some(parts)
}

/// The commands a command dictionary's "Add command" offers
/// (`search-engine.md` §7.3), each shown by its label.
pub const COMMON_COMMANDS: &[&str] = &[
    "{PLOVER:TOGGLE}",
    "{PLOVER:SUSPEND}",
    "{PLOVER:RESUME}",
    "{PLOVER:ADD_TRANSLATION}",
    "{PLOVER:LOOKUP}",
    "{PLOVER:SUGGESTIONS}",
    "{PLOVER:FOCUS}",
    "{PLOVER:CONFIGURE}",
    "{PLOVER:QUIT}",
    "{^
}{^}{-|}",
    "{^
^}",
    "{^

^}{-|}",
    "{^ ^}",
    "{^}",
    "{}",
    "{-|}",
    "{>}",
    "{<}",
    "{*-|}",
    "{*>}",
    "{*<}",
    "{*?}",
    "{*!}",
    "{*+}",
    "{*}",
    "{MODE:CAPS}",
    "{MODE:LOWER}",
    "{MODE:TITLE}",
    "{MODE:CAMEL}",
    "{MODE:SNAKE}",
    "{MODE:RESET}",
    "=undo",
    "=repeat_last_translation",
];

/// A macro (`=undo`, `=repeat_last_translation`), by Plover's macro names.
pub fn macro_label(translation: &str) -> Option<String> {
    let body = translation.strip_prefix('=')?;
    let name = body.split(':').next().unwrap_or(body);
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    Some(match name {
        "undo" => "Undo last stroke".into(),
        "repeat_last_stroke" => "Repeat last stroke".into(),
        "repeat_last_translation" => "Repeat last translation".into(),
        "repeat_last_fragment" => "Repeat last fragment".into(),
        "retro_toggle_asterisk" => "Toggle asterisk on last stroke".into(),
        "retro_delete_space" => "Delete the last space".into(),
        "retro_insert_space" => "Insert a space before the last word".into(),
        other => sentence(other),
    })
}

/// Formatting controls with no `:name:` form: Plover reads these itself.
pub fn control_label(body: &str) -> Option<&'static str> {
    Some(match body {
        "-|" => "Capitalize the next word",
        ">" => "Lowercase the next letter",
        "<" => "Uppercase the next word",
        "*-|" => "Capitalize the last word",
        "*>" => "Lowercase the last letter",
        "*<" => "Uppercase the last word",
        "*+" => "Repeat last stroke",
        "*" => "Toggle asterisk on last stroke",
        "*?" => "Insert a space before the last word",
        "*!" => "Delete the last space",
        "$" => "End the word",
        _ => return None,
    })
}

/// A meta that does something rather than write text: a Plover command, a
/// mode, a case or a retro command. `None` for affixes, punctuation and
/// key combos.
pub fn meta_label(body: &str) -> Option<String> {
    if let Some(label) = control_label(body) {
        return Some(label.into());
    }
    let (name, arg) = parse_meta(body)?;
    Some(match name.as_str() {
        "command" => plover_command(&arg),
        "mode" => mode(&arg),
        "case" | "retro_case" => {
            let retro = name == "retro_case";
            match (arg.to_ascii_lowercase().as_str(), retro) {
                ("cap_first_word", false) => "Capitalize the next word".into(),
                ("upper_first_word", false) => "Uppercase the next word".into(),
                ("lower_first_char", false) => "Lowercase the next letter".into(),
                ("cap_first_word", true) => "Capitalize the last word".into(),
                ("upper_first_word", true) => "Uppercase the last word".into(),
                ("lower_first_char", true) => "Lowercase the last letter".into(),
                (other, _) => format!("{} {}", if retro { "Retro case:" } else { "Case:" }, other.replace('_', " ")),
            }
        }
        "retro_currency" => "Format the last number as currency".into(),
        "word_end" => "End the word".into(),
        "if_next_matches" => "Depends on the next word".into(),
        "attach" | "carry_capitalize" | "glue" | "comma" | "stop" | "key_combo" => return None,
        other => {
            let arg = if arg.is_empty() { String::new() } else { format!(": {arg}") };
            format!("{}{arg}", sentence(other))
        }
    })
}

fn plover_command(arg: &str) -> String {
    let name = arg.split(':').next().unwrap_or(arg).to_ascii_uppercase();
    let label = match name.as_str() {
        "TOGGLE" => "Toggle steno output",
        "SUSPEND" => "Stop steno output",
        "RESUME" => "Start steno output",
        "ADD_TRANSLATION" => "Add a translation",
        "LOOKUP" => "Look up a translation",
        "SUGGESTIONS" => "Show suggestions",
        "CONFIGURE" => "Open settings",
        "FOCUS" => "Show the main window",
        "QUIT" => "Quit",
        "SET_CONFIG" => "Change a setting",
        "TOGGLE_DICT" => "Turn a dictionary on or off",
        "SOLO_DICT" => "Use one dictionary only",
        "END_SOLO_DICT" => "Use all dictionaries again",
        _ => return format!("Plover command: {}", sentence(&name.to_ascii_lowercase())),
    };
    label.into()
}

fn mode(arg: &str) -> String {
    let (name, value) = arg.split_once(':').unwrap_or((arg, ""));
    match name.to_ascii_uppercase().as_str() {
        "CAPS" => "Caps mode on".into(),
        "LOWER" => "Lowercase mode on".into(),
        "TITLE" => "Title case mode on".into(),
        "CAMEL" => "Camel case mode on".into(),
        "SNAKE" => "Snake case mode on".into(),
        "RESET" => "Reset modes".into(),
        "RESET_CASE" => "Reset case mode".into(),
        "RESET_SPACE" => "Reset space mode".into(),
        "SET_SPACE" => format!("Space mode: \"{value}\""),
        other => format!("Mode: {}", other.to_ascii_lowercase().replace('_', " ")),
    }
}

/// `retro_insert_space` → "Retro insert space".
fn sentence(name: &str) -> String {
    let words = name.replace('_', " ");
    let mut chars = words.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

// ---------- key combos ----------

/// A key combo's label: `control(shift(t))` is "Ctrl+Shift+T", `Alt_L(Tab
/// Tab)` is "Alt+Tab Tab", an empty combo is "No key".
pub fn combo_label(combo: &str) -> String {
    let keys = split_keys(combo.trim());
    if keys.is_empty() {
        return "No key".into();
    }
    keys.iter().map(|k| key_label(k)).collect::<Vec<_>>().join(" ")
}

/// Labels for several key combos in a row: `Left`, `Left`, `Left` is "Left ×3".
pub fn combos_label(combos: &[&str]) -> String {
    let labels: Vec<String> = combos.iter().map(|c| combo_label(c)).collect();
    if labels.len() > 1 && labels.iter().all(|l| *l == labels[0]) {
        return format!("{} ×{}", labels[0], labels.len());
    }
    labels.join(", ")
}

/// The keys of a combo at the top level: `a b(c d)` is `a`, `b(c d)`.
fn split_keys(combo: &str) -> Vec<&str> {
    let (mut keys, mut depth, mut start) = (Vec::new(), 0i32, 0);
    for (i, c) in combo.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if c.is_whitespace() && depth == 0 => {
                if start < i {
                    keys.push(&combo[start..i]);
                }
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    if start < combo.len() {
        keys.push(&combo[start..]);
    }
    keys
}

fn key_label(key: &str) -> String {
    if let Some((name, inner)) = key.split_once('(') {
        let inner = inner.strip_suffix(')').unwrap_or(inner).trim();
        let held = modifier(name).map_or_else(|| name_label(name), str::to_owned);
        if inner.is_empty() {
            return held;
        }
        return format!("{held}+{}", split_keys(inner).iter().map(|k| key_label(k)).collect::<Vec<_>>().join(" "));
    }
    modifier(key).map_or_else(|| name_label(key), str::to_owned)
}

/// The OS's name for the super key.
const SUPER: &str = if cfg!(windows) {
    "Win"
} else if cfg!(target_os = "macos") {
    "Cmd"
} else {
    "Super"
};

/// Alt is Option on a Mac, and Return is Return (as `keycaps.js` shows them).
const ALT: &str = if cfg!(target_os = "macos") { "Option" } else { "Alt" };
const RETURN: &str = if cfg!(target_os = "macos") { "Return" } else { "Enter" };

fn modifier(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    let base = lower.strip_suffix("_l").or_else(|| lower.strip_suffix("_r")).unwrap_or(&lower);
    Some(match base {
        "control" | "ctrl" => "Ctrl",
        "alt" | "option" => ALT,
        "shift" => "Shift",
        "super" | "windows" | "command" | "meta" => SUPER,
        _ => return None,
    })
}

fn name_label(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let named = match lower.as_str() {
        "return" | "enter" => RETURN,
        "kp_enter" => "Enter",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "tab" => "Tab",
        "escape" => "Esc",
        "space" => "Space",
        "up" => "Up",
        "down" => "Down",
        "left" => "Left",
        "right" => "Right",
        "page_up" | "prior" => "Page Up",
        "page_down" | "next" => "Page Down",
        "home" => "Home",
        "end" => "End",
        "insert" => "Insert",
        "print" => "Print Screen",
        "menu" => "Menu",
        "caps_lock" => "Caps Lock",
        "num_lock" => "Num Lock",
        "scroll_lock" => "Scroll Lock",
        "audioplay" => "Play",
        "audiopause" => "Pause",
        "audiostop" => "Stop",
        "audioprev" => "Previous track",
        "audionext" => "Next track",
        "audiomute" => "Mute",
        "audiolowervolume" => "Volume down",
        "audioraisevolume" => "Volume up",
        "eject" => "Eject",
        _ => "",
    };
    if !named.is_empty() {
        return named.into();
    }
    if let Some(n) = lower.strip_prefix("kp_") {
        let n = match n {
            "add" => "+",
            "subtract" => "-",
            "multiply" => "*",
            "divide" => "/",
            "decimal" => ".",
            n => n,
        };
        return format!("Num {n}");
    }
    if lower.len() > 1 && lower.starts_with('f') && lower[1..].bytes().all(|b| b.is_ascii_digit()) {
        return lower.to_ascii_uppercase();
    }
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => c.to_uppercase().collect(),
        _ => match key_name_to_char(name).or_else(|| key_name_to_char(&lower)) {
            Some(c) if !c.is_whitespace() => c.to_string(),
            _ => sentence(&lower),
        },
    }
}
