//! A small backtracking regular-expression engine with Python `re`
//! semantics, standard library only.
//!
//! Plover's formatter and orthography rules are written as Python regexes.
//! Keeping the patterns verbatim (rather than hand-translating each one) is
//! the safest port, so this module implements the subset they use:
//!
//! - literals, `.`, classes `[a-z]`, `[^...]`, `\d \w \s \D \W \S`
//! - groups `( )`, `(?: )`, `(?P<name> )`, alternation `|`
//! - quantifiers `* + ? {m} {m,} {m,n}`, greedy and lazy (`*?` ...)
//! - anchors `^ $ \A \Z \b \B`, lookahead `(?= )` `(?! )`,
//!   fixed-width lookbehind `(?<= )` `(?<! )`, backreferences `\1`
//! - flags: ignore case, dot-all (also inline `(?i)` / `(?s)` at the start)
//!
//! Positions are in characters (Python string indices), not bytes.

use std::cell::Cell;
use std::fmt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub ignore_case: bool,
    pub dot_all: bool,
}

#[derive(Clone, Debug)]
enum ClassItem {
    Range(char, char),
    Digit(bool),
    Word(bool),
    Space(bool),
}

#[derive(Clone, Debug)]
enum Node {
    Empty,
    Char(char),
    Any,
    Class(Vec<ClassItem>, bool),
    Start,
    End,
    StartText,
    EndText,
    WordBoundary(bool),
    Group(Box<Node>, Option<usize>),
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat { node: Box<Node>, min: usize, max: Option<usize>, greedy: bool },
    Backref(usize),
    Look { node: Box<Node>, ahead: bool, negate: bool, width: usize },
}

/// A compile error: the pattern and what is wrong with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub pattern: String,
    pub message: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bad regex {:?}: {}", self.pattern, self.message)
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Debug)]
pub struct Regex {
    node: Node,
    groups: usize,
    names: Vec<(String, usize)>,
    flags: Flags,
}

type Spans = Vec<Option<(usize, usize)>>;

/// A successful match. Group 0 is the whole match.
#[derive(Clone, Debug)]
pub struct Match<'t> {
    text: &'t [char],
    spans: Spans,
}

impl Match<'_> {
    pub fn span(&self, group: usize) -> Option<(usize, usize)> {
        self.spans.get(group).copied().flatten()
    }
    pub fn start(&self) -> usize {
        self.spans[0].unwrap().0
    }
    pub fn end(&self) -> usize {
        self.spans[0].unwrap().1
    }
    /// The text of a group, `None` if it did not take part in the match.
    pub fn group(&self, group: usize) -> Option<String> {
        self.span(group).map(|(s, e)| self.text[s..e].iter().collect())
    }
    pub fn as_string(&self) -> String {
        self.group(0).unwrap_or_default()
    }
}

impl Regex {
    pub fn new(pattern: &str) -> Result<Regex, Error> {
        Regex::with_flags(pattern, Flags::default())
    }

    pub fn with_flags(pattern: &str, flags: Flags) -> Result<Regex, Error> {
        let mut p = Parser { chars: pattern.chars().collect(), pos: 0, groups: 0, names: Vec::new(), flags };
        p.inline_flags();
        let node = p.alt().map_err(|message| Error { pattern: pattern.to_owned(), message })?;
        if p.pos < p.chars.len() {
            return Err(Error { pattern: pattern.to_owned(), message: "unbalanced parenthesis".into() });
        }
        Ok(Regex { node, groups: p.groups, names: p.names, flags: p.flags })
    }

    /// Number of capturing groups.
    pub fn groups(&self) -> usize {
        self.groups
    }

    pub fn group_index(&self, name: &str) -> Option<usize> {
        self.names.iter().find(|(n, _)| n == name).map(|(_, i)| *i)
    }

    fn try_at<'t>(&self, text: &'t [char], start: usize, full: bool, must_advance: bool) -> Option<Match<'t>> {
        let m = Matcher { text, flags: self.flags, steps: Cell::new(0), depth: Cell::new(0) };
        let mut caps: Spans = vec![None; self.groups + 1];
        let mut end = None;
        let ok = m.run(&self.node, start, &mut caps, &mut |pos, _caps| {
            if (full && pos != text.len()) || (must_advance && pos == start) {
                return false;
            }
            end = Some(pos);
            true
        });
        if !ok {
            return None;
        }
        caps[0] = Some((start, end?));
        Some(Match { text, spans: caps })
    }

    /// Python's `re.match`: a match that starts at the beginning.
    pub fn match_start<'t>(&self, text: &'t [char]) -> Option<Match<'t>> {
        self.try_at(text, 0, false, false)
    }

    /// Python's `re.search` from `start`. With `must_advance`, an empty match
    /// at `start` itself is refused (how `findall` and `split` step on).
    pub fn search_from<'t>(&self, text: &'t [char], start: usize, must_advance: bool) -> Option<Match<'t>> {
        (start..=text.len()).find_map(|pos| self.try_at(text, pos, false, must_advance && pos == start))
    }

    pub fn is_match_start(&self, text: &str) -> bool {
        let chars: Vec<char> = text.chars().collect();
        self.match_start(&chars).is_some()
    }

    /// Every non-overlapping match, left to right (Python 3.7+ rules for
    /// empty matches).
    pub fn find_iter<'t>(&self, text: &'t [char]) -> Vec<Match<'t>> {
        let mut out = Vec::new();
        let mut pos = 0;
        let mut must_advance = false;
        while pos <= text.len() {
            let Some(m) = self.search_from(text, pos, must_advance) else { break };
            must_advance = m.start() == m.end();
            pos = m.end();
            out.push(m);
        }
        out
    }

    /// Python's `findall` for a pattern without groups: the matched texts.
    pub fn find_all(&self, text: &str) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        self.find_iter(&chars).iter().map(Match::as_string).collect()
    }

    /// Python's `re.split`: pieces between matches, with the groups of each
    /// match in between (`None` for a group that did not take part).
    pub fn split(&self, text: &str, max_split: usize) -> Vec<Option<String>> {
        let chars: Vec<char> = text.chars().collect();
        let mut out = Vec::new();
        let mut last = 0;
        let mut pos = 0;
        let mut must_advance = false;
        let mut n = 0;
        while max_split == 0 || n < max_split {
            if pos > chars.len() {
                break;
            }
            let Some(m) = self.search_from(&chars, pos, must_advance) else { break };
            out.push(Some(chars[last..m.start()].iter().collect()));
            for g in 1..=self.groups {
                out.push(m.group(g));
            }
            n += 1;
            must_advance = m.start() == m.end();
            last = m.end();
            pos = m.end();
        }
        out.push(Some(chars[last..].iter().collect()));
        out
    }

    /// Python's `Match.expand`: `\1`, `\g<1>`, `\g<name>` and escapes.
    pub fn expand(&self, m: &Match<'_>, template: &str) -> String {
        let t: Vec<char> = template.chars().collect();
        let mut out = String::new();
        let mut i = 0;
        while i < t.len() {
            let c = t[i];
            i += 1;
            if c != '\\' || i >= t.len() {
                out.push(c);
                continue;
            }
            let e = t[i];
            i += 1;
            match e {
                '0'..='9' => {
                    let mut n = e.to_digit(10).unwrap() as usize;
                    if i < t.len() && t[i].is_ascii_digit() && n * 10 + (t[i].to_digit(10).unwrap() as usize) <= self.groups {
                        n = n * 10 + t[i].to_digit(10).unwrap() as usize;
                        i += 1;
                    }
                    out.push_str(&m.group(n).unwrap_or_default());
                }
                'g' if t.get(i) == Some(&'<') => {
                    let close = t[i..].iter().position(|&c| c == '>').map_or(t.len(), |p| i + p);
                    let name: String = t[i + 1..close].iter().collect();
                    i = close + 1;
                    let n = name.parse().ok().or_else(|| self.group_index(&name)).unwrap_or(usize::MAX);
                    out.push_str(&m.group(n).unwrap_or_default());
                }
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '\\' => out.push('\\'),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
        }
        out
    }

    /// Python's `re.sub` with a template.
    pub fn replace_all(&self, text: &str, template: &str) -> String {
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::new();
        let mut last = 0;
        for m in self.find_iter(&chars) {
            out.extend(&chars[last..m.start()]);
            out.push_str(&self.expand(&m, template));
            last = m.end();
        }
        out.extend(&chars[last..]);
        out
    }
}

// ---------------------------------------------------------------- parsing

struct Parser {
    chars: Vec<char>,
    pos: usize,
    groups: usize,
    names: Vec<(String, usize)>,
    flags: Flags,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn starts_with(&self, s: &str) -> bool {
        let s: Vec<char> = s.chars().collect();
        self.chars[self.pos..].starts_with(&s)
    }

    /// `(?i)`, `(?s)`, `(?is)` at the start of the pattern.
    fn inline_flags(&mut self) {
        while self.starts_with("(?") {
            let mut i = self.pos + 2;
            let mut flags = self.flags;
            while let Some(&c) = self.chars.get(i) {
                match c {
                    'i' => flags.ignore_case = true,
                    's' => flags.dot_all = true,
                    'm' | 'x' | 'u' | 'a' | 'L' => {}
                    _ => break,
                }
                i += 1;
            }
            if i > self.pos + 2 && self.chars.get(i) == Some(&')') {
                self.flags = flags;
                self.pos = i + 1;
            } else {
                break;
            }
        }
    }

    fn alt(&mut self) -> Result<Node, String> {
        let mut branches = vec![self.concat()?];
        while self.eat('|') {
            branches.push(self.concat()?);
        }
        Ok(if branches.len() == 1 { branches.pop().unwrap() } else { Node::Alt(branches) })
    }

    fn concat(&mut self) -> Result<Node, String> {
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.atom()?;
            let atom = self.quantifier(atom)?;
            items.push(atom);
        }
        Ok(match items.len() {
            0 => Node::Empty,
            1 => items.pop().unwrap(),
            _ => Node::Concat(items),
        })
    }

    fn number(&mut self) -> Result<Option<usize>, String> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
        }
        if self.pos == start {
            return Ok(None);
        }
        let text: String = self.chars[start..self.pos].iter().collect();
        text.parse().map(Some).map_err(|_| "number too large".into())
    }

    fn quantifier(&mut self, atom: Node) -> Result<Node, String> {
        let (min, max) = match self.peek() {
            Some('*') => {
                self.pos += 1;
                (0, None)
            }
            Some('+') => {
                self.pos += 1;
                (1, None)
            }
            Some('?') => {
                self.pos += 1;
                (0, Some(1))
            }
            Some('{') => {
                let save = self.pos;
                self.pos += 1;
                let min = self.number()?;
                let (min, max) = if self.eat(',') {
                    (min.unwrap_or(0), self.number()?)
                } else {
                    match min {
                        Some(n) => (n, Some(n)),
                        None => {
                            self.pos = save;
                            return Ok(atom);
                        }
                    }
                };
                if !self.eat('}') {
                    // Not a quantifier: Python reads `{` literally.
                    self.pos = save;
                    return Ok(atom);
                }
                if max.is_some_and(|m| m < min) {
                    return Err("min repeat greater than max repeat".into());
                }
                (min, max)
            }
            _ => return Ok(atom),
        };
        if matches!(atom, Node::Start | Node::End | Node::Empty) {
            return Err("nothing to repeat".into());
        }
        let greedy = !self.eat('?');
        Ok(Node::Repeat { node: Box::new(atom), min, max, greedy })
    }

    fn atom(&mut self) -> Result<Node, String> {
        let c = self.peek().ok_or("unexpected end")?;
        self.pos += 1;
        Ok(match c {
            '.' => Node::Any,
            '^' => Node::Start,
            '$' => Node::End,
            '[' => self.class()?,
            '(' => self.group()?,
            '\\' => self.escape(false)?.into_node(),
            '*' | '+' | '?' => return Err("nothing to repeat".into()),
            c => Node::Char(c),
        })
    }

    fn group(&mut self) -> Result<Node, String> {
        let node = if self.eat('?') {
            if self.eat(':') {
                Node::Group(Box::new(self.alt()?), None)
            } else if self.eat('=') || self.starts_with("!") {
                let negate = self.eat('!');
                let inner = self.alt()?;
                Node::Look { node: Box::new(inner), ahead: true, negate, width: 0 }
            } else if self.eat('<') && (self.peek() == Some('=') || self.peek() == Some('!')) {
                let negate = self.peek() == Some('!');
                self.pos += 1;
                let inner = self.alt()?;
                let width = fixed_width(&inner).ok_or("look-behind requires fixed-width pattern")?;
                Node::Look { node: Box::new(inner), ahead: false, negate, width }
            } else if self.eat('P') && self.eat('<') {
                let start = self.pos;
                while self.peek().is_some_and(|c| c != '>') {
                    self.pos += 1;
                }
                let name: String = self.chars[start..self.pos].iter().collect();
                if !self.eat('>') {
                    return Err("unterminated group name".into());
                }
                self.groups += 1;
                let index = self.groups;
                self.names.push((name, index));
                Node::Group(Box::new(self.alt()?), Some(index))
            } else {
                return Err("unsupported group".into());
            }
        } else {
            self.groups += 1;
            let index = self.groups;
            Node::Group(Box::new(self.alt()?), Some(index))
        };
        if !self.eat(')') {
            return Err("missing )".into());
        }
        Ok(node)
    }

    fn escape(&mut self, in_class: bool) -> Result<Escape, String> {
        let c = self.peek().ok_or("bad escape (end of pattern)")?;
        self.pos += 1;
        Ok(match c {
            'd' => Escape::Item(ClassItem::Digit(true)),
            'D' => Escape::Item(ClassItem::Digit(false)),
            'w' => Escape::Item(ClassItem::Word(true)),
            'W' => Escape::Item(ClassItem::Word(false)),
            's' => Escape::Item(ClassItem::Space(true)),
            'S' => Escape::Item(ClassItem::Space(false)),
            'n' => Escape::Char('\n'),
            't' => Escape::Char('\t'),
            'r' => Escape::Char('\r'),
            'f' => Escape::Char('\u{c}'),
            'v' => Escape::Char('\u{b}'),
            'a' => Escape::Char('\u{7}'),
            'b' if in_class => Escape::Char('\u{8}'),
            'b' => Escape::Node(Node::WordBoundary(true)),
            'B' if !in_class => Escape::Node(Node::WordBoundary(false)),
            'A' if !in_class => Escape::Node(Node::StartText),
            'Z' if !in_class => Escape::Node(Node::EndText),
            // Hex digits only: from_str_radix alone would take a sign (`\x+1`).
            'x' => {
                let hex: String = self.chars.get(self.pos..self.pos + 2).filter(|d| d.iter().all(char::is_ascii_hexdigit)).ok_or("bad \\x")?.iter().collect();
                self.pos += 2;
                Escape::Char(char::from_u32(u32::from_str_radix(&hex, 16).map_err(|_| "bad \\x")?).ok_or("bad \\x")?)
            }
            'u' => {
                let hex: String = self.chars.get(self.pos..self.pos + 4).filter(|d| d.iter().all(char::is_ascii_hexdigit)).ok_or("bad \\u")?.iter().collect();
                self.pos += 4;
                Escape::Char(char::from_u32(u32::from_str_radix(&hex, 16).map_err(|_| "bad \\u")?).ok_or("bad \\u")?)
            }
            '1'..='9' if !in_class => {
                self.pos -= 1;
                let n = self.number()?.ok_or("bad group reference")?;
                Escape::Node(Node::Backref(n))
            }
            c if c.is_ascii_alphanumeric() => return Err(format!("bad escape \\{c}")),
            c => Escape::Char(c),
        })
    }

    fn class(&mut self) -> Result<Node, String> {
        let negate = self.eat('^');
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let c = self.peek().ok_or("unterminated character set")?;
            if c == ']' && !first {
                self.pos += 1;
                break;
            }
            first = false;
            self.pos += 1;
            let lo = if c == '\\' {
                match self.escape(true)? {
                    Escape::Char(c) => c,
                    Escape::Item(item) => {
                        items.push(item);
                        continue;
                    }
                    Escape::Node(_) => return Err("bad escape in set".into()),
                }
            } else {
                c
            };
            if self.peek() == Some('-') && self.chars.get(self.pos + 1).is_some_and(|&c| c != ']') {
                self.pos += 1;
                let c = self.peek().unwrap();
                self.pos += 1;
                let hi = if c == '\\' {
                    match self.escape(true)? {
                        Escape::Char(c) => c,
                        _ => return Err("bad character range".into()),
                    }
                } else {
                    c
                };
                if hi < lo {
                    return Err("bad character range".into());
                }
                items.push(ClassItem::Range(lo, hi));
            } else {
                items.push(ClassItem::Range(lo, lo));
            }
        }
        Ok(Node::Class(items, negate))
    }
}

enum Escape {
    Char(char),
    Item(ClassItem),
    Node(Node),
}

impl Escape {
    fn into_node(self) -> Node {
        match self {
            Escape::Char(c) => Node::Char(c),
            Escape::Item(item) => Node::Class(vec![item], false),
            Escape::Node(n) => n,
        }
    }
}

/// Width of a pattern that always matches the same number of characters.
fn fixed_width(node: &Node) -> Option<usize> {
    match node {
        Node::Empty | Node::Start | Node::End | Node::StartText | Node::EndText | Node::WordBoundary(_) | Node::Look { .. } => Some(0),
        Node::Char(_) | Node::Any | Node::Class(..) => Some(1),
        Node::Group(n, _) => fixed_width(n),
        Node::Concat(items) => items.iter().try_fold(0usize, |acc, item| acc.checked_add(fixed_width(item)?)),
        Node::Alt(branches) => {
            let first = fixed_width(&branches[0])?;
            branches.iter().all(|b| fixed_width(b) == Some(first)).then_some(first)
        }
        Node::Repeat { node, min, max, .. } => (Some(*min) == *max).then(|| fixed_width(node)?.checked_mul(*min)).flatten(),
        Node::Backref(_) => None,
    }
}

// ---------------------------------------------------------------- matching

/// Python's `\w`: letters, digits and underscore (Unicode).
pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Python's `\d`: decimal digits (Unicode).
pub fn is_digit_char(c: char) -> bool {
    c.is_ascii_digit() || (!c.is_ascii() && c.is_numeric() && c.to_digit(10).is_none() && is_decimal(c))
}

fn is_decimal(c: char) -> bool {
    // Unicode decimal digits come in runs of ten starting at a code point
    // ending in 0 (or 6 for a few scripts); `is_numeric` also covers
    // fractions and Roman numerals, which `\d` does not.
    c.is_numeric() && !matches!(c, '\u{2150}'..='\u{218F}' | '\u{00BC}'..='\u{00BE}' | '\u{00B2}' | '\u{00B3}' | '\u{00B9}')
}

struct Matcher<'t> {
    text: &'t [char],
    flags: Flags,
    steps: Cell<usize>,
    /// How deep `run` is nested now: each level is a few stack frames.
    depth: Cell<usize>,
}

const MAX_STEPS: usize = 1_000_000;
/// Deeper than this the match fails rather than overflow the stack. Repeats
/// of one character don't nest (see [`Matcher::repeat_one`]), so only a
/// repeated group over thousands of characters gets here.
const MAX_DEPTH: usize = 2_000;

fn fold(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

impl Matcher<'_> {
    fn item_matches(&self, item: &ClassItem, c: char) -> bool {
        match *item {
            ClassItem::Range(lo, hi) => {
                if (lo..=hi).contains(&c) {
                    return true;
                }
                if self.flags.ignore_case {
                    let l = fold(c);
                    let u = c.to_uppercase().next().unwrap_or(c);
                    return (lo..=hi).contains(&l) || (lo..=hi).contains(&u);
                }
                false
            }
            ClassItem::Digit(yes) => is_digit_char(c) == yes,
            ClassItem::Word(yes) => is_word_char(c) == yes,
            ClassItem::Space(yes) => c.is_whitespace() == yes,
        }
    }

    fn is_word_at(&self, pos: usize) -> bool {
        self.text.get(pos).is_some_and(|&c| is_word_char(c))
    }

    /// Matches `node` at `pos`, then calls `k` with the end position. Returns
    /// true as soon as some way of matching makes `k` succeed.
    /// Whether a one-character node (`Char`, `Any`, `Class`) matches at `pos`.
    fn one(&self, node: &Node, pos: usize) -> bool {
        let Some(&t) = self.text.get(pos) else { return false };
        match node {
            Node::Char(c) => t == *c || (self.flags.ignore_case && fold(t) == fold(*c)),
            Node::Any => self.flags.dot_all || t != '\n',
            Node::Class(items, negate) => items.iter().any(|i| self.item_matches(i, t)) != *negate,
            _ => false,
        }
    }

    fn run(&self, node: &Node, pos: usize, caps: &mut Spans, k: &mut dyn FnMut(usize, &mut Spans) -> bool) -> bool {
        self.steps.set(self.steps.get() + 1);
        if self.steps.get() > MAX_STEPS || self.depth.get() >= MAX_DEPTH {
            return false;
        }
        self.depth.set(self.depth.get() + 1);
        let found = self.run_node(node, pos, caps, k);
        self.depth.set(self.depth.get() - 1);
        found
    }

    fn run_node(&self, node: &Node, pos: usize, caps: &mut Spans, k: &mut dyn FnMut(usize, &mut Spans) -> bool) -> bool {
        let text = self.text;
        match node {
            Node::Empty => k(pos, caps),
            Node::Char(_) | Node::Any | Node::Class(..) => self.one(node, pos) && k(pos + 1, caps),
            Node::Start | Node::StartText => pos == 0 && k(pos, caps),
            Node::End => (pos == text.len() || (pos + 1 == text.len() && text[pos] == '\n')) && k(pos, caps),
            Node::EndText => pos == text.len() && k(pos, caps),
            Node::WordBoundary(yes) => {
                let boundary = (pos > 0 && self.is_word_at(pos - 1)) != self.is_word_at(pos);
                boundary == *yes && k(pos, caps)
            }
            Node::Group(inner, None) => self.run(inner, pos, caps, k),
            Node::Group(inner, Some(i)) => {
                let i = *i;
                self.run(inner, pos, caps, &mut |end, caps: &mut Spans| {
                    let old = caps[i];
                    caps[i] = Some((pos, end));
                    if k(end, caps) {
                        return true;
                    }
                    caps[i] = old;
                    false
                })
            }
            Node::Concat(items) => self.concat(items, pos, caps, k),
            Node::Alt(branches) => branches.iter().any(|b| self.run(b, pos, caps, k)),
            Node::Repeat { node, min, max, greedy } if matches!(**node, Node::Char(_) | Node::Any | Node::Class(..)) => {
                self.repeat_one(node, *min, *max, *greedy, pos, caps, k)
            }
            Node::Repeat { node, min, max, greedy } => self.repeat(node, *min, *max, *greedy, 0, pos, usize::MAX, caps, k),
            Node::Backref(i) => {
                let Some(Some((s, e))) = caps.get(*i).copied() else { return false };
                let len = e - s;
                if pos + len > text.len() {
                    return false;
                }
                let same = (0..len).all(|j| {
                    let (a, b) = (text[s + j], text[pos + j]);
                    a == b || (self.flags.ignore_case && fold(a) == fold(b))
                });
                same && k(pos + len, caps)
            }
            Node::Look { node, ahead, negate, width } => {
                let start = if *ahead {
                    pos
                } else if pos >= *width {
                    pos - width
                } else {
                    return *negate && k(pos, caps);
                };
                let mut inner_caps = caps.clone();
                let found = self.run(node, start, &mut inner_caps, &mut |end, _| *ahead || end == pos);
                if found != *negate {
                    if found && !*negate {
                        *caps = inner_caps;
                    }
                    k(pos, caps)
                } else {
                    false
                }
            }
        }
    }

    fn concat(&self, items: &[Node], pos: usize, caps: &mut Spans, k: &mut dyn FnMut(usize, &mut Spans) -> bool) -> bool {
        match items.split_first() {
            None => k(pos, caps),
            Some((first, rest)) => self.run(first, pos, caps, &mut |p, caps: &mut Spans| self.concat(rest, p, caps, k)),
        }
    }

    /// A repeat of one character, in a loop: the same choices in the same
    /// order as [`Matcher::repeat`], without a level of nesting per
    /// character (a long run of text would overflow the stack).
    #[allow(clippy::too_many_arguments)]
    fn repeat_one(&self, node: &Node, min: usize, max: Option<usize>, greedy: bool, pos: usize, caps: &mut Spans, k: &mut dyn FnMut(usize, &mut Spans) -> bool) -> bool {
        let limit = max.unwrap_or(usize::MAX);
        let mut n = 0;
        while n < limit && self.one(node, pos + n) {
            n += 1;
        }
        self.steps.set(self.steps.get().saturating_add(n));
        if n < min {
            return false;
        }
        let mut try_at = |count: usize| {
            self.steps.set(self.steps.get().saturating_add(1));
            self.steps.get() <= MAX_STEPS && k(pos + count, caps)
        };
        if greedy { (min..=n).rev().any(&mut try_at) } else { (min..=n).any(&mut try_at) }
    }

    #[allow(clippy::too_many_arguments)]
    fn repeat(
        &self,
        node: &Node,
        min: usize,
        max: Option<usize>,
        greedy: bool,
        count: usize,
        pos: usize,
        last: usize,
        caps: &mut Spans,
        k: &mut dyn FnMut(usize, &mut Spans) -> bool,
    ) -> bool {
        let can_more = max.is_none_or(|m| count < m) && (count < min || pos != last);
        let more = |caps: &mut Spans, k: &mut dyn FnMut(usize, &mut Spans) -> bool| {
            can_more
                && self.run(node, pos, caps, &mut |p, caps: &mut Spans| {
                    // An empty iteration after the minimum would loop forever.
                    if p == pos && count >= min {
                        return false;
                    }
                    self.repeat(node, min, max, greedy, count + 1, p, pos, caps, k)
                })
        };
        if count < min {
            return more(caps, k);
        }
        // Not identical: `||` stops at the first branch that succeeds.
        #[allow(clippy::if_same_then_else)]
        if greedy {
            more(caps, k) || k(pos, caps)
        } else {
            k(pos, caps) || more(caps, k)
        }
    }
}
