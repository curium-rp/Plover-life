//! Keystroke output: types the engine's output into whatever app has focus.
//!
//! Text goes out as Unicode characters (so the keyboard layout and Caps Lock
//! do not change it), except new lines and tabs, which press Return and Tab.
//! Key combos (`{#Control_L(c)}`) use Plover's key names, parsed by
//! `backend::key_combo`; the OS layer maps names to its key codes.
//!
//! Keys sent here are marked as injected, so the keyboard machine never reads
//! them back as steno.

use plover_backend::key_combo;
use plover_backend::Output;

use crate::sys::output::{self as os, Event};

/// Gets typing ready. Call it on the main thread, at the start: macOS gives
/// the keyboard layout to no other.
pub fn prepare() {
    os::prepare();
}

/// Sends one piece of engine output. Commands are not keystrokes: they are
/// ignored here and handled by the app.
pub fn send(output: &Output) -> Result<(), String> {
    match output {
        Output::Backspaces(n) => backspaces(*n),
        Output::Text(text) => text_out(text),
        Output::Combo(combo) => combo_out(combo),
        Output::Command(_) => Ok(()),
    }
}

/// Deletes `n` characters before the cursor.
pub fn backspaces(n: usize) -> Result<(), String> {
    if n == 0 {
        return Ok(());
    }
    let code = os::key_code("backspace").ok_or("no Backspace key")?;
    let events: Vec<Event> = (0..n).flat_map(|_| [Event::Key(code, true), Event::Key(code, false)]).collect();
    os::send(&events)
}

/// Types `text`.
pub fn text_out(text: &str) -> Result<(), String> {
    let mut events = Vec::with_capacity(text.len() * 2);
    for c in text.chars() {
        let named = match c {
            '\n' => os::key_code("return"),
            '\t' => os::key_code("tab"),
            _ => None,
        };
        if let Some(code) = named {
            events.push(Event::Key(code, true));
            events.push(Event::Key(code, false));
            continue;
        }
        let mut units = [0u16; 2];
        for unit in c.encode_utf16(&mut units) {
            events.push(Event::Char(*unit, true));
            events.push(Event::Char(*unit, false));
        }
    }
    if events.is_empty() {
        return Ok(());
    }
    os::send(&events)
}

/// Presses a key combo in Plover's language, e.g. `control_l(c)` or `Return Return`.
pub fn combo_out(combo: &str) -> Result<(), String> {
    let events = key_combo::parse(combo, os::key_code).map_err(|e| e.to_string())?;
    let events: Vec<Event> = events.into_iter().map(|(code, down)| Event::Key(code, down)).collect();
    if events.is_empty() {
        return Ok(());
    }
    os::send(&events)
}
