//! The console's commands without the GUI crate, for tools that run before the
//! app can be built: the app bundles `packs/*.db`, so building it needs them
//! first. `scripts/build-packs.py` builds the stock packs with this:
//!
//! `cargo run -p plover-console --example pack -- pack build <pack> <folder> <version>`

fn main() {
    std::process::exit(plover_console::run(std::env::args_os().skip(1).collect()));
}
