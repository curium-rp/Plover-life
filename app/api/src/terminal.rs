//! The text terminal, for the console manager: keys in, escape codes out.

use crate::sys::terminal as os;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    /// Ctrl with a letter, in lower case.
    Ctrl(char),
    Enter,
    Esc,
    Tab,
    BackTab,
    Backspace,
    Delete,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    /// The window changed size.
    Resize,
}

/// A full-screen terminal. Dropping it puts the terminal back as it was.
pub struct Terminal(os::Terminal);

impl Terminal {
    pub fn open() -> Result<Terminal, String> {
        os::Terminal::open().map(Terminal)
    }

    /// Columns and rows.
    pub fn size(&self) -> (usize, usize) {
        self.0.size()
    }

    /// Waits up to `wait` for input. Returns everything that is waiting, so
    /// a paste is drawn once and not once for each letter; empty if nothing.
    pub fn read(&mut self, wait: std::time::Duration) -> Result<Vec<Key>, String> {
        self.0.read(wait)
    }

    pub fn write(&mut self, text: &str) -> Result<(), String> {
        self.0.write(text)
    }
}

/// Opens a console window if this process has no terminal and no redirected
/// input, as when it is started from a shortcut. `true` if it opened one.
pub fn ensure_console() -> bool {
    os::ensure_console()
}

/// The terminal of a program that runs until it is stopped. It hears Ctrl+C,
/// Ctrl+Break and the window closing. Dropping it puts the terminal back, and
/// lets a closing window finish closing.
pub struct Running(os::Running);

impl Running {
    pub fn open() -> Result<Running, String> {
        os::Running::open().map(Running)
    }

    pub fn stop_asked(&self) -> bool {
        self.0.stop_asked()
    }

    /// Throws away what was typed into the terminal, which the shell would
    /// otherwise run afterwards.
    pub fn discard_typed(&self) {
        self.0.discard_typed();
    }
}

/// Whether Ctrl+C is waiting to be read. It stays there for [`Terminal::read`].
pub fn interrupted() -> bool {
    os::interrupted()
}

/// Starts this program again without a terminal, so the shell gets its prompt
/// back. `false` if that couldn't be done.
pub fn detach() -> bool {
    os::detach()
}

/// Starts this program again detached with `args` (no terminal attached).
pub fn spawn_detached(args: &[&str]) -> bool {
    os::spawn_detached(args)
}
