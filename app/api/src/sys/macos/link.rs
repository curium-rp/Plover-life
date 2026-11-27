//! macOS's part of the socket link (`sys::unix::local`).

use std::io;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::time::Duration;

use crate::sys::unix::{check, user};

/// A full queue refuses here, as a dead socket does, so a refusal is asked again.
pub(crate) const REFUSAL_SETTLES: Duration = Duration::from_millis(200);

/// `sun_path` has 104 bytes, with the NUL. A link's name takes up to 40.
const LONGEST_FOLDER: usize = 104 - 1 - 1 - 40;

/// Where the socket may be, best first. `/tmp` is the fallback: macOS sweeps
/// it, and a long home path doesn't fit a socket's.
pub(crate) fn folders() -> Vec<PathBuf> {
    let caches = super::home().map(|home| home.join("Library/Caches/plover-life"));
    let mut folders: Vec<PathBuf> = caches.filter(|folder| folder.as_os_str().as_bytes().len() <= LONGEST_FOLDER).into_iter().collect();
    folders.push(format!("/tmp/plover-life-{}", user()).into());
    folders
}

/// A socket whose connect never waits, and whose writes raise no SIGPIPE.
pub(crate) fn socket() -> io::Result<OwnedFd> {
    let on: libc::c_int = 1;
    // SAFETY: the fd is new and OwnedFd closes it, also when a step fails.
    // `on` is a live int, given with its real size.
    unsafe {
        let fd = check(libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0))?;
        let socket = OwnedFd::from_raw_fd(fd);
        check(libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC))?;
        check(libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK))?;
        check(libc::setsockopt(fd, libc::SOL_SOCKET, libc::SO_NOSIGPIPE, (&raw const on).cast(), size_of::<libc::c_int>() as libc::socklen_t))?;
        Ok(socket)
    }
}

/// The user at the other end.
pub(crate) fn peer(fd: RawFd) -> Option<libc::uid_t> {
    let (mut user, mut group) = (libc::uid_t::MAX, libc::gid_t::MAX);
    // SAFETY: the fd is open and both outs are live.
    let got = unsafe { libc::getpeereid(fd, &mut user, &mut group) };
    (got == 0).then_some(user)
}
