//! A module's tables from its upstream `.py` file (`git-history.md` §7.7).
//!
//! [`crate::pyread`] reads the file's top-level data; this turns the upstream
//! names into the tables the Rust rules read (a JSON value, which table edits
//! `@[path]` and the table editor work on). What upstream keeps in code
//! rather than data (Emily's modifier keys, Abby's cancel stroke) is here,
//! with the text the table editor shows about each module.

use crate::json::Value;
use crate::pyread::{Py, PyModule};

use super::Module;

/// What the table editor says about each module.
fn about(module: Module) -> &'static str {
    match module {
        Module::AbbyLeftHandModifiers => "Abby's left-hand modifiers (abby-left-hand-modifiers.py) as tables. Two strokes: the first picks the modifiers, the second the key. A modifier stroke's place in the list is its bits: ctrl 1, alt 2, shift 4, super 8. The first stroke alone, or with the cancel stroke, writes nothing.",
        Module::EmilyModifiers => "Emily's modifiers (emily-modifiers.py) as tables. One stroke presses a key with modifiers: the left hand spells the key (spelling; AO + -R -W -K -S as 1 2 4 8 for a digit, with T and P for an F-key; * for the symbols, whose four columns are no vowel, A, O, AO), the modifier keys on the right pick the modifiers, innermost first, and the stroke must end with the ender.",
        Module::EmilySymbols => "Emily's symbols (emily-symbols.py) as tables. The starter begins every stroke; -FRPBLG pick the symbol, whose four columns are no vowel, -E, -U, -EU; A and O take away the space on the left and right, * capitalizes the next word and -S / -T repeat the symbol 2 to 4 times.",
        Module::JeffPhrasing => "Jeff's phrasing (jeff-phrasing.py) as tables. One stroke: starter (who), middle (do/can/shall/will), structure (be/have/still/never/just...) and ender (the verb). A node is a text, a [word, verb form] pair, or an object keyed by tense or verb form, with 'default' for any other.",
    }
}

/// Emily's modifier keys, innermost first: upstream has them in its code.
const EMILY_MODIFIERS: [(&str, &str); 4] = [("R", "shift"), ("B", "alt"), ("P", "super"), ("F", "control")];

/// Abby's cancel stroke: upstream has it in its code.
const ABBY_CANCEL: &str = "SKPH";

/// The tables of `module` from the data of its `.py` file.
pub(super) fn from_py(module: Module, py: &PyModule) -> Result<Value, String> {
    let longest = int(py.get("LONGEST_KEY")?, "LONGEST_KEY")?;
    if longest != module.longest_key() as i64 {
        return Err(format!("LONGEST_KEY is {longest}; the rules read {} stroke(s)", module.longest_key()));
    }
    let mut out = vec![("about".to_owned(), Value::String(about(module).to_owned()))];
    let mut put = |key: &str, value: Value| out.push((key.to_owned(), value));
    match module {
        Module::EmilySymbols => {
            let method = py.get("attachmentMethod")?.as_str().ok_or("attachmentMethod is text")?;
            if method != "space" {
                return Err(format!("attachmentMethod \"{method}\": only \"space\" is read"));
            }
            let starter = only(py.get("uniqueStarters")?, "uniqueStarters")?;
            let symbols = py.get("symbols")?.get_str(&starter).ok_or_else(|| format!("symbols has no \"{starter}\""))?;
            put("starter", Value::String(starter));
            put("symbols", symbols.to_json("default"));
        }
        Module::EmilyModifiers => {
            put("ender", Value::String(only(py.get("uniqueEnders")?, "uniqueEnders")?));
            let pair = |(key, modifier): &(&str, &str)| Value::Array(vec![Value::String((*key).to_owned()), Value::String((*modifier).to_owned())]);
            put("modifiers", Value::Array(EMILY_MODIFIERS.iter().map(pair).collect()));
            put("spelling", py.get("spelling")?.to_json("default"));
            put("symbols", py.get("symbols")?.to_json("default"));
        }
        Module::AbbyLeftHandModifiers => {
            put("cancel", Value::String(ABBY_CANCEL.to_owned()));
            put("modifiers", py.get("modifiers")?.to_json("default"));
            put("keys", py.get("keys")?.to_json("default"));
        }
        Module::JeffPhrasing => {
            let there = py.get("THERE_SUFFIXES")?;
            put("non_phrase_strokes", keys(py.get("NON_PHRASE_STROKES")?, "NON_PHRASE_STROKES")?);
            put("there_suffixes", keys(there, "THERE_SUFFIXES")?);
            let starter = |v: &Py| -> Result<Value, String> {
                let [word, form, valid] = parts(v, "a starter")?;
                let valid = match valid {
                    Py::None => Value::Null,
                    v if v == there => Value::String("there_suffixes".into()),
                    v => keys(v, "valid enders")?,
                };
                Ok(Value::Object(vec![("word".into(), word.to_json("default")), ("form".into(), form.to_json("default")), ("valid_enders".into(), valid)]))
            };
            let structure = |v: &Py| -> Result<Value, String> {
                let [format, use_middle, update] = parts(v, "a structure")?;
                Ok(Value::Object(vec![
                    ("format".into(), format.to_json("default")),
                    ("use_middle_form".into(), use_middle.to_json("default")),
                    ("verb_update".into(), update.to_json("default")),
                ]))
            };
            put("starters", each(py.get("STARTERS")?, "STARTERS", &starter)?);
            put("simple_starters", py.get("SIMPLE_STARTERS")?.to_json("default"));
            put("simple_pronouns", each(py.get("SIMPLE_PRONOUNS")?, "SIMPLE_PRONOUNS", &starter)?);
            put("simple_structures", each(py.get("SIMPLE_STRUCTURES")?, "SIMPLE_STRUCTURES", &structure)?);
            put("structure_exceptions", each(py.get("STRUCTURE_EXCEPTIONS")?, "STRUCTURE_EXCEPTIONS", &structure)?);
            put("structures", each(py.get("STRUCTURES")?, "STRUCTURES", &structure)?);
            put("middles", py.get("MIDDLES")?.to_json("default"));
            put("enders", py.get("ENDERS")?.to_json("default"));
        }
    }
    Ok(Value::Object(out))
}

fn int(v: &Py, name: &str) -> Result<i64, String> {
    match v {
        Py::Int(i) => Ok(*i),
        _ => Err(format!("{name} is a number")),
    }
}

/// The one text of a list (`uniqueStarters = ["SKWH"]`): the rules take one.
fn only(v: &Py, name: &str) -> Result<String, String> {
    match v.items() {
        Some([Py::Str(s)]) => Ok(s.clone()),
        _ => Err(format!("{name} is a list of one text: the rules read one")),
    }
}

/// The keys of a dict (`{"STHR": True}`), or the items of a list or set, as texts.
fn keys(v: &Py, name: &str) -> Result<Value, String> {
    let items: Vec<&Py> = match v {
        Py::Dict(pairs) => pairs.iter().map(|(k, _)| k).collect(),
        _ => v.items().ok_or_else(|| format!("{name} is a dict, list or set"))?.iter().collect(),
    };
    items.into_iter().map(|k| k.as_str().map(|s| Value::String(s.to_owned())).ok_or_else(|| format!("{name} has a key that isn't text"))).collect::<Result<_, _>>().map(Value::Array)
}

/// A tuple of three.
fn parts<'a>(v: &'a Py, what: &str) -> Result<[&'a Py; 3], String> {
    match v {
        Py::Tuple(items) if items.len() == 3 => Ok([&items[0], &items[1], &items[2]]),
        _ => Err(format!("{what} is a tuple of three")),
    }
}

/// A dict with text keys, each value turned by `f`.
fn each(v: &Py, name: &str, f: &dyn Fn(&Py) -> Result<Value, String>) -> Result<Value, String> {
    let Py::Dict(pairs) = v else { return Err(format!("{name} is a dict")) };
    pairs
        .iter()
        .map(|(k, v)| {
            let key = k.as_str().ok_or_else(|| format!("{name} has a key that isn't text"))?;
            Ok((key.to_owned(), f(v).map_err(|e| format!("{name}[\"{key}\"]: {e}"))?))
        })
        .collect::<Result<_, String>>()
        .map(Value::Object)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stroke::Stroke;

    fn tables(module: Module, source: &str) -> Result<super::super::Tables, String> {
        let py = PyModule::parse(source).map_err(|e| e.to_string())?;
        let root = from_py(module, &py)?;
        super::super::Tables::read(module, &root)
    }

    const SYMBOLS: &str = r#"# Emily's Symbol Dictionary
import re

uniqueStarters = ["SKWHR"]
attachmentMethod = "space"
LONGEST_KEY = 1

symbols = {
    "SKWHR": {
        "FR"    : ["!", "¬", "↦", "¡"],
        "FP"    : ["\"", "“", "”", "„"],
    }
}

def lookup(chord):
    stroke = chord[0]
    raise KeyError
"#;

    #[test]
    fn a_module_reads_its_data_and_not_its_code() {
        let t = tables(Module::EmilySymbols, SYMBOLS).unwrap();
        let write = |s: &str| t.as_ref().lookup(&[Stroke::parse(s).unwrap()]);
        assert_eq!(write("SKWHR-FR").as_deref(), Some("{^} ! {^}"), "the starter comes from the file");
        assert_eq!(write("SKWHR-FP").as_deref(), Some("{^} \" {^}"));
        assert_eq!(write("SKWH-FR"), None);
    }

    #[test]
    fn data_the_rules_cant_take_is_refused() {
        let longer = SYMBOLS.replace("LONGEST_KEY = 1", "LONGEST_KEY = 2");
        assert!(tables(Module::EmilySymbols, &longer).err().unwrap().contains("LONGEST_KEY"));
        let attach = SYMBOLS.replace(r#""space""#, r#""attachment""#);
        assert!(tables(Module::EmilySymbols, &attach).err().unwrap().contains("attachmentMethod"));
        let two = SYMBOLS.replace(r#"["SKWHR"]"#, r#"["SKWHR", "SKWH"]"#);
        assert!(tables(Module::EmilySymbols, &two).err().unwrap().contains("one"));
        let computed = SYMBOLS.replace(r#"uniqueStarters = ["SKWHR"]"#, r#"uniqueStarters = list("SKWHR")"#);
        assert!(tables(Module::EmilySymbols, &computed).err().unwrap().contains("code, not data"));
    }

    /// Every module of the stock pack reads, with the rules' own checks.
    #[test]
    fn the_stock_packs_modules_read() {
        // packs/ is built, not committed: a fresh clone (or CI) has none yet.
        let Some(pack) = super::super::stock_pack() else {
            eprintln!("skipped: no packs/lapwing.db (build it with scripts/build-packs.py)");
            return;
        };
        let stock = crate::pack::Stock::open(&pack).unwrap();
        for module in [Module::EmilySymbols, Module::EmilyModifiers, Module::AbbyLeftHandModifiers, Module::JeffPhrasing] {
            let bytes = stock.content(module.name()).unwrap().expect(module.name());
            tables(module, &String::from_utf8_lossy(&bytes)).unwrap_or_else(|e| panic!("{}: {e}", module.name()));
        }
    }

    /// The theory loads a module from its .py file, and from the stock
    /// pack's copy when there is none. It changes the tables
    /// every stack uses, so it runs alone.
    #[test]
    #[ignore = "changes the process-wide module tables: run alone"]
    fn a_theory_loads_a_module_from_its_file() {
        use crate::theory::{Problem, Theory};
        let dir = std::env::temp_dir().join(format!("plover-pyread-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let name = "emily-symbols.py";
        let write = |d: &mut Box<dyn crate::Dictionary>, s: &str| d.lookup(&[Stroke::parse(s).unwrap()]);
        std::fs::write(dir.join(name), SYMBOLS).unwrap();
        let (d, problem) = Theory::Lapwing.load_one(&dir, name);
        assert!(problem.is_none());
        assert_eq!(write(&mut d.unwrap(), "SKWHR-FR").as_deref(), Some("{^} ! {^}"), "from the file");
        std::fs::write(dir.join(name), SYMBOLS.replace("symbols = {", "symbols = dict(")).unwrap();
        let (d, problem) = Theory::Lapwing.load_one(&dir, name);
        assert!(matches!(&problem, Some(Problem::Module(e)) if e.contains("emily-symbols.py")), "{problem:?}");
        assert_eq!(write(&mut d.unwrap(), "SKWHR-FR").as_deref(), Some("{^} ! {^}"), "an unreadable file keeps the tables it had");
        std::fs::remove_file(dir.join(name)).unwrap();
        let (d, _) = Theory::Lapwing.load_one(&dir, name);
        assert_eq!(write(&mut d.unwrap(), "SKWH-FR").as_deref(), Some("{^} ! {^}"), "no file: the stock pack's");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
