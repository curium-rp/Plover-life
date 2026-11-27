//! The terminal is `sys::unix`'s. Only leaving it differs.

use std::process::{Command, Stdio};

use crate::sys::unix::terminal as unix;
pub use unix::{ensure_console, interrupted, Running, Terminal};

/// Through `open` from an app: permissions are then asked for Plover-life,
/// and not for the terminal it was started from. `open` doesn't hand the
/// environment on, so with folders set by it this is an ordinary detach.
pub fn detach() -> bool {
    let folders_set = ["PLOVERRS_DICTS", "PLOVERRS_USERDATA"].iter().any(|name| std::env::var_os(name).is_some());
    let app = match super::bundle() {
        Some(app) if !folders_set => app,
        _ => return unix::detach(),
    };
    let mut open = Command::new("/usr/bin/open");
    open.arg("-n").arg(app);
    if std::env::args_os().len() > 1 {
        open.arg("--args").args(std::env::args_os().skip(1));
    }
    let done = open.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    done.is_ok_and(|status| status.success())
}
