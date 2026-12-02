//! Theories: Plover and Lapwing. Each has its own dictionary folder and its
//! own default dictionary stack, copied from its Plover system file
//! (`english_stenotype.py` for Plover, `plover_lapwing/system.py` for Lapwing).

use std::fmt;
use std::path::Path;

use crate::dictionary::{Dictionary, DictionaryStack, JsonDictionary, LoadError, ModalDictionary, Notation};
use crate::json::Value;
use crate::lapwing;

/// One line of a theory's dictionary stack, as saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackItem {
    /// A file in the theory's folder, a full path, or a built-in's name.
    pub file: String,
    pub enabled: bool,
}

impl StackItem {
    pub fn list_to_json(items: &[StackItem]) -> Value {
        Value::Array(
            items
                .iter()
                .map(|i| Value::Object(vec![("file".into(), Value::String(i.file.clone())), ("enabled".into(), Value::Bool(i.enabled))]))
                .collect(),
        )
    }

    pub fn list_from_json(value: &Value) -> Option<Vec<StackItem>> {
        let Value::Array(items) = value else { return None };
        items
            .iter()
            .map(|v| {
                let file = v.get("file")?.as_str().filter(|f| !f.is_empty())?.to_owned();
                Some(StackItem { file, enabled: v.get("enabled")?.as_bool()? })
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Theory {
    Plover,
    Lapwing,
}

impl Theory {
    pub const ALL: [Theory; 2] = [Theory::Plover, Theory::Lapwing];

    /// The id used in settings and as the folder name under `dicts/`.
    pub fn id(self) -> &'static str {
        match self {
            Theory::Plover => "plover",
            Theory::Lapwing => "lapwing",
        }
    }

    pub fn from_id(id: &str) -> Option<Theory> {
        Theory::ALL.into_iter().find(|t| t.id() == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Theory::Plover => "Plover",
            Theory::Lapwing => "Lapwing",
        }
    }

    /// How this theory's dictionaries write outlines.
    pub fn notation(self) -> Notation {
        match self {
            Theory::Plover => Notation::PLOVER,
            Theory::Lapwing => Notation::LAPWING,
        }
    }

    /// The default stack, highest priority first. `.py` names are the Rust
    /// ports in [`crate::lapwing`]; the rest are files in the theory folder.
    pub fn default_dictionaries(self) -> &'static [&'static str] {
        match self {
            Theory::Plover => &["user.json", "commands.json", "main.json"],
            Theory::Lapwing => &[
                "user.json",
                "jeff-phrasing.py",
                "abby-left-hand-modifiers.py",
                "emily-modifiers.py",
                "emily-symbols.py",
                "lapwing-movement.modal",
                "lapwing-commands.json",
                "lapwing-numbers.json",
                "lapwing-uk-additions.json",
                "lapwing-proper-nouns.json",
                "lapwing-base.json",
            ],
        }
    }

    /// [`default_dictionaries`](Self::default_dictionaries), all on.
    pub fn default_stack(self) -> Vec<StackItem> {
        self.default_dictionaries().iter().map(|&file| StackItem { file: file.to_owned(), enabled: true }).collect()
    }

    /// Loads a list of dictionaries from `folder` (normally `dicts/<id>`),
    /// highest priority first. A file that is missing or broken is skipped
    /// and reported; a missing `user.json` is not reported.
    pub fn load(self, folder: &Path, names: &[&str]) -> Loaded {
        let mut stack = DictionaryStack::new();
        let mut problems = Vec::new();
        for &name in names {
            let (dictionary, problem) = self.load_one(folder, name);
            if let Some(d) = dictionary {
                stack.push_from(name.to_owned(), d);
            }
            problems.extend(problem);
        }
        Loaded { stack, problems }
    }

    /// Loads one stack item. A missing `user.json` is neither a dictionary
    /// nor a problem: it is created by the first edit.
    pub fn load_one(self, folder: &Path, name: &str) -> (Option<Box<dyn Dictionary>>, Option<Problem>) {
        let path = folder.join(name);
        // A rule module: its tables from its .py file, or from the stock
        // pack's copy when the folder has none (git-history.md §7.7).
        if lapwing::is_builtin(name) {
            let read = if path.exists() { lapwing::load_py(name, &path) } else { lapwing::load_stock(name) };
            let module = lapwing::builtin(name);
            let problem = read.err().map(|e| Problem::Module(if module.is_some() { format!("{e} (the tables read before, or the stock pack's, are used)") } else { e }));
            return (module.map(|r| Box::new(r) as Box<dyn Dictionary>), problem);
        }
        if name == "user.json" && !path.exists() {
            return (None, None);
        }
        let kind = name.to_ascii_lowercase();
        if kind.ends_with(".modal") {
            match ModalDictionary::load(&path, self.notation()) {
                Ok(d) => (Some(Box::new(d)), None),
                Err(e) => (None, Some(Problem::Load(e))),
            }
        } else if kind.ends_with(".json") {
            match JsonDictionary::load(&path, self.notation()) {
                Ok(d) => {
                    let invalid = d.invalid_count();
                    (Some(Box::new(d)), (invalid > 0).then(|| Problem::InvalidKeys(name.to_owned(), invalid)))
                }
                Err(e) => (None, Some(Problem::Load(e))),
            }
        } else {
            (None, Some(Problem::UnknownKind(name.to_owned())))
        }
    }

    /// Loads [`default_dictionaries`](Self::default_dictionaries).
    pub fn load_default(self, folder: &Path) -> Loaded {
        self.load(folder, self.default_dictionaries())
    }
}

impl fmt::Display for Theory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A loaded stack and what went wrong on the way.
pub struct Loaded {
    pub stack: DictionaryStack,
    pub problems: Vec<Problem>,
}

#[derive(Debug)]
pub enum Problem {
    Load(LoadError),
    /// Keys skipped because they are not valid steno (Plover logs these too).
    InvalidKeys(String, usize),
    UnknownKind(String),
    /// A rule module's .py file (or the stock pack's copy) couldn't be read.
    Module(String),
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::Load(e) => write!(f, "{e}"),
            Problem::InvalidKeys(name, n) => write!(f, "{name}: {n} entries skipped (not valid steno)"),
            Problem::UnknownKind(name) => write!(f, "{name}: unknown dictionary type"),
            Problem::Module(e) => write!(f, "{e}"),
        }
    }
}
