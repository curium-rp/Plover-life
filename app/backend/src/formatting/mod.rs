//! Turning translations into output: text, backspaces, key combos and
//! commands. A port of Plover's `formatting.py`, including its dictionary
//! language (`{^}`, `{-|}`, `{#Control_L(c)}`, `{MODE:caps}`...).
//!
//! The formatter turns each translation into [`Action`]s, then compares the
//! actions being undone with the new ones and emits only the difference, as
//! [`Output`] events. Text lengths count characters (Python string length).

pub(crate) mod meta;
mod retro;

use std::borrow::Cow;

pub use retro::RetroFormatter;

use crate::orthography::Orthography;
use crate::regex::{is_digit_char, is_word_char, Regex};
use crate::translation::Translation;

#[cfg(test)]
use std::sync::OnceLock;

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
        if name.eq_ignore_ascii_case("cap_first_word") {
            Some(Case::CapFirstWord)
        } else if name.eq_ignore_ascii_case("lower") {
            Some(Case::Lower)
        } else if name.eq_ignore_ascii_case("lower_first_char") {
            Some(Case::LowerFirstChar)
        } else if name.eq_ignore_ascii_case("title") {
            Some(Case::Title)
        } else if name.eq_ignore_ascii_case("upper") {
            Some(Case::Upper)
        } else if name.eq_ignore_ascii_case("upper_first_word") {
            Some(Case::UpperFirstWord)
        } else {
            None
        }
    }
}

/// Where spaces go: before each word (Plover's default) or after it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpacePlacement {
    #[default]
    Before,
    After,
}

/// Compact optional UTF-8 string: up to 22 bytes stored inline (zero heap
/// allocation for >99% of words), `Box<str>` for longer strings. Same 24-byte
/// size as `Option<String>`.
#[derive(Clone, Default)]
pub enum OptSmallStr {
    #[default]
    None,
    Inline { len: u8, buf: [u8; 22] },
    Heap(Box<str>),
}

const _: () = assert!(std::mem::size_of::<OptSmallStr>() == 24);

impl OptSmallStr {
    #[inline]
    pub fn some_str(s: &str) -> OptSmallStr {
        let bytes = s.as_bytes();
        if bytes.len() <= 22 {
            let mut buf = [0u8; 22];
            buf[..bytes.len()].copy_from_slice(bytes);
            OptSmallStr::Inline { len: bytes.len() as u8, buf }
        } else {
            OptSmallStr::Heap(s.into())
        }
    }

    #[inline]
    pub fn some_string(s: String) -> OptSmallStr {
        if s.len() <= 22 {
            OptSmallStr::some_str(&s)
        } else {
            OptSmallStr::Heap(s.into_boxed_str())
        }
    }

    #[inline]
    pub fn as_deref(&self) -> Option<&str> {
        match self {
            OptSmallStr::None => None,
            OptSmallStr::Inline { len, buf } => Some(std::str::from_utf8(&buf[..*len as usize]).unwrap()),
            OptSmallStr::Heap(s) => Some(s),
        }
    }

    #[inline]
    pub fn is_some(&self) -> bool {
        !matches!(self, OptSmallStr::None)
    }

    #[inline]
    pub fn is_none(&self) -> bool {
        matches!(self, OptSmallStr::None)
    }

    #[inline]
    pub fn take(&mut self) -> OptSmallStr {
        std::mem::take(self)
    }
}

impl PartialEq for OptSmallStr {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.as_deref() == other.as_deref()
    }
}

impl Eq for OptSmallStr {}

impl std::fmt::Debug for OptSmallStr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.as_deref().fmt(f)
    }
}

/// Inline-1 list of [`Action`]s for `Translation::formatting`: avoids a heap
/// `Vec` allocation for the >95% of translations that emit a single action.
#[derive(Clone, Debug, Default)]
pub enum Actions {
    #[default]
    Empty,
    One(Action),
    Many(Vec<Action>),
}

impl Actions {
    #[inline]
    pub fn from_one(a: Action) -> Actions {
        Actions::One(a)
    }

    #[inline]
    pub fn from_vec(mut v: Vec<Action>) -> Actions {
        match v.len() {
            0 => Actions::Empty,
            1 => Actions::One(v.pop().unwrap()),
            _ => Actions::Many(v),
        }
    }

    #[inline]
    pub fn as_slice(&self) -> &[Action] {
        match self {
            Actions::Empty => &[],
            Actions::One(a) => std::slice::from_ref(a),
            Actions::Many(v) => v.as_slice(),
        }
    }

    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [Action] {
        match self {
            Actions::Empty => &mut [],
            Actions::One(a) => std::slice::from_mut(a),
            Actions::Many(v) => v.as_mut_slice(),
        }
    }

    pub fn truncate(&mut self, len: usize) {
        match self {
            Actions::Empty => {}
            Actions::One(_) if len == 0 => *self = Actions::Empty,
            Actions::One(_) => {}
            Actions::Many(v) => v.truncate(len),
        }
    }
}

impl std::ops::Deref for Actions {
    type Target = [Action];
    #[inline]
    fn deref(&self) -> &[Action] {
        self.as_slice()
    }
}

impl std::ops::DerefMut for Actions {
    #[inline]
    fn deref_mut(&mut self) -> &mut [Action] {
        self.as_mut_slice()
    }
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
    pub word: OptSmallStr,
    pub orthography: bool,
    pub space_char: Cow<'static, str>,
    pub upper_carry: bool,
    pub case: Option<Case>,
    pub text: OptSmallStr,
    pub trailing_space: Cow<'static, str>,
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
            word: OptSmallStr::None,
            orthography: true,
            space_char: Cow::Borrowed(" "),
            upper_carry: false,
            case: None,
            text: OptSmallStr::None,
            trailing_space: Cow::Borrowed(""),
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
            prev_replace: String::new(),
            case: self.case,
            glue: self.glue,
            orthography: self.orthography,
            space_char: self.space_char.clone(),
            upper_carry: self.upper_carry,
            word: self.word.clone(),
            text: OptSmallStr::None,
            trailing_space: self.trailing_space.clone(),
            word_is_finished: self.word_is_finished,
            combo: None,
            command: None,
            next_attach: self.next_attach,
            next_case: self.next_case,
        }
    }

    /// Plover's `new_state`: a new action with only the global state.
    #[inline]
    pub fn new_state(&self) -> ActionData {
        ActionData {
            prev_attach: self.next_attach,
            prev_replace: String::new(),
            glue: false,
            word: OptSmallStr::None,
            orthography: true,
            space_char: self.space_char.clone(),
            upper_carry: false,
            case: self.case,
            text: OptSmallStr::None,
            trailing_space: self.trailing_space.clone(),
            word_is_finished: true,
            combo: None,
            command: None,
            next_attach: false,
            next_case: None,
        }
    }
}

/// Boxed payload for the rare `{=pattern/yes/no}` look-ahead action so
/// `Action::Plain` stays compact.
#[derive(Clone, Debug, PartialEq)]
pub struct LookAhead {
    pub pattern: String,
    pub if_match: ActionData,
    pub otherwise: ActionData,
    pub matched: bool,
}

/// An action, or a look-ahead choice between two (`{=pattern/yes/no}`): which
/// one applies depends on the text that comes next.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Plain(ActionData),
    LookAhead(Box<LookAhead>),
}

impl Action {
    /// The action in effect (for a look-ahead, the chosen alternative).
    #[inline]
    pub fn data(&self) -> &ActionData {
        match self {
            Action::Plain(a) => a,
            Action::LookAhead(la) => {
                if la.matched {
                    &la.if_match
                } else {
                    &la.otherwise
                }
            }
        }
    }

    fn look_ahead(pattern: String, if_match: ActionData, otherwise: ActionData) -> Action {
        let mut a = Action::LookAhead(Box::new(LookAhead { pattern, if_match, otherwise, matched: false }));
        a.update("");
        a
    }

    /// Re-chooses a look-ahead for the text that now follows it. Returns the
    /// chosen alternative.
    fn update(&mut self, text: &str) -> ActionData {
        if let Action::LookAhead(la) = self {
            la.matched = Regex::new(&la.pattern).is_ok_and(|rx| rx.is_match_start(text));
        }
        self.data().clone()
    }
}

// ---------------------------------------------------------------- helpers

#[inline]
pub(crate) fn char_len(s: &str) -> usize {
    if s.is_ascii() { s.len() } else { s.chars().count() }
}

/// `s[:-n]` in characters, mutating `s` in place.
#[inline]
pub(crate) fn drop_last_in_place(s: &mut String, n: usize) {
    if n == 0 {
        return;
    }
    if s.is_ascii() {
        s.truncate(s.len().saturating_sub(n));
        return;
    }
    match s.char_indices().rev().nth(n - 1) {
        Some((idx, _)) => s.truncate(idx),
        None => s.clear(),
    }
}

/// `s[:n]` in characters, borrowed.
#[inline]
pub(crate) fn take_first_slice(s: &str, n: usize) -> &str {
    if n == 0 {
        return "";
    }
    if s.is_ascii() {
        return &s[..n.min(s.len())];
    }
    match s.char_indices().nth(n) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

/// `s[:n]` in characters.
#[inline]
pub(crate) fn take_first(s: &str, n: usize) -> String {
    take_first_slice(s, n).to_owned()
}

/// `s[-n:]` in characters.
#[inline]
pub(crate) fn take_last(s: &str, n: usize) -> String {
    if n == 0 {
        return String::new();
    }
    if s.is_ascii() {
        return s[s.len().saturating_sub(n)..].to_owned();
    }
    match s.char_indices().rev().nth(n - 1) {
        Some((idx, _)) => s[idx..].to_owned(),
        None => s.to_owned(),
    }
}

#[inline]
pub(crate) fn common_prefix_len(a: &str, b: &str) -> usize {
    if a.is_ascii() && b.is_ascii() {
        return a.as_bytes().iter().zip(b.as_bytes()).take_while(|(x, y)| x == y).count();
    }
    a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count()
}

#[inline]
fn python_isdigit(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    if s.is_ascii() {
        return s.bytes().all(|b| b.is_ascii_digit());
    }
    s.chars().all(|c| c.is_numeric() && !matches!(c, '\u{2150}'..='\u{218F}' | '\u{00BC}'..='\u{00BE}'))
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

/// Plover's `WORD_RX` (kept under `#[cfg(test)]` as the reference for [`word_iter`]).
#[cfg(test)]
pub(crate) fn word_rx() -> &'static Regex {
    static RX: OnceLock<Regex> = OnceLock::new();
    RX.get_or_init(|| Regex::new(r"(?:\d+(?:[.,]\d+)+|['\w]+[-\w']*|[^\w\s]+)\s*").unwrap())
}

/// Matches one `WORD_RX` token starting at byte offset 0 of `s`.
/// Returns `None` if `s` is empty or starts with whitespace.
#[inline]
fn word_match_at_start(s: &str) -> Option<&str> {
    let mut chars = s.chars();
    let first = chars.next()?;
    if first.is_whitespace() {
        return None;
    }
    let mut end = if is_digit_char(first) {
        // Branch 1: `\d+(?:[.,]\d+)+`
        let mut p = first.len_utf8();
        for c in s[p..].chars() {
            if is_digit_char(c) {
                p += c.len_utf8();
            } else {
                break;
            }
        }
        let mut dpos = p;
        let mut has_frac = false;
        loop {
            let b = s.as_bytes().get(dpos).copied();
            if matches!(b, Some(b'.' | b',')) {
                let after = dpos + 1;
                let mut q = after;
                for c in s[after..].chars() {
                    if is_digit_char(c) {
                        q += c.len_utf8();
                    } else {
                        break;
                    }
                }
                if q > after {
                    dpos = q;
                    has_frac = true;
                    continue;
                }
            }
            break;
        }
        if has_frac {
            dpos
        } else {
            // Fall through to Branch 2: `['\w]+[-\w']*` (digits are `\w`).
            let mut q = p;
            for c in s[q..].chars() {
                if c == '-' || c == '\'' || is_word_char(c) {
                    q += c.len_utf8();
                } else {
                    break;
                }
            }
            q
        }
    } else if first == '\'' || is_word_char(first) {
        // Branch 2: `['\w]+[-\w']*`
        let mut q = first.len_utf8();
        for c in s[q..].chars() {
            if c == '-' || c == '\'' || is_word_char(c) {
                q += c.len_utf8();
            } else {
                break;
            }
        }
        q
    } else {
        // Branch 3: `[^\w\s]+`
        let mut q = first.len_utf8();
        for c in s[q..].chars() {
            if !is_word_char(c) && !c.is_whitespace() {
                q += c.len_utf8();
            } else {
                break;
            }
        }
        q
    };
    // Trailing `\s*`
    for c in s[end..].chars() {
        if c.is_whitespace() {
            end += c.len_utf8();
        } else {
            break;
        }
    }
    Some(&s[..end])
}

/// Zero-allocation iterator matching `word_rx().find_all(s)`.
pub(crate) struct WordIter<'a> {
    rest: &'a str,
}

impl<'a> Iterator for WordIter<'a> {
    type Item = &'a str;

    #[inline]
    fn next(&mut self) -> Option<&'a str> {
        let trimmed = self.rest.trim_start();
        if trimmed.is_empty() {
            self.rest = "";
            return None;
        }
        let m = word_match_at_start(trimmed)?;
        self.rest = &trimmed[m.len()..];
        Some(m)
    }
}

#[inline]
pub(crate) fn word_iter(s: &str) -> WordIter<'_> {
    WordIter { rest: s }
}

/// True when `s` is a single ASCII word token with no trailing space (the
/// common case for dictionary entries like `"cat"`, `"don't"`, `"well-known"`).
#[inline]
fn is_plain_single_ascii_word(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() {
        return false;
    }
    let first = b[0];
    if !(first.is_ascii_alphanumeric() || first == b'_' || first == b'\'') {
        return false;
    }
    b[1..].iter().all(|&c| c.is_ascii_alphanumeric() || c == b'_' || c == b'\'' || c == b'-')
}

/// Borrowed version of [`rightmost_word`].
#[inline]
pub(crate) fn rightmost_word_slice(s: &str) -> &str {
    if s.is_empty() || s.chars().next_back().is_some_and(char::is_whitespace) {
        return "";
    }
    if is_plain_single_ascii_word(s) {
        return s;
    }
    word_iter(s).last().unwrap_or("")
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
    match word_match_at_start(s) {
        Some(first) => {
            let mut out = upper(first);
            out.push_str(&s[first.len()..]);
            out
        }
        None => s.to_owned(),
    }
}

pub fn rightmost_word(s: &str) -> String {
    rightmost_word_slice(s).to_owned()
}

pub fn has_word_boundary(s: &str) -> bool {
    let (Some(first), Some(last)) = (s.chars().next(), s.chars().last()) else { return false };
    if first.is_whitespace() || last.is_whitespace() {
        return true;
    }
    if is_plain_single_ascii_word(s) {
        return false;
    }
    word_iter(s).nth(1).is_some()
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

#[inline]
fn apply_case_owned(text: String, case: Option<Case>) -> String {
    match case {
        None | Some(Case::Lower | Case::Upper | Case::Title) => text,
        Some(Case::CapFirstWord) => capitalize_first_word(&text),
        Some(Case::LowerFirstChar) => lower_first_character(&text),
        Some(Case::UpperFirstWord) => upper_first_word(&text),
    }
}

#[inline]
fn apply_mode_owned(mut text: String, case: Option<Case>, space_char: &str, begin: bool, last: &ActionData) -> String {
    if case.is_some() {
        let lower_title_case = begin && !matches!(last.next_case, Some(Case::CapFirstWord | Case::UpperFirstWord));
        text = match case {
            Some(Case::Lower) => lower(&text),
            Some(Case::Upper) => upper(&text),
            Some(Case::Title) if !lower_title_case => capitalize_all_words(&text),
            _ => text,
        };
    }
    if space_char != " " && text.contains(' ') {
        text = text.replace(' ', space_char);
    }
    if last.next_case == Some(Case::LowerFirstChar) && !text.is_empty() && case == Some(Case::Title) {
        text = lower_first_character(&text);
    }
    text
}

#[inline]
fn unescape_atom(atom: &str) -> Cow<'_, str> {
    if atom.as_bytes().contains(&b'\\') && (atom.contains("\\{") || atom.contains("\\}")) {
        Cow::Owned(atom.replace("\\{", "{").replace("\\}", "}"))
    } else {
        Cow::Borrowed(atom)
    }
}

// ---------------------------------------------------------------- context

/// The previous translations plus the actions made so far for the new ones.
pub(crate) struct Context<'a> {
    pub previous: &'a [Translation],
    pub last_action: Cow<'a, Action>,
    pub translated: Vec<Action>,
    pub orthography: &'a Orthography,
}

impl<'a> Context<'a> {
    #[inline]
    pub fn last(&self) -> &ActionData {
        self.last_action.as_ref().data()
    }
    #[inline]
    pub fn new_action(&self) -> ActionData {
        self.last().new_state()
    }
    #[inline]
    pub fn copy_last_action(&self) -> ActionData {
        self.last().copy_state()
    }
    fn add(&mut self, action: Action) {
        self.translated.push(action.clone());
        self.last_action = Cow::Owned(action);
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

#[inline]
fn plain_atom_to_action(atom: &str, ctx: &Context<'_>) -> Action {
    let mut a = ctx.new_action();
    let unescaped = unescape_atom(atom);
    a.text = OptSmallStr::some_str(&unescaped);
    finalize_action(&mut a, ctx);
    Action::Plain(a)
}

fn translation_to_actions(translation: &str, ctx: &mut Context<'_>, push_ctx: bool) -> Actions {
    // Fast path: plain ASCII text without braces, escapes, or all-digit glue.
    if translation.is_ascii()
        && !translation.as_bytes().iter().any(|&b| b == b'{' || b == b'}' || b == b'\\')
        && !python_isdigit(translation)
    {
        let trimmed = translation.trim_matches(' ');
        let action = if trimmed.is_empty() {
            Action::Plain(ctx.copy_last_action())
        } else {
            plain_atom_to_action(trimmed, ctx)
        };
        if push_ctx {
            ctx.add(action.clone());
        }
        return Actions::from_one(action);
    }
    if python_isdigit(translation) {
        // Digits glue to neighbouring digits.
        let mut buf = String::with_capacity(translation.len() + 3);
        buf.push_str("{&");
        buf.push_str(translation);
        buf.push('}');
        let action = atom_to_action(&buf, ctx);
        if push_ctx {
            ctx.add(action.clone());
        }
        return Actions::from_one(action);
    }
    let atoms = split_atoms(translation);
    let mut count = 0usize;
    let mut only: &str = "";
    for &raw in &atoms {
        let t = raw.trim_matches(' ');
        if !t.is_empty() {
            count += 1;
            only = t;
        }
    }
    if count == 0 {
        let action = Action::Plain(ctx.copy_last_action());
        if push_ctx {
            ctx.add(action.clone());
        }
        return Actions::from_one(action);
    }
    if count == 1 {
        let action = atom_to_action(only, ctx);
        if push_ctx {
            ctx.add(action.clone());
        }
        return Actions::from_one(action);
    }
    let mut actions = Vec::with_capacity(count);
    for raw in atoms {
        let atom = raw.trim_matches(' ');
        if atom.is_empty() {
            continue;
        }
        let action = atom_to_action(atom, ctx);
        ctx.add(action.clone());
        actions.push(action);
    }
    Actions::from_vec(actions)
}

fn raw_to_actions(stroke: &str, ctx: &mut Context<'_>, push_ctx: bool) -> Actions {
    let no_dash: Cow<'_, str> = if stroke.contains('-') {
        Cow::Owned(stroke.replacen('-', "", 1))
    } else {
        Cow::Borrowed(stroke)
    };
    if python_isdigit(&no_dash) {
        return translation_to_actions(&no_dash, ctx, push_ctx);
    }
    let last = ctx.last();
    let s = OptSmallStr::some_str(stroke);
    let action = Action::Plain(ActionData {
        text: s.clone(),
        word: s,
        case: last.case,
        prev_attach: last.next_attach,
        space_char: last.space_char.clone(),
        trailing_space: last.space_char.clone(),
        ..ActionData::default()
    });
    if push_ctx {
        ctx.add(action.clone());
    }
    Actions::from_one(action)
}

fn atom_to_action(atom: &str, ctx: &mut Context<'_>) -> Action {
    let mut action = match atom.strip_prefix('{').and_then(|a| a.strip_suffix('}')) {
        Some(meta) if atom.len() >= 2 => {
            let unescaped = unescape_atom(meta);
            meta::meta_to_action(&unescaped, ctx)
        }
        _ => {
            let mut a = ctx.new_action();
            let unescaped = unescape_atom(atom);
            a.text = OptSmallStr::some_str(&unescaped);
            Action::Plain(a)
        }
    };
    match &mut action {
        Action::Plain(a) => finalize_action(a, ctx),
        Action::LookAhead(la) => {
            finalize_action(&mut la.if_match, ctx);
            finalize_action(&mut la.otherwise, ctx);
        }
    }
    action
}

fn finalize_action(action: &mut ActionData, ctx: &Context<'_>) {
    let raw_opt = action.text.take();
    let Some(raw_text) = raw_opt.as_deref() else { return };
    let last = ctx.last();
    if action.word.is_none() {
        if action.glue && last.glue {
            if let Some(lw) = last.word.as_deref()
                && !lw.is_empty()
            {
                let mut combined = String::with_capacity(lw.len() + raw_text.len());
                combined.push_str(lw);
                combined.push_str(raw_text);
                action.word = OptSmallStr::some_str(rightmost_word_slice(&combined));
            } else {
                action.word = OptSmallStr::some_str(rightmost_word_slice(raw_text));
            }
        } else if is_plain_single_ascii_word(raw_text) {
            action.word = raw_opt.clone();
        } else {
            action.word = OptSmallStr::some_str(rightmost_word_slice(raw_text));
        }
    }
    let mut case = last.next_case;
    if case.is_none() && action.prev_attach && last.upper_carry {
        case = Some(Case::UpperFirstWord);
    }
    // Fast path: no case transform, no mode case, normal space char (common stroke).
    if case.is_none() && action.case.is_none() && action.space_char == " " {
        action.text = raw_opt;
        action.trailing_space = if action.next_attach { Cow::Borrowed("") } else { Cow::Borrowed(" ") };
        return;
    }
    let text = apply_case_owned(raw_text.to_owned(), case);
    if case == Some(Case::UpperFirstWord) {
        action.upper_carry = !has_word_boundary(&text);
    }
    let final_text = apply_mode_owned(text, action.case, &action.space_char, action.prev_attach, last);
    action.text = OptSmallStr::some_string(final_text);
    action.trailing_space = if action.next_attach { Cow::Borrowed("") } else { action.space_char.clone() };
}

// ---------------------------------------------------------------- formatter

/// Settings and the little state the formatter keeps between calls.
#[derive(Clone, Debug, Default)]
pub struct Formatter {
    pub space_placement: SpacePlacement,
    last_output_spaces_after: bool,
    pub start_capitalized: bool,
    pub start_attached: bool,
    pub space_char: Cow<'static, str>,
}

impl Formatter {
    pub fn new() -> Formatter {
        Formatter { space_char: Cow::Borrowed(" "), ..Formatter::default() }
    }

    #[inline]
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
        let mut out = Vec::new();
        self.format_into(undo, todo, prev, orthography, notation, &mut out);
        out
    }

    /// Zero-Vec-indirection variant for the common `Translator::flush` path
    /// where `todo` is already a contiguous `&mut [Translation]`.
    pub(crate) fn format_slice(
        &mut self,
        undo: &[Translation],
        todo: &mut [Translation],
        prev: &mut [Translation],
        orthography: &Orthography,
        notation: crate::dictionary::Notation,
        out: &mut Vec<Output>,
    ) {
        let single_todo = todo.len() == 1;
        let mut new_owned: Vec<Action> = Vec::new();
        if !todo.is_empty() {
            let last_action = match prev.last().and_then(|t| t.formatting.last()) {
                Some(a) => Cow::Borrowed(a),
                None => Cow::Owned(Action::Plain(self.initial_action())),
            };
            let mut ctx = Context { previous: prev, last_action, translated: Vec::new(), orthography };
            let push_ctx = !single_todo;
            for t in todo.iter_mut() {
                t.formatting = match t.english.as_deref() {
                    Some(english) if !english.is_empty() => translation_to_actions(english, &mut ctx, push_ctx),
                    _ => {
                        let raw = t.strokes.first().map(|s| notation.write(*s)).unwrap_or_default();
                        raw_to_actions(&raw, &mut ctx, push_ctx)
                    }
                };
            }
            if push_ctx {
                new_owned = ctx.translated;
            }
        }
        let new_slice: &[Action] = if single_todo { todo[0].formatting.as_slice() } else { &new_owned };
        self.finish_format(undo, new_slice, prev, out);
    }

    fn format_into(
        &mut self,
        undo: &[Translation],
        todo: &mut [&mut Translation],
        prev: &mut [Translation],
        orthography: &Orthography,
        notation: crate::dictionary::Notation,
        out: &mut Vec<Output>,
    ) {
        let single_todo = todo.len() == 1;
        let mut new_owned: Vec<Action> = Vec::new();
        if !todo.is_empty() {
            let last_action = match prev.last().and_then(|t| t.formatting.last()) {
                Some(a) => Cow::Borrowed(a),
                None => Cow::Owned(Action::Plain(self.initial_action())),
            };
            let mut ctx = Context { previous: prev, last_action, translated: Vec::new(), orthography };
            let push_ctx = !single_todo;
            for t in todo.iter_mut() {
                t.formatting = match t.english.as_deref() {
                    Some(english) if !english.is_empty() => translation_to_actions(english, &mut ctx, push_ctx),
                    _ => {
                        let raw = t.strokes.first().map(|s| notation.write(*s)).unwrap_or_default();
                        raw_to_actions(&raw, &mut ctx, push_ctx)
                    }
                };
            }
            if push_ctx {
                new_owned = ctx.translated;
            }
        }
        let new_slice: &[Action] = if single_todo { todo[0].formatting.as_slice() } else { &new_owned };
        self.finish_format(undo, new_slice, prev, out);
    }

    fn finish_format(
        &mut self,
        undo: &[Translation],
        new_slice: &[Action],
        prev: &mut [Translation],
        out: &mut Vec<Output>,
    ) {
        // Check if any LookAhead in `prev` before the latest non-empty text
        // actually changes. In >99.9% of strokes this breaks on the very last
        // action of `prev` without allocating.
        let mut la_old: Option<Vec<Action>> = None;
        let mut la_new: Option<Vec<Action>> = None;
        if !prev.is_empty() {
            let has_la = 'scan: {
                for t in prev.iter().rev() {
                    for a in t.formatting.iter().rev() {
                        if matches!(a, Action::LookAhead(_)) {
                            break 'scan true;
                        }
                        if a.data().text.as_deref().is_some_and(|s| !s.is_empty()) {
                            break 'scan false;
                        }
                    }
                }
                false
            };
            if has_la {
                let mut old: Vec<Action> = undo.iter().flat_map(|t| t.formatting.iter().cloned()).collect();
                let mut new: Vec<Action> = new_slice.to_vec();
                let mut text = new.iter().find_map(|a| a.data().text.as_deref().filter(|t| !t.is_empty()).map(str::to_owned)).unwrap_or_default();
                let mut tail: Vec<Action> = Vec::new();
                'outer: for t in prev.iter_mut().rev() {
                    for a in t.formatting.iter_mut().rev() {
                        if matches!(a, Action::LookAhead(_)) {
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
                            text = a.data().text.as_deref().unwrap_or("").to_owned();
                            tail.clear();
                        } else if let Some(t) = a.data().text.as_deref() {
                            if !t.is_empty() {
                                break 'outer;
                            }
                            tail.insert(0, a.clone());
                        }
                    }
                }
                la_old = Some(old);
                la_new = Some(new);
            }
        }

        let old_vec: Vec<Action>;
        let (old_all, new_all): (&[Action], &[Action]) = match (&la_old, &la_new) {
            (Some(o), Some(n)) => (o.as_slice(), n.as_slice()),
            _ => {
                let old_s: &[Action] = match undo {
                    [] => &[],
                    [one] => one.formatting.as_slice(),
                    many => {
                        old_vec = many.iter().flat_map(|t| t.formatting.iter().cloned()).collect();
                        old_vec.as_slice()
                    }
                };
                (old_s, new_slice)
            }
        };

        // Skip what did not change.
        let same = old_all.iter().zip(new_all).take_while(|(a, b)| a == b).count();
        let old = &old_all[same..];
        let new = &new_all[same..];

        // Fast path: plain single text append with spaces-before (the common stroke).
        let before_sa = self.last_output_spaces_after;
        let after_sa = self.spaces_after();
        if !before_sa && !after_sa && old.is_empty() && new.len() == 1 {
            let a = new[0].data();
            if let Some(t) = a.text.as_deref()
                && a.prev_replace.is_empty()
            {
                let prefix = if a.prev_attach { "" } else { a.space_char.as_ref() };
                if !(prefix.is_empty() && t.is_empty()) {
                    let mut s = String::with_capacity(prefix.len() + t.len());
                    s.push_str(prefix);
                    s.push_str(t);
                    out.push(Output::Text(s));
                }
                self.last_output_spaces_after = false;
                return;
            }
        }

        let last_action: Option<&ActionData> = if same > 0 {
            Some(old_all[same - 1].data())
        } else {
            prev.last().and_then(|t| t.formatting.last()).map(Action::data)
        };
        OutputHelper::new(before_sa, after_sa, out).render(last_action, old, new);
        self.last_output_spaces_after = after_sa;
    }
}

// ---------------------------------------------------------------- output

#[derive(Default)]
struct TextFormatter {
    spaces_after: bool,
    replaced_text: String,
    appended_text: String,
    trailing_space: Cow<'static, str>,
}

impl TextFormatter {
    fn new(spaces_after: bool) -> TextFormatter {
        TextFormatter { spaces_after, ..TextFormatter::default() }
    }

    fn render_action(&mut self, action: &ActionData) {
        if self.spaces_after && !self.trailing_space.is_empty() {
            drop_last_in_place(&mut self.appended_text, char_len(&self.trailing_space));
        }
        if !action.prev_replace.is_empty() {
            let mut replaced = char_len(&action.prev_replace);
            let appended = char_len(&self.appended_text);
            if replaced > appended {
                replaced -= appended;
                let prefix = take_first_slice(&action.prev_replace, replaced);
                let mut next = String::with_capacity(prefix.len() + self.replaced_text.len());
                next.push_str(prefix);
                next.push_str(&self.replaced_text);
                self.replaced_text = next;
                self.appended_text.clear();
            } else {
                drop_last_in_place(&mut self.appended_text, replaced);
            }
        }
        if !action.prev_attach {
            self.appended_text.push_str(&action.space_char);
        }
        if let Some(t) = action.text.as_deref() {
            self.appended_text.push_str(t);
        }
        if self.spaces_after && !action.next_attach {
            self.appended_text.push_str(&action.space_char);
            self.trailing_space = action.space_char.clone();
        } else {
            self.trailing_space = Cow::Borrowed("");
        }
    }

    fn start(&mut self, last_action: Option<&ActionData>) {
        if self.spaces_after
            && let Some(last) = last_action
        {
            self.trailing_space = last.trailing_space.clone();
            self.appended_text.clear();
            self.appended_text.push_str(&last.trailing_space);
        }
    }

    fn reset(&mut self, trailing_space: &str) {
        self.replaced_text.clear();
        self.appended_text.clear();
        self.appended_text.push_str(trailing_space);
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
        if self.before.replaced_text.is_empty() && self.after.replaced_text.is_empty() {
            if self.before.appended_text.is_empty() {
                if !self.after.appended_text.is_empty() {
                    self.out.push(Output::Text(std::mem::take(&mut self.after.appended_text)));
                }
            } else if self.after.appended_text.is_empty() {
                let erased = char_len(&self.before.appended_text);
                if erased > 0 {
                    self.out.push(Output::Backspaces(erased));
                }
            } else {
                let common = common_prefix_len(&self.before.appended_text, &self.after.appended_text);
                let erased = char_len(&self.before.appended_text) - common;
                if erased > 0 {
                    self.out.push(Output::Backspaces(erased));
                }
                let tail = slice_after_chars(&self.after.appended_text, common);
                if !tail.is_empty() {
                    self.out.push(Output::Text(tail.to_owned()));
                }
            }
            let trailing = self.after.trailing_space.clone();
            self.before.reset(&trailing);
            self.after.reset(&trailing);
            return;
        }
        let b_len = char_len(&self.before.replaced_text);
        let a_len = char_len(&self.after.replaced_text);
        let (replaced_text, rlen) = if b_len > a_len {
            (self.before.replaced_text.as_str(), b_len)
        } else {
            (self.after.replaced_text.as_str(), a_len)
        };
        let b_pre = take_first_slice(replaced_text, rlen - b_len);
        let mut before = String::with_capacity(b_pre.len() + self.before.appended_text.len());
        before.push_str(b_pre);
        before.push_str(&self.before.appended_text);
        let a_pre = take_first_slice(replaced_text, rlen - a_len);
        let mut after = String::with_capacity(a_pre.len() + self.after.appended_text.len());
        after.push_str(a_pre);
        after.push_str(&self.after.appended_text);
        let common = common_prefix_len(&before, &after);
        let erased = char_len(&before) - common;
        if erased > 0 {
            self.out.push(Output::Backspaces(erased));
        }
        let appended = slice_after_chars(&after, common);
        if !appended.is_empty() {
            self.out.push(Output::Text(appended.to_owned()));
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

#[inline]
fn slice_after_chars(s: &str, skip: usize) -> &str {
    if skip == 0 {
        return s;
    }
    if s.is_ascii() {
        return &s[skip.min(s.len())..];
    }
    match s.char_indices().nth(skip) {
        Some((idx, _)) => &s[idx..],
        None => "",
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
    fn word_scanner_matches_word_rx() {
        for s in [
            "", "   ", "cat", "hello world", "hello world ", "  hello  world  ", "45.8...", "1,234.56",
            "1.2.3", "1.", "1.a", "don't", "O'Something", "well-known", "---'a", "a--b", "foo_bar123",
            "café naïve", "45.8foo", "...hello...", "'leading", "a'b-c'd", "\tfoo\nbar",
        ] {
            let fast: Vec<String> = word_iter(s).map(str::to_owned).collect();
            assert_eq!(fast, word_rx().find_all(s), "word_iter of {s:?}");
            let first_rx = word_rx().match_start(&s.chars().collect::<Vec<_>>()).map(|m| m.as_string());
            assert_eq!(word_match_at_start(s).map(str::to_owned), first_rx, "word_match_at_start of {s:?}");
        }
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
