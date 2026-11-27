//! The message box, through whatever the desktop has.

use std::path::Path;
use std::process::{Command, Stdio};

use super::env_is_set;

/// How to end a copy that doesn't answer.
pub const END_IT: &str = "with: pkill plover-life";

/// As GTK looks for one: the variables, or Wayland's default socket.
pub fn has_screen() -> bool {
    ["DISPLAY", "WAYLAND_DISPLAY", "BROADWAY_DISPLAY"].into_iter().any(env_is_set)
        || std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|dir| Path::new(&dir).join("wayland-0").exists())
}

pub fn notice(text: &str) {
    if env_is_set("DISPLAY") || env_is_set("WAYLAND_DISPLAY") {
        let tools: [(&str, &[&str]); 3] = [
            ("zenity", &["--info", "--no-markup", "--title=Plover-life", "--text"]),
            ("kdialog", &["--title", "Plover-life", "--msgbox"]),
            ("notify-send", &["--app-name=Plover-life", "Plover-life"]),
        ];
        for (tool, args) in tools {
            if Command::new(tool).args(args).arg(text).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok() {
                return;
            }
        }
    }
    eprintln!("{text}");
}

/// Nothing here holds another program's window back.
pub fn let_others_take_focus() {}

pub fn wait(time: std::time::Duration) {
    std::thread::sleep(time);
}
