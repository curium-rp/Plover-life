//! The built-in rule modules: Lapwing's Python dictionaries, run in Rust
//! (`search-engine.md` §5, `git-history.md` §7.7).
//!
//! Plover runs these as Python code (the `plover_python_dictionary` plugin).
//! Plover-life has no Python: it reads the data at the top of each upstream
//! `.py` file (`backend::pyread`, [`py::from_py`]) into tables, and its
//! rules are Rust, checked stroke by stroke against the Python originals.
//! No copy of the tables is built into the exe: the file in the theory's
//! folder is read, or, when there is none, the copy in the stock pack
//! `packs/lapwing.db` ([`stock_pack`]).
//!
//! | Python file                   | Rust module                  | Strokes |
//! |-------------------------------|------------------------------|---------|
//! | `jeff-phrasing.py`            | [`jeff_phrasing`]            | 1       |
//! | `abby-left-hand-modifiers.py` | [`abby_left_hand_modifiers`] | 1–2     |
//! | `emily-modifiers.py`          | [`emily_modifiers`]          | 1       |
//! | `emily-symbols.py`            | [`emily_symbols`]            | 1       |
//!
//! The rules read strokes as Lapwing writes them: no number key, so `#S`
//! stays `#S` and never becomes `1`.
//!
//! Each module also lists every outline it writes ([`RuleDictionary::entries`]),
//! so search finds `KR-FLGTS` from "ctrl+c", and edits (overlay commits)
//! sit on top of the rules as they do on a `.json` file.

pub mod abby_left_hand_modifiers;
pub mod emily_modifiers;
pub mod emily_symbols;
pub mod jeff_phrasing;
mod py;

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

use crate::dictionary::{Dictionary, Outline, Span};
use crate::json::Value;
use crate::stroke::Stroke;

/// The letters of the given keys that are in the stroke, in order:
/// `letters(KAT, ["S-", "T-", "K-"])` is `"K"`.
pub(crate) fn letters(stroke: Stroke, keys: &[&str]) -> String {
    keys.iter().filter(|k| stroke.contains(k)).map(|k| k.trim_matches('-')).collect()
}

// ---------- reading the tables ----------

/// Checks that `text` is some of `keys`, in steno order (`FRB` of
/// `FRPBLG`), as the rules read a stroke: other text could never match.
pub(crate) fn keys_in<'a>(text: &'a str, keys: &str) -> Result<(), &'a str> {
    let ordered: String = keys.chars().filter(|c| text.contains(*c)).collect();
    if ordered == text { Ok(()) } else { Err(text) }
}

fn field<'a>(v: &'a Value, key: &str) -> Result<&'a Value, String> {
    v.get(key).ok_or_else(|| format!("no \"{key}\""))
}

pub(crate) fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    field(v, key)?.as_str().ok_or_else(|| format!("\"{key}\" is text"))
}

pub(crate) fn list<'a>(v: &'a Value, key: &str) -> Result<&'a [Value], String> {
    match field(v, key)? {
        Value::Array(items) => Ok(items),
        _ => Err(format!("\"{key}\" is a list")),
    }
}

pub(crate) fn pairs<'a>(v: &'a Value, key: &str) -> Result<&'a [(String, Value)], String> {
    field(v, key)?.as_object().ok_or_else(|| format!("\"{key}\" is an object"))
}

// ---------- the modules as dictionaries ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Module {
    JeffPhrasing,
    AbbyLeftHandModifiers,
    EmilyModifiers,
    EmilySymbols,
}

/// One module's tables with table edits on them.
enum Tables {
    JeffPhrasing(jeff_phrasing::Tables),
    AbbyLeftHandModifiers(abby_left_hand_modifiers::Tables),
    EmilyModifiers(emily_modifiers::Tables),
    EmilySymbols(emily_symbols::Tables),
}

/// A module's tables, as read or edited.
#[derive(Clone, Copy)]
enum TablesRef<'a> {
    JeffPhrasing(&'a jeff_phrasing::Tables),
    AbbyLeftHandModifiers(&'a abby_left_hand_modifiers::Tables),
    EmilyModifiers(&'a emily_modifiers::Tables),
    EmilySymbols(&'a emily_symbols::Tables),
}

impl Tables {
    fn read(module: Module, v: &Value) -> Result<Tables, String> {
        Ok(match module {
            Module::JeffPhrasing => Tables::JeffPhrasing(jeff_phrasing::read(v)?),
            Module::AbbyLeftHandModifiers => Tables::AbbyLeftHandModifiers(abby_left_hand_modifiers::read(v)?),
            Module::EmilyModifiers => Tables::EmilyModifiers(emily_modifiers::read(v)?),
            Module::EmilySymbols => Tables::EmilySymbols(emily_symbols::read(v)?),
        })
    }

    fn as_ref(&self) -> TablesRef<'_> {
        match self {
            Tables::JeffPhrasing(t) => TablesRef::JeffPhrasing(t),
            Tables::AbbyLeftHandModifiers(t) => TablesRef::AbbyLeftHandModifiers(t),
            Tables::EmilyModifiers(t) => TablesRef::EmilyModifiers(t),
            Tables::EmilySymbols(t) => TablesRef::EmilySymbols(t),
        }
    }
}

impl TablesRef<'_> {
    fn lookup(self, outline: &[Stroke]) -> Option<String> {
        match (self, outline) {
            (TablesRef::AbbyLeftHandModifiers(t), _) => abby_left_hand_modifiers::lookup_in(t, outline),
            (TablesRef::JeffPhrasing(t), [stroke]) => jeff_phrasing::lookup_in(t, *stroke),
            (TablesRef::EmilyModifiers(t), [stroke]) => emily_modifiers::lookup_in(t, *stroke),
            (TablesRef::EmilySymbols(t), [stroke]) => emily_symbols::lookup_in(t, *stroke),
            _ => None,
        }
    }

    /// Everything these tables write, packed into one shared text buffer and
    /// sorted by outline (so `peek_listed` uses binary search with no HashMap).
    fn written(self) -> Written {
        let outlines: Vec<Outline> = match self {
            TablesRef::JeffPhrasing(t) => jeff_phrasing::strokes(t).into_iter().map(|s| Outline::from([s])).collect(),
            TablesRef::AbbyLeftHandModifiers(t) => abby_left_hand_modifiers::outlines(t).into_iter().map(Outline::from).collect(),
            TablesRef::EmilyModifiers(t) => emily_modifiers::strokes(t).into_iter().map(|s| Outline::from([s])).collect(),
            TablesRef::EmilySymbols(t) => emily_symbols::strokes(t).into_iter().map(|s| Outline::from([s])).collect(),
        };
        let mut text = String::new();
        let mut entries: Vec<(Outline, Span)> = Vec::with_capacity(outlines.len());
        for o in outlines {
            if let Some(t) = self.lookup(&o) {
                let span = Span::push(&mut text, &t);
                entries.push((o, span));
            }
        }
        entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        entries.dedup_by(|a, b| a.0 == b.0);
        text.shrink_to_fit();
        entries.shrink_to_fit();
        Written { text: Arc::new(text), entries }
    }
}

impl Module {
    fn name(self) -> &'static str {
        match self {
            Module::JeffPhrasing => "jeff-phrasing.py",
            Module::AbbyLeftHandModifiers => "abby-left-hand-modifiers.py",
            Module::EmilyModifiers => "emily-modifiers.py",
            Module::EmilySymbols => "emily-symbols.py",
        }
    }

    fn longest_key(self) -> usize {
        if self == Module::AbbyLeftHandModifiers { 2 } else { 1 }
    }

    /// The tables in use: as last read from the module's `.py` file, else
    /// from the stock pack's copy. `None` when neither can be read.
    fn base(self) -> Option<Arc<Base>> {
        if let Some(base) = BASES[self as usize].read().unwrap().as_ref() {
            return Some(base.clone());
        }
        self.read_stock().ok()?;
        BASES[self as usize].read().unwrap().clone()
    }

    /// Reads `source` (a `.py` file's text) into the tables modules made
    /// from now on use. Refused, and the tables stay as they were, when its
    /// data can't be read or the rules can't take it.
    fn take(self, source: &str) -> Result<(), String> {
        let name = self.name();
        let py = crate::pyread::PyModule::parse(source).map_err(|e| format!("{name}: {e}"))?;
        let root = py::from_py(self, &py).map_err(|e| format!("{name}: {e}"))?;
        let slot = &BASES[self as usize];
        if slot.read().unwrap().as_ref().is_some_and(|b| b.root == root) {
            return Ok(()); // the same tables: keep what search worked out
        }
        let base = Base::new(self, root).map_err(|e| format!("{name}: {e}"))?;
        *slot.write().unwrap() = Some(Arc::new(base));
        Ok(())
    }

    /// Takes the stock pack's copy of the module's `.py` file.
    fn read_stock(self) -> Result<(), String> {
        let name = self.name();
        let pack = stock_pack().ok_or_else(|| format!("{name} is not in the theory's folder, and no stock pack (packs/lapwing.db) was found"))?;
        let stock = crate::pack::Stock::open(&pack)?;
        let bytes = stock.content(name)?.ok_or_else(|| format!("{name} is not in {}", pack.display()))?;
        self.take(&String::from_utf8_lossy(&bytes))
    }
}

/// The stock pack the modules come from when the theory's folder has no
/// `.py` file: `lapwing.db` in `PLOVERRS_PACKS`, else in the first `packs`
/// folder found going up from the app and from the working folder.
pub fn stock_pack() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("PLOVERRS_PACKS") {
        return Some(PathBuf::from(dir).join("lapwing.db")).filter(|p| p.is_file());
    }
    let starts = [std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)), std::env::current_dir().ok()];
    starts.into_iter().flatten().find_map(|start| start.ancestors().map(|d| d.join("packs").join("lapwing.db")).find(|p| p.is_file()))
}

/// A module's compact tables before any edit (only a few KB).
struct Base {
    root: Value,
    tables: Tables,
}

impl Base {
    fn new(module: Module, root: Value) -> Result<Base, String> {
        let tables = Tables::read(module, &root)?;
        Ok(Base { root, tables })
    }
}

static BASES: [RwLock<Option<Arc<Base>>>; 4] = [RwLock::new(None), RwLock::new(None), RwLock::new(None), RwLock::new(None)];

/// Shared on-demand search buffer per module, keyed by `Arc::ptr_eq` on its
/// `Base`. Released when leaving Search so `Written` is never pinned while typing.
static WRITTEN: [RwLock<Option<(Arc<Base>, Arc<Written>)>>; 4] = [RwLock::new(None), RwLock::new(None), RwLock::new(None), RwLock::new(None)];

impl Module {
    fn written_for(self, base: &Arc<Base>) -> Arc<Written> {
        if let Some((b, w)) = WRITTEN[self as usize].read().unwrap().as_ref()
            && Arc::ptr_eq(b, base)
        {
            return w.clone();
        }
        let built = Arc::new(base.tables.as_ref().written());
        *WRITTEN[self as usize].write().unwrap() = Some((base.clone(), built.clone()));
        built
    }
}

/// What a module writes: one shared contiguous text buffer + entries sorted
/// by outline (binary-searched on `peek_listed`, shared with `search::Index`).
struct Written {
    text: Arc<String>,
    entries: Vec<(Outline, Span)>,
}

/// Tables changed by table edits, and what they write once search asks.
struct Edited {
    tables: Tables,
    written: OnceLock<Written>,
}

/// A rule module in the stack: its rules, with the user's edits on top.
///
/// Two kinds of edit, both overlay commits (`search-engine.md` §7.3): an
/// outline's entry ([`Dictionary::set_entry`]), and a value in the module's
/// tables ([`set_table`](Self::set_table)), such as Emily's symbol starter,
/// which changes every outline the tables write.
pub struct RuleDictionary {
    module: Module,
    /// The tables it was made with: a `.py` file read later doesn't change it.
    base: Arc<Base>,
    /// Shared search buffer attached on demand; cleared via `clear_search_cache`.
    written: OnceLock<Arc<Written>>,
    /// Overlay commits applied: `Some` writes it, `None` hides the rule's entry.
    edits: HashMap<Outline, Option<String>>,
    longest_key: usize,
    /// Table edits by commit key (`@["starter"]`), in the order applied.
    table_edits: Vec<(String, Option<String>)>,
    edited: Option<Edited>,
}

impl RuleDictionary {
    fn new(module: Module) -> Option<RuleDictionary> {
        let base = module.base()?;
        Some(RuleDictionary {
            module,
            base,
            written: OnceLock::new(),
            edits: HashMap::new(),
            longest_key: module.longest_key(),
            table_edits: Vec::new(),
            edited: None,
        })
    }

    fn tables(&self) -> TablesRef<'_> {
        self.edited.as_ref().map_or_else(|| self.base.tables.as_ref(), |e| e.tables.as_ref())
    }

    fn written(&self) -> &Written {
        match &self.edited {
            Some(e) => e.written.get_or_init(|| e.tables.as_ref().written()),
            None => self.written.get_or_init(|| self.module.written_for(&self.base)),
        }
    }

    fn written_if_ready(&self) -> Option<&Written> {
        match &self.edited {
            Some(e) => e.written.get(),
            None => self.written.get().map(Arc::as_ref),
        }
    }

    /// Releases this module's materialized search buffer (`Written`) so it is
    /// not pinned in RAM while typing.
    pub fn clear_search_cache(&mut self) {
        self.written = OnceLock::new();
        if let Some(e) = &mut self.edited {
            e.written = OnceLock::new();
        }
    }

    /// Every entry: what the rules write, with the edits on top.
    pub fn entries(&self) -> impl Iterator<Item = (&[Stroke], &str)> {
        let written = self.written();
        let buf = written.text.as_str();
        let base = written
            .entries
            .iter()
            .filter(|(o, _)| !self.edits.contains_key(o))
            .map(move |(o, span)| (o.as_slice(), span.slice(buf)));
        base.chain(self.edits.iter().filter_map(|(o, t)| t.as_deref().map(|t| (o.as_slice(), t))))
    }

    /// Shared text buffer, sorted base `(Outline, Span)` entries, and overlay
    /// edits for zero-copy search indexing.
    pub(crate) fn shared_written(&self) -> (Arc<String>, &[(Outline, Span)], &HashMap<Outline, Option<String>>) {
        let written = self.written();
        (written.text.clone(), &written.entries, &self.edits)
    }

    /// What the rules write for `outline`, before any outline edit (table
    /// edits included).
    pub fn base(&self, outline: &[Stroke]) -> Option<String> {
        self.tables().lookup(outline)
    }

    /// Works out what the module writes ahead of a search (most of a second
    /// for `jeff-phrasing.py`). Call it off the stroke path.
    pub fn prepare_search(&self) {
        self.written();
    }

    /// Whether table edits changed this module's tables.
    pub fn has_table_edits(&self) -> bool {
        self.edited.is_some()
    }

    /// Puts a table edit on: `key` is a [`table_key`], `value` the JSON to
    /// put there, or `None` to take an object's member out. An edit the
    /// tables can't take (a modifier list that is no longer 16 strokes) is
    /// refused, and the tables stay as they were.
    pub fn set_table(&mut self, key: &str, value: Option<&str>) -> Result<(), String> {
        let mut next = self.table_edits.clone();
        match next.iter_mut().find(|(k, _)| k == key) {
            Some(edit) => edit.1 = value.map(str::to_owned),
            None => next.push((key.to_owned(), value.map(str::to_owned))),
        }
        let root = match self.build(&next) {
            // Taking out a member that only an earlier edit of its own added
            // (a row moved there, now moved on or back): drop that edit.
            Err(_) if value.is_none() && next.iter().any(|(k, _)| k == key) => {
                next.retain(|(k, _)| k != key);
                self.build(&next)?
            }
            built => built?,
        };
        self.edited = Some(Edited { tables: Tables::read(self.module, &root)?, written: OnceLock::new() });
        self.table_edits = next;
        Ok(())
    }

    /// The base tables with `edits` on them.
    fn build(&self, edits: &[(String, Option<String>)]) -> Result<Value, String> {
        let module = self.module;
        let mut root = self.base.root.clone();
        for (key, value) in edits {
            let path = table_path(key).ok_or_else(|| format!("Not a table edit: {key}"))?;
            let value = match value {
                Some(text) => Some(crate::json::parse(text).map_err(|e| format!("{key}: {e}"))?),
                None => None,
            };
            if !patch(&mut root, &path, value) {
                return Err(format!("{} has no place {}", module.name(), &key[1..]));
            }
        }
        Tables::read(module, &root).map_err(|e| format!("{}: {e}", module.name()))?;
        Ok(root)
    }

    /// The base tables, and as they are with the table edits: what the
    /// module editor draws.
    pub fn table_values(&self) -> (Value, Value) {
        let base = self.base.root.clone();
        let now = self.build(&self.table_edits).unwrap_or_else(|_| base.clone());
        (base, now)
    }

    fn get(&self, outline: &[Stroke]) -> Option<String> {
        if outline.is_empty() || outline.len() > self.longest_key {
            return None;
        }
        match self.edits.get(outline) {
            Some(edit) => edit.clone(),
            None => self.tables().lookup(outline),
        }
    }

    /// As [`get`](Self::get), from the list of what the rules write once
    /// search has made it: search asks this for every entry it shows.
    fn peek_listed(&self, outline: &[Stroke]) -> Option<Cow<'_, str>> {
        if let Some(edit) = self.edits.get(outline) {
            return edit.as_deref().map(Cow::Borrowed);
        }
        match self.written_if_ready() {
            Some(written) => written
                .entries
                .binary_search_by(|(o, _)| o.as_slice().cmp(outline))
                .ok()
                .map(|i| Cow::Borrowed(written.entries[i].1.slice(&written.text))),
            None => self.get(outline).map(Cow::Owned),
        }
    }
}

impl Dictionary for RuleDictionary {
    fn name(&self) -> &str {
        self.module.name()
    }
    fn longest_key(&self) -> usize {
        self.longest_key
    }
    fn lookup(&mut self, outline: &[Stroke]) -> Option<String> {
        self.get(outline)
    }
    fn peek(&self, outline: &[Stroke]) -> Option<Cow<'_, str>> {
        self.peek_listed(outline)
    }
    fn entries(&self) -> Option<Box<dyn Iterator<Item = (&[Stroke], &str)> + '_>> {
        Some(Box::new(RuleDictionary::entries(self)))
    }
    fn set_entry(&mut self, outline: Outline, translation: Option<String>) -> bool {
        self.longest_key = self.longest_key.max(outline.len());
        self.edits.insert(outline, translation);
        true
    }
    fn as_rule(&self) -> Option<&RuleDictionary> {
        Some(self)
    }
    fn as_rule_mut(&mut self) -> Option<&mut RuleDictionary> {
        Some(self)
    }
}

// ---------- table edits ----------

/// The commit key for a place in a module's tables: `@` and the path as a
/// JSON list, `@["symbols","FR",1]`. Steno never starts with `@`, so it
/// can't be taken for an outline.
pub fn table_key(path: &[Value]) -> String {
    format!("@{}", Value::Array(path.to_vec()).to_json())
}

/// Whether a commit key is a table edit.
pub fn is_table_key(key: &str) -> bool {
    key.starts_with("@[")
}

/// The path in a [`table_key`].
pub fn table_path(key: &str) -> Option<Vec<Value>> {
    match crate::json::parse(key.strip_prefix('@')?).ok()? {
        Value::Array(path) if !path.is_empty() && path.iter().all(|p| matches!(p, Value::String(_) | Value::Number(_))) => Some(path),
        _ => None,
    }
}

/// Puts `value` at `path` in `root`; `None` takes an object's member out.
/// False if the path isn't there (only an object's last step may be new).
fn patch(root: &mut Value, path: &[Value], value: Option<Value>) -> bool {
    let Some((last, parents)) = path.split_last() else { return false };
    let mut at = root;
    for step in parents {
        let next = match (at, step) {
            (Value::Object(fields), Value::String(k)) => fields.iter_mut().rev().find(|(name, _)| name == k).map(|(_, v)| v),
            (Value::Array(items), Value::Number(n)) => n.parse::<usize>().ok().and_then(|i| items.get_mut(i)),
            _ => None,
        };
        let Some(next) = next else { return false };
        at = next;
    }
    match (at, last, value) {
        (Value::Object(fields), Value::String(k), None) => {
            let before = fields.len();
            fields.retain(|(name, _)| name != k);
            fields.len() != before
        }
        (Value::Object(fields), Value::String(k), Some(v)) => {
            match fields.iter_mut().rev().find(|(name, _)| name == k) {
                Some(field) => field.1 = v,
                None => fields.push((k.clone(), v)),
            }
            true
        }
        (Value::Array(items), Value::Number(n), Some(v)) => match n.parse::<usize>().ok().and_then(|i| items.get_mut(i)) {
            Some(item) => {
                *item = v;
                true
            }
            None => false,
        },
        _ => false,
    }
}

fn module(name: &str) -> Option<Module> {
    Some(match name {
        "jeff-phrasing.py" => Module::JeffPhrasing,
        "abby-left-hand-modifiers.py" => Module::AbbyLeftHandModifiers,
        "emily-modifiers.py" => Module::EmilyModifiers,
        "emily-symbols.py" => Module::EmilySymbols,
        _ => return None,
    })
}

/// Whether `name` is a rule module's Python file name.
pub fn is_builtin(name: &str) -> bool {
    module(name).is_some()
}

/// A rule module by its Python file name, with the tables in use. `None`
/// for another name, or when its tables can't be read (no file, no pack).
pub fn builtin(name: &str) -> Option<RuleDictionary> {
    RuleDictionary::new(module(name)?)
}

/// Reads a module's tables from its upstream `.py` file (`git-history.md`
/// §7.7): only the data at the top level, never the code. Modules made from
/// then on use them. Refused, and the tables stay as they were, when the
/// file can't be read or its tables can't work with the rules.
pub fn load_py(name: &str, path: &Path) -> Result<(), String> {
    let module = module(name).ok_or_else(|| format!("{name} is not a rule module"))?;
    let source = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    module.take(&source)
}

/// The module has no `.py` file in the theory's folder: its tables from the
/// stock pack's copy.
pub fn load_stock(name: &str) -> Result<(), String> {
    module(name).ok_or_else(|| format!("{name} is not a rule module"))?.read_stock()
}

/// Works out what a module writes ahead of the first search (most of a
/// second for `jeff-phrasing.py`). Call it off the stroke path.
pub fn prepare_search(name: &str) {
    if let Some(m) = module(name)
        && let Some(base) = m.base()
    {
        m.written_for(&base);
    }
}

/// Drops cached `Written` search buffers from `WRITTEN` while keeping the
/// compact `BASES` rule tables intact for instant typing.
pub fn release_search_cache() {
    for slot in &WRITTEN {
        *slot.write().unwrap() = None;
    }
}

/// How the module editor shows a module's tables (`search-engine.md` §7.3):
/// `settings` are drawn first, on their own; each table may name its
/// `columns` (a row's variants), its row `labels`, what its row keys are
/// (`keys`) and what its texts are (`values`): "symbol" texts follow the
/// row rules of §6.2, "key" is a key name, "stroke" an outline, "letters"
/// steno letters with no hyphen (`FR`, `LGTS`), "text" anything.
pub fn editor_json(name: &str) -> Option<&'static str> {
    Some(match module(name)? {
        Module::EmilySymbols => r#"{"settings":{"starter":{"label":"Starter: the left-hand keys that begin every symbol stroke","values":"letters"}},
            "tables":{"symbols":{"label":"Symbols by right-hand keys (-FRPBLG)","keys":"letters","values":"symbol","columns":["","-E","-U","-EU"]}}}"#,
        Module::EmilyModifiers => r#"{"settings":{"ender":{"label":"Ender: the right-hand keys every modifier stroke ends with","values":"letters"}},
            "tables":{"modifiers":{"label":"Modifier keys: right-hand key and the modifier it holds, innermost first","values":"text","columns":["Key","Modifier"]},
            "spelling":{"label":"Keys spelled by the left hand","keys":"letters","values":"key"},
            "symbols":{"label":"Keys with * by the left hand","keys":"letters","values":"key","columns":["","A","O","AO"]}}}"#,
        Module::AbbyLeftHandModifiers => r#"{"settings":{"cancel":{"label":"Cancel: the second stroke that writes nothing","values":"stroke"}},
            "tables":{"modifiers":{"label":"First strokes: the modifiers they hold","values":"stroke",
              "labels":["None","Ctrl","Alt","Ctrl+Alt","Shift","Ctrl+Shift","Alt+Shift","Ctrl+Alt+Shift","Super","Ctrl+Super","Alt+Super","Ctrl+Alt+Super","Shift+Super","Ctrl+Shift+Super","Alt+Shift+Super","Ctrl+Alt+Shift+Super"]},
            "keys":{"label":"Second strokes: the key they press","keys":"stroke","values":"key"}}}"#,
        Module::JeffPhrasing => r#"{"settings":{},
            "tables":{"non_phrase_strokes":{"label":"Strokes that are never a phrase","values":"stroke"},
            "starters":{"label":"Starters (who)","keys":"letters","values":"text"},
            "simple_starters":{"label":"Short-form starters","keys":"letters","values":"text"},
            "simple_pronouns":{"label":"Short-form pronouns","keys":"letters","values":"text"},
            "middles":{"label":"Middles (do, can, shall, will)","keys":"letters","values":"text"},
            "structures":{"label":"Structures (be, have, still, never, just)","keys":"letters","values":"text"},
            "simple_structures":{"label":"Short-form structures","keys":"letters","values":"text"},
            "structure_exceptions":{"label":"Structure exceptions","keys":"letters","values":"text"},
            "enders":{"label":"Enders (the verb)","keys":"letters","values":"text"},
            "there_suffixes":{"label":"Enders that go with there","values":"letters"}}}"#,
    })
}

/// The value at a table edit's place in a module's base tables, as JSON
/// text: the base a table edit is made over. `None` if it isn't there.
pub fn table_base(name: &str, key: &str) -> Option<String> {
    let base = module(name)?.base()?;
    let path = table_path(key)?;
    let mut at = &base.root;
    for step in &path {
        at = match (at, step) {
            (Value::Object(_), Value::String(k)) => at.get(k)?,
            (Value::Array(items), Value::Number(n)) => items.get(n.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(at.to_json())
}

/// The names [`builtin`] knows.
pub const BUILTINS: [&str; 4] = ["jeff-phrasing.py", "abby-left-hand-modifiers.py", "emily-modifiers.py", "emily-symbols.py"];

#[cfg(test)]
mod tests {
    use super::*;

    fn outline(text: &str) -> Outline {
        text.split('/').map(|s| Stroke::parse(s).unwrap()).collect()
    }

    #[test]
    fn modules_list_what_they_write_and_take_edits() {
        let mut symbols = builtin("emily-symbols.py").unwrap();
        let bang: Vec<_> = symbols.entries().filter(|(_, t)| *t == "{^} ! {^}").map(|(o, _)| crate::dictionary::outline_text(o)).collect();
        assert_eq!(bang, ["SKWH-FR"]);
        symbols.set_entry(outline("SKWH-FR"), None);
        symbols.set_entry(outline("SKWH-FRLG"), Some("bang".into()));
        assert_eq!(symbols.lookup(&outline("SKWH-FR")), None, "an edit hides the rule's entry");
        assert_eq!(symbols.base(&outline("SKWH-FR")).as_deref(), Some("{^} ! {^}"));
        assert!(symbols.entries().any(|(o, t)| *o == *outline("SKWH-FRLG") && t == "bang"));
        assert!(!symbols.entries().any(|(o, _)| *o == *outline("SKWH-FR")));

        let abby = builtin("abby-left-hand-modifiers.py").unwrap();
        assert!(abby.entries().any(|(o, t)| *o == *outline("KHR/KR") && t == "{#control_l(c)}"));
        let modifiers = builtin("emily-modifiers.py").unwrap();
        assert!(modifiers.entries().any(|(o, t)| *o == *outline("KR-FLGTS") && t == "{^}{#control(c)}{^}"));
    }

    #[test]
    fn table_edits_change_what_the_rules_write() {
        let key = |path: &str| format!("@{path}");
        let mut symbols = builtin("emily-symbols.py").unwrap();
        // A new starter moves every symbol.
        symbols.set_table(&key(r#"["starter"]"#), Some(r#""SKWHR""#)).unwrap();
        assert_eq!(symbols.lookup(&outline("SKWH-FR")), None);
        assert_eq!(symbols.lookup(&outline("SKWHR-FR")).as_deref(), Some("{^} ! {^}"));
        assert!(symbols.entries().any(|(o, t)| *o == *outline("SKWHR-FR") && t == "{^} ! {^}"));
        // A row moved to other keys: one removed, one set.
        symbols.set_table(&key(r#"["symbols","FR"]"#), None).unwrap();
        symbols.set_table(&key(r#"["symbols","FRB"]"#), Some(r#"["!","¬","↦","¡"]"#)).unwrap();
        assert_eq!(symbols.lookup(&outline("SKWHR-FRB")).as_deref(), Some("{^} ! {^}"));
        assert_eq!(symbols.base(&outline("SKWHR-FRB")).as_deref(), Some("{^} ! {^}"), "the base is what the edited tables write");
        // Tables that can't work are refused, and stay as they were.
        let mut abby = builtin("abby-left-hand-modifiers.py").unwrap();
        assert!(abby.set_table(&key(r#"["modifiers"]"#), Some(r#"["KHR"]"#)).is_err());
        assert_eq!(abby.lookup(&outline("KHR/A")).as_deref(), Some("{#control_l(a)}"));
        assert!(abby.set_table(&key(r#"["nothing","here"]"#), Some("1")).is_err());
        // The editor sees both.
        let (base, now) = symbols.table_values();
        assert_eq!(base.get("starter").and_then(|v| v.as_str()), Some("SKWH"));
        assert_eq!(now.get("starter").and_then(|v| v.as_str()), Some("SKWHR"));
        assert_eq!(table_base("emily-symbols.py", &key(r#"["symbols","FR",1]"#)).as_deref(), Some(r#""¬""#));
        assert!(is_table_key(&table_key(&[Value::String("starter".into())])));
    }
}
