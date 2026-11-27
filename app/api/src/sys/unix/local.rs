//! The local link: a Unix socket in a folder only this user can open. Both
//! ends also check who the other is.

use std::fs::{DirBuilder, File};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{check, user};
use crate::sys::host::{link, wait};

/// How often a wait looks at `stop`.
const LOOK: Duration = Duration::from_millis(100);

/// A real folder of this user's that others can't enter.
fn is_private(folder: &Path) -> bool {
    std::fs::symlink_metadata(folder).is_ok_and(|about| about.is_dir() && about.uid() == user() && about.mode() & 0o077 == 0)
}

fn folder_to_bind() -> Result<PathBuf, String> {
    let folders = link::folders();
    for folder in &folders {
        let _ = DirBuilder::new().mode(0o700).create(folder); // it may be there already
        if is_private(folder) {
            return Ok(folder.clone());
        }
    }
    let last = folders.last().map(|folder| folder.display().to_string()).unwrap_or_default();
    Err(format!("{last} is not private to you, so the console's link is off."))
}

pub struct Pipe {
    stream: UnixStream,
    until: Option<Instant>,
    stop: fn() -> bool,
}

impl Pipe {
    pub fn wait_until(&mut self, until: Instant) {
        self.until = Some(until);
    }

    pub fn read(&self, buffer: &mut [u8]) -> io::Result<usize> {
        match self.when_ready(libc::POLLIN, || (&self.stream).read(buffer)) {
            // The other end closed.
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => Ok(0),
            read => read,
        }
    }

    pub fn write(&self, bytes: &[u8]) -> io::Result<usize> {
        self.when_ready(libc::POLLOUT, || (&self.stream).write(bytes))
    }

    /// Tries `act` until it doesn't have to wait, `until`, or `stop`.
    fn when_ready(&self, events: libc::c_short, mut act: impl FnMut() -> io::Result<usize>) -> io::Result<usize> {
        loop {
            match act() {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                done => return done,
            }
            if (self.stop)() {
                return Err(io::ErrorKind::ConnectionAborted.into());
            }
            let left = self.until.map(|until| until.saturating_duration_since(Instant::now()));
            if left == Some(Duration::ZERO) {
                return Err(io::ErrorKind::TimedOut.into());
            }
            wait(self.stream.as_raw_fd(), events, left.map_or(LOOK, |left| left.min(LOOK)))?;
        }
    }
}

pub struct Server {
    listener: UnixListener,
    path: PathBuf,
}

impl Server {
    pub fn bind(name: &str) -> Result<Server, String> {
        let failed = |e: io::Error| format!("Could not open the console's link: {e}");
        let folder = folder_to_bind()?;
        // Two starting at once would each remove the other's socket.
        let one_at_a_time = File::open(&folder).map_err(failed)?;
        one_at_a_time.lock().map_err(failed)?;
        let path = folder.join(name);
        match dial_settled(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            // Left by a process that ended.
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => std::fs::remove_file(&path).map_err(failed)?,
            Err(e) if e.kind() != io::ErrorKind::WouldBlock => return Err(failed(e)),
            _ => return Err("Could not open the console's link: another process has it.".into()),
        }
        let listener = UnixListener::bind(&path).map_err(failed)?;
        Ok(Server { listener, path })
    }

    pub fn accept(&mut self) -> Result<Pipe, String> {
        loop {
            let (stream, _) = self.listener.accept().map_err(|e| format!("Local link: {e}"))?;
            if is_this_user(&stream) && stream.set_nonblocking(true).is_ok() {
                return Ok(Pipe { stream, until: None, stop: || false });
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// [`dial`], sure about a refusal: some systems refuse for a full queue
/// too, and then it's no socket of a process that ended.
fn dial_settled(path: &Path) -> io::Result<UnixStream> {
    let started = Instant::now();
    loop {
        match dial(path) {
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused && started.elapsed() < link::REFUSAL_SETTLES => {
                std::thread::sleep(Duration::from_millis(20));
            }
            done => return done,
        }
    }
}

/// One try to connect, which never waits: std's would, for a full queue.
fn dial(path: &Path) -> io::Result<UnixStream> {
    let bytes = path.as_os_str().as_bytes();
    // SAFETY: all zero is a valid sockaddr_un.
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bytes.len() >= address.sun_path.len() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "the socket's path is too long"));
    }
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (to, from) in address.sun_path.iter_mut().zip(bytes) {
        *to = *from as _;
    }
    let socket = link::socket()?;
    // SAFETY: the socket is open. The address is live, NUL-terminated, and
    // given with its real size.
    unsafe {
        check(libc::connect(socket.as_raw_fd(), (&raw const address).cast(), size_of::<libc::sockaddr_un>() as libc::socklen_t))?;
    }
    Ok(socket.into())
}

fn is_this_user(stream: &UnixStream) -> bool {
    link::peer(stream.as_raw_fd()) == Some(user())
}

pub fn connect(name: &str, until: Instant, stop: fn() -> bool) -> Result<Option<Pipe>, String> {
    for folder in link::folders().into_iter().filter(|folder| is_private(folder)) {
        let path = folder.join(name);
        loop {
            match dial_settled(&path) {
                Ok(stream) if is_this_user(&stream) => return Ok(Some(Pipe { stream, until: Some(until), stop })),
                Ok(_) => return Err("The app's link belongs to another user, so it was not used.".into()),
                Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused) => break,
                // A crowd of callers takes turns.
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if stop() {
                        return Err("Stopped waiting for the app. Nothing was sent.".into());
                    }
                    if Instant::now() >= until {
                        return Err("The app is too busy to answer. Nothing was sent.".into());
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(e) => return Err(format!("Could not reach the running app: {e}")),
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(5)
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn silence_and_a_stop_end_a_wait() {
        let name = format!("ploverrs-test-silent-{}", std::process::id());
        let mut server = Server::bind(&name).unwrap();
        let caller = connect(&name, soon(), || true).unwrap().unwrap();
        let mut accepted = server.accept().unwrap();
        accepted.wait_until(Instant::now() + Duration::from_millis(200));
        assert_eq!(accepted.read(&mut [0; 8]).unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert_eq!(caller.read(&mut [0; 8]).unwrap_err().kind(), io::ErrorKind::ConnectionAborted);
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn the_same_user_gets_through() {
        const LENGTH: usize = 2_000_000; // more than the socket holds at a time
        let name = format!("ploverrs-test-{}", std::process::id());
        assert!(connect(&name, soon(), || false).unwrap().is_none());
        let mut server = Server::bind(&name).unwrap();
        assert!(Server::bind(&name).is_err(), "two servers took one name");
        let serving = std::thread::spawn(move || loop {
            let mut caller = server.accept().unwrap();
            caller.wait_until(soon());
            let (mut all, mut buffer) = (Vec::new(), [0; 8192]);
            while all.len() < LENGTH {
                match caller.read(&mut buffer).unwrap() {
                    0 => break,
                    read => all.extend_from_slice(&buffer[..read]),
                }
            }
            if all.is_empty() {
                continue; // the second bind, looking
            }
            let mut left = &all[..];
            while !left.is_empty() {
                let sent = caller.write(left).unwrap();
                left = &left[sent..];
            }
            return all.len();
        });
        let pipe = connect(&name, soon(), || false).unwrap().unwrap();
        let sent = vec![b'h'; LENGTH];
        let mut left = &sent[..];
        while !left.is_empty() {
            let wrote = pipe.write(left).unwrap();
            left = &left[wrote..];
        }
        let (mut got, mut buffer) = (0, [0; 8192]);
        while got < LENGTH {
            let read = pipe.read(&mut buffer).unwrap();
            assert!(read > 0, "it closed at {got}");
            got += read;
        }
        assert_eq!(serving.join().unwrap(), LENGTH);
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn a_socket_left_by_a_crash_is_replaced() {
        let name = format!("ploverrs-test-stale-{}", std::process::id());
        let path = folder_to_bind().unwrap().join(&name);
        drop(UnixListener::bind(&path).unwrap()); // std leaves the file
        assert!(connect(&name, soon(), || false).unwrap().is_none(), "a dead socket looked like the app");
        drop(Server::bind(&name).unwrap());
        assert!(!path.exists(), "the socket was left behind");
    }
}
