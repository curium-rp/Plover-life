//! Writes strokes through the engine with a theory's real dictionaries and
//! prints the text that would be typed.
//!
//! ```text
//! cargo run --release -p plover-backend --example write -- lapwing "SWR-RPBGT KAT -S TP-PL"
//! cargo run --release -p plover-backend --example write -- plover "KAPB/TKAU/-PB KAT -S TP-PL *"
//! ```
//!
//! Strokes are separated by spaces or `/`. `*` is undo (unless a dictionary
//! defines it). The `dicts/` folder is found as in the `lookup` example.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use plover_backend::orthography::Orthography;
use plover_backend::{Engine, EngineConfig, Event, Output, Theory};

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
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(theory), Some(strokes)) = (args.first().and_then(|t| Theory::from_id(t)), args.get(1)) else {
        eprintln!("usage: write <plover|lapwing> \"STROKE STROKE/STROKE ...\"");
        std::process::exit(2);
    };
    let root = dicts_dir().expect("no dicts/ folder found (set PLOVERRS_DICTS)");
    let started = Instant::now();
    let loaded = theory.load_default(&root.join(theory.id()));
    let mut orthography = Orthography::english();
    if orthography.load_word_list(&root.join("american_english_words.txt")).is_err() {
        eprintln!("warning: no american_english_words.txt; suffixes use rules only");
    }
    let mut engine = Engine::new(theory, loaded.stack, Arc::new(orthography), EngineConfig::default());
    println!("{theory} ready in {:.0?}", started.elapsed());

    let mut text = String::new();
    for part in strokes.split([' ', '/']).filter(|s| !s.is_empty()) {
        let Some(outline) = theory.notation().parse(part) else {
            println!("{part:>12}  not valid steno");
            continue;
        };
        for stroke in outline.iter() {
            let events = engine.stroke(*stroke);
            let mut shown = Vec::new();
            for e in events {
                match e {
                    Event::Output(Output::Backspaces(n)) => {
                        let len = text.chars().count();
                        text = text.chars().take(len.saturating_sub(n)).collect();
                        shown.push(format!("⌫{n}"));
                    }
                    Event::Output(Output::Text(t)) => {
                        text.push_str(&t);
                        shown.push(format!("{t:?}"));
                    }
                    Event::Output(Output::Combo(c)) => shown.push(format!("keys {c}")),
                    Event::Output(Output::Command(c)) => shown.push(format!("command {c}")),
                    Event::OutputChanged(on) => shown.push(format!("output {}", if on { "on" } else { "off" })),
                }
            }
            println!("{part:>12}  {:<40} {text:?}", shown.join(" "));
        }
    }
}
