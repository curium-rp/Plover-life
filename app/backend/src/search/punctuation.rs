//! Text as Advanced Search compares it (FalcoType's `text.js` and the
//! Strict mode of `punctuation.js`): whitespace runs are one space, an
//! in-word ’ is ', and length counts graphemes, with no crate (§11).

/// The text to look an entry up by: lower case, one space between words,
/// curly apostrophes and quotes as plain ones.
pub fn fold_key(text: &str) -> String {
    canonical(text).to_lowercase()
}

/// The text as typed text is compared: trimmed, one space between words,
/// curly apostrophes as plain ones (Côte d’Ivoire is Côte d'Ivoire).
pub fn canonical(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(word.chars().filter(|c| !matches!(c, '\u{200B}'..='\u{200D}' | '\u{FEFF}')).map(plain));
    }
    out
}

fn plain(c: char) -> char {
    match c {
        '’' | '‘' => '\'',
        _ => c,
    }
}

/// Graphemes, near enough: a combining mark, a joiner or a variation
/// selector stays with the character before it.
pub fn graphemes(text: &str) -> usize {
    let mut count = 0;
    let mut join = false;
    for c in text.chars() {
        let extends = matches!(c, '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{20D0}'..='\u{20FF}' | '\u{FE00}'..='\u{FE0F}' | '\u{1F3FB}'..='\u{1F3FF}' | '\u{E0020}'..='\u{E007F}');
        if c == '\u{200D}' {
            join = true;
            continue;
        }
        if !extends && !join {
            count += 1;
        }
        join = false;
    }
    count
}

/// A letter that starts a sentence-case capital: the text's first letter.
pub fn capital_first(text: &str) -> bool {
    text.chars().next().is_some_and(char::is_uppercase)
}

/// The first letter in lower case: "Cat" → "cat".
pub fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Every letter in capitals, at least two of them: "OK".
pub fn all_caps(text: &str) -> bool {
    text.chars().filter(|c| c.is_alphabetic()).count() > 1 && !text.chars().any(char::is_lowercase)
}

/// Letters only, one space between words: a plain word or phrase.
pub fn is_letters(text: &str) -> bool {
    !text.is_empty() && text.split(' ').all(|w| !w.is_empty() && w.chars().all(char::is_alphabetic))
}
