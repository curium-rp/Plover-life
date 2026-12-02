//! Strokes to translations (Plover's `translation.py` and `plover/macro`).
//!
//! The translator keeps recent translations. Each new stroke is matched
//! greedily against the dictionaries, longest outline first, so a stroke can
//! replace the translations before it (`cat` then `catalogue`). The result is
//! a list of translations to undo and a list to do, which the formatter turns
//! into output.

use crate::dictionary::{DictionaryStack, Notation};
use crate::formatting::{Action, Formatter, Output, RetroFormatter};
use crate::orthography::Orthography;
use crate::stroke::Stroke;

/// Keys that may carry a suffix folded into the last stroke (`-Z -D -S -G`).
pub const SUFFIX_KEYS: [&str; 4] = ["-Z", "-D", "-S", "-G"];

/// The stroke that undoes when no dictionary defines it.
pub fn undo_stroke() -> Stroke {
    Stroke::from_keys(["*"])
}

/// Plover's "back" for undo with nothing left to undo.
pub const BACK_STRING: &str = if cfg!(target_os = "macos") {
    "{#Alt_L(BackSpace)}{^}"
} else {
    "{#Control_L(BackSpace)}{^}"
};

/// Strokes and what they translated to.
#[derive(Clone, Debug)]
pub struct Translation {
    pub strokes: Vec<Stroke>,
    /// `None` when no dictionary has the outline: the raw steno is written.
    pub english: Option<String>,
    /// Translations this one replaced; undoing it puts them back.
    pub replaced: Vec<Translation>,
    /// The actions the formatter made for it.
    pub formatting: Vec<Action>,
    pub is_retrospective_command: bool,
    /// The caller's id of the stroke that made it. Its `strokes` don't say:
    /// they can be joined, toggled, or a retrospective command's alone.
    made_by: u64,
    /// The strokes a retrospective toggle took into this one.
    toggled: Vec<u64>,
}

impl PartialEq for Translation {
    fn eq(&self, other: &Self) -> bool {
        self.strokes == other.strokes && self.english == other.english
    }
}

impl Translation {
    pub fn new(strokes: Vec<Stroke>, english: Option<String>) -> Translation {
        Translation { strokes, english, replaced: Vec::new(), formatting: Vec::new(), is_retrospective_command: false, made_by: 0, toggled: Vec::new() }
    }

    pub fn len(&self) -> usize {
        self.strokes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.strokes.is_empty()
    }

    /// The caller's id of the stroke that created this translation.
    pub fn made_by(&self) -> u64 {
        self.made_by
    }

    /// Whether undoing this translation changes what was written.
    pub fn has_undo(&self) -> bool {
        if self.formatting.is_empty() || !self.replaced.is_empty() {
            return true;
        }
        self.formatting.iter().any(|a| a.data().text.as_deref().is_some_and(|t| !t.is_empty()) || !a.data().prev_replace.is_empty())
    }
}

/// Recent translations (Plover's `_State`).
#[derive(Clone, Debug, Default)]
pub struct State {
    pub translations: Vec<Translation>,
    /// The newest translation that no longer fits; kept as context.
    pub tail: Option<Translation>,
}

impl State {
    fn restrict_size(&mut self, n: usize) {
        let mut strokes = 0;
        let mut keep = 0;
        for t in self.translations.iter().rev() {
            strokes += t.len();
            keep += 1;
            if strokes >= n {
                break;
            }
        }
        let drop = self.translations.len() - keep;
        if drop > 0 {
            self.tail = Some(self.translations[drop - 1].clone());
            self.translations.drain(..drop);
        }
    }
}

#[derive(Clone, Copy)]
enum Macro {
    Undo,
    RepeatLastStroke,
    RepeatLastTranslation(usize),
    RepeatLastWord(usize),
    RepeatLastFragment(usize),
    RepeatLastCharacter(usize),
    RetroToggleAsterisk,
    RetroDeleteSpace,
    RetroInsertSpace,
    /// Macro syntax with an unknown name, or arguments to a macro that takes
    /// none. Plover raises an error and the stroke does nothing.
    Invalid,
}

fn repeat_count(cmdline: &str) -> usize {
    cmdline
        .split(',')
        .next()
        .and_then(|s| s.trim().parse::<isize>().ok())
        .map_or(1, |n| n.max(0) as usize)
}

fn macro_for(mapping: Option<&str>, stroke: Stroke) -> Option<Macro> {
    let Some(mapping) = mapping else {
        return (stroke == undo_stroke()).then_some(Macro::Undo);
    };
    let (name, cmdline) = match mapping {
        "{*}" => ("retro_toggle_asterisk", ""),
        "{*!}" => ("retro_delete_space", ""),
        "{*?}" => ("retro_insert_space", ""),
        "{*+}" => ("repeat_last_stroke", ""),
        m => {
            // Plover's `=\w+(:|$)`: `=name` or `=name:cmdline`.
            let rest = m.strip_prefix('=')?;
            let end = rest.find(|c: char| !crate::regex::is_word_char(c)).unwrap_or(rest.len());
            if end == 0 {
                return None;
            }
            let after = &rest[end..];
            if !(after.is_empty() || after == "\n" || after.starts_with(':')) {
                return None;
            }
            (&rest[..end], after.strip_prefix(':').unwrap_or(""))
        }
    };
    // Plover's plugin registry ignores case.
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "repeat_last_translation" => return Some(Macro::RepeatLastTranslation(repeat_count(cmdline))),
        "repeat_last_word" => return Some(Macro::RepeatLastWord(repeat_count(cmdline))),
        "repeat_last_fragment" => return Some(Macro::RepeatLastFragment(repeat_count(cmdline))),
        "repeat_last_character" => return Some(Macro::RepeatLastCharacter(repeat_count(cmdline))),
        _ => {}
    }
    let found = match lower.as_str() {
        "undo" => Macro::Undo,
        "repeat_last_stroke" => Macro::RepeatLastStroke,
        "retro_toggle_asterisk" | "retrospective_toggle_asterisk" => Macro::RetroToggleAsterisk,
        "retro_delete_space" | "retrospective_delete_space" => Macro::RetroDeleteSpace,
        "retro_insert_space" | "retrospective_insert_space" => Macro::RetroInsertSpace,
        _ => return Some(Macro::Invalid),
    };
    Some(if cmdline.is_empty() { found } else { Macro::Invalid })
}

/// The translator plus the formatter: strokes in, output out.
pub struct Translator {
    pub dictionary: DictionaryStack,
    pub formatter: Formatter,
    pub orthography: std::sync::Arc<Orthography>,
    pub notation: Notation,
    state: State,
    undo_length: usize,
    to_undo: Vec<Translation>,
    to_do: usize,
    output: Vec<Output>,
    /// The caller's id of the stroke being translated.
    id: u64,
    toggled: Vec<u64>,
    undid: Option<Vec<u64>>,
}

impl Translator {
    pub fn new(dictionary: DictionaryStack, orthography: std::sync::Arc<Orthography>, notation: Notation) -> Translator {
        Translator {
            dictionary,
            formatter: Formatter::new(),
            orthography,
            notation,
            state: State::default(),
            undo_length: 0,
            to_undo: Vec::new(),
            to_do: 0,
            output: Vec::new(),
            id: 0,
            toggled: Vec::new(),
            undid: None,
        }
    }

    /// At least this many strokes stay undoable (Plover's `undo_levels`).
    pub fn set_min_undo_length(&mut self, n: usize) {
        self.undo_length = n;
        self.resize();
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn set_state(&mut self, state: State) {
        self.state = state;
    }

    pub fn clear_state(&mut self) {
        self.state = State::default();
    }

    /// Translates one stroke and returns what to send.
    pub fn translate(&mut self, stroke: Stroke) -> Vec<Output> {
        self.translate_as(0, stroke)
    }

    /// The same, for a stroke the caller numbers, so [`undid`](Self::undid)
    /// can name it later.
    pub fn translate_as(&mut self, id: u64, stroke: Stroke) -> Vec<Output> {
        self.id = id;
        self.toggled.clear();
        self.undid = None;
        self.translate_stroke(stroke);
        self.flush(Vec::new());
        self.dictionary.stroke_done();
        std::mem::take(&mut self.output)
    }

    /// The strokes the last one took back if it was an undo, else `None`.
    /// Empty when there was nothing in the history to take back.
    pub fn undid(&self) -> Option<&[u64]> {
        self.undid.as_deref()
    }

    fn resize(&mut self) {
        let n = self.dictionary.longest_key().max(self.undo_length);
        self.state.restrict_size(n);
    }

    fn flush(&mut self, extra: Vec<Translation>) {
        let undo = std::mem::take(&mut self.to_undo);
        let to_do = std::mem::take(&mut self.to_do);
        let len = self.state.translations.len();
        let split = len - to_do;
        let mut extra = extra;
        if !undo.is_empty() || to_do > 0 || !extra.is_empty() {
            let (prev, todo) = self.state.translations.split_at_mut(split);
            let prev: &mut [Translation] = if prev.is_empty() {
                match &mut self.state.tail {
                    Some(t) => std::slice::from_mut(t),
                    None => &mut [],
                }
            } else {
                prev
            };
            let mut todo: Vec<&mut Translation> = todo.iter_mut().chain(extra.iter_mut()).collect();
            let out = self.formatter.format(&undo, &mut todo, prev, &self.orthography, self.notation);
            self.output.extend(out);
        }
        self.resize();
    }

    fn lookup_strokes(&mut self, strokes: &[Stroke]) -> Option<String> {
        self.dictionary.lookup(strokes)
    }

    fn lookup_with_suffix(&mut self, strokes: &[Stroke], suffixes: &[(Stroke, String)]) -> Option<String> {
        if suffixes.is_empty() {
            return self.lookup_strokes(strokes);
        }
        for (suffix_stroke, suffix_mapping) in suffixes {
            let mut main = strokes.to_vec();
            let last = main.last_mut()?;
            *last = Stroke::from_bits(last.bits() & !suffix_stroke.bits());
            if let Some(m) = self.lookup_strokes(&main) {
                return Some(format!("{m} {suffix_mapping}"));
            }
        }
        None
    }

    fn involved_suffixes(&mut self, stroke: Stroke) -> Vec<(Stroke, String)> {
        let mut out = Vec::new();
        for key in SUFFIX_KEYS {
            let suffix = Stroke::from_keys([key]);
            if stroke.bits() & suffix.bits() != suffix.bits() {
                continue;
            }
            if let Some(m) = self.lookup_strokes(&[suffix]) {
                out.push((suffix, m));
            }
        }
        out
    }

    /// A lookup that also tries folded suffixes (used by retro insert space).
    pub fn lookup(&mut self, strokes: &[Stroke], suffix: bool) -> Option<String> {
        if let Some(r) = self.lookup_strokes(strokes) {
            return Some(r);
        }
        if !suffix {
            return None;
        }
        let suffixes = self.involved_suffixes(*strokes.last()?);
        if suffixes.is_empty() {
            return None;
        }
        self.lookup_with_suffix(strokes, &suffixes)
    }

    fn previous_word_is_finished(last: &[Translation]) -> bool {
        match last.last().and_then(|t| t.formatting.last()) {
            Some(a) => a.data().word_is_finished,
            None => true,
        }
    }

    fn lookup_with_prefix(&mut self, max_len: usize, last_finished: bool, strokes: &[Stroke], suffixes: &[(Stroke, String)]) -> Option<String> {
        if strokes.len() < max_len && last_finished {
            let mut with_prefix = vec![Stroke::EMPTY];
            with_prefix.extend_from_slice(strokes);
            if let Some(m) = self.lookup_with_suffix(&with_prefix, suffixes) {
                return Some(m);
            }
        }
        if strokes.len() <= max_len {
            return self.lookup_with_suffix(strokes, suffixes);
        }
        None
    }

    fn translate_stroke(&mut self, stroke: Stroke) {
        let max_len = self.dictionary.longest_key();
        let finished = Self::previous_word_is_finished(&self.state.translations);
        let mapping = self.lookup_with_prefix(max_len, finished, &[stroke], &[]);
        if let Some(m) = macro_for(mapping.as_deref(), stroke) {
            self.run_macro(m, stroke);
            return;
        }
        let t = match self.find_longest_match(2, max_len, stroke, false) {
            Some(t) => t,
            None => match mapping {
                Some(m) => Translation::new(vec![stroke], Some(m)),
                None => self.find_longest_match(1, max_len, stroke, true).unwrap_or_else(|| Translation::new(vec![stroke], None)),
            },
        };
        self.translate_translation(t);
    }

    fn translate_translation(&mut self, mut t: Translation) {
        t.made_by = self.id;
        t.toggled = std::mem::take(&mut self.toggled);
        self.undo(t.replaced.len());
        self.do_(vec![t]);
    }

    fn untranslate_translation(&mut self, t: &Translation) {
        self.undo(1);
        self.do_(t.replaced.clone());
    }

    /// Takes back the latest `count` translations.
    fn undo(&mut self, count: usize) {
        for _ in 0..count {
            let popped = self.state.translations.pop().expect("undo past the start of history");
            if self.to_do > 0 {
                self.to_do -= 1;
            } else {
                self.to_undo.insert(0, popped);
            }
        }
    }

    fn do_(&mut self, translations: Vec<Translation>) {
        self.to_do += translations.len();
        self.state.translations.extend(translations);
    }

    fn find_longest_match(&mut self, min_len: usize, max_len: usize, stroke: Stroke, with_suffixes: bool) -> Option<Translation> {
        let suffixes = if with_suffixes {
            let s = self.involved_suffixes(stroke);
            if s.is_empty() {
                return None;
            }
            s
        } else {
            Vec::new()
        };
        // How many of the latest translations the new stroke can join.
        let mut num_strokes = 1;
        let mut count = 0;
        for t in self.state.translations.iter().rev() {
            num_strokes += t.len();
            if num_strokes > max_len {
                break;
            }
            count += 1;
        }
        let len = self.state.translations.len();
        let start = len - count;
        // The history is only copied for the candidate that matches.
        for i in start..=len {
            let mut strokes: Vec<Stroke> = self.state.translations[i..].iter().flat_map(|t| t.strokes.iter().copied()).collect();
            strokes.push(stroke);
            if strokes.len() < min_len {
                continue;
            }
            // Plover passes only the joinable translations before this
            // candidate, so the longest candidate counts as a word start.
            let finished = Self::previous_word_is_finished(&self.state.translations[start..i]);
            if let Some(m) = self.lookup_with_prefix(max_len, finished, &strokes, &suffixes) {
                let mut t = Translation::new(strokes, Some(m));
                t.replaced = self.state.translations[i..].to_vec();
                return Some(t);
            }
        }
        None
    }

    // ------------------------------------------------------------ macros

    fn run_macro(&mut self, m: Macro, stroke: Stroke) {
        match m {
            Macro::Undo => self.macro_undo(stroke),
            Macro::RepeatLastStroke => {
                if let Some(last) = self.state.translations.last().and_then(|t| t.strokes.last()).copied() {
                    self.dictionary.restart_stroke();
                    self.translate_stroke(last);
                }
            }
            Macro::RepeatLastTranslation(count) => {
                if count == 0 || self.state.translations.is_empty() {
                    return;
                }
                let start = self.state.translations.len().saturating_sub(count);
                let repeated: Vec<Translation> = self.state.translations[start..]
                    .iter()
                    .map(|t| Translation::new(t.strokes.clone(), t.english.clone()))
                    .collect();
                for t in repeated {
                    self.translate_translation(t);
                }
            }
            Macro::RepeatLastWord(count) => {
                if count == 0 || self.state.translations.is_empty() {
                    return;
                }
                let words = RetroFormatter::new(&self.state.translations).last_words(count, false);
                for word in words {
                    self.translate_translation(Translation::new(vec![stroke], Some(word)));
                }
            }
            Macro::RepeatLastFragment(count) => {
                if count == 0 || self.state.translations.is_empty() {
                    return;
                }
                let fragments = RetroFormatter::new(&self.state.translations).last_n_fragments(count);
                for fragment in fragments {
                    self.translate_translation(Translation::new(vec![stroke], Some(fragment)));
                }
            }
            Macro::RepeatLastCharacter(count) => {
                if count == 0 || self.state.translations.is_empty() {
                    return;
                }
                let text = RetroFormatter::new(&self.state.translations).last_text(count);
                self.translate_translation(Translation::new(vec![stroke], Some(text)));
            }
            Macro::RetroToggleAsterisk => {
                let Some(t) = self.state.translations.last().cloned() else { return };
                self.untranslate_translation(&t);
                // Undoing what comes next takes these strokes back too.
                self.toggled.extend(t.toggled);
                self.toggled.push(t.made_by);
                let last = *t.strokes.last().unwrap();
                let star = Stroke::from_keys(["*"]);
                self.dictionary.restart_stroke();
                self.translate_stroke(Stroke::from_bits(last.bits() ^ star.bits()));
            }
            Macro::RetroDeleteSpace => self.macro_delete_space(stroke),
            Macro::RetroInsertSpace => self.macro_insert_space(stroke),
            Macro::Invalid => {}
        }
    }

    fn macro_undo(&mut self, stroke: Stroke) {
        let mut undid = std::mem::take(&mut self.toggled);
        // Plover walks the history with a reversed() iterator while it
        // changes; this follows the same indexes.
        let mut index = self.state.translations.len() as isize - 1;
        while index >= 0 && (index as usize) < self.state.translations.len() {
            let t = self.state.translations[index as usize].clone();
            self.untranslate_translation(&t);
            undid.push(t.made_by);
            undid.extend_from_slice(&t.toggled);
            if t.has_undo() {
                self.undid = Some(undid);
                return;
            }
            index -= 1;
        }
        self.undid = Some(undid);
        // Nothing left to undo: delete the last word instead, without
        // keeping it in the history.
        self.flush(vec![Translation::new(vec![stroke], Some(BACK_STRING.into()))]);
    }

    fn macro_delete_space(&mut self, stroke: Stroke) {
        let n = self.state.translations.len();
        if n < 2 {
            return;
        }
        let replaced = self.state.translations[n - 2..].to_vec();
        if replaced[1].is_retrospective_command {
            return;
        }
        let mut english = Vec::new();
        for t in &replaced {
            if let Some(e) = &t.english {
                english.push(e.clone());
            } else if t.strokes.len() == 1 {
                let raw = self.notation.write(t.strokes[0]).replacen('-', "", 1);
                if !raw.is_empty() && raw.chars().all(|c| c.is_ascii_digit()) {
                    english.push(format!("{{&{raw}}}"));
                }
            }
        }
        if english.len() > 1 {
            let mut t = Translation::new(vec![stroke], Some(english.join("{^~|^}")));
            t.replaced = replaced;
            t.is_retrospective_command = true;
            self.translate_translation(t);
        }
    }

    fn macro_insert_space(&mut self, stroke: Stroke) {
        let Some(replaced) = self.state.translations.last().cloned() else { return };
        if replaced.is_retrospective_command {
            return;
        }
        let Some(&lookup_stroke) = replaced.strokes.last() else { return };
        let mut english: Vec<String> = replaced
            .replaced
            .iter()
            .map(|t| t.english.clone().filter(|e| !e.is_empty()).unwrap_or_else(|| self.notation.write_outline(&t.strokes)))
            .collect();
        if !english.is_empty() {
            let last = self.lookup(&[lookup_stroke], true).filter(|e| !e.is_empty()).unwrap_or_else(|| self.notation.write(lookup_stroke));
            english.push(last);
            let mut t = Translation::new(vec![stroke], Some(english.join(" ")));
            t.replaced = vec![replaced];
            t.is_retrospective_command = true;
            self.translate_translation(t);
        }
    }
}
