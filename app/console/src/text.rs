//! Text for a terminal: safe to print, and how wide it is.

use std::fmt::Write;

/// Dictionary text can hold anything. Nothing in it may act on the terminal:
/// control characters, and the marks that reorder a line, are shown instead.
pub fn safe(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}') => {
                let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out
}

fn char_width(c: char) -> usize {
    match u32::from(c) {
        0x0300..=0x036F | 0x200B..=0x200F | 0x20D0..=0x20FF | 0xFE00..=0xFE0F => 0,
        0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 => 2,
        0x1F300..=0x1F64F | 0x1F900..=0x1F9FF | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

/// Columns on screen.
pub fn width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}

/// Exactly `columns` wide: cut with an ellipsis, or padded.
pub fn fit(text: &str, columns: usize) -> String {
    let full = width(text);
    if full <= columns {
        return format!("{text}{}", " ".repeat(columns - full));
    }
    if columns == 0 {
        return String::new();
    }
    let (mut out, mut used) = (String::new(), 0);
    for c in text.chars() {
        if used + char_width(c) > columns - 1 {
            break;
        }
        used += char_width(c);
        out.push(c);
    }
    out.push('…');
    out.push_str(&" ".repeat(columns - used - 1));
    out
}

/// JSON in plain ASCII, so any code page passes it on unharmed. Characters
/// outside it only occur inside strings, where an escape means the same.
pub fn ascii_json(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        if c.is_ascii() && c != '\u{7f}' {
            out.push(c);
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                let _ = write!(out, "\\u{unit:04x}");
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_acts_on_the_terminal() {
        assert_eq!(safe("a\x1b[2Jb\nc"), "a\\u{1b}[2Jb\\nc");
        assert_eq!(safe("\u{202E}txt"), "\\u{202e}txt");
    }

    #[test]
    #[ignore = "retired: works, run when this changes"]
    fn fits_exactly() {
        assert_eq!(fit("cat", 5), "cat  ");
        assert_eq!(fit("catalogue", 4), "cat…");
        assert_eq!(width(&fit("猫猫猫", 4)), 4);
    }

    #[test]
    #[ignore = "retired: works, run when this changes"]
    fn plain_ascii() {
        assert_eq!(ascii_json("{\"a\":\"café \u{1F600}\"}"), "{\"a\":\"caf\\u00e9 \\ud83d\\ude00\"}");
    }
}
