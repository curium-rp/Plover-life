//! Reads the data of a Python file without running it (`git-history.md` §7.7).
//!
//! Lapwing's rule dictionaries are Python files: tables at the top level and
//! code that reads them. Plover-life keeps the code in Rust and reads only the
//! tables, so the file shown in the stack is the real upstream file.
//!
//! Only `NAME = <expression>` at the top level is read, in file order; every
//! other statement (`import`, `def` and its body, `if`, ...) is skipped. An
//! expression may be:
//!
//! - a string (raw, joined when adjacent), an integer, `True`, `False`, `None`;
//! - a list, tuple, set or dict;
//! - a name set earlier in the file, a subscript of one (`TO_BE["past"]`);
//! - `+` of two of those, unary `-` of an integer;
//! - a list, set or dict comprehension: `for` clauses over a list, tuple,
//!   set, dict (its keys) or string, without `if`.
//!
//! Anything else (a call, an attribute, an operator not listed) makes that
//! name an error, kept with the line and column; the other names still read.
//! Nothing runs, and nothing is imported.

use std::collections::HashMap;
use std::fmt;

/// A value read from a Python file.
#[derive(Clone, Debug, PartialEq)]
pub enum Py {
    None,
    Bool(bool),
    Int(i64),
    Str(String),
    List(Vec<Py>),
    Tuple(Vec<Py>),
    Set(Vec<Py>),
    /// In file order, as Python keeps it.
    Dict(Vec<(Py, Py)>),
}

impl Py {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Py::Str(s) => Some(s),
            _ => None,
        }
    }

    /// A dict's value for `key`.
    pub fn get(&self, key: &Py) -> Option<&Py> {
        match self {
            Py::Dict(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// A dict's value for a text key.
    pub fn get_str(&self, key: &str) -> Option<&Py> {
        self.get(&Py::Str(key.to_owned()))
    }

    /// The items of a list, tuple or set.
    pub fn items(&self) -> Option<&[Py]> {
        match self {
            Py::List(v) | Py::Tuple(v) | Py::Set(v) => Some(v),
            _ => None,
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Py::None => "None",
            Py::Bool(_) => "bool",
            Py::Int(_) => "int",
            Py::Str(_) => "str",
            Py::List(_) => "list",
            Py::Tuple(_) => "tuple",
            Py::Set(_) => "set",
            Py::Dict(_) => "dict",
        }
    }
}

/// Why a name couldn't be read: what, and where in the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PyError {
    pub line: usize,
    pub column: usize,
    pub message: String,
}

impl fmt::Display for PyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}, column {}: {}", self.line, self.column, self.message)
    }
}

/// The top-level names of a Python file, each read or an error.
#[derive(Clone, Debug, Default)]
pub struct PyModule {
    names: HashMap<String, Result<Py, PyError>>,
    order: Vec<String>,
}

impl PyModule {
    /// Reads `source`. A file that can't be split into tokens at all (an
    /// unclosed string or bracket) is an error; otherwise each name is read
    /// on its own.
    pub fn parse(source: &str) -> Result<PyModule, PyError> {
        let tokens = Lexer::new(source).run()?;
        let mut module = PyModule::default();
        for statement in statements(&tokens) {
            module.statement(statement);
        }
        Ok(module)
    }

    /// The value of a top-level name.
    pub fn get(&self, name: &str) -> Result<&Py, String> {
        match self.names.get(name) {
            Some(Ok(value)) => Ok(value),
            Some(Err(e)) => Err(format!("{name}: {e}")),
            None => Err(format!("no {name}")),
        }
    }

    /// Every name read, in the order first set.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.order.iter().map(String::as_str)
    }

    fn set(&mut self, name: &str, value: Result<Py, PyError>) {
        if !self.names.contains_key(name) {
            self.order.push(name.to_owned());
        }
        self.names.insert(name.to_owned(), value);
    }

    fn statement(&mut self, tokens: &[Token]) {
        // Only statements at the top level: the body of a `def` is indented.
        let Some(first) = tokens.first() else { return };
        if first.column != 1 {
            return;
        }
        let Tok::Name(name) = &first.tok else { return };
        if matches!(name.as_str(), "import" | "from" | "def" | "class" | "if" | "for" | "while" | "try" | "with" | "assert" | "del" | "global" | "return" | "pass" | "raise" | "async" | "elif" | "else" | "except" | "finally") {
            return;
        }
        match tokens.get(1).map(|t| &t.tok) {
            Some(Tok::Op("=")) => {}
            // `X += ...` changes a table with code: the name can't be trusted.
            Some(Tok::Op(op)) if op.ends_with('=') && !matches!(*op, "==" | "!=" | "<=" | ">=") => {
                let t = &tokens[1];
                self.set(name, Err(PyError { line: t.line, column: t.column, message: format!("changed by `{op}`") }));
                return;
            }
            _ => return,
        }
        let rest = &tokens[2..];
        let value = Parser { tokens: rest, at: 0, end: last_place(tokens), depth: 0 }.whole().and_then(|expr| self.eval(&expr, &mut Vec::new()));
        self.set(name, value);
    }

    fn eval(&self, expr: &Expr, scope: &mut Vec<(String, Py)>) -> Result<Py, PyError> {
        let fail = |message: String| Err(PyError { line: expr.line, column: expr.column, message });
        match &expr.kind {
            Kind::Value(v) => Ok(v.clone()),
            Kind::Name(name) => {
                if let Some((_, v)) = scope.iter().rev().find(|(n, _)| n == name) {
                    return Ok(v.clone());
                }
                match self.names.get(name) {
                    Some(Ok(v)) => Ok(v.clone()),
                    Some(Err(e)) => fail(format!("{name} could not be read ({e})")),
                    None => fail(format!("{name} is not set before this")),
                }
            }
            Kind::List(items) => Ok(Py::List(self.eval_all(items, scope)?)),
            Kind::Tuple(items) => Ok(Py::Tuple(self.eval_all(items, scope)?)),
            Kind::Set(items) => Ok(Py::Set(dedupe(self.eval_all(items, scope)?))),
            Kind::Dict(pairs) => {
                let mut out = Vec::with_capacity(pairs.len());
                for (k, v) in pairs {
                    insert(&mut out, self.eval(k, scope)?, self.eval(v, scope)?);
                }
                Ok(Py::Dict(out))
            }
            Kind::Index(on, index) => {
                let on_value = self.eval(on, scope)?;
                let key = self.eval(index, scope)?;
                match (&on_value, &key) {
                    (Py::Dict(_), _) => on_value.get(&key).cloned().map_or_else(|| fail(format!("no key {}", show(&key))), Ok),
                    (Py::List(v) | Py::Tuple(v), Py::Int(i)) => at_index(v.len(), *i).map(|i| v[i].clone()).map_or_else(|| fail(format!("no item {i}")), Ok),
                    (Py::Str(s), Py::Int(i)) => {
                        let chars: Vec<char> = s.chars().collect();
                        at_index(chars.len(), *i).map(|i| Py::Str(chars[i].to_string())).map_or_else(|| fail(format!("no character {i}")), Ok)
                    }
                    _ => fail(format!("can't index a {} with a {}", on_value.kind(), key.kind())),
                }
            }
            Kind::Add(a, b) => match (self.eval(a, scope)?, self.eval(b, scope)?) {
                (Py::Str(a), Py::Str(b)) if a.len() + b.len() > MAX_SIZE => fail(too_big()),
                (Py::Str(a), Py::Str(b)) => Ok(Py::Str(a + &b)),
                (Py::Int(a), Py::Int(b)) => a.checked_add(b).map(Py::Int).map_or_else(|| fail("number too big".into()), Ok),
                (Py::List(a) | Py::Tuple(a), Py::List(b) | Py::Tuple(b)) if a.len() + b.len() > MAX_SIZE => fail(too_big()),
                (Py::List(mut a), Py::List(b)) => {
                    a.extend(b);
                    Ok(Py::List(a))
                }
                (Py::Tuple(mut a), Py::Tuple(b)) => {
                    a.extend(b);
                    Ok(Py::Tuple(a))
                }
                (a, b) => fail(format!("can't add a {} and a {}", a.kind(), b.kind())),
            },
            Kind::Neg(a) => match self.eval(a, scope)? {
                Py::Int(i) => i.checked_neg().map(Py::Int).map_or_else(|| fail("number too big".into()), Ok),
                other => fail(format!("can't negate a {}", other.kind())),
            },
            Kind::Comp { shape, element, value, clauses } => {
                let mut out = Comp { list: Vec::new(), dict: Vec::new() };
                self.comprehend(element, value.as_deref(), clauses, scope, &mut out)?;
                Ok(match shape {
                    Shape::List => Py::List(out.list),
                    Shape::Set => Py::Set(dedupe(out.list)),
                    Shape::Dict => Py::Dict(out.dict),
                })
            }
        }
    }

    fn eval_all(&self, items: &[Expr], scope: &mut Vec<(String, Py)>) -> Result<Vec<Py>, PyError> {
        items.iter().map(|e| self.eval(e, scope)).collect()
    }

    fn comprehend(&self, element: &Expr, value: Option<&Expr>, clauses: &[(Vec<String>, Expr)], scope: &mut Vec<(String, Py)>, out: &mut Comp) -> Result<(), PyError> {
        let Some(((targets, source), rest)) = clauses.split_first() else {
            if out.list.len().max(out.dict.len()) >= MAX_SIZE {
                return Err(PyError { line: element.line, column: element.column, message: too_big() });
            }
            match value {
                Some(v) => {
                    let (k, v) = (self.eval(element, scope)?, self.eval(v, scope)?);
                    insert(&mut out.dict, k, v);
                }
                None => out.list.push(self.eval(element, scope)?),
            }
            return Ok(());
        };
        let items = match self.eval(source, scope)? {
            Py::List(v) | Py::Tuple(v) | Py::Set(v) => v,
            Py::Dict(pairs) => pairs.into_iter().map(|(k, _)| k).collect(),
            Py::Str(s) => s.chars().map(|c| Py::Str(c.to_string())).collect(),
            other => return Err(PyError { line: source.line, column: source.column, message: format!("can't loop over a {}", other.kind()) }),
        };
        for item in items {
            let bound = scope.len();
            if let [one] = targets.as_slice() {
                scope.push((one.clone(), item));
            } else {
                let parts = item.items().filter(|p| p.len() == targets.len()).ok_or_else(|| PyError { line: source.line, column: source.column, message: format!("can't unpack into {} names", targets.len()) })?;
                scope.extend(targets.iter().cloned().zip(parts.iter().cloned()));
            }
            let result = self.comprehend(element, value, rest, scope, out);
            scope.truncate(bound);
            result?;
        }
        Ok(())
    }
}

struct Comp {
    list: Vec<Py>,
    dict: Vec<(Py, Py)>,
}

/// A dict's insert: a key set again keeps its place.
fn insert(pairs: &mut Vec<(Py, Py)>, key: Py, value: Py) {
    match pairs.iter_mut().find(|(k, _)| *k == key) {
        Some(pair) => pair.1 = value,
        None => pairs.push((key, value)),
    }
}

fn dedupe(items: Vec<Py>) -> Vec<Py> {
    let mut out: Vec<Py> = Vec::with_capacity(items.len());
    for item in items {
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

fn too_big() -> String {
    format!("the value grows past {MAX_SIZE} items")
}

fn at_index(len: usize, i: i64) -> Option<usize> {
    let i = if i < 0 { len as i64 + i } else { i };
    (0..len as i64).contains(&i).then_some(i as usize)
}

fn show(value: &Py) -> String {
    match value {
        Py::Str(s) => format!("{s:?}"),
        Py::Int(i) => i.to_string(),
        Py::None => "None".into(),
        other => other.kind().into(),
    }
}

// ---------- tokens ----------

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Name(String),
    Str(String),
    Int(i64),
    Op(&'static str),
    /// Something read but not taken (a float, an f-string): an error if used.
    Other(String),
    /// The end of a statement at bracket depth 0.
    End,
}

#[derive(Clone, Debug)]
struct Token {
    tok: Tok,
    line: usize,
    column: usize,
}

const OPS: [&str; 41] = [
    "**=", "//=", ">>=", "<<=", "...", "->", ":=", "==", "!=", "<=", ">=", "**", "//", "<<", ">>", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "@=", "(", ")", "[", "]", "{", "}", ",", ":", ".", ";", "=",
    "+", "-", "*", "/", "%", "@",
];
const MORE_OPS: [&str; 6] = ["<", ">", "&", "|", "^", "~"];

struct Lexer {
    chars: Vec<char>,
    at: usize,
    line: usize,
    line_start: usize,
    depth: usize,
    out: Vec<Token>,
}

impl Lexer {
    fn new(src: &str) -> Lexer {
        Lexer { chars: src.chars().collect(), at: 0, line: 1, line_start: 0, depth: 0, out: Vec::new() }
    }

    fn peek(&self, n: usize) -> Option<char> {
        self.chars.get(self.at + n).copied()
    }

    fn error(&self, message: &str) -> PyError {
        PyError { line: self.line, column: self.at - self.line_start + 1, message: message.into() }
    }

    fn newline(&mut self) {
        self.line += 1;
        self.line_start = self.at;
    }

    fn push(&mut self, tok: Tok, line: usize, column: usize) {
        self.out.push(Token { tok, line, column });
    }

    fn end_statement(&mut self) {
        if self.depth == 0 && !matches!(self.out.last(), None | Some(Token { tok: Tok::End, .. })) {
            let (line, column) = (self.line, self.at - self.line_start + 1);
            self.push(Tok::End, line, column);
        }
    }

    fn run(mut self) -> Result<Vec<Token>, PyError> {
        while let Some(c) = self.peek(0) {
            let (line, column) = (self.line, self.at - self.line_start + 1);
            match c {
                '\n' => {
                    self.at += 1;
                    self.end_statement();
                    self.newline();
                }
                '#' => {
                    while self.peek(0).is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                }
                '\\' if self.peek(1) == Some('\n') || (self.peek(1) == Some('\r') && self.peek(2) == Some('\n')) => {
                    self.at += if self.peek(1) == Some('\r') { 3 } else { 2 };
                    self.newline();
                }
                c if c.is_whitespace() => self.at += 1,
                ';' if self.depth == 0 => {
                    self.at += 1;
                    self.end_statement();
                }
                c if c == '"' || c == '\'' => {
                    let s = self.string("")?;
                    self.push(Tok::Str(s), line, column);
                }
                c if c.is_ascii_digit() || (c == '.' && self.peek(1).is_some_and(|d| d.is_ascii_digit())) => {
                    let tok = self.number();
                    self.push(tok, line, column);
                }
                c if c.is_alphabetic() || c == '_' => {
                    let start = self.at;
                    while self.peek(0).is_some_and(|c| c.is_alphanumeric() || c == '_') {
                        self.at += 1;
                    }
                    let word: String = self.chars[start..self.at].iter().collect();
                    let lower = word.to_ascii_lowercase();
                    if matches!(self.peek(0), Some('"' | '\'')) && matches!(lower.as_str(), "r" | "u" | "b" | "f" | "rb" | "br" | "fr" | "rf") {
                        let s = self.string(&lower)?;
                        let tok = if lower.contains('f') || lower.contains('b') { Tok::Other(format!("a {word}-string")) } else { Tok::Str(s) };
                        self.push(tok, line, column);
                    } else {
                        self.push(Tok::Name(word), line, column);
                    }
                }
                _ => {
                    let op = OPS.iter().chain(MORE_OPS.iter()).find(|op| op.chars().enumerate().all(|(i, ch)| self.peek(i) == Some(ch)));
                    let Some(op) = op else { return Err(self.error(&format!("unexpected {c:?}"))) };
                    self.at += op.chars().count();
                    match *op {
                        "(" | "[" | "{" => self.depth += 1,
                        ")" | "]" | "}" => self.depth = self.depth.checked_sub(1).ok_or_else(|| self.error(&format!("unmatched {op}")))?,
                        _ => {}
                    }
                    self.push(Tok::Op(op), line, column);
                }
            }
        }
        if self.depth > 0 {
            return Err(self.error("a bracket is never closed"));
        }
        self.end_statement();
        Ok(self.out)
    }

    fn number(&mut self) -> Tok {
        let start = self.at;
        while self.peek(0).is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.') {
            self.at += 1;
        }
        let text: String = self.chars[start..self.at].iter().filter(|c| **c != '_').collect();
        let parsed = if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
            i64::from_str_radix(hex, 16).ok()
        } else if text.len() > 1 && text.starts_with('0') {
            text.chars().all(|c| c == '0').then_some(0)
        } else {
            text.parse().ok()
        };
        parsed.map_or(Tok::Other(format!("the number {text}")), Tok::Int)
    }

    /// A string literal from its opening quote; `prefix` as lowercased.
    fn string(&mut self, prefix: &str) -> Result<String, PyError> {
        let raw = prefix.contains('r');
        let quote = self.peek(0).unwrap_or('"');
        let triple = self.peek(1) == Some(quote) && self.peek(2) == Some(quote);
        self.at += if triple { 3 } else { 1 };
        let mut out = String::new();
        loop {
            let Some(c) = self.peek(0) else { return Err(self.error("a string is never closed")) };
            if c == quote && (!triple || (self.peek(1) == Some(quote) && self.peek(2) == Some(quote))) {
                self.at += if triple { 3 } else { 1 };
                return Ok(out);
            }
            if c == '\n' {
                if !triple {
                    return Err(self.error("a string is never closed"));
                }
                out.push('\n');
                self.at += 1;
                self.newline();
                continue;
            }
            if c != '\\' {
                out.push(c);
                self.at += 1;
                continue;
            }
            let next = self.peek(1).ok_or_else(|| self.error("a string is never closed"))?;
            if raw {
                // Raw: the backslash stays, and the next character can't close the string.
                out.push('\\');
                out.push(next);
                self.at += 2;
                if next == '\n' {
                    self.newline();
                }
                continue;
            }
            self.at += 2;
            match next {
                '\n' => self.newline(),
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '0' => out.push('\0'),
                'a' => out.push('\x07'),
                'b' => out.push('\x08'),
                'f' => out.push('\x0c'),
                'v' => out.push('\x0b'),
                '\\' | '\'' | '"' => out.push(next),
                'x' | 'u' | 'U' => {
                    let len = match next {
                        'x' => 2,
                        'u' => 4,
                        _ => 8,
                    };
                    let digits: String = (0..len).filter_map(|i| self.peek(i)).collect();
                    // Hex digits only: from_str_radix alone would take a sign (`\x+1`).
                    let hex = digits.len() == len && digits.chars().all(|d| d.is_ascii_hexdigit());
                    let c = hex.then(|| u32::from_str_radix(&digits, 16).ok()).flatten().and_then(char::from_u32);
                    let c = c.ok_or_else(|| self.error(&format!("bad escape \\{next}{digits}")))?;
                    out.push(c);
                    self.at += len;
                }
                'N' => return Err(self.error("\\N{...} escapes are not read")),
                // An unknown escape keeps its backslash, as in Python.
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
        }
    }
}

/// The statements of a token list, each without its `End`.
fn statements(tokens: &[Token]) -> impl Iterator<Item = &[Token]> {
    tokens.split(|t| t.tok == Tok::End).filter(|s| !s.is_empty())
}

fn last_place(tokens: &[Token]) -> (usize, usize) {
    tokens.last().map_or((1, 1), |t| (t.line, t.column))
}

// ---------- expressions ----------

#[derive(Clone, Debug)]
struct Expr {
    kind: Kind,
    line: usize,
    column: usize,
}

#[derive(Clone, Debug)]
enum Kind {
    Value(Py),
    Name(String),
    List(Vec<Expr>),
    Tuple(Vec<Expr>),
    Set(Vec<Expr>),
    Dict(Vec<(Expr, Expr)>),
    Index(Box<Expr>, Box<Expr>),
    Add(Box<Expr>, Box<Expr>),
    Neg(Box<Expr>),
    /// `value` is set for a dict comprehension. Each clause is `for targets in source`.
    Comp { shape: Shape, element: Box<Expr>, value: Option<Box<Expr>>, clauses: Vec<(Vec<String>, Expr)> },
}

#[derive(Clone, Copy, Debug)]
enum Shape {
    List,
    Set,
    Dict,
}

struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
    /// Where the statement ends, for "ends too soon".
    end: (usize, usize),
    /// Brackets, signs and `+` terms open now: past [`MAX_DEPTH`] the value
    /// is refused, so reading and freeing it can't overflow the stack.
    depth: usize,
}

const MAX_DEPTH: usize = 200;
/// The most characters or items one value may grow to with `+` or a
/// comprehension (a doubling chain would otherwise eat all memory).
const MAX_SIZE: usize = 100_000;

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.at).map(|t| &t.tok)
    }

    fn place(&self) -> (usize, usize) {
        self.tokens.get(self.at).map_or(self.end, |t| (t.line, t.column))
    }

    fn error<T>(&self, message: String) -> Result<T, PyError> {
        let (line, column) = self.place();
        Err(PyError { line, column, message })
    }

    fn is_op(&self, op: &str) -> bool {
        matches!(self.peek(), Some(Tok::Op(o)) if *o == op)
    }

    fn is_name(&self, name: &str) -> bool {
        matches!(self.peek(), Some(Tok::Name(n)) if n == name)
    }

    fn expect(&mut self, op: &str) -> Result<(), PyError> {
        if self.is_op(op) {
            self.at += 1;
            Ok(())
        } else {
            self.error(format!("expected `{op}`"))
        }
    }

    fn expr_at(&self, kind: Kind, (line, column): (usize, usize)) -> Expr {
        Expr { kind, line, column }
    }

    /// The whole right side of `NAME =`: one expression, or a tuple without brackets.
    fn whole(mut self) -> Result<Expr, PyError> {
        let start = self.place();
        let first = self.expr()?;
        let expr = if self.is_op(",") {
            let mut items = vec![first];
            while self.is_op(",") {
                self.at += 1;
                if self.peek().is_none() {
                    break;
                }
                items.push(self.expr()?);
            }
            self.expr_at(Kind::Tuple(items), start)
        } else {
            first
        };
        match self.peek() {
            None => Ok(expr),
            Some(tok) => self.error(format!("{} is not read here", describe(tok))),
        }
    }

    fn expr(&mut self) -> Result<Expr, PyError> {
        let open = self.depth;
        let left = self.sum();
        self.depth = open;
        left
    }

    /// Each `+` nests the sum one level deeper.
    fn sum(&mut self) -> Result<Expr, PyError> {
        let mut left = self.unary()?;
        while self.is_op("+") {
            let place = self.place();
            self.at += 1;
            self.deeper()?;
            let right = self.unary()?;
            left = self.expr_at(Kind::Add(Box::new(left), Box::new(right)), place);
        }
        Ok(left)
    }

    fn deeper(&mut self) -> Result<(), PyError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return self.error(format!("nested more than {MAX_DEPTH} deep"));
        }
        Ok(())
    }

    fn unary(&mut self) -> Result<Expr, PyError> {
        let open = self.depth;
        self.deeper()?;
        let expr = self.signed();
        self.depth = open;
        expr
    }

    fn signed(&mut self) -> Result<Expr, PyError> {
        if self.is_op("-") {
            let place = self.place();
            self.at += 1;
            let inner = self.unary()?;
            return Ok(self.expr_at(Kind::Neg(Box::new(inner)), place));
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr, PyError> {
        let mut on = self.atom()?;
        loop {
            if self.is_op("[") {
                let place = self.place();
                self.at += 1;
                if self.is_op(":") {
                    return self.error("slices are not read".into());
                }
                let index = self.expr()?;
                if self.is_op(":") {
                    return self.error("slices are not read".into());
                }
                self.expect("]")?;
                on = self.expr_at(Kind::Index(Box::new(on), Box::new(index)), place);
            } else if self.is_op("(") {
                return self.error("a call is code, not data".into());
            } else if self.is_op(".") {
                return self.error("an attribute is code, not data".into());
            } else {
                return Ok(on);
            }
        }
    }

    fn atom(&mut self) -> Result<Expr, PyError> {
        let place = self.place();
        let Some(tok) = self.peek().cloned() else { return self.error("the value ends too soon".into()) };
        self.at += 1;
        let kind = match tok {
            Tok::Str(mut s) => {
                // Adjacent strings are one.
                while let Some(Tok::Str(more)) = self.peek() {
                    s.push_str(more);
                    self.at += 1;
                }
                Kind::Value(Py::Str(s))
            }
            Tok::Int(i) => Kind::Value(Py::Int(i)),
            Tok::Name(n) => match n.as_str() {
                "None" => Kind::Value(Py::None),
                "True" => Kind::Value(Py::Bool(true)),
                "False" => Kind::Value(Py::Bool(false)),
                "lambda" | "not" | "await" | "yield" => {
                    self.at -= 1;
                    return self.error(format!("`{n}` is code, not data"));
                }
                _ => Kind::Name(n),
            },
            Tok::Op("(") => return self.round(place),
            Tok::Op("[") => return self.square(place),
            Tok::Op("{") => return self.curly(place),
            other => {
                self.at -= 1;
                return self.error(format!("{} is not read", describe(&other)));
            }
        };
        Ok(self.expr_at(kind, place))
    }

    /// `(...)`: a tuple, or brackets around one value.
    fn round(&mut self, place: (usize, usize)) -> Result<Expr, PyError> {
        if self.is_op(")") {
            self.at += 1;
            return Ok(self.expr_at(Kind::Tuple(Vec::new()), place));
        }
        let first = self.expr()?;
        if self.is_name("for") {
            return self.error("a generator is code, not data".into());
        }
        if self.is_op(")") {
            self.at += 1;
            return Ok(first);
        }
        let items = self.rest_of_list(first, ")")?;
        Ok(self.expr_at(Kind::Tuple(items), place))
    }

    fn square(&mut self, place: (usize, usize)) -> Result<Expr, PyError> {
        if self.is_op("]") {
            self.at += 1;
            return Ok(self.expr_at(Kind::List(Vec::new()), place));
        }
        let first = self.expr()?;
        if self.is_name("for") {
            let clauses = self.clauses()?;
            self.expect("]")?;
            return Ok(self.expr_at(Kind::Comp { shape: Shape::List, element: Box::new(first), value: None, clauses }, place));
        }
        let items = self.rest_of_list(first, "]")?;
        Ok(self.expr_at(Kind::List(items), place))
    }

    fn curly(&mut self, place: (usize, usize)) -> Result<Expr, PyError> {
        if self.is_op("}") {
            self.at += 1;
            return Ok(self.expr_at(Kind::Dict(Vec::new()), place));
        }
        if self.is_op("**") {
            return self.error("`**` in a dict is code, not data".into());
        }
        let first = self.expr()?;
        if !self.is_op(":") {
            // A set.
            if self.is_name("for") {
                let clauses = self.clauses()?;
                self.expect("}")?;
                return Ok(self.expr_at(Kind::Comp { shape: Shape::Set, element: Box::new(first), value: None, clauses }, place));
            }
            let items = self.rest_of_list(first, "}")?;
            return Ok(self.expr_at(Kind::Set(items), place));
        }
        self.at += 1;
        let value = self.expr()?;
        if self.is_name("for") {
            let clauses = self.clauses()?;
            self.expect("}")?;
            return Ok(self.expr_at(Kind::Comp { shape: Shape::Dict, element: Box::new(first), value: Some(Box::new(value)), clauses }, place));
        }
        let mut pairs = vec![(first, value)];
        while self.is_op(",") {
            self.at += 1;
            if self.is_op("}") {
                break;
            }
            if self.is_op("**") {
                return self.error("`**` in a dict is code, not data".into());
            }
            let k = self.expr()?;
            self.expect(":")?;
            pairs.push((k, self.expr()?));
        }
        self.expect("}")?;
        Ok(self.expr_at(Kind::Dict(pairs), place))
    }

    /// After the first item: `, item`... and the closing bracket.
    fn rest_of_list(&mut self, first: Expr, close: &str) -> Result<Vec<Expr>, PyError> {
        let mut items = vec![first];
        while self.is_op(",") {
            self.at += 1;
            if self.is_op(close) {
                break;
            }
            items.push(self.expr()?);
        }
        self.expect(close)?;
        Ok(items)
    }

    /// `for a in x for b, c in y`; `if` is not read.
    fn clauses(&mut self) -> Result<Vec<(Vec<String>, Expr)>, PyError> {
        let mut clauses = Vec::new();
        while self.is_name("for") {
            self.at += 1;
            // Each `for` nests the loop one level deeper.
            self.deeper()?;
            let mut targets = Vec::new();
            loop {
                match self.peek() {
                    Some(Tok::Name(n)) if n != "in" => {
                        targets.push(n.clone());
                        self.at += 1;
                    }
                    _ => return self.error("expected a name after `for`".into()),
                }
                if !self.is_op(",") {
                    break;
                }
                self.at += 1;
            }
            if !self.is_name("in") {
                return self.error("expected `in`".into());
            }
            self.at += 1;
            clauses.push((targets, self.expr()?));
        }
        if self.is_name("if") {
            return self.error("`if` in a comprehension is code, not data".into());
        }
        Ok(clauses)
    }
}

fn describe(tok: &Tok) -> String {
    match tok {
        Tok::Name(n) => format!("`{n}`"),
        Tok::Str(_) => "a string".into(),
        Tok::Int(i) => format!("the number {i}"),
        Tok::Op(op) => format!("`{op}`"),
        Tok::Other(what) => what.clone(),
        Tok::End => "the end of the line".into(),
    }
}

// ---------- to JSON ----------

impl Py {
    /// As JSON: lists, tuples and sets become arrays; a dict becomes an
    /// object, its keys as text, with `none_key` for a `None` key. A key
    /// that is a number or a bool is written as Python writes it.
    pub fn to_json(&self, none_key: &str) -> crate::json::Value {
        use crate::json::Value;
        match self {
            Py::None => Value::Null,
            Py::Bool(b) => Value::Bool(*b),
            Py::Int(i) => Value::Number(i.to_string()),
            Py::Str(s) => Value::String(s.clone()),
            Py::List(v) | Py::Tuple(v) | Py::Set(v) => Value::Array(v.iter().map(|p| p.to_json(none_key)).collect()),
            Py::Dict(pairs) => Value::Object(
                pairs
                    .iter()
                    .map(|(k, v)| {
                        let key = match k {
                            Py::Str(s) => s.clone(),
                            Py::None => none_key.to_owned(),
                            Py::Int(i) => i.to_string(),
                            Py::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
                            other => show(other),
                        };
                        (key, v.to_json(none_key))
                    })
                    .collect(),
            ),
        }
    }
}
