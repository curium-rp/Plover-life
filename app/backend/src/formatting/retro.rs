//! Reading back what has been written: past actions, text fragments and
//! words, last first (Plover's `RetroFormatter`).

use super::{char_len, drop_last_in_place, take_last, word_iter, Action, ActionData};
use crate::translation::Translation;

/// Zero-allocation scanner matching Plover's `fragment_rx` (`\s*[^\s]+\s*|^\s*$`).
/// Yields each fragment slice in left-to-right order.
fn for_each_fragment<'a>(s: &'a str, mut f: impl FnMut(&'a str)) {
    let mut chars = s.char_indices().peekable();
    // Consume leading whitespace.
    while chars.peek().is_some_and(|&(_, c)| c.is_whitespace()) {
        chars.next();
    }
    if chars.peek().is_none() {
        // Whole string is empty or whitespace: matches `^\s*$`.
        f(s);
        return;
    }
    let mut start = 0usize;
    loop {
        // Consume `[^\s]+`.
        while chars.peek().is_some_and(|&(_, c)| !c.is_whitespace()) {
            chars.next();
        }
        // Consume trailing `\s*`.
        while chars.peek().is_some_and(|&(_, c)| c.is_whitespace()) {
            chars.next();
        }
        let end = chars.peek().map_or(s.len(), |&(i, _)| i);
        f(&s[start..end]);
        if end == s.len() {
            break;
        }
        start = end;
    }
}

pub struct RetroFormatter<'a> {
    previous: &'a [Translation],
    pending: &'a [Action],
}

impl<'a> RetroFormatter<'a> {
    pub fn new(previous: &'a [Translation]) -> RetroFormatter<'a> {
        RetroFormatter { previous, pending: &[] }
    }

    pub(crate) fn with_pending(previous: &'a [Translation], pending: &'a [Action]) -> RetroFormatter<'a> {
        RetroFormatter { previous, pending }
    }

    /// Past actions, last first.
    pub fn last_actions(&self) -> impl Iterator<Item = &'a ActionData> {
        let pending = self.pending.iter().rev();
        let previous = self.previous.iter().rev().flat_map(|t| t.formatting.iter().rev());
        pending.chain(previous).map(Action::data)
    }

    /// Yields text fragments (non-space characters plus the spaces after them),
    /// last first, stopping as soon as `on_fragment` returns `false`.
    fn visit_fragments(&self, mut on_fragment: impl FnMut(&str) -> bool) {
        let mut replace = 0usize;
        let mut next_action: Option<&ActionData> = None;
        let mut current = String::new();
        let mut combined = String::new();
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for action in self.last_actions() {
            let mut part_len = 0usize;
            combined.clear();
            if let Some(t) = action.text.as_deref() {
                combined.push_str(t);
            }
            if let Some(next) = next_action
                && next.text.is_some()
                && !next.prev_attach
            {
                combined.push_str(&next.space_char);
            }
            if replace > 0 {
                let len = char_len(&combined);
                if len > replace {
                    drop_last_in_place(&mut combined, replace);
                    replace = 0;
                    part_len = combined.len();
                } else {
                    replace -= len;
                    combined.clear();
                }
            } else {
                part_len = combined.len();
            }
            if part_len > 0 {
                combined.push_str(&current);
                spans.clear();
                let base = combined.as_ptr() as usize;
                for_each_fragment(&combined, |frag| {
                    let s = frag.as_ptr() as usize - base;
                    spans.push((s, s + frag.len()));
                });
                if let Some((&(fs, fe), rest)) = spans.split_first() {
                    for &(rs, re) in rest.iter().rev() {
                        if !on_fragment(&combined[rs..re]) {
                            return;
                        }
                    }
                    current.clear();
                    current.push_str(&combined[fs..fe]);
                }
            }
            replace += char_len(&action.prev_replace);
            next_action = Some(action);
        }
        // Python: "".isspace() is false, so an empty fragment is yielded too.
        if current.is_empty() || !current.chars().all(char::is_whitespace) {
            on_fragment(current.trim_start());
        }
    }

    /// Text fragments (non-space characters plus the spaces after them),
    /// last first.
    pub fn last_fragments(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.visit_fragments(|frag| {
            out.push(frag.to_owned());
            true
        });
        out
    }

    /// The last `count` fragments, in reading order (Plover's `RetroFormatter.last_fragments(count)`).
    pub fn last_n_fragments(&self, count: usize) -> Vec<String> {
        if count == 0 {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(count);
        self.visit_fragments(|frag| {
            out.push(frag.to_owned());
            out.len() < count
        });
        out.reverse();
        out
    }

    /// The last `count` words, in reading order. Unless `strip`, each word
    /// keeps the spaces after it.
    pub fn last_words(&self, count: usize, strip: bool) -> Vec<String> {
        if count == 0 {
            return Vec::new();
        }
        let mut words = Vec::with_capacity(count);
        let mut frag_spans: Vec<(usize, usize)> = Vec::new();
        self.visit_fragments(|fragment| {
            frag_spans.clear();
            let base = fragment.as_ptr() as usize;
            for w in word_iter(fragment) {
                let s = w.as_ptr() as usize - base;
                frag_spans.push((s, s + w.len()));
            }
            for &(s, e) in frag_spans.iter().rev() {
                let word = &fragment[s..e];
                words.push(if strip { word.trim_end().to_owned() } else { word.to_owned() });
                if words.len() == count {
                    return false;
                }
            }
            true
        });
        words.reverse();
        words
    }

    /// The last `size` characters.
    pub fn last_text(&self, size: usize) -> String {
        if size == 0 {
            return String::new();
        }
        let mut pieces: Vec<String> = Vec::new();
        let mut total_chars = 0usize;
        self.visit_fragments(|fragment| {
            total_chars += char_len(fragment);
            pieces.push(fragment.to_owned());
            total_chars < size
        });
        if pieces.len() == 1 {
            return take_last(&pieces[0], size);
        }
        let total_bytes: usize = pieces.iter().map(String::len).sum();
        let mut text = String::with_capacity(total_bytes);
        for p in pieces.iter().rev() {
            text.push_str(p);
        }
        take_last(&text, size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regex::Regex;

    #[test]
    fn fragment_scanner_matches_regex() {
        let rx = Regex::new(r"\s*[^\s]+\s*|^\s*$").unwrap();
        for s in ["", "   ", "hello", " hello ", "hello world", "  a  b  c  ", "\t\nfoo\nbar\t", "café  naïve "] {
            let mut fast = Vec::new();
            for_each_fragment(s, |f| fast.push(f.to_owned()));
            assert_eq!(fast, rx.find_all(s), "fragments of {s:?}");
        }
    }
}
