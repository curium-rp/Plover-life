//! Strokes to translations (Plover's `translation.py` and `plover/macro`).
//!
//! The translator keeps recent translations. Each new stroke is matched
//! greedily against the dictionaries, longest outline first, so a stroke can
//! replace the translations before it (`cat` then `catalogue`). The result is
//! a list of translations to undo and a list to do, which the formatter turns
//! into output.

use crate::dictionary::{DictionaryStack, Notation, Outline};
use crate::formatting::{Actions, Formatter, Output, RetroFormatter};
use crate::orthography::Orthography;
use crate::stroke::Stroke;

/// Keys that may carry a suffix folded into the last stroke (`-Z -D -S -G`).
pub const SUFFIX_KEYS: [&str; 4] = ["-Z", "-D", "-S", "-G"];
const SUFFIX_STROKES: [Stroke; 4] = [Stroke::SUFFIX_Z, Stroke::SUFFIX_D, Stroke::SUFFIX_S, Stroke::SUFFIX_G];
const ALL_SUFFIX_BITS: u32 =
    Stroke::SUFFIX_Z.bits() | Stroke::SUFFIX_D.bits() | Stroke::SUFFIX_S.bits() | Stroke::SUFFIX_G.bits();

/// The stroke that undoes when no dictionary defines it.
#[inline]
pub const fn undo_stroke() -> Stroke {
    Stroke::STAR
}

/// Plover's "back" for undo with nothing left to undo.
pub const BACK_STRING: &str = if cfg!(target_os = "macos") {
    "{#Alt_L(BackSpace)}{^}"
} else {
    "{#Control_L(BackSpace)}{^}"
};

/// Strokes and what they translated to.
#[derive(Clone, Debug, Default)]
pub struct Translation {
    pub strokes: Outline,
    /// `None` when no dictionary has the outline: the raw steno is written.
    pub english: Option<String>,
    /// Translations this one replaced; undoing it puts them back.
    pub replaced: Vec<Translation>,
    /// The actions the formatter made for it.
    pub formatting: Actions,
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
    pub fn new(strokes: impl Into<Outline>, english: Option<String>) -> Translation {
        Translation {
            strokes: strokes.into(),
            english,
            replaced: Vec::new(),
            formatting: Actions::Empty,
            is_retrospective_command: false,
            made_by: 0,
            toggled: Vec::new(),
        }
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
    translations: Vec<Translation>,
    /// Index of the oldest live translation in `translations`; compacted in
    /// batches to avoid memmoving ~100 translations on every single stroke.
    head: usize,
    /// The newest translation that no longer fits; kept as context.
    pub tail: Option<Translation>,
}

impl State {
    #[inline]
    pub fn translations(&self) -> &[Translation] {
        &self.translations[self.head..]
    }

    #[inline]
    pub fn translations_mut(&mut self) -> &mut [Translation] {
        &mut self.translations[self.head..]
    }

    #[inline]
    fn len(&self) -> usize {
        self.translations.len() - self.head
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self.head == self.translations.len()
    }

    #[inline]
    fn push(&mut self, t: Translation) {
        self.translations.push(t);
    }

    #[inline]
    fn extend(&mut self, ts: Vec<Translation>) {
        self.translations.extend(ts);
    }

    #[inline]
    fn pop(&mut self) -> Option<Translation> {
        if self.head < self.translations.len() {
            self.translations.pop()
        } else {
            None
        }
    }

    fn restrict_size(&mut self, n: usize) {
        let live = &self.translations[self.head..];
        let mut strokes = 0;
        let mut keep = 0;
        for t in live.iter().rev() {
            strokes += t.len();
            keep += 1;
            if strokes >= n {
                break;
            }
        }
        let drop = live.len() - keep;
        if drop > 0 {
            let new_head = self.head + drop;
            // Free dropped slots promptly and keep the newest dropped one as `tail`.
            for slot in &mut self.translations[self.head..new_head - 1] {
                *slot = Translation::default();
            }
            self.tail = Some(std::mem::take(&mut self.translations[new_head - 1]));
            self.head = new_head;
            if self.head >= 64 {
                self.translations.drain(..self.head);
                self.head = 0;
            }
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
        return (stroke == Stroke::STAR).then_some(Macro::Undo);
    };
    let first = *mapping.as_bytes().first()?;
    if first != b'{' && first != b'=' {
        return None;
    }
    let (name, cmdline) = match mapping {
        "{*}" => return Some(Macro::RetroToggleAsterisk),
        "{*!}" => return Some(Macro::RetroDeleteSpace),
        "{*?}" => return Some(Macro::RetroInsertSpace),
        "{*+}" => return Some(Macro::RepeatLastStroke),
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
    if name.eq_ignore_ascii_case("repeat_last_translation") {
        return Some(Macro::RepeatLastTranslation(repeat_count(cmdline)));
    }
    if name.eq_ignore_ascii_case("repeat_last_word") {
        return Some(Macro::RepeatLastWord(repeat_count(cmdline)));
    }
    if name.eq_ignore_ascii_case("repeat_last_fragment") {
        return Some(Macro::RepeatLastFragment(repeat_count(cmdline)));
    }
    if name.eq_ignore_ascii_case("repeat_last_character") {
        return Some(Macro::RepeatLastCharacter(repeat_count(cmdline)));
    }
    let found = if name.eq_ignore_ascii_case("undo") {
        Macro::Undo
    } else if name.eq_ignore_ascii_case("repeat_last_stroke") {
        Macro::RepeatLastStroke
    } else if name.eq_ignore_ascii_case("retro_toggle_asterisk") || name.eq_ignore_ascii_case("retrospective_toggle_asterisk") {
        Macro::RetroToggleAsterisk
    } else if name.eq_ignore_ascii_case("retro_delete_space") || name.eq_ignore_ascii_case("retrospective_delete_space") {
        Macro::RetroDeleteSpace
    } else if name.eq_ignore_ascii_case("retro_insert_space") || name.eq_ignore_ascii_case("retrospective_insert_space") {
        Macro::RetroInsertSpace
    } else {
        return Some(Macro::Invalid);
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
        self.state.translations.clear();
        self.state.head = 0;
        self.state.tail = None;
    }

    /// Translates one stroke and returns what to send.
    pub fn translate(&mut self, stroke: Stroke) -> Vec<Output> {
        self.translate_as(0, stroke)
    }

    /// The same, for a stroke the caller numbers, so [`undid`](Self::undid)
    /// can name it later.
    pub fn translate_as(&mut self, id: u64, stroke: Stroke) -> Vec<Output> {
        self.translate_as_internal(id, stroke);
        std::mem::take(&mut self.output)
    }

    /// Translates one stroke into `buf` (reusing its capacity across strokes).
    pub(crate) fn translate_as_into(&mut self, id: u64, stroke: Stroke, buf: &mut Vec<Output>) {
        self.translate_as_internal(id, stroke);
        buf.clear();
        std::mem::swap(&mut self.output, buf);
    }

    #[inline]
    fn translate_as_internal(&mut self, id: u64, stroke: Stroke) {
        self.output.clear();
        self.id = id;
        self.toggled.clear();
        self.undid = None;
        self.translate_stroke(stroke);
        self.flush(Vec::new());
        self.dictionary.stroke_done();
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

    fn flush(&mut self, mut extra: Vec<Translation>) {
        let undo = std::mem::take(&mut self.to_undo);
        let to_do = std::mem::take(&mut self.to_do);
        let len = self.state.len();
        let split = len - to_do;
        if !undo.is_empty() || to_do > 0 || !extra.is_empty() {
            let head = self.state.head;
            let (prev, todo) = self.state.translations[head..].split_at_mut(split);
            let prev: &mut [Translation] = if prev.is_empty() {
                match &mut self.state.tail {
                    Some(t) => std::slice::from_mut(t),
                    None => &mut [],
                }
            } else {
                prev
            };
            if extra.is_empty() {
                self.formatter.format_slice(&undo, todo, prev, &self.orthography, self.notation, &mut self.output);
            } else {
                let mut todo_refs: Vec<&mut Translation> = todo.iter_mut().chain(extra.iter_mut()).collect();
                let out = self.formatter.format(&undo, &mut todo_refs, prev, &self.orthography, self.notation);
                self.output.extend(out);
            }
        }
        self.resize();
    }

    /// Stack-allocated list of up to 4 folded suffixes present on a stroke.
    fn involved_suffixes(&mut self, stroke: Stroke, max_len: usize) -> (usize, [(Stroke, String); 4]) {
        let mut items: [(Stroke, String); 4] = Default::default();
        if stroke.bits() & ALL_SUFFIX_BITS == 0 {
            return (0, items);
        }
        let mut len = 0usize;
        for suffix in SUFFIX_STROKES {
            if stroke.bits() & suffix.bits() == 0 {
                continue;
            }
            if let Some(m) = self.dictionary.lookup_str_with_max(&[suffix], max_len) {
                items[len] = (suffix, m.into_owned());
                len += 1;
            }
        }
        (len, items)
    }

    fn lookup_slice_with_suffix(
        &mut self,
        max_len: usize,
        buf: &mut [Stroke],
        suffixes: &[(Stroke, String)],
    ) -> Option<String> {
        if suffixes.is_empty() {
            return self.dictionary.lookup_str_with_max(buf, max_len).map(|s| s.into_owned());
        }
        let last_idx = buf.len().checked_sub(1)?;
        let orig = buf[last_idx];
        for (suffix_stroke, suffix_mapping) in suffixes {
            buf[last_idx] = Stroke::from_bits(orig.bits() & !suffix_stroke.bits());
            let hit = self.dictionary.lookup_str_with_max(buf, max_len).map(|m| {
                let mut out = String::with_capacity(m.len() + 1 + suffix_mapping.len());
                out.push_str(&m);
                out.push(' ');
                out.push_str(suffix_mapping);
                out
            });
            buf[last_idx] = orig;
            if hit.is_some() {
                return hit;
            }
        }
        None
    }

    /// A lookup that also tries folded suffixes (used by retro insert space).
    pub fn lookup(&mut self, strokes: &[Stroke], suffix: bool) -> Option<String> {
        let max_len = self.dictionary.longest_key();
        if let Some(r) = self.dictionary.lookup_str_with_max(strokes, max_len) {
            return Some(r.into_owned());
        }
        if !suffix {
            return None;
        }
        let (slen, sitems) = self.involved_suffixes(*strokes.last()?, max_len);
        if slen == 0 {
            return None;
        }
        let mut buf = strokes.to_vec();
        self.lookup_slice_with_suffix(max_len, &mut buf, &sitems[..slen])
    }

    #[inline]
    fn previous_word_is_finished(last: &[Translation]) -> bool {
        match last.last().and_then(|t| t.formatting.last()) {
            Some(a) => a.data().word_is_finished,
            None => true,
        }
    }

    #[inline]
    fn lookup_in_buf(
        &mut self,
        max_len: usize,
        has_prefix: bool,
        last_finished: bool,
        buf: &mut [Stroke],
        off: usize,
        end: usize,
        suffixes: &[(Stroke, String)],
    ) -> Option<String> {
        let cand_len = end - off;
        if has_prefix && cand_len < max_len && last_finished {
            let saved = buf[off - 1];
            buf[off - 1] = Stroke::EMPTY;
            let hit = self.lookup_slice_with_suffix(max_len, &mut buf[off - 1..end], suffixes);
            buf[off - 1] = saved;
            if hit.is_some() {
                return hit;
            }
        }
        if cand_len <= max_len {
            return self.lookup_slice_with_suffix(max_len, &mut buf[off..end], suffixes);
        }
        None
    }

    fn translate_stroke(&mut self, stroke: Stroke) {
        let max_len = self.dictionary.longest_key();
        let has_prefix = self.dictionary.has_prefix();
        let finished = Self::previous_word_is_finished(self.state.translations());
        let mut single = [Stroke::EMPTY, stroke];
        let mapping = self.lookup_in_buf(max_len, has_prefix, finished, &mut single, 1, 2, &[]);
        if let Some(m) = macro_for(mapping.as_deref(), stroke) {
            self.run_macro(m, stroke);
            return;
        }
        let t = match self.find_longest_match(2, max_len, has_prefix, stroke, false) {
            Some(t) => t,
            None => match mapping {
                Some(m) => Translation::new([stroke], Some(m)),
                None => self.find_longest_match(1, max_len, has_prefix, stroke, true).unwrap_or_else(|| Translation::new([stroke], None)),
            },
        };
        self.translate_translation(t);
    }

    fn translate_translation(&mut self, mut t: Translation) {
        t.made_by = self.id;
        t.toggled = std::mem::take(&mut self.toggled);
        self.undo(t.replaced.len());
        self.do_one(t);
    }

    fn untranslate_translation(&mut self, t: &Translation) {
        self.undo(1);
        self.do_(t.replaced.clone());
    }

    /// Takes back the latest `count` translations.
    fn undo(&mut self, count: usize) {
        for _ in 0..count {
            let popped = self.state.pop().expect("undo past the start of history");
            if self.to_do > 0 {
                self.to_do -= 1;
            } else {
                self.to_undo.insert(0, popped);
            }
        }
    }

    #[inline]
    fn do_one(&mut self, translation: Translation) {
        self.to_do += 1;
        self.state.push(translation);
    }

    fn do_(&mut self, translations: Vec<Translation>) {
        self.to_do += translations.len();
        self.state.extend(translations);
    }

    fn find_longest_match(&mut self, min_len: usize, max_len: usize, has_prefix: bool, stroke: Stroke, with_suffixes: bool) -> Option<Translation> {
        let (slen, sitems) = if with_suffixes {
            let s = self.involved_suffixes(stroke, max_len);
            if s.0 == 0 {
                return None;
            }
            s
        } else {
            (0, Default::default())
        };
        let suffixes = &sitems[..slen];
        // How many of the latest translations the new stroke can join.
        let mut total_strokes = 1usize;
        let mut count = 0usize;
        for t in self.state.translations().iter().rev() {
            let next = total_strokes + t.len();
            if next > max_len {
                break;
            }
            total_strokes = next;
            count += 1;
        }
        if total_strokes < min_len {
            return None;
        }
        let len = self.state.len();
        let start = len - count;

        // Assemble the joinable strokes once into a stack buffer (slot 0 is
        // reserved for the optional `/WORD` prefix `Stroke::EMPTY`), so every
        // candidate length is a zero-allocation slice.
        const STACK_CAP: usize = 32;
        let need_buf = total_strokes + 1;
        let need_off = count + 1;
        let mut stack_buf = [Stroke::EMPTY; STACK_CAP];
        let mut stack_off = [0usize; STACK_CAP];
        let mut heap_buf: Vec<Stroke>;
        let mut heap_off: Vec<usize>;
        let (buf, offsets): (&mut [Stroke], &mut [usize]) = if need_buf <= STACK_CAP && need_off <= STACK_CAP {
            (&mut stack_buf[..need_buf], &mut stack_off[..need_off])
        } else {
            heap_buf = vec![Stroke::EMPTY; need_buf];
            heap_off = vec![0usize; need_off];
            (&mut heap_buf[..], &mut heap_off[..])
        };
        let mut pos = 1usize;
        for (k, t) in self.state.translations()[start..len].iter().enumerate() {
            offsets[k] = pos;
            let n = t.strokes.len();
            buf[pos..pos + n].copy_from_slice(&t.strokes);
            pos += n;
        }
        offsets[count] = pos;
        buf[pos] = stroke;
        let end = pos + 1;

        // The history is only copied for the candidate that matches.
        for k in 0..=count {
            let off = offsets[k];
            if end - off < min_len {
                continue;
            }
            let i = start + k;
            // Plover passes only the joinable translations before this
            // candidate, so the longest candidate counts as a word start.
            let finished = Self::previous_word_is_finished(&self.state.translations()[start..i]);
            if let Some(m) = self.lookup_in_buf(max_len, has_prefix, finished, buf, off, end, suffixes) {
                let mut t = Translation::new(&buf[off..end], Some(m));
                t.replaced = self.state.translations()[i..].to_vec();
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
                if let Some(last) = self.state.translations().last().and_then(|t| t.strokes.last()).copied() {
                    self.dictionary.restart_stroke();
                    self.translate_stroke(last);
                }
            }
            Macro::RepeatLastTranslation(count) => {
                if count == 0 || self.state.is_empty() {
                    return;
                }
                let start = self.state.len().saturating_sub(count);
                let repeated: Vec<Translation> = self.state.translations()[start..]
                    .iter()
                    .map(|t| Translation::new(t.strokes.clone(), t.english.clone()))
                    .collect();
                for t in repeated {
                    self.translate_translation(t);
                }
            }
            Macro::RepeatLastWord(count) => {
                if count == 0 || self.state.is_empty() {
                    return;
                }
                let words = RetroFormatter::new(self.state.translations()).last_words(count, false);
                for word in words {
                    self.translate_translation(Translation::new([stroke], Some(word)));
                }
            }
            Macro::RepeatLastFragment(count) => {
                if count == 0 || self.state.is_empty() {
                    return;
                }
                let fragments = RetroFormatter::new(self.state.translations()).last_n_fragments(count);
                for fragment in fragments {
                    self.translate_translation(Translation::new([stroke], Some(fragment)));
                }
            }
            Macro::RepeatLastCharacter(count) => {
                if count == 0 || self.state.is_empty() {
                    return;
                }
                let text = RetroFormatter::new(self.state.translations()).last_text(count);
                self.translate_translation(Translation::new([stroke], Some(text)));
            }
            Macro::RetroToggleAsterisk => {
                let Some(t) = self.state.translations().last().cloned() else { return };
                self.untranslate_translation(&t);
                // Undoing what comes next takes these strokes back too.
                self.toggled.extend(t.toggled);
                self.toggled.push(t.made_by);
                let last = *t.strokes.last().unwrap();
                self.dictionary.restart_stroke();
                self.translate_stroke(Stroke::from_bits(last.bits() ^ Stroke::STAR.bits()));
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
        let mut index = self.state.len() as isize - 1;
        while index >= 0 && (index as usize) < self.state.len() {
            let t = self.state.translations()[index as usize].clone();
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
        self.flush(vec![Translation::new([stroke], Some(BACK_STRING.into()))]);
    }

    fn macro_delete_space(&mut self, stroke: Stroke) {
        let n = self.state.len();
        if n < 2 {
            return;
        }
        let replaced = self.state.translations()[n - 2..].to_vec();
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
            let mut t = Translation::new([stroke], Some(english.join("{^~|^}")));
            t.replaced = replaced;
            t.is_retrospective_command = true;
            self.translate_translation(t);
        }
    }

    fn macro_insert_space(&mut self, stroke: Stroke) {
        let Some(replaced) = self.state.translations().last().cloned() else { return };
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
            let mut t = Translation::new([stroke], Some(english.join(" ")));
            t.replaced = vec![replaced];
            t.is_retrospective_command = true;
            self.translate_translation(t);
        }
    }
}
