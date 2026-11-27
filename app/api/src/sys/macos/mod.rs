//! macOS: an event tap, CGEvent typing, termios serial, the terminal and a
//! Unix socket, through Apple's C APIs and `libc`. ALL_md/MacOS.md says why
//! each part is as it is. Plover HID is not written yet (its step 4).

pub mod desktop;
pub mod files;
pub mod hid;
pub mod hook;
pub mod output;
pub mod serial;
pub mod terminal;

pub use super::unix::local;

mod cf;
mod ffi;
mod keys;
mod layout;
mod permission;
pub(crate) mod link;

use std::ffi::{CStr, OsStr};
use std::io;
use std::os::fd::RawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::unix::{check, user};

/// Why a port may not open, after the system's own words.
pub(crate) const PORT_DENIED: &str = "";

/// Waits until `fd` is ready for `events` or has failed. `false`: time is up.
/// With select: poll here doesn't support devices, so no tty.
pub(crate) fn wait(fd: RawFd, events: libc::c_short, time: Duration) -> io::Result<bool> {
    if !(0..libc::FD_SETSIZE as RawFd).contains(&fd) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "too many files are open to wait on this one"));
    }
    // Rounded up: a wait under a microsecond mustn't become a spin.
    let micros = time.as_nanos().div_ceil(1000);
    let mut time = libc::timeval {
        tv_sec: (micros / 1_000_000).min(i32::MAX as u128) as libc::time_t,
        tv_usec: (micros % 1_000_000) as libc::suseconds_t,
    };
    let none = std::ptr::null_mut();
    // SAFETY: all zero is an empty fd_set, `fd` fits in one, and the sets and
    // the time outlive the call.
    let ready = unsafe {
        let mut set: libc::fd_set = std::mem::zeroed();
        libc::FD_SET(fd, &mut set);
        let set: *mut libc::fd_set = &mut set;
        let (read, write) = if events & libc::POLLOUT != 0 { (none, set) } else { (set, none) };
        check(libc::select(fd + 1, read, write, none, &mut time))
    };
    match ready {
        Ok(ready) => Ok(ready > 0),
        Err(e) if e.kind() == io::ErrorKind::Interrupted => Ok(false),
        Err(e) => Err(e),
    }
}

/// Readable with nothing to read is a hang-up.
pub(crate) fn hung_up(fd: RawFd) -> bool {
    match wait(fd, libc::POLLIN, Duration::ZERO) {
        Ok(false) => false,
        Ok(true) => {
            let mut waiting: libc::c_int = 0;
            // SAFETY: the fd is the caller's, and `waiting` is a live int.
            let got = unsafe { libc::ioctl(fd, libc::FIONREAD, &mut waiting) };
            got < 0 || waiting == 0
        }
        Err(_) => true,
    }
}

/// The user's home, from the account and not the environment: a console
/// started by cron or over ssh must find the same folders.
fn home() -> Option<PathBuf> {
    let mut room = [0 as libc::c_char; 4096];
    // SAFETY: all zero is a valid passwd to fill in. The room is live with its
    // real size, and the name is copied before either goes away.
    unsafe {
        let mut account: libc::passwd = std::mem::zeroed();
        let mut found = std::ptr::null_mut();
        let got = libc::getpwuid_r(user(), &mut account, room.as_mut_ptr(), room.len(), &mut found);
        if got != 0 || found.is_null() || account.pw_dir.is_null() {
            return None;
        }
        Some(Path::new(OsStr::from_bytes(CStr::from_ptr(account.pw_dir).to_bytes())).to_owned())
    }
}

/// The `.app` this program runs from. Links are followed: macOS gives the
/// link's own path.
fn bundle() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?.canonicalize().ok()?;
    let folder = program.parent().filter(|folder| folder.ends_with("Contents/MacOS"))?;
    let app = folder.parent()?.parent()?;
    app.extension().is_some_and(|extension| extension == "app").then(|| app.to_owned())
}
