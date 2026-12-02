//! A link between this user's processes on this computer. It is never a
//! network port: other users, other computers and sandboxed programs (a
//! browser's pages) can't open it.
//!
//! No read or write has to wait for good: see [`Pipe::wait_until`].

use std::io::{self, Read, Write};
use std::time::Instant;

use crate::sys::local as os;

/// One caller's connection.
pub struct Pipe(os::Pipe);

impl Pipe {
    /// Reads and writes fail with `TimedOut` at `until`. Without one they
    /// wait for the other end.
    pub fn wait_until(&mut self, until: Instant) {
        self.0.wait_until(until);
    }
}

impl Read for &Pipe {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.read(buffer)
    }
}

impl Write for &Pipe {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The end that waits for callers.
pub struct Server(os::Server);

impl Server {
    /// Takes `name`. Fails if a process already has it.
    pub fn bind(name: &str) -> Result<Server, String> {
        os::Server::bind(name).map(Server)
    }

    /// Waits for the next caller.
    pub fn accept(&mut self) -> Result<Pipe, String> {
        self.0.accept().map(Pipe)
    }
}

/// `None` when nothing is listening on `name`. Refuses a listener that
/// belongs to another user. Connecting, and everything after on the pipe,
/// fails at `until`, or with `ConnectionAborted` once `stop` is true.
pub fn connect(name: &str, until: Instant, stop: fn() -> bool) -> Result<Option<Pipe>, String> {
    Ok(os::connect(name, until, stop)?.map(Pipe))
}
