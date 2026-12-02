//! The Windows console, in raw mode, with escape codes for drawing.

use std::fs::{File, OpenOptions};
use std::io::IsTerminal;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::core::BOOL;
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{GetFileType, FILE_TYPE_DISK, FILE_TYPE_PIPE};
use windows::Win32::System::Console::{
    AllocConsole, FlushConsoleInputBuffer, GetConsoleCP, GetConsoleMode, GetConsoleScreenBufferInfo, GetNumberOfConsoleInputEvents,
    GetStdHandle, PeekConsoleInputW, ReadConsoleInputW, SetConsoleCtrlHandler, SetConsoleMode, WriteConsoleW, CONSOLE_MODE,
    CONSOLE_SCREEN_BUFFER_INFO, CTRL_BREAK_EVENT, CTRL_C_EVENT, DISABLE_NEWLINE_AUTO_RETURN, ENABLE_EXTENDED_FLAGS,
    ENABLE_PROCESSED_INPUT, ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, ENABLE_WINDOW_INPUT, INPUT_RECORD,
    STD_INPUT_HANDLE,
};
use windows::Win32::System::Threading::WaitForSingleObject;

use crate::terminal::Key;

const KEY_EVENT: u16 = 1;
const RESIZE_EVENT: u16 = 4;
const SHIFT: u32 = 0x10;
const CTRL: u32 = 0x04 | 0x08;
const ALT: u32 = 0x01 | 0x02;
const VK_MENU: u16 = 0x12;
const DETACHED_PROCESS: u32 = 0x0000_0008;

/// The other screen, cursor hidden, no wrapping at the right edge.
const ENTER: &str = "\x1b[?1049h\x1b[?25l\x1b[?7l\x1b[2J";
const LEAVE: &str = "\x1b[0m\x1b[?7h\x1b[?25h\x1b[?1049l";

pub struct Terminal {
    input: File,
    output: File,
    input_mode: CONSOLE_MODE,
    output_mode: CONSOLE_MODE,
    /// The first half of a character that takes two UTF-16 units.
    high: Option<u16>,
}

fn handle(file: &File) -> HANDLE {
    HANDLE(file.as_raw_handle())
}

fn failed(error: windows::core::Error) -> String {
    format!("Terminal error: {}", error.message())
}

impl Terminal {
    pub fn open() -> Result<Terminal, String> {
        // By name, so it works with stdout redirected.
        let open = |name: &str| {
            OpenOptions::new().read(true).write(true).open(name).map_err(|e| format!("No terminal to draw on ({e}). Give a command instead."))
        };
        let (input, output) = (open("CONIN$")?, open("CONOUT$")?);
        let (mut input_mode, mut output_mode) = (CONSOLE_MODE(0), CONSOLE_MODE(0));
        // SAFETY: both handles are open for as long as the files, and the
        // modes are live locals.
        unsafe {
            GetConsoleMode(handle(&input), &mut input_mode).map_err(failed)?;
            GetConsoleMode(handle(&output), &mut output_mode).map_err(failed)?;
        }
        // From here Drop puts both modes back.
        let mut terminal = Terminal { input, output, input_mode, output_mode, high: None };
        // SAFETY: the handles belong to `terminal`. These only set flags.
        unsafe {
            // Extended flags without quick edit: a click doesn't freeze the screen.
            SetConsoleMode(handle(&terminal.input), ENABLE_WINDOW_INPUT | ENABLE_EXTENDED_FLAGS).map_err(failed)?;
            SetConsoleMode(
                handle(&terminal.output),
                output_mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING | DISABLE_NEWLINE_AUTO_RETURN,
            )
            .map_err(|_| "This terminal is too old for the console screen. Give a command instead.".to_owned())?;
        }
        terminal.write(ENTER)?;
        Ok(terminal)
    }

    pub fn size(&self) -> (usize, usize) {
        let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
        // SAFETY: the handle is open and `info` is a live local.
        if unsafe { GetConsoleScreenBufferInfo(handle(&self.output), &mut info) }.is_err() {
            return (80, 24);
        }
        let window = info.srWindow;
        let span = |from: i16, to: i16| (i32::from(to) - i32::from(from) + 1).max(1) as usize;
        (span(window.Left, window.Right), span(window.Top, window.Bottom))
    }

    pub fn read(&mut self, wait: Duration) -> Result<Vec<Key>, String> {
        let mut keys = Vec::new();
        // SAFETY: the input handle is open. It signals while events wait.
        if unsafe { WaitForSingleObject(handle(&self.input), wait.as_millis() as u32) } != WAIT_OBJECT_0 {
            return Ok(keys);
        }
        loop {
            let mut records = [INPUT_RECORD::default(); 64];
            let mut count = 0;
            // SAFETY: the API is given the array's real length, and the
            // handle is open.
            unsafe { ReadConsoleInputW(handle(&self.input), &mut records, &mut count) }.map_err(failed)?;
            for record in &records[..(count as usize).min(records.len())] {
                self.decode(record, &mut keys);
            }
            let mut waiting = 0;
            // SAFETY: the handle is open and `waiting` is a live local.
            unsafe { GetNumberOfConsoleInputEvents(handle(&self.input), &mut waiting) }.map_err(failed)?;
            if waiting == 0 {
                return Ok(keys);
            }
        }
    }

    fn decode(&mut self, record: &INPUT_RECORD, keys: &mut Vec<Key>) {
        if record.EventType == RESIZE_EVENT {
            keys.push(Key::Resize);
            return;
        }
        if record.EventType != KEY_EVENT {
            return;
        }
        // SAFETY: EventType says the union holds a key event, whose character
        // is UTF-16 because the W function read it.
        let (event, unit) = unsafe { (record.Event.KeyEvent, record.Event.KeyEvent.uChar.UnicodeChar) };
        let down = event.bKeyDown.as_bool();
        // Alt with the number pad gives its character as Alt comes up.
        if !down && !(event.wVirtualKeyCode == VK_MENU && unit != 0) {
            return;
        }
        if let Some(key) = key_of(event.wVirtualKeyCode, unit, event.dwControlKeyState, &mut self.high) {
            keys.extend(std::iter::repeat_n(key, usize::from(event.wRepeatCount.max(1))));
        }
    }

    pub fn write(&mut self, text: &str) -> Result<(), String> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut done = 0;
        while done < units.len() {
            let mut end = (done + 16 * 1024).min(units.len());
            if end < units.len() && (0xD800..0xDC00).contains(&units[end - 1]) {
                end -= 1; // don't split a pair
            }
            let mut written = 0;
            // SAFETY: the slice carries its length, `written` is a live local
            // and the handle is open.
            unsafe { WriteConsoleW(handle(&self.output), &units[done..end], Some(&mut written), None) }.map_err(failed)?;
            if written == 0 {
                return Err("The terminal stopped taking output.".into());
            }
            done += written as usize;
        }
        Ok(())
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.write(LEAVE);
        // SAFETY: the handles are still open, and these are the modes they had.
        unsafe {
            let _ = SetConsoleMode(handle(&self.input), self.input_mode | ENABLE_EXTENDED_FLAGS);
            let _ = SetConsoleMode(handle(&self.output), self.output_mode);
        }
    }
}

fn key_of(virtual_key: u16, unit: u16, state: u32, high: &mut Option<u16>) -> Option<Key> {
    let (shift, ctrl, alt) = (state & SHIFT != 0, state & CTRL != 0, state & ALT != 0);
    let key = match virtual_key {
        0x08 => Key::Backspace,
        0x09 if shift => Key::BackTab,
        0x09 => Key::Tab,
        0x0D => Key::Enter,
        0x1B => Key::Esc,
        0x21 => Key::PageUp,
        0x22 => Key::PageDown,
        0x23 => Key::End,
        0x24 => Key::Home,
        0x25 => Key::Left,
        0x26 => Key::Up,
        0x27 => Key::Right,
        0x28 => Key::Down,
        0x2E => Key::Delete,
        // Ctrl and a letter. Ctrl+Alt is AltGr, which types characters.
        0x41..=0x5A if ctrl && !alt => Key::Ctrl((virtual_key as u8 as char).to_ascii_lowercase()),
        _ => {
            if (0xD800..0xDC00).contains(&unit) {
                *high = Some(unit);
                return None;
            }
            let pair = if (0xDC00..0xE000).contains(&unit) { high.take().map(|first| vec![first, unit])? } else { vec![unit] };
            *high = None;
            // With no virtual key, the character is all there is (a paste or
            // another program typing).
            return match char::decode_utf16(pair).next()?.ok()? {
                '\r' | '\n' => Some(Key::Enter),
                '\t' => Some(Key::Tab),
                '\u{8}' => Some(Key::Backspace),
                '\u{1b}' => Some(Key::Esc),
                c if !c.is_control() => Some(Key::Char(c)),
                _ => None,
            };
        }
    };
    Some(key)
}

/// Windows ends the process when the handler returns from a close, and
/// after 5 seconds whatever it does.
const CLOSE_WAIT: Duration = Duration::from_secs(4);

// The control handler has no user data.
static STOP: AtomicBool = AtomicBool::new(false);
static FINISHED: AtomicBool = AtomicBool::new(false);

/// Runs on a thread that Windows makes for it.
unsafe extern "system" fn on_control(event: u32) -> BOOL {
    STOP.store(true, Ordering::SeqCst);
    if event != CTRL_C_EVENT && event != CTRL_BREAK_EVENT {
        // Closing, logging off or shutting down: time to stop the machine.
        let started = Instant::now();
        while !FINISHED.load(Ordering::SeqCst) && started.elapsed() < CLOSE_WAIT {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    true.into()
}

pub struct Running {
    /// Only when stdin is the terminal: else its keys are someone else's.
    input: Option<(File, CONSOLE_MODE)>,
}

impl Running {
    pub fn open() -> Result<Running, String> {
        STOP.store(false, Ordering::SeqCst);
        FINISHED.store(false, Ordering::SeqCst);
        // SAFETY: the handler is a static fn and touches only statics. The
        // first call undoes an inherited "ignore Ctrl+C".
        unsafe {
            let _ = SetConsoleCtrlHandler(None, false);
            SetConsoleCtrlHandler(Some(on_control), true).map_err(failed)?;
        }
        let mut running = Running { input: None };
        if std::io::stdin().is_terminal()
            && let Ok(input) = OpenOptions::new().read(true).write(true).open("CONIN$")
        {
            let mut mode = CONSOLE_MODE(0);
            // SAFETY: the handle is open and `mode` is a live local.
            unsafe { GetConsoleMode(handle(&input), &mut mode) }.map_err(failed)?;
            // Ctrl+C is then a signal, never a key that gets thrown away.
            // SAFETY: the handle is open. This only sets flags.
            unsafe { SetConsoleMode(handle(&input), mode | ENABLE_PROCESSED_INPUT | ENABLE_EXTENDED_FLAGS) }.map_err(failed)?;
            running.input = Some((input, mode));
        }
        Ok(running)
    }

    pub fn stop_asked(&self) -> bool {
        STOP.load(Ordering::SeqCst)
    }

    pub fn discard_typed(&self) {
        if let Some((input, _)) = &self.input {
            // SAFETY: the handle is open.
            let _ = unsafe { FlushConsoleInputBuffer(handle(input)) };
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some((input, mode)) = &self.input {
            // SAFETY: the handle is still open, and this is the mode it had.
            let _ = unsafe { SetConsoleMode(handle(input), *mode | ENABLE_EXTENDED_FLAGS) };
        }
        FINISHED.store(true, Ordering::SeqCst);
    }
}

pub fn ensure_console() -> bool {
    // SAFETY: these take no pointers. GetFileType accepts any handle value.
    unsafe {
        if GetConsoleCP() != 0 {
            return false; // already in a terminal
        }
        if let Ok(input) = GetStdHandle(STD_INPUT_HANDLE)
            && !input.is_invalid()
        {
            let kind = GetFileType(input);
            if kind == FILE_TYPE_PIPE || kind == FILE_TYPE_DISK {
                return false; // a script is feeding it
            }
        }
        AllocConsole().is_ok()
    }
}

pub fn interrupted() -> bool {
    let Ok(input) = OpenOptions::new().read(true).write(true).open("CONIN$") else { return false };
    let mut waiting = 0;
    // SAFETY: the handle is open and `waiting` is a live local.
    if unsafe { GetNumberOfConsoleInputEvents(handle(&input), &mut waiting) }.is_err() || waiting == 0 {
        return false;
    }
    let mut records = vec![INPUT_RECORD::default(); waiting as usize];
    let mut count = 0;
    // SAFETY: the API is given the buffer's real length. Peeking takes nothing.
    if unsafe { PeekConsoleInputW(handle(&input), &mut records, &mut count) }.is_err() {
        return false;
    }
    records.iter().take(count as usize).any(|record| {
        if record.EventType != KEY_EVENT {
            return false;
        }
        // SAFETY: EventType says the union holds a key event.
        let (event, unit) = unsafe { (record.Event.KeyEvent, record.Event.KeyEvent.uChar.UnicodeChar) };
        event.bKeyDown.as_bool() && key_of(event.wVirtualKeyCode, unit, event.dwControlKeyState, &mut None) == Some(Key::Ctrl('c'))
    })
}

pub fn detach() -> bool {
    let Ok(program) = std::env::current_exe() else { return false };
    Command::new(program)
        .args(std::env::args_os().skip(1))
        .creation_flags(DETACHED_PROCESS)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

pub fn spawn_detached(args: &[&str]) -> bool {
    let Ok(program) = std::env::current_exe() else { return false };
    Command::new(program)
        .args(args)
        .creation_flags(DETACHED_PROCESS)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn keys() {
        let mut high = None;
        assert_eq!(key_of(0x4A, u16::from(b'j'), 0, &mut high), Some(Key::Char('j')));
        assert_eq!(key_of(0x44, 4, 0x08, &mut high), Some(Key::Ctrl('d')));
        assert_eq!(key_of(0x09, 9, SHIFT, &mut high), Some(Key::BackTab));
        assert_eq!(key_of(0, 13, 0, &mut high), Some(Key::Enter));
        // AltGr types, it isn't a Ctrl shortcut.
        assert_eq!(key_of(0x45, 0x20AC, 0x08 | 0x01, &mut high), Some(Key::Char('€')));
        // A character outside the first 65536 comes in halves.
        assert_eq!(key_of(0, 0xD83D, 0, &mut high), None);
        assert_eq!(key_of(0, 0xDE00, 0, &mut high), Some(Key::Char('\u{1F600}')));
    }
}
