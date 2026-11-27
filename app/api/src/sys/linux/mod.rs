//! Linux: evdev and uinput for the keyboard, XTEST for typing on X11, hidraw,
//! tty serial, the terminal and a Unix socket, through `libc`.

pub mod desktop;
pub mod files;
pub mod hid;
pub mod hook;
pub mod output;
pub mod serial;

pub use super::unix::{local, terminal};

mod evdev;
mod library;
pub(crate) mod link;
mod x11;
mod xkb;

use std::io;
use std::os::fd::RawFd;
use std::time::Duration;

pub(crate) use super::unix::check;

/// Why a port may not open, after the system's own words.
pub(crate) const PORT_DENIED: &str = ". Join the dialout group (uucp on Arch), then sign in again";

/// Waits until `fd` is ready for `events` or has failed. `false`: time is up.
pub(crate) fn wait(fd: RawFd, events: libc::c_short, time: Duration) -> io::Result<bool> {
    let mut poll = libc::pollfd { fd, events, revents: 0 };
    // Rounded up: a wait under a millisecond mustn't become a spin.
    let time = time.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32;
    // SAFETY: one live pollfd, and its count is 1.
    match check(unsafe { libc::poll(&mut poll, 1, time) }) {
        Ok(ready) => Ok(ready > 0),
        Err(e) if e.kind() == io::ErrorKind::Interrupted => Ok(false),
        Err(e) => Err(e),
    }
}

pub(crate) fn hung_up(fd: RawFd) -> bool {
    let mut poll = libc::pollfd { fd, events: 0, revents: 0 };
    // SAFETY: one live pollfd, and its count is 1.
    unsafe { libc::poll(&mut poll, 1, 0) > 0 && poll.revents & (libc::POLLHUP | libc::POLLERR) != 0 }
}

pub(crate) fn env_is_set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|value| !value.is_empty())
}
