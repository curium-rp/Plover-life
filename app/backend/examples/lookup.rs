//! Loads a theory's dictionaries from `dicts/` and looks up outlines.
//!
//! ```text
//! cargo run --release -p plover-backend --example lookup -- lapwing SWR-RPBGT STPH-R/-R
//! cargo run --release -p plover-backend --example lookup -- plover KAT TKPWO/-G
//! ```
//!
//! Strokes joined by `/` are looked up one after another, as a writer would
//! stroke them (so modal dictionaries see each stroke), then as one outline.
//! The `dicts/` folder is found from `PLOVERRS_DICTS` or by walking up from
//! the current folder.

use std::path::PathBuf;
use std::time::Instant;

use plover_backend::{Notation, Theory};

fn dicts_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("PLOVERRS_DICTS") {
        return Some(dir.into());
    }
    let mut dir = std::env::current_dir().ok()?;
    loop {
        for rel in ["userdata/dicts", "dicts"] {
            let candidate = dir.join(rel);
            if candidate.is_dir() {
                return Some(candidate);
            }
        }
        if !dir.pop() {
            return None;
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(theory) = args.next().as_deref().and_then(Theory::from_id) else {
        eprintln!("usage: lookup <plover|lapwing> <outline>...");
        std::process::exit(2);
    };
    let Some(root) = dicts_dir() else {
        eprintln!("no dicts/ folder found (set PLOVERRS_DICTS)");
        std::process::exit(1);
    };
    let started = Instant::now();
    let mut loaded = theory.load_default(&root.join(theory.id()));
    println!("{theory}: loaded from {} in {:.0?}", root.join(theory.id()).display(), started.elapsed());
    for e in loaded.stack.entries() {
        let size = e.dictionary.as_json().map_or("rules".to_owned(), |d| format!("{} entries", d.len()));
        println!("  {:<32} {size}", e.dictionary.name());
    }
    for p in &loaded.problems {
        println!("  ! {p}");
    }

    for text in args {
        let Some(outline) = theory.notation().parse(&text).or_else(|| Notation::PLOVER.parse(&text)) else {
            println!("{text}: not valid steno");
            continue;
        };
        let stack = &mut loaded.stack;
        if outline.len() > 1 {
            let parts: Vec<String> = outline
                .iter()
                .map(|s| {
                    let found = stack.find(&[*s]);
                    stack.stroke_done();
                    found.map_or("(none)".into(), |(_, t)| t)
                })
                .collect();
            println!("{text}: stroke by stroke {parts:?}");
        }
        match stack.find(&outline) {
            Some((i, t)) => println!("{text}: {t:?}  [{}]", stack.entries()[i].dictionary.name()),
            None => println!("{text}: (none)"),
        }
        stack.stroke_done();
    }
}
