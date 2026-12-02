//! The one program. `plover-life` is the GUI, and `plover-life console` is
//! the setup screen with steno, or one command (`run` is an old name). That is
//! decided before any window or WebView exists.
//!
//! It is a console-subsystem program so the console has a real terminal.
//! windows-app-manifest.xml keeps a double-click from opening one.

use std::io::IsTerminal;

fn main() {
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    let first = args.first().and_then(|a| a.to_str());
    if matches!(first, Some("console" | "--no-gui" | "--tui")) {
        args.remove(0);
        std::process::exit(plover_console::run(args));
    }
    if matches!(first, Some("run" | "--help" | "-h")) {
        std::process::exit(plover_console::run(args));
    }
    let force_tray = matches!(first, Some("--tray"));
    // Said before detaching, or GTK's failure would be seen by nobody.
    if !plover_frontend::desktop::has_screen() {
        eprintln!("There is no screen to open the window on. Use plover-life console, which has no window.");
        std::process::exit(2);
    }
    // The GUI doesn't keep the shell waiting. Debug builds stay, for their
    // messages and for `cargo tauri dev`.
    if !cfg!(debug_assertions) && std::io::stdout().is_terminal() && plover_frontend::terminal::detach() {
        return;
    }
    plover_life::run_with_options(force_tray);
}
