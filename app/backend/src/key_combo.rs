//! Plover's key combo language: `{#Control_L(c)}`, `{#Shift_L(Home)}`,
//! `{#Return Return}` (ported from `key_combo.py`).
//!
//! [`parse`] turns a combo into key presses and releases by key name. The
//! `api` layer maps names to the OS's key codes.

use std::fmt;
use std::sync::OnceLock;

use crate::regex::{is_word_char, Regex};

/// Plover's `KEYNAME_TO_CHAR` (key_combo.py): key names that type a
/// character. Digits and `a`-`z` name themselves (see [`key_name_to_char`]).
pub const KEYNAME_TO_CHAR: &[(&str, char)] = &[
    ("aacute", 'á'),
    ("acircumflex", 'â'),
    ("acute", '´'),
    ("adiaeresis", 'ä'),
    ("ae", 'æ'),
    ("agrave", 'à'),
    ("ampersand", '&'),
    ("apostrophe", '\''),
    ("aring", 'å'),
    ("asciicircum", '^'),
    ("asciitilde", '~'),
    ("asterisk", '*'),
    ("at", '@'),
    ("atilde", 'ã'),
    ("backslash", '\\'),
    ("bar", '|'),
    ("braceleft", '{'),
    ("braceright", '}'),
    ("bracketleft", '['),
    ("bracketright", ']'),
    ("brokenbar", '¦'),
    ("ccedilla", 'ç'),
    ("cedilla", '¸'),
    ("cent", '¢'),
    ("clear", '\u{b}'),
    ("colon", ':'),
    ("comma", ','),
    ("copyright", '©'),
    ("currency", '¤'),
    ("degree", '°'),
    ("diaeresis", '¨'),
    ("division", '÷'),
    ("dollar", '$'),
    ("eacute", 'é'),
    ("ecircumflex", 'ê'),
    ("ediaeresis", 'ë'),
    ("egrave", 'è'),
    ("equal", '='),
    ("eth", 'ð'),
    ("exclam", '!'),
    ("exclamdown", '¡'),
    ("grave", '`'),
    ("greater", '>'),
    ("guillemotleft", '«'),
    ("guillemotright", '»'),
    ("hyphen", '\u{ad}'),
    ("iacute", 'í'),
    ("icircumflex", 'î'),
    ("idiaeresis", 'ï'),
    ("igrave", 'ì'),
    ("less", '<'),
    ("macron", '¯'),
    ("masculine", 'º'),
    ("minus", '-'),
    ("mu", 'µ'),
    ("multiply", '×'),
    ("nobreakspace", '\u{a0}'),
    ("notsign", '¬'),
    ("ntilde", 'ñ'),
    ("numbersign", '#'),
    ("oacute", 'ó'),
    ("ocircumflex", 'ô'),
    ("odiaeresis", 'ö'),
    ("ograve", 'ò'),
    ("onehalf", '½'),
    ("onequarter", '¼'),
    ("onesuperior", '¹'),
    ("ooblique", 'Ø'),
    ("ordfeminine", 'ª'),
    ("oslash", 'ø'),
    ("otilde", 'õ'),
    ("paragraph", '¶'),
    ("parenleft", '('),
    ("parenright", ')'),
    ("percent", '%'),
    ("period", '.'),
    ("periodcentered", '·'),
    ("plus", '+'),
    ("plusminus", '±'),
    ("question", '?'),
    ("questiondown", '¿'),
    ("quotedbl", '"'),
    ("quoteleft", '`'),
    ("quoteright", '\''),
    ("registered", '®'),
    ("return", '\u{d}'),
    ("section", '§'),
    ("semicolon", ';'),
    ("slash", '/'),
    ("space", ' '),
    ("ssharp", 'ß'),
    ("sterling", '£'),
    ("tab", '\u{9}'),
    ("thorn", 'þ'),
    ("threequarters", '¾'),
    ("threesuperior", '³'),
    ("twosuperior", '²'),
    ("uacute", 'ú'),
    ("ucircumflex", 'û'),
    ("udiaeresis", 'ü'),
    ("ugrave", 'ù'),
    ("underscore", '_'),
    ("yacute", 'ý'),
    ("ydiaeresis", 'ÿ'),
    ("yen", '¥'),
];

/// The character a key name types, if it types one.
pub fn key_name_to_char(name: &str) -> Option<char> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && (c.is_ascii_digit() || c.is_ascii_lowercase()) {
            return Some(c);
        }
    KEYNAME_TO_CHAR.iter().find(|(n, _)| *n == name).map(|(_, c)| *c)
}

/// The key name that types a character, if there is one.
pub fn char_to_key_name(c: char) -> Option<&'static str> {
    const DIGITS_AND_LETTERS: &str = "0123456789abcdefghijklmnopqrstuvwxyz";
    if let Some(i) = DIGITS_AND_LETTERS.find(c) {
        return Some(&DIGITS_AND_LETTERS[i..i + 1]);
    }
    // Plover builds this map from KEYNAME_TO_CHAR, so the last name wins.
    KEYNAME_TO_CHAR.iter().rev().find(|(_, ch)| *ch == c).map(|(n, _)| *n)
}

/// A key going down (`true`) or up.
pub type KeyEvent<K> = (K, bool);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComboError {
    /// Bad syntax: an invalid character or unbalanced parentheses.
    Syntax(String),
    /// An unknown key, or a key pressed twice.
    Value(String),
}

impl fmt::Display for ComboError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ComboError::Syntax(m) | ComboError::Value(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for ComboError {}

fn split_rx() -> &'static Regex {
    static RX: OnceLock<Regex> = OnceLock::new();
    RX.get_or_init(|| Regex::new(r"(\s+|(?:\w+(?:\s*\()?)|.)").unwrap())
}

/// Parses a combo. `key_code` maps a lowercase key name to a key code, or
/// `None` for an unknown key.
pub fn parse<K: Clone + PartialEq>(combo: &str, mut key_code: impl FnMut(&str) -> Option<K>) -> Result<Vec<KeyEvent<K>>, ComboError> {
    let mut events = Vec::new();
    let mut down: Vec<K> = Vec::new();
    let mut count = 0;
    let error = |token: &str, count: usize, details: &str| {
        let before: String = combo.chars().take(count).collect();
        let after: String = combo.chars().skip(count + token.chars().count()).collect();
        format!("{details} in \"{before}[{token}]{after}\"")
    };
    let tokens: Vec<String> = split_rx().split(combo, 0).into_iter().flatten().filter(|t| !t.is_empty()).collect();
    let mut last_token = String::new();
    for token in tokens {
        if token.chars().all(char::is_whitespace) {
        } else if token.chars().next().is_some_and(is_word_char) {
            let (name, release) = match token.strip_suffix('(') {
                Some(name) => (name.trim_end().to_lowercase(), false),
                None => (token.to_lowercase(), true),
            };
            let Some(code) = key_code(&name) else {
                return Err(ComboError::Value(error(&token, count, "unknown key")));
            };
            if down.contains(&code) {
                return Err(ComboError::Value(error(&token, count, &format!("key \"{name}\" already pressed"))));
            }
            events.push((code.clone(), true));
            if release {
                events.push((code, false));
            } else {
                down.push(code);
            }
        } else if token == ")" {
            let Some(code) = down.pop() else {
                return Err(ComboError::Syntax(error(&token, count, "unbalanced \")\"")));
            };
            events.push((code, false));
        } else {
            return Err(ComboError::Syntax(error(&token, count, &format!("invalid character \"{token}\""))));
        }
        count += token.chars().count();
        last_token = token;
    }
    if !down.is_empty() {
        return Err(ComboError::Syntax(error(&last_token, count.saturating_sub(last_token.chars().count()), "unbalanced \"(\"")));
    }
    Ok(events)
}
