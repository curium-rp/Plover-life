//! What Linux and macOS share: tty serial, the terminal and the Unix socket
//! link. What differs is asked of `sys::host`: waiting, a hang-up, the port
//! list, and how a socket is made and checked.

pub mod local;
pub mod random;
pub mod serial;
pub mod terminal;

use std::io;

/// A libc result as an `io::Result`.
pub(crate) fn check(result: libc::c_int) -> io::Result<libc::c_int> {
    if result < 0 { Err(io::Error::last_os_error()) } else { Ok(result) }
}

pub(crate) fn user() -> libc::uid_t {
    // SAFETY: it takes nothing and can't fail.
    unsafe { libc::getuid() }
}
