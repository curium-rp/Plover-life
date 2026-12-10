//! The `.modal` dictionary format of the `plover_modal_dictionary` plugin
//! (Kaoffie, MIT), ported from its `dictionary.py`.
//!
//! A modal file has an `entry` table and a `dict` table (and optionally an
//! `exit` table). A stroke from `entry` turns the mode on; while it is on,
//! strokes are looked up in `dict` too, so `STPH-R` (left arrow) can be
//! followed by plain `-R`, `-R`, `-R`. The mode ends on the first stroke
//! `dict` does not have (`exit_on_mismatch`).
//!
//! The dictionary is stateful: [`Dictionary::stroke_done`] must be called
//! once after each stroke, as Plover's plugin hooks the `stroked` event.

use std::borrow::Cow;
use std::path::Path;

use super::{file_name, longest, read_entries, read_text, Dictionary, FastBuildHasher, FastMap, LoadError, Notation, Outline};
use crate::json;
use crate::stroke::Stroke;

/// The options at the top of a `.modal` file. Defaults match the plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModalOptions {
    /// While the mode is on, `entry` strokes are not looked up.
    pub exclude_entry: bool,
    /// A stroke `dict` does not have ends the mode.
    pub exit_on_mismatch: bool,
    /// A stroke that matches ends the mode.
    pub exit_on_match: bool,
    /// Lookups that Plover makes for a folded suffix (the stroke split into
    /// parts) are ignored.
    pub ignore_folding: bool,
}

impl Default for ModalOptions {
    fn default() -> Self {
        ModalOptions { exclude_entry: false, exit_on_mismatch: true, exit_on_match: false, ignore_folding: true }
    }
}

#[derive(Clone, Debug, Default)]
struct State {
    new_stroke: bool,
    current: Option<Stroke>,
    ignore: bool,
    activated: bool,
    dormant: bool,
    dormant_buffer: usize,
    to_activate: bool,
    to_deactivate: bool,
    matched: bool,
    matched_len: usize,
}

#[derive(Clone, Debug)]
pub struct ModalDictionary {
    name: String,
    options: ModalOptions,
    entry: FastMap<Outline, String>,
    dict: FastMap<Outline, String>,
    exit: FastMap<Outline, String>,
    longest_key: usize,
    has_prefix: bool,
    /// 64-bit bloom mask on last stroke of `entry` keys (8 bytes) for fast miss when inactive.
    entry_last_bloom: u64,
    invalid: usize,
    state: State,
}

#[inline]
fn stroke_bloom_bit(s: Stroke) -> u64 {
    1u64 << (((s.bits() as u64).wrapping_mul(0x517c_c1b7_2722_0a95) >> 58) & 63)
}

impl ModalDictionary {
    pub fn parse(name: &str, text: &str, notation: Notation) -> Result<ModalDictionary, json::Error> {
        let value = json::parse(text)?;
        let bad = |message| json::Error { line: 1, column: 1, message };
        if value.as_object().is_none() {
            return Err(bad("a modal dictionary must be a JSON object"));
        }
        let defaults = ModalOptions::default();
        let flag = |key: &str, default: bool| value.get(key).and_then(json::Value::as_bool).unwrap_or(default);
        let options = ModalOptions {
            exclude_entry: flag("exclude_entry", defaults.exclude_entry),
            exit_on_mismatch: flag("exit_on_mismatch", defaults.exit_on_mismatch),
            exit_on_match: flag("exit_on_match", defaults.exit_on_match),
            ignore_folding: flag("ignore_folding", defaults.ignore_folding),
        };
        let mut invalid = 0;
        let mut table = |key: &str| -> Result<FastMap<Outline, String>, json::Error> {
            match value.get(key) {
                None | Some(json::Value::Null) => Ok(FastMap::with_hasher(FastBuildHasher)),
                Some(json::Value::Object(pairs)) => {
                    let (t, n) = read_entries(pairs, notation);
                    invalid += n;
                    Ok(t)
                }
                // The plugin also accepts a path to another dictionary file here.
                Some(_) => Err(bad("modal tables given as a file path are not supported")),
            }
        };
        let entry = table("entry")?;
        let dict = table("dict")?;
        let exit = table("exit")?;
        let longest_key = longest(&entry).max(longest(&dict)).max(longest(&exit));
        let has_prefix = [&entry, &dict, &exit].iter().any(|t| t.keys().any(|k| k.first().is_some_and(|s| s.is_empty())));
        let mut entry_last_bloom = 0u64;
        for k in entry.keys() {
            if let Some(&last) = k.last() {
                entry_last_bloom |= stroke_bloom_bit(last);
            }
        }
        Ok(ModalDictionary {
            name: name.to_owned(),
            options,
            entry,
            dict,
            exit,
            longest_key,
            has_prefix,
            entry_last_bloom,
            invalid,
            state: State { new_stroke: true, ..State::default() },
        })
    }

    pub fn load(path: &Path, notation: Notation) -> Result<ModalDictionary, LoadError> {
        let text = read_text(path)?;
        ModalDictionary::parse(&file_name(path), &text, notation).map_err(|e| LoadError::Json(path.to_owned(), e))
    }

    pub fn options(&self) -> ModalOptions {
        self.options
    }

    /// True while the mode is on.
    pub fn is_active(&self) -> bool {
        self.state.activated
    }

    pub fn invalid_count(&self) -> usize {
        self.invalid
    }

    /// Turns the mode off and forgets every stroke seen.
    pub fn reset(&mut self) {
        self.state = State { new_stroke: true, ..State::default() };
    }

    /// Applies `f` to every translation in `entry`, `dict`, and `exit`.
    pub(crate) fn map_translations(&mut self, mut f: impl FnMut(&str) -> Option<String>) {
        for table in [&mut self.entry, &mut self.dict, &mut self.exit] {
            for value in table.values_mut() {
                if let Some(mapped) = f(value) {
                    *value = mapped;
                }
            }
        }
    }
}

impl Dictionary for ModalDictionary {
    fn name(&self) -> &str {
        &self.name
    }

    fn longest_key(&self) -> usize {
        self.longest_key
    }

    fn lookup(&mut self, key: &[Stroke]) -> Option<String> {
        self.lookup_str(key).map(Cow::into_owned)
    }

    fn lookup_str(&mut self, key: &[Stroke]) -> Option<Cow<'_, str>> {
        if key.len() > self.longest_key {
            return None;
        }
        let s = &mut self.state;
        if s.ignore || key.is_empty() {
            return None;
        }
        if s.new_stroke {
            s.new_stroke = false;
            s.current = key.last().copied();
        } else if key.last().copied() != s.current && self.options.ignore_folding {
            s.ignore = true;
            return None;
        }

        if s.activated || (s.dormant && key.len() > s.dormant_buffer) {
            let from_exit = self.exit.get(key);
            let output = from_exit.or_else(|| self.dict.get(key));
            if let Some(text) = output {
                if key.len() >= s.matched_len {
                    s.matched = true;
                    s.matched_len = key.len();
                    s.to_deactivate = from_exit.is_some();
                    if !s.activated {
                        s.to_activate = true;
                    }
                }
                return Some(Cow::Borrowed(text.as_str()));
            }
        }

        if (!s.activated || !self.options.exclude_entry)
            && (self.entry_last_bloom & stroke_bloom_bit(key[key.len() - 1])) != 0
            && let Some(text) = self.entry.get(key)
        {
            if key.len() >= s.matched_len {
                s.matched = true;
                s.matched_len = key.len();
                s.to_activate = true;
                s.to_deactivate = false;
            }
            return Some(Cow::Borrowed(text.as_str()));
        }
        None
    }

    #[inline]
    fn has_prefix(&self) -> bool {
        self.has_prefix
    }

    fn stroke_done(&mut self) {
        let o = self.options;
        let s = &mut self.state;
        if s.activated {
            if s.to_deactivate || (o.exit_on_mismatch && !s.matched) || (o.exit_on_match && s.matched) {
                s.activated = false;
                s.dormant = true;
                s.dormant_buffer = 1;
            }
        } else if s.to_activate {
            if !s.to_deactivate {
                s.activated = true;
            }
        } else if s.dormant {
            s.dormant_buffer += 1;
            if s.dormant_buffer >= self.longest_key {
                s.dormant = false;
                s.dormant_buffer = 0;
            }
        }
        s.new_stroke = true;
        s.current = None;
        s.ignore = false;
        s.to_activate = false;
        s.matched = false;
        s.matched_len = 0;
        s.to_deactivate = false;
    }

    fn restart_stroke(&mut self) {
        let s = &mut self.state;
        s.new_stroke = true;
        s.current = None;
        s.ignore = false;
        s.to_activate = false;
        s.matched = false;
        s.matched_len = 0;
        s.to_deactivate = false;
    }

    fn reset(&mut self) {
        ModalDictionary::reset(self);
    }

    fn peek_live(&self, key: &[Stroke]) -> Option<Cow<'_, str>> {
        if key.is_empty() || key.len() > self.longest_key {
            return None;
        }
        if self.state.activated
            && let Some(text) = self.exit.get(key).or_else(|| self.dict.get(key))
        {
            return Some(Cow::Borrowed(text));
        }
        if (!self.state.activated || !self.options.exclude_entry)
            && let Some(text) = self.entry.get(key)
        {
            return Some(Cow::Borrowed(text));
        }
        None
    }

    fn as_modal_mut(&mut self) -> Option<&mut ModalDictionary> {
        Some(self)
    }
}
