//! Measures how long the engine takes per stroke, with a theory's real
//! dictionaries. The strokes are every outline in the JSON dictionaries
//! (in a fixed shuffled order), so lookups, suffix folding, prefixes,
//! glue and undo all get exercised.
//!
//! ```text
//! cargo run --release -p plover-backend --example bench -- plover
//! cargo run --release -p plover-backend --example bench -- lapwing
//! ```

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use plover_backend::orthography::Orthography;
use plover_backend::{Engine, EngineConfig, Stroke, Theory};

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
    let theory = std::env::args().nth(1).and_then(|t| Theory::from_id(&t)).unwrap_or(Theory::Plover);
    let limit: usize = std::env::args().nth(2).and_then(|n| n.parse().ok()).unwrap_or(300_000);
    let root = dicts_dir();
    let loaded = theory.load_default(&root.join(theory.id()));
    let mut orthography = Orthography::english();
    let _ = orthography.load_word_list(&root.join("american_english_words.txt"));
    let mut engine = Engine::new(theory, loaded.stack, Arc::new(orthography), EngineConfig::default());

    // Every outline in the JSON dictionaries, plus an undo now and then.
    let mut outlines: Vec<Vec<Stroke>> = engine
        .dictionaries()
        .entries()
        .iter()
        .filter_map(|e| e.dictionary.as_json())
        .flat_map(|d| d.iter().map(|(k, _)| k.to_vec()))
        .collect();
    // Fixed shuffle (xorshift), so runs compare.
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    for i in (1..outlines.len()).rev() {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        outlines.swap(i, (seed % (i as u64 + 1)) as usize);
    }
    let undo = Stroke::parse("*").unwrap();
    let mut strokes = Vec::new();
    for (i, outline) in outlines.iter().enumerate() {
        strokes.extend_from_slice(outline);
        if i % 9 == 8 {
            strokes.push(undo);
        }
        if strokes.len() >= limit {
            break;
        }
    }

    // Warm up, then time every stroke.
    for s in strokes.iter().take(5_000) {
        engine.stroke(*s);
    }
    engine.clear_history();
    let mut times = Vec::with_capacity(strokes.len());
    let started = Instant::now();
    for s in &strokes {
        let t = Instant::now();
        std::hint::black_box(engine.stroke(*s));
        times.push(t.elapsed());
    }
    let total = started.elapsed();
    times.sort();
    let pct = |p: f64| times[((times.len() as f64 - 1.0) * p) as usize];
    let us = |d: Duration| d.as_secs_f64() * 1e6;
    println!(
        "{theory}: {} strokes in {:.0?}  mean {:.2} µs  p50 {:.2} µs  p99 {:.2} µs  p99.9 {:.2} µs  max {:.2} µs",
        strokes.len(),
        total,
        us(total) / strokes.len() as f64,
        us(pct(0.5)),
        us(pct(0.99)),
        us(pct(0.999)),
        us(*times.last().unwrap()),
    );
}
