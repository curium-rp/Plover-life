//! The terminal is `sys::unix`'s. Only leaving it differs.

use std::ffi::OsStr;
use std::process::{Command, Stdio};

use crate::sys::unix::terminal as unix;
pub use unix::{ensure_console, interrupted, Running, Terminal};

fn open_bundle<I, S>(args: I) -> Option<bool>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let folders_set = ["PLOVERRS_DICTS", "PLOVERRS_USERDATA"].iter().any(|name| std::env::var_os(name).is_some());
    let app = super::bundle().filter(|_| !folders_set)?;
    let mut open = Command::new("/usr/bin/open");
    open.arg("-n").arg(app);
    let mut args = args.into_iter().peekable();
    if args.peek().is_some() {
        open.arg("--args").args(args);
    }
    let done = open.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    Some(done.is_ok_and(|status| status.success()))
}

/// Through `open` from an app: permissions are then asked for Plover-life,
/// and not for the terminal it was started from. `open` doesn't hand the
/// environment on, so with folders set by it this is an ordinary detach.
pub fn detach() -> bool {
    open_bundle(std::env::args_os().skip(1)).unwrap_or_else(unix::detach)
}

/// Starts Plover-life detached with `args` (e.g. `["--tray"]` when handing off from console).
pub fn spawn_detached(args: &[&str]) -> bool {
    open_bundle(args.iter().copied()).unwrap_or_else(|| unix::spawn_detached(args))
}
