//! Reading back what has been written: past actions, text fragments and
//! words, last first (Plover's `RetroFormatter`).

use std::sync::OnceLock;

use super::{char_len, drop_last, take_last, word_rx, Action, ActionData};
use crate::regex::Regex;
use crate::translation::Translation;

fn fragment_rx() -> &'static Regex {
    static RX: OnceLock<Regex> = OnceLock::new();
    RX.get_or_init(|| Regex::new(r"\s*[^\s]+\s*|^\s*$").unwrap())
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

    /// Text fragments (non-space characters plus the spaces after them),
    /// last first.
    pub fn last_fragments(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut replace = 0usize;
        let mut next_action: Option<&ActionData> = None;
        let mut current = String::new();
        for action in self.last_actions() {
            let mut part = action.text.clone().unwrap_or_default();
            if let Some(next) = next_action
                && next.text.is_some() && !next.prev_attach {
                    part.push_str(&next.space_char);
                }
            if replace > 0 {
                let len = char_len(&part);
                if len > replace {
                    part = drop_last(&part, replace);
                    replace = 0;
                } else {
                    replace -= len;
                    part.clear();
                }
            }
            if !part.is_empty() {
                let fragments = fragment_rx().find_all(&(part + &current));
                if let Some((first, rest)) = fragments.split_first() {
                    out.extend(rest.iter().rev().cloned());
                    current = first.clone();
                }
            }
            replace += char_len(&action.prev_replace);
            next_action = Some(action);
        }
        // Python: "".isspace() is false, so an empty fragment is yielded too.
        if current.is_empty() || !current.chars().all(char::is_whitespace) {
            out.push(current.trim_start().to_owned());
        }
        out
    }

    /// The last `count` fragments, in reading order (Plover's `RetroFormatter.last_fragments(count)`).
    pub fn last_n_fragments(&self, count: usize) -> Vec<String> {
        if count == 0 {
            return Vec::new();
        }
        let mut out: Vec<String> = self.last_fragments().into_iter().take(count).collect();
        out.reverse();
        out
    }

    /// The last `count` words, in reading order. Unless `strip`, each word
    /// keeps the spaces after it.
    pub fn last_words(&self, count: usize, strip: bool) -> Vec<String> {
        if count == 0 {
            return Vec::new();
        }
        let mut words = Vec::new();
        'outer: for fragment in self.last_fragments() {
            for word in word_rx().find_all(&fragment).into_iter().rev() {
                words.insert(0, if strip { word.trim_end().to_owned() } else { word });
                if words.len() == count {
                    break 'outer;
                }
            }
        }
        words
    }

    /// The last `size` characters.
    pub fn last_text(&self, size: usize) -> String {
        if size == 0 {
            return String::new();
        }
        let mut text = String::new();
        for fragment in self.last_fragments() {
            text = fragment + &text;
            if char_len(&text) >= size {
                break;
            }
        }
        take_last(&text, size)
    }
}
