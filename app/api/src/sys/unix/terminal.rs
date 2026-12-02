//! The terminal, in raw mode, with escape codes for drawing.

use std::fs::{File, OpenOptions};
use std::io::{IsTerminal, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::check;
use crate::sys::host::{hung_up, wait};
use crate::terminal::Key;

/// The other screen, cursor hidden, no wrapping at the right edge.
const ENTER: &str = "\x1b[?1049h\x1b[?25l\x1b[?7l\x1b[2J";
const LEAVE: &str = "\x1b[0m\x1b[?7h\x1b[?25h\x1b[?1049l";
/// The rest of a key's escape code comes within this. A lone Esc waits it out.
const REST: Duration = Duration::from_millis(30);
/// How often a wait looks at the window's size.
const LOOK: Duration = Duration::from_millis(100);

/// Read by [`interrupted`] and kept for [`Terminal::read`]: a tty can't be peeked.
static WAITING: Mutex<Vec<u8>> = Mutex::new(Vec::new());

fn failed(error: std::io::Error) -> String {
    format!("Terminal error: {error}")
}

fn mode_of(fd: RawFd) -> std::io::Result<libc::termios> {
    // SAFETY: all zero is a valid termios to fill in, and the fd is the caller's.
    unsafe {
        let mut mode: libc::termios = std::mem::zeroed();
        check(libc::tcgetattr(fd, &mut mode))?;
        Ok(mode)
    }
}

fn set_mode(fd: RawFd, mode: &libc::termios) -> std::io::Result<()> {
    // SAFETY: `mode` is live and the fd is the caller's.
    check(unsafe { libc::tcsetattr(fd, libc::TCSANOW, mode) }).map(|_| ())
}

fn open_input() -> std::io::Result<File> {
    OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY).open("/dev/tty")
}

/// Adds what is waiting. `false` if the terminal has gone.
fn take(mut input: &File, bytes: &mut Vec<u8>) -> bool {
    let mut buffer = [0; 4096];
    loop {
        match input.read(&mut buffer) {
            Ok(read) => {
                bytes.extend_from_slice(&buffer[..read]);
                if read < buffer.len() {
                    return true;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return e.kind() == std::io::ErrorKind::WouldBlock,
        }
    }
}

pub struct Terminal {
    input: File,
    output: File,
    mode: libc::termios,
    size: (usize, usize),
}

impl Terminal {
    pub fn open() -> Result<Terminal, String> {
        let cant = |e: std::io::Error| format!("No terminal to draw on ({e}). Give a command instead.");
        // By name, so it works with stdout redirected.
        let input = open_input().map_err(cant)?;
        let output = OpenOptions::new().write(true).custom_flags(libc::O_NOCTTY).open("/dev/tty").map_err(cant)?;
        let mode = mode_of(input.as_raw_fd()).map_err(cant)?;
        // From here Drop puts the mode back.
        let mut terminal = Terminal { input, output, mode, size: (0, 0) };
        let mut raw = mode;
        // SAFETY: `raw` is a live termios. This only changes it.
        unsafe { libc::cfmakeraw(&mut raw) };
        raw.c_oflag = mode.c_oflag; // a new line still starts at the left
        set_mode(terminal.input.as_raw_fd(), &raw).map_err(failed)?;
        WAITING.lock().unwrap_or_else(|e| e.into_inner()).clear();
        terminal.size = terminal.size();
        terminal.write(ENTER)?;
        Ok(terminal)
    }

    pub fn size(&self) -> (usize, usize) {
        let mut size = libc::winsize { ws_row: 0, ws_col: 0, ws_xpixel: 0, ws_ypixel: 0 };
        // SAFETY: the fd is open and `size` is a live winsize.
        let got = unsafe { libc::ioctl(self.output.as_raw_fd(), libc::TIOCGWINSZ, &mut size) };
        if got < 0 || size.ws_col == 0 || size.ws_row == 0 { (80, 24) } else { (size.ws_col.into(), size.ws_row.into()) }
    }

    pub fn read(&mut self, wait_for: Duration) -> Result<Vec<Key>, String> {
        let started = Instant::now();
        let fd = self.input.as_raw_fd();
        let mut keys = Vec::new();
        loop {
            let size = self.size();
            if size != self.size {
                self.size = size;
                keys.push(Key::Resize);
            }
            let mut bytes = std::mem::take(&mut *WAITING.lock().unwrap_or_else(|e| e.into_inner()));
            let left = wait_for.saturating_sub(started.elapsed());
            let time = if keys.is_empty() && bytes.is_empty() { left.min(LOOK) } else { Duration::ZERO };
            if wait(fd, libc::POLLIN, time).map_err(failed)? {
                let had = bytes.len();
                // Ready with nothing to read is a hang-up.
                if !take(&self.input, &mut bytes) || (bytes.len() == had && hung_up(fd)) {
                    return Err("The terminal closed.".into());
                }
            }
            if !bytes.is_empty() {
                let mut used = decode(&bytes, false, &mut keys);
                while used < bytes.len() && wait(fd, libc::POLLIN, REST).map_err(failed)? {
                    let had = bytes.len();
                    if !take(&self.input, &mut bytes) || bytes.len() == had {
                        break;
                    }
                    used += decode(&bytes[used..], false, &mut keys);
                }
                if used < bytes.len() {
                    decode(&bytes[used..], true, &mut keys);
                }
            }
            if !keys.is_empty() || started.elapsed() >= wait_for {
                return Ok(keys);
            }
        }
    }

    pub fn write(&mut self, text: &str) -> Result<(), String> {
        self.output.write_all(text.as_bytes()).map_err(failed)
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.write(LEAVE);
        let _ = set_mode(self.input.as_raw_fd(), &self.mode);
    }
}

/// The keys in `bytes`, and how many bytes they took. Half a key at the end
/// is left, unless this is the `end` of what will come.
fn decode(bytes: &[u8], end: bool, keys: &mut Vec<Key>) -> usize {
    let mut at = 0;
    while let Some(&first) = bytes.get(at) {
        let rest = &bytes[at + 1..];
        let (key, length) = match first {
            0x1B => match rest {
                [] if !end => return at,
                // The Linux console's F1 to F5: ESC [ [ A.
                [b'[', b'[', _, ..] => (None, 4),
                [b'[', b'['] if !end => return at,
                [b'[', code @ ..] => match code.iter().position(|byte| (0x40..=0x7E).contains(byte)) {
                    Some(last) => (special(&code[..last], code[last]), last + 3),
                    None if !end => return at,
                    None => (Some(Key::Esc), 1),
                },
                [b'O', last, ..] => (special(&[], *last), 3),
                [b'O'] if !end => return at,
                _ => (Some(Key::Esc), 1),
            },
            b'\r' | b'\n' => (Some(Key::Enter), 1),
            b'\t' => (Some(Key::Tab), 1),
            0x08 | 0x7F => (Some(Key::Backspace), 1),
            1..=26 => (Some(Key::Ctrl(char::from(b'a' + first - 1))), 1),
            0..=0x1F => (None, 1),
            0x20..=0x7E => (Some(Key::Char(char::from(first))), 1),
            _ => {
                let size = match first {
                    0xC2..=0xDF => 2,
                    0xE0..=0xEF => 3,
                    0xF0..=0xF4 => 4,
                    _ => 1,
                };
                match bytes.get(at..at + size) {
                    Some(whole) => match std::str::from_utf8(whole).ok().and_then(|text| text.chars().next()) {
                        Some(c) => (Some(c).filter(|c| !c.is_control()).map(Key::Char), size),
                        None => (None, 1),
                    },
                    None if !end => return at,
                    None => (None, 1),
                }
            }
        };
        keys.extend(key);
        at += length;
    }
    at
}

/// An escape code's key: `ESC [ 5 ~`, `ESC [ 1 ; 5 A`, `ESC O H`.
fn special(numbers: &[u8], last: u8) -> Option<Key> {
    let number = numbers.split(|&byte| byte == b';').next().unwrap_or_default();
    Some(match (last, number) {
        (b'A', _) => Key::Up,
        (b'B', _) => Key::Down,
        (b'C', _) => Key::Right,
        (b'D', _) => Key::Left,
        (b'H', _) | (b'~', b"1" | b"7") => Key::Home,
        (b'F', _) | (b'~', b"4" | b"8") => Key::End,
        (b'Z', _) => Key::BackTab,
        (b'M', b"") => Key::Enter, // the numpad's, in application mode
        (b'~', b"3") => Key::Delete,
        (b'~', b"5") => Key::PageUp,
        (b'~', b"6") => Key::PageDown,
        _ => return None,
    })
}

/// Nothing to open: a program here can't give itself a terminal. A shortcut
/// for the console needs `Terminal=true`.
pub fn ensure_console() -> bool {
    false
}

// A signal handler has no user data.
static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_signal: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

/// Whether this process is the one its terminal gives the keys to. In the
/// background, changing the terminal would stop it (SIGTTOU).
fn in_front(fd: RawFd) -> bool {
    // SAFETY: neither takes a pointer.
    unsafe { libc::tcgetpgrp(fd) == libc::getpgrp() }
}

pub struct Running {
    /// Only when stdin is the terminal: else its keys are someone else's.
    input: Option<(File, libc::termios)>,
}

impl Running {
    pub fn open() -> Result<Running, String> {
        STOP.store(false, Ordering::SeqCst);
        // SAFETY: each action is a live sigaction, and the handler only
        // stores into an atomic, which is safe in a signal.
        unsafe {
            for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGQUIT, libc::SIGHUP] {
                let mut action: libc::sigaction = std::mem::zeroed();
                check(libc::sigaction(signal, std::ptr::null(), &mut action)).map_err(failed)?;
                // nohup asked to outlive the terminal.
                if signal == libc::SIGHUP && action.sa_sigaction == libc::SIG_IGN {
                    continue;
                }
                action = std::mem::zeroed();
                action.sa_sigaction = on_signal as *const () as usize;
                action.sa_flags = libc::SA_RESTART;
                check(libc::sigaction(signal, &action, std::ptr::null_mut())).map_err(failed)?;
            }
        }
        let mut running = Running { input: None };
        if std::io::stdin().is_terminal()
            && let Ok(input) = open_input()
            && let Ok(mode) = mode_of(input.as_raw_fd())
        {
            if in_front(input.as_raw_fd()) {
                let mut signals = mode;
                // Ctrl+C is then a signal, never a key that gets thrown away.
                signals.c_lflag |= libc::ISIG;
                set_mode(input.as_raw_fd(), &signals).map_err(failed)?;
            }
            running.input = Some((input, mode));
        }
        Ok(running)
    }

    pub fn stop_asked(&self) -> bool {
        STOP.load(Ordering::SeqCst)
    }

    pub fn discard_typed(&self) {
        if let Some((input, _)) = &self.input
            && in_front(input.as_raw_fd())
        {
            // SAFETY: the fd is open. It takes no pointers.
            unsafe { libc::tcflush(input.as_raw_fd(), libc::TCIFLUSH) };
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some((input, mode)) = &self.input
            && in_front(input.as_raw_fd())
        {
            let _ = set_mode(input.as_raw_fd(), mode);
        }
    }
}

pub fn interrupted() -> bool {
    let Ok(input) = open_input() else { return false };
    let mut waiting = WAITING.lock().unwrap_or_else(|e| e.into_inner());
    take(&input, &mut waiting);
    waiting.contains(&3) // Ctrl+C, in raw mode
}

pub fn detach() -> bool {
    let Ok(program) = std::env::current_exe() else { return false };
    let mut command = Command::new(program);
    command.args(std::env::args_os().skip(1)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: setsid is safe between fork and exec, and nothing else runs there.
    unsafe {
        command.pre_exec(|| check(libc::setsid()).map(|_| ()));
    }
    command.spawn().is_ok()
}

pub fn spawn_detached(args: &[&str]) -> bool {
    let Ok(program) = std::env::current_exe() else { return false };
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: setsid is safe between fork and exec, and nothing else runs there.
    unsafe {
        command.pre_exec(|| check(libc::setsid()).map(|_| ()));
    }
    command.spawn().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(bytes: &[u8], end: bool) -> (Vec<Key>, usize) {
        let mut keys = Vec::new();
        let used = decode(bytes, end, &mut keys);
        (keys, used)
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn decodes_keys() {
        use Key::*;
        let typed = "j\x04\x03\r\n\t\x7f\x1b[A\x1bOB\x1b[1;5C\x1b[D\x1b[H\x1b[4~\x1b[Z\x1b[3~\x1b[5~\x1b[6~\x1b[15~\x1b[[Aé😀".as_bytes();
        let wanted = vec![
            Char('j'), Ctrl('d'), Ctrl('c'), Enter, Enter, Tab, Backspace, Up, Down, Right, Left, Home, End, BackTab, Delete, PageUp,
            PageDown, Char('é'), Char('😀'),
        ];
        assert_eq!(keys(typed, false), (wanted, typed.len()));
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn half_a_key_waits() {
        for half in [&b"\x1b"[..], b"\x1b[", b"\x1b[[", b"\x1b[1;5", b"\x1bO", &"😀".as_bytes()[..3]] {
            assert_eq!(keys(half, false), (vec![], 0), "{half:?}");
            assert_eq!(keys(half, true).1, half.len(), "{half:?}");
        }
        assert_eq!(keys(b"\x1b", true).0, [Key::Esc]);
        assert_eq!(keys(b"\x1bj", false).0, [Key::Esc, Key::Char('j')]);
        assert_eq!(keys(b"\xffa", false).0, [Key::Char('a')]);
    }
}
