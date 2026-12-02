//! Searches a theory's real dictionaries, as the Search view does, and
//! prints the results with the time taken.
//!
//! ```text
//! cargo run --release -p plover-backend --example search -- plover cat
//! cargo run --release -p plover-backend --example search -- lapwing KAT
//! ```

use std::path::PathBuf;
use std::time::Instant;

use plover_backend::search::search;
use plover_backend::Theory;

fn dicts_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("PLOVERRS_DICTS") {
        return dir.into();
    }
    let mut dir = std::env::current_dir().unwrap();
    loop {
        for rel in ["userdata/dicts", "dicts"] {
            let candidate = dir.join(rel);
            if candidate.is_dir() {
                return candidate;
            }
        }
        assert!(dir.pop(), "no dicts/ folder found (set PLOVERRS_DICTS)");
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(theory), Some(query)) = (args.first().and_then(|t| Theory::from_id(t)), args.get(1)) else {
        eprintln!("usage: search <plover|lapwing> <query>");
        std::process::exit(2);
    };
    let stack = theory.load_default(&dicts_dir().join(theory.id())).stack;
    let started = Instant::now();
    let results = search(&stack, theory.notation(), query, 20);
    let took = started.elapsed();
    if let Some((outline, translation)) = &results.from_outline {
        println!("{outline} writes {translation}");
    }
    for f in &results.found {
        let outlines: Vec<String> = f.outlines.iter().map(|o| format!("{} ({})", o.outline, o.dictionary)).collect();
        println!("{:<24} {:<14} {}", f.translation, f.matched.id(), outlines.join(", "));
    }
    println!("{} matches in {took:.1?}", results.total);
}
