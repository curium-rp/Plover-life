//! Linux's part of the socket link (`sys::unix::local`).

use std::io;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};
use std::path::PathBuf;
use std::time::Duration;

use crate::sys::unix::{check, user};

/// A full queue says "would block" here, so a refusal is final.
pub(crate) const REFUSAL_SETTLES: Duration = Duration::ZERO;

/// Where the socket may be, best first. Not from the environment: a console
/// started by cron or over ssh must find the same one.
pub(crate) fn folders() -> Vec<PathBuf> {
    let user = user();
    vec![format!("/run/user/{user}").into(), format!("/tmp/plover-life-{user}").into()]
}

/// A socket whose connect never waits.
pub(crate) fn socket() -> io::Result<OwnedFd> {
    // SAFETY: it takes no pointers. The fd is new and OwnedFd closes it.
    unsafe {
        let fd = check(libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC, 0))?;
        Ok(OwnedFd::from_raw_fd(fd))
    }
}

/// The user at the other end.
pub(crate) fn peer(fd: RawFd) -> Option<libc::uid_t> {
    let mut peer = libc::ucred { pid: 0, uid: libc::uid_t::MAX, gid: 0 };
    let mut size = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the fd is open, and `size` is the live ucred's real size.
    let got = unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut peer).cast(), &mut size) };
    (got == 0).then_some(peer.uid)
}
