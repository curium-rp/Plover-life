//! Prints the data a `.py` file holds, as JSON, one name per line
//! (`backend::pyread`). For checking a Lapwing module by eye.
//!
//! `cargo run -p plover-backend --example pydump -- <file.py>`

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: pydump <file.py>");
        std::process::exit(2);
    };
    let source = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let module = plover_backend::pyread::PyModule::parse(&source).unwrap_or_else(|e| panic!("{path}: {e}"));
    for name in module.names() {
        match module.get(name) {
            Ok(value) => println!("{name} = {}", value.to_json("None").to_json()),
            Err(e) => println!("{name}: ERROR {e}"),
        }
    }
}
