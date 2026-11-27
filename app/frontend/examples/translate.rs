//! Runs strokes through the app's translator with the real dictionaries and
//! prints what would be typed (nothing is sent to the OS).
//!
//! ```text
//! cargo run -p plover-frontend --example translate -- lapwing "KAT -S TP-PL"
//! ```

use std::sync::Arc;

use plover_backend::Output;
use plover_frontend::{find_dicts_folder, Theory, Translated, Translator, TranslatorListener};

struct Print;

impl TranslatorListener for Print {
    fn translated(&self, t: &Translated) {
        println!("{:>12}  {:<16} {:?}", t.outline, t.english.as_deref().unwrap_or(""), t.output);
    }
    fn command(&self, command: &str) {
        println!("{:>12}  command {command}", "");
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(theory), Some(strokes)) = (args.first().and_then(|t| Theory::from_id(t)), args.get(1)) else {
        eprintln!("usage: translate <plover|lapwing> \"STROKE STROKE ...\"");
        std::process::exit(2);
    };
    let translator = Translator::with_output(find_dicts_folder(), Arc::new(|_: &Output| Ok(())));
    translator.add_listener(Arc::new(Print));
    translator.set_theory_blocking(theory);
    let status = translator.status();
    println!("{}", status.to_json());

    for (i, part) in strokes.split([' ', '/']).filter(|s| !s.is_empty()).enumerate() {
        let Some(outline) = theory.notation().parse(part) else {
            println!("{part:>12}  not valid steno");
            continue;
        };
        for stroke in outline.iter() {
            translator.translate(&plover_frontend::StrokeEvent {
                id: i as u64 + 1,
                stroke: *stroke,
                positions: Default::default(),
                source: plover_frontend::MachineKind::Keyboard,
                time_ms: 0,
            });
        }
    }
}
