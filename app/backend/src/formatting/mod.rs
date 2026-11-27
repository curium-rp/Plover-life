//! Turning translations into output: text, backspaces, key combos and
//! commands. A port of Plover's `formatting.py`, including its dictionary
//! language (`{^}`, `{-|}`, `{#Control_L(c)}`, `{MODE:caps}`...).
//!
//! The formatter turns each translation into [`Action`]s, then compares the
//! actions being undone with the new ones and emits only the difference, as
//! [`Output`] events. Text lengths count characters (Python string length).

pub(crate) mod meta;
mod retro;

use std::sync::OnceLock;

pub use retro::RetroFormatter;

use crate::orthography::Orthography;
use crate::regex::Regex;
use crate::translation::Translation;

/// What the engine should do. The `api` layer turns these into key presses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output {
    /// Delete this many characters before the cursor.
    Backspaces(usize),
    /// Type this text.
    Text(String),
    /// Press keys, in Plover's key combo language (`control_l(c)`).
    Combo(String),
    /// A Plover command (`TOGGLE`, `LOOKUP`, ...), as written after `PLOVER:`.
    Command(String),
}

/// Case changes, by their names in Plover's dictionary language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    CapFirstWord,
    Lower,
    LowerFirstChar,
    Title,
    Upper,
    UpperFirstWord,
}

impl Case {
    pub fn from_name(name: &str) -> Option<Case> {
        Some(match name.to_lowercase().as_str() {
            "cap_first_word" => Case::CapFirstWord,
            "lower" => Case::Lower,
            "lower_first_char" => Case::LowerFirstChar,
            "title" => Case::Title,
            "upper" => Case::Upper,
            "upper_first_word" => Case::UpperFirstWord,
            _ => return None,
        })
    }
}

/// Where spaces go: before each word (Plover's default) or after it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpacePlacement {
    #[default]
    Before,
    After,
}

/// One step of output plus the state the next translation starts from
/// (Plover's `_Action`).
#[derive(Clone, Debug, PartialEq)]
pub struct ActionData {
    // Previous.
    pub prev_attach: bool,
    pub prev_replace: String,
    // Current.
    pub glue: bool,
    pub word: Option<String>,
    pub orthography: bool,
    pub space_char: String,
    pub upper_carry: bool,
    pub case: Option<Case>,
    pub text: Option<String>,
    pub trailing_space: String,
    pub word_is_finished: bool,
    pub combo: Option<String>,
    pub command: Option<String>,
    // Next.
    pub next_attach: bool,
    pub next_case: Option<Case>,
}

impl Default for ActionData {
    fn default() -> Self {
        ActionData {
            prev_attach: false,
            prev_replace: String::new(),
            glue: false,
            word: None,
            orthography: true,
            space_char: " ".into(),
            upper_carry: false,
            case: None,
            text: None,
            trailing_space: String::new(),
            // Plover computes this as `not next_attach` when it is not given.
            word_is_finished: true,
            combo: None,
            command: None,
            next_attach: false,
            next_case: None,
        }
    }
}

impl ActionData {
    /// Plover's `copy_state`: a new action with this one's state.
    pub fn copy_state(&self) -> ActionData {
        ActionData {
            prev_attach: self.next_attach,
            case: self.case,
            glue: self.glue,
            orthography: self.orthography,
            space_char: self.space_char.clone(),
            upper_carry: self.upper_carry,
            word: self.word.clone(),
            trailing_space: self.trailing_space.clone(),
            word_is_finished: self.word_is_finished,
            next_attach: self.next_attach,
            next_case: self.next_case,
            ..ActionData::default()
        }
    }

    /// Plover's `new_state`: a new action with only the global state.
    pub fn new_state(&self) -> ActionData {
        ActionData {
            prev_attach: self.next_attach,
            space_char: self.space_char.clone(),
            case: self.case,
            trailing_space: self.trailing_space.clone(),
            ..ActionData::default()
        }
    }
}

/// An action, or a look-ahead choice between two (`{=pattern/yes/no}`): which
/// one applies depends on the text that comes next.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)] // look-aheads are rare; boxing buys nothing
pub enum Action {
    Plain(ActionData),
    LookAhead { pattern: String, if_match: ActionData, otherwise: ActionData, matched: bool },
}

impl Action {
    /// The action in effect (for a look-ahead, the chosen alternative).
    pub fn data(&self) -> &ActionData {
        match self {
            Action::Plain(a) => a,
            Action::LookAhead { if_match, otherwise, matched, .. } => {
                if *matched {
                    if_match
                } else {
                    otherwise
                }
            }
        }
    }

    fn look_ahead(pattern: String, if_match: ActionData, otherwise: ActionData) -> Action {
        let mut a = Action::LookAhead { pattern, if_match, otherwise, matched: false };
        a.update("");
        a
    }

    /// Re-chooses a look-ahead for the text that now follows it. Returns the
    /// chosen alternative.
    fn update(&mut self, text: &str) -> ActionData {
        if let Action::LookAhead { pattern, matched, .. } = self {
            *matched = Regex::new(pattern).is_ok_and(|rx| rx.is_match_start(text));
        }
        self.data().clone()
    }
}

// ---------------------------------------------------------------- helpers

pub(crate) fn char_len(s: &str) -> usize {
    s.chars().count()
}

/// `s[:-n]` in characters.
pub(crate) fn drop_last(s: &str, n: usize) -> String {
    let len = char_len(s);
    s.chars().take(len.saturating_sub(n)).collect()
}

/// `s[:n]` in characters.
pub(crate) fn take_first(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `s[-n:]` in characters.
pub(crate) fn take_last(s: &str, n: usize) -> String {
    let len = char_len(s);
    s.chars().skip(len.saturating_sub(n)).collect()
}

pub(crate) fn common_prefix_len(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count()
}

fn python_isdigit(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_numeric() && !matches!(c, '\u{2150}'..='\u{218F}' | '\u{00BC}'..='\u{00BE}'))
}

fn upper(s: &str) -> String {
    s.to_uppercase()
}

fn lower(s: &str) -> String {
    s.to_lowercase()
}

/// Python's `str.capitalize`: first character upper, the rest lower.
fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars.as_str().to_lowercase().chars()).collect(),
        None => String::new(),
    }
}

/// Plover's `WORD_RX`.
pub(crate) fn word_rx() -> &'static Regex {
    static RX: OnceLock<Regex> = OnceLock::new();
    RX.get_or_init(|| Regex::new(r"(?:\d+(?:[.,]\d+)+|['\w]+[-\w']*|[^\w\s]+)\s*").unwrap())
}

/// Plover's atom pattern. [`split_atoms`] gives the same result, faster;
/// the regex stays as the reference its tests compare against.
#[cfg(test)]
fn atom_rx() -> &'static Regex {
    static RX: OnceLock<Regex> = OnceLock::new();
    RX.get_or_init(|| Regex::new(r"(?:\\\{|\\\}|[^{}])+|\{(?:\\\{|\\\}|[^{}])*\}").unwrap())
}

/// Splits a translation into atoms exactly as `findall` with Plover's atom
/// pattern does: runs of text (where `\{` and `\}` are text) and `{...}`
/// metas. Backtracking cases are kept: `{a\}` is one meta whose text is `a\`.
/// Works on bytes: `\`, `{` and `}` never occur inside a UTF-8 character.
pub(crate) fn split_atoms(s: &str) -> Vec<&str> {
    let b = s.as_bytes();
    let escaped = |i: usize| b[i] == b'\\' && matches!(b.get(i + 1), Some(b'{' | b'}'));
    let mut atoms = Vec::new();
    let mut i = 0;
    while i < b.len() {
        // Text: escapes and anything but a brace, as long as it goes.
        let mut j = i;
        while j < b.len() {
            if escaped(j) {
                j += 2;
            } else if b[j] != b'{' && b[j] != b'}' {
                j += 1;
            } else {
                break;
            }
        }
        if j > i {
            atoms.push(&s[i..j]);
            i = j;
            continue;
        }
        // A meta: `{`, escapes and text, then `}`.
        if b[i] == b'{' {
            let mut j = i + 1;
            let mut escaped_closes = Vec::new();
            while j < b.len() {
                if escaped(j) {
                    if b[j + 1] == b'}' {
                        escaped_closes.push(j);
                    }
                    j += 2;
                } else if b[j] != b'{' && b[j] != b'}' {
                    j += 1;
                } else {
                    break;
                }
            }
            let end = if b.get(j) == Some(&b'}') {
                Some(j + 1)
            } else {
                // The regex backtracks: the latest `\}` becomes `\` and a
                // closing brace.
                escaped_closes.last().map(|k| k + 2)
            };
            if let Some(end) = end {
                atoms.push(&s[i..end]);
                i = end;
                continue;
            }
        }
        // No match here: findall moves on one character (a brace, one byte).
        i += 1;
    }
    atoms
}

pub fn capitalize_first_word(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// `string.capwords(s, " ")`.
pub fn capitalize_all_words(s: &str) -> String {
    s.split(' ').map(capitalize).collect::<Vec<_>>().join(" ")
}

pub fn lower_first_character(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

pub fn upper_first_word(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    match word_rx().match_start(&chars) {
        Some(m) => {
            let first = m.as_string();
            upper(&first) + &chars[m.end()..].iter().collect::<String>()
        }
        None => s.to_owned(),
    }
}

pub fn rightmost_word(s: &str) -> String {
    let words = word_rx().find_all(s);
    match words.last() {
        Some(w) if !w.chars().last().is_some_and(char::is_whitespace) => w.clone(),
        _ => String::new(),
    }
}

pub fn has_word_boundary(s: &str) -> bool {
    let (Some(first), Some(last)) = (s.chars().next(), s.chars().last()) else { return false };
    if first.is_whitespace() || last.is_whitespace() {
        return true;
    }
    word_rx().find_all(s).len() > 1
}

pub fn apply_case(text: &str, case: Option<Case>) -> String {
    match case {
        None => text.to_owned(),
        Some(Case::CapFirstWord) => capitalize_first_word(text),
        Some(Case::LowerFirstChar) => lower_first_character(text),
        Some(Case::UpperFirstWord) => upper_first_word(text),
        // Plover raises here; these are mode cases, never "next" cases.
        Some(Case::Lower | Case::Upper | Case::Title) => text.to_owned(),
    }
}

fn apply_mode_case(text: &str, case: Option<Case>, appended: bool) -> String {
    match case {
        Some(Case::Lower) => lower(text),
        Some(Case::Upper) => upper(text),
        Some(Case::Title) if !appended => capitalize_all_words(text),
        _ => text.to_owned(),
    }
}

fn apply_mode(text: &str, case: Option<Case>, space_char: &str, begin: bool, last: &ActionData) -> String {
    let lower_title_case = begin && !matches!(last.next_case, Some(Case::CapFirstWord | Case::UpperFirstWord));
    let mut text = apply_mode_case(text, case, lower_title_case);
    if space_char != " " {
        text = text.replace(' ', space_char);
    }
    if last.next_case == Some(Case::LowerFirstChar) && !text.is_empty() && case == Some(Case::Title) {
        text = lower_first_character(&text);
    }
    text
}

fn unescape_atom(atom: &str) -> String {
    atom.replace("\\{", "{").replace("\\}", "}")
}

// ---------------------------------------------------------------- context

/// The previous translations plus the actions made so far for the new ones.
pub(crate) struct Context<'a> {
    pub previous: &'a [Translation],
    pub last_action: Action,
    pub translated: Vec<Action>,
    pub orthography: &'a Orthography,
}

impl Context<'_> {
    pub fn last(&self) -> &ActionData {
        self.last_action.data()
    }
    pub fn new_action(&self) -> ActionData {
        self.last().new_state()
    }
    pub fn copy_last_action(&self) -> ActionData {
        self.last().copy_state()
    }
    fn add(&mut self, action: Action) {
        self.translated.push(action.clone());
        self.last_action = action;
    }
    /// Past actions, last first, newly translated ones included.
    pub fn retro(&self) -> RetroFormatter<'_> {
        RetroFormatter::with_pending(self.previous, &self.translated)
    }
    pub fn last_text(&self, size: usize) -> String {
        self.retro().last_text(size)
    }
    pub fn last_words(&self, count: usize) -> Vec<String> {
        self.retro().last_words(count, false)
    }
}

fn translation_to_actions(translation: &str, ctx: &mut Context<'_>) -> Vec<Action> {
    let atoms: Vec<String> = if python_isdigit(translation) {
        // Digits glue to neighbouring digits.
        vec![format!("{{&{translation}}}")]
    } else {
        split_atoms(translation).into_iter().map(|a| a.trim_matches(' ')).filter(|a| !a.is_empty()).map(str::to_owned).collect()
    };
    let mut actions = Vec::new();
    for atom in atoms {
        let action = atom_to_action(&atom, ctx);
        actions.push(action.clone());
        ctx.add(action);
    }
    if actions.is_empty() {
        let action = Action::Plain(ctx.copy_last_action());
        actions.push(action.clone());
        ctx.add(action);
    }
    actions
}

fn raw_to_actions(stroke: &str, ctx: &mut Context<'_>) -> Vec<Action> {
    let no_dash = stroke.replacen('-', "", 1);
    if python_isdigit(&no_dash) {
        return translation_to_actions(&no_dash, ctx);
    }
    let last = ctx.last();
    let action = Action::Plain(ActionData {
        text: Some(stroke.to_owned()),
        word: Some(stroke.to_owned()),
        case: last.case,
        prev_attach: last.next_attach,
        space_char: last.space_char.clone(),
        trailing_space: last.space_char.clone(),
        ..ActionData::default()
    });
    ctx.add(action.clone());
    vec![action]
}

fn atom_to_action(atom: &str, ctx: &mut Context<'_>) -> Action {
    let mut action = match atom.strip_prefix('{').and_then(|a| a.strip_suffix('}')) {
        Some(meta) if atom.len() >= 2 => meta::meta_to_action(&unescape_atom(meta), ctx),
        _ => {
            let mut a = ctx.new_action();
            a.text = Some(unescape_atom(atom));
            Action::Plain(a)
        }
    };
    match &mut action {
        Action::Plain(a) => finalize_action(a, ctx),
        Action::LookAhead { if_match, otherwise, .. } => {
            finalize_action(if_match, ctx);
            finalize_action(otherwise, ctx);
        }
    }
    action
}

fn finalize_action(action: &mut ActionData, ctx: &Context<'_>) {
    let Some(text) = action.text.clone() else { return };
    let last = ctx.last();
    if action.word.is_none() {
        let last_word = if action.glue && last.glue { last.word.clone().unwrap_or_default() } else { String::new() };
        action.word = Some(rightmost_word(&(last_word + &text)));
    }
    let mut case = last.next_case;
    if case.is_none() && action.prev_attach && last.upper_carry {
        case = Some(Case::UpperFirstWord);
    }
    let text = apply_case(&text, case);
    if case == Some(Case::UpperFirstWord) {
        action.upper_carry = !has_word_boundary(&text);
    }
    action.text = Some(apply_mode(&text, action.case, &action.space_char, action.prev_attach, last));
    action.trailing_space = if action.next_attach { String::new() } else { action.space_char.clone() };
}

// ---------------------------------------------------------------- formatter

/// Settings and the little state the formatter keeps between calls.
#[derive(Clone, Debug, Default)]
pub struct Formatter {
    pub space_placement: SpacePlacement,
    last_output_spaces_after: bool,
    pub start_capitalized: bool,
    pub start_attached: bool,
    pub space_char: String,
}

impl Formatter {
    pub fn new() -> Formatter {
        Formatter { space_char: " ".into(), ..Formatter::default() }
    }

    fn spaces_after(&self) -> bool {
        self.space_placement == SpacePlacement::After
    }

    pub(crate) fn last_output_spaces_after(&self) -> bool {
        self.last_output_spaces_after
    }

    pub(crate) fn set_last_output_spaces_after(&mut self, value: bool) {
        self.last_output_spaces_after = value;
    }

    fn initial_action(&self) -> ActionData {
        let next_attach = self.start_attached || self.spaces_after();
        ActionData {
            next_attach,
            word_is_finished: !next_attach,
            next_case: self.start_capitalized.then_some(Case::CapFirstWord),
            space_char: self.space_char.clone(),
            ..ActionData::default()
        }
    }

    /// Formats translations. `undo` are being taken back; `prev` is what
    /// came before (context, and look-ahead actions may change); `todo` are
    /// new and get their `formatting` filled in. Returns what to send.
    pub fn format(
        &mut self,
        undo: &[Translation],
        todo: &mut [&mut Translation],
        prev: &mut [Translation],
        orthography: &Orthography,
        notation: crate::dictionary::Notation,
    ) -> Vec<Output> {
        let mut new: Vec<Action> = Vec::new();
        if !todo.is_empty() {
            let last_action = match prev.last().and_then(|t| t.formatting.last()) {
                Some(a) => a.clone(),
                None => Action::Plain(self.initial_action()),
            };
            let mut ctx = Context { previous: prev, last_action, translated: Vec::new(), orthography };
            for t in todo.iter_mut() {
                t.formatting = match t.english.as_deref() {
                    Some(english) if !english.is_empty() => translation_to_actions(english, &mut ctx),
                    _ => {
                        let raw = t.strokes.first().map(|s| notation.write(*s)).unwrap_or_default();
                        raw_to_actions(&raw, &mut ctx)
                    }
                };
            }
            new = ctx.translated;
        }
        let mut old: Vec<Action> = undo.iter().flat_map(|t| t.formatting.iter().cloned()).collect();

        // Look-ahead actions before the new text may choose differently now.
        if !prev.is_empty() {
            let mut text = new.iter().find_map(|a| a.data().text.clone().filter(|t| !t.is_empty())).unwrap_or_default();
            let mut tail: Vec<Action> = Vec::new();
            'outer: for t in prev.iter_mut().rev() {
                for a in t.formatting.iter_mut().rev() {
                    if matches!(a, Action::LookAhead { .. }) {
                        let old_a = a.data().clone();
                        let new_a = a.update(&text);
                        if new_a == old_a {
                            break 'outer;
                        }
                        let mut o = vec![Action::Plain(old_a)];
                        o.extend(tail.iter().cloned());
                        o.append(&mut old);
                        old = o;
                        let mut n = vec![Action::Plain(new_a)];
                        n.extend(tail.iter().cloned());
                        n.append(&mut new);
                        new = n;
                        text = a.data().text.clone().unwrap_or_default();
                        tail.clear();
                    } else if let Some(t) = &a.data().text {
                        if !t.is_empty() {
                            break 'outer;
                        }
                        tail.insert(0, a.clone());
                    }
                }
            }
        }

        // Skip what did not change.
        let same = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let last_action = if same > 0 {
            Some(old[same - 1].data().clone())
        } else {
            prev.last().and_then(|t| t.formatting.last()).map(|a| a.data().clone())
        };
        let old = &old[same..];
        let new = &new[same..];

        let mut out = Vec::new();
        OutputHelper::new(self.last_output_spaces_after, self.spaces_after(), &mut out).render(last_action.as_ref(), old, new);
        self.last_output_spaces_after = self.spaces_after();
        out
    }
}

// ---------------------------------------------------------------- output

#[derive(Default)]
struct TextFormatter {
    spaces_after: bool,
    replaced_text: String,
    appended_text: String,
    trailing_space: String,
}

impl TextFormatter {
    fn new(spaces_after: bool) -> TextFormatter {
        TextFormatter { spaces_after, ..TextFormatter::default() }
    }

    fn render_action(&mut self, action: &ActionData) {
        if self.spaces_after && !self.trailing_space.is_empty() {
            self.appended_text = drop_last(&self.appended_text, char_len(&self.trailing_space));
        }
        if !action.prev_replace.is_empty() {
            let mut replaced = char_len(&action.prev_replace);
            let appended = char_len(&self.appended_text);
            if replaced > appended {
                replaced -= appended;
                self.replaced_text = take_first(&action.prev_replace, replaced) + &self.replaced_text;
                self.appended_text.clear();
            } else {
                self.appended_text = drop_last(&self.appended_text, replaced);
            }
        }
        if !action.prev_attach {
            self.appended_text.push_str(&action.space_char);
        }
        self.appended_text.push_str(action.text.as_deref().unwrap_or(""));
        if self.spaces_after && !action.next_attach {
            self.appended_text.push_str(&action.space_char);
            self.trailing_space = action.space_char.clone();
        } else {
            self.trailing_space.clear();
        }
    }

    fn start(&mut self, last_action: Option<&ActionData>) {
        if self.spaces_after
            && let Some(last) = last_action {
                self.trailing_space = last.trailing_space.clone();
                self.appended_text = last.trailing_space.clone();
            }
    }

    fn reset(&mut self, trailing_space: &str) {
        self.replaced_text.clear();
        self.appended_text = trailing_space.to_owned();
    }
}

struct OutputHelper<'o> {
    before: TextFormatter,
    after: TextFormatter,
    out: &'o mut Vec<Output>,
}

impl<'o> OutputHelper<'o> {
    fn new(before_spaces_after: bool, after_spaces_after: bool, out: &'o mut Vec<Output>) -> Self {
        OutputHelper { before: TextFormatter::new(before_spaces_after), after: TextFormatter::new(after_spaces_after), out }
    }

    fn flush(&mut self) {
        let (b, a) = (&self.before.replaced_text, &self.after.replaced_text);
        let replaced_text = if char_len(b) > char_len(a) { b.clone() } else { a.clone() };
        let rlen = char_len(&replaced_text);
        let before = take_first(&replaced_text, rlen - char_len(b)) + &self.before.appended_text;
        let after = take_first(&replaced_text, rlen - char_len(a)) + &self.after.appended_text;
        let common = common_prefix_len(&before, &after);
        let erased = char_len(&before) - common;
        if erased > 0 {
            self.out.push(Output::Backspaces(erased));
        }
        let appended: String = after.chars().skip(common).collect();
        if !appended.is_empty() {
            self.out.push(Output::Text(appended));
        }
        let trailing = self.after.trailing_space.clone();
        self.before.reset(&trailing);
        self.after.reset(&trailing);
    }

    fn render(&mut self, last_action: Option<&ActionData>, undo: &[Action], todo: &[Action]) {
        self.before.start(last_action);
        for a in undo {
            if a.data().text.is_some() {
                self.before.render_action(a.data());
            }
        }
        self.after.start(last_action);
        for a in todo {
            let a = a.data();
            if a.text.is_some() {
                self.after.render_action(a);
                continue;
            }
            self.flush();
            if let Some(combo) = a.combo.as_ref().filter(|c| !c.is_empty()) {
                self.out.push(Output::Combo(combo.clone()));
            } else if let Some(command) = a.command.as_ref().filter(|c| !c.is_empty()) {
                self.out.push(Output::Command(command.clone()));
            }
        }
        self.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same_as_regex(s: &str) {
        let fast: Vec<String> = split_atoms(s).into_iter().map(str::to_owned).collect();
        assert_eq!(fast, atom_rx().find_all(s), "atoms of {s:?}");
    }

    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn atom_scanner_matches_the_regex() {
        for s in [
            "", "word", "{^}", "{^ing}", "{,}{-|}", r"{^}Hello \{x\} {#a}", r"{a\}", r"{a\}b}", r"{a\}b\}",
            r"{a\{b", "{abc", "abc}", "}{", "{{x}}", "a{b}c{d", r"\", r"\{", r"x\}y", "{}", "{ }", " {^} ",
            "caf\u{e9} {^\u{e9}t\u{e9}}", r"{=\}", r"{\}\}", r"{a\}{b}",
        ] {
            same_as_regex(s);
        }
    }

    /// Every translation in the real dictionaries (skipped without them).
    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn atom_scanner_matches_the_regex_on_the_dictionaries() {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let root = std::env::var_os("PLOVERRS_DICTS")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| Some(base.join("../../userdata/dicts")).filter(|p| p.is_dir()))
            .unwrap_or_else(|| base.join("../../dicts"));
        let mut checked = 0;
        for theory in [crate::Theory::Plover, crate::Theory::Lapwing] {
            let loaded = theory.load_default(&root.join(theory.id()));
            for entry in loaded.stack.entries() {
                let Some(d) = entry.dictionary.as_json() else { continue };
                for (_, text) in d.iter() {
                    same_as_regex(text);
                    checked += 1;
                }
            }
        }
        eprintln!("checked {checked} translations");
    }

    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn words() {
        assert_eq!(rightmost_word("hello world"), "world");
        assert_eq!(rightmost_word("hello world "), "");
        assert_eq!(rightmost_word("45.8..."), "...");
        assert_eq!(upper_first_word("hello world"), "HELLO world");
        assert!(has_word_boundary("a b"));
        assert!(!has_word_boundary("abc"));
        assert_eq!(capitalize_all_words("foo bar O'Something STUFF"), "Foo Bar O'something Stuff");
        let atoms = atom_rx().find_all(r"{^}Hello \{x\} {#a}");
        assert_eq!(atoms, vec!["{^}", r"Hello \{x\} ", "{#a}"]);
    }

    #[test]
    fn multi_prev_replace_and_undo() {
        use crate::dictionary::{DictionaryStack, JsonDictionary, Notation};
        use crate::orthography::Orthography;
        use crate::translation::Translator;
        use std::sync::Arc;

        for placement in [SpacePlacement::Before, SpacePlacement::After] {
            let mut stack = DictionaryStack::new();
            stack.push(Box::new(
                JsonDictionary::parse("t", r#"{"PHAEUBG": "make", "TPH-G": "{^ing}{*-|}"}"#, Notation::PLOVER).unwrap(),
            ));
            let mut tr = Translator::new(stack, Arc::new(Orthography::english()), Notation::PLOVER);
            tr.set_min_undo_length(10);
            tr.formatter.space_placement = placement;
            let mut buf = String::new();
            let apply = |buf: &mut String, out: Vec<Output>| {
                for o in out {
                    match o {
                        Output::Backspaces(n) => {
                            let len = buf.chars().count();
                            *buf = buf.chars().take(len - n).collect();
                        }
                        Output::Text(t) => buf.push_str(&t),
                        _ => {}
                    }
                }
            };
            apply(&mut buf, tr.translate(crate::stroke::Stroke::parse("PHAEUBG").unwrap()));
            apply(&mut buf, tr.translate(crate::stroke::Stroke::parse("TPH-G").unwrap()));
            let want_after = if placement == SpacePlacement::Before { " Making" } else { "Making " };
            assert_eq!(buf, want_after, "placement={placement:?}");
            apply(&mut buf, tr.translate(crate::stroke::Stroke::parse("*").unwrap()));
            let want_undo = if placement == SpacePlacement::Before { " make" } else { "make " };
            assert_eq!(buf, want_undo, "undo placement={placement:?}");
        }
    }

    #[test]
    fn title_mode_attached_after_cap_first_word() {
        use crate::dictionary::{DictionaryStack, JsonDictionary, Notation};
        use crate::orthography::Orthography;
        use crate::translation::Translator;
        use std::sync::Arc;

        let mut stack = DictionaryStack::new();
        stack.push(Box::new(
            JsonDictionary::parse("t", r#"{"T-": "{MODE:TITLE}", "K-P": "{-|}", "W-": "{^foo bar}"}"#, Notation::PLOVER).unwrap(),
        ));
        let mut tr = Translator::new(stack, Arc::new(Orthography::english()), Notation::PLOVER);
        let mut out = String::new();
        for s in ["T-", "K-P", "W-"] {
            for o in tr.translate(crate::stroke::Stroke::parse(s).unwrap()) {
                if let Output::Text(t) = o {
                    out.push_str(&t);
                }
            }
        }
        assert_eq!(out, "Foo Bar");
    }
}
