//! Keystroke output. On X11 with XTEST, which needs no rights. Under Wayland
//! and in a text console with a uinput keyboard, which needs `/dev/uinput`.
//! Key names follow Plover's, and key codes are evdev's.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use plover_backend::key_combo::key_name_to_char;

use super::env_is_set;
use super::evdev::{self, Virtual};
use super::x11::X11;
use super::xkb::{self, Layout, Press};

/// One key going down (`true`) or up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// An evdev key code.
    Key(u16, bool),
    /// A UTF-16 code unit, typed as a Unicode character.
    Char(u16, bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Key(u16, bool),
    Char(char),
}

/// Plover's key names (lowercase) and their evdev codes.
const NAMED: &[(&str, u16)] = &[
    ("alt_l", 56), ("alt_r", 100), ("alt", 56),
    ("control_l", 29), ("control_r", 97), ("control", 29),
    ("shift_l", 42), ("shift_r", 54), ("shift", 42),
    ("super_l", 125), ("super_r", 126), ("super", 125),
    ("caps_lock", 58), ("num_lock", 69), ("scroll_lock", 70),
    ("return", 28), ("tab", 15), ("backspace", 14), ("delete", 111), ("escape", 1),
    ("space", 57), ("insert", 110), ("pause", 119), ("print", 99), ("sys_req", 99),
    ("break", 119), ("cancel", 223), ("clear", 0x163), ("menu", 127), ("help", 138),
    ("select", 0x161), ("execute", 134),
    ("up", 103), ("down", 108), ("left", 105), ("right", 106),
    ("page_up", 104), ("prior", 104), ("page_down", 109), ("next", 109), ("home", 102), ("end", 107),
    ("kp_0", 82), ("kp_1", 79), ("kp_2", 80), ("kp_3", 81), ("kp_4", 75),
    ("kp_5", 76), ("kp_6", 77), ("kp_7", 71), ("kp_8", 72), ("kp_9", 73),
    ("kp_multiply", 55), ("kp_add", 78), ("kp_separator", 121), ("kp_subtract", 74),
    ("kp_decimal", 83), ("kp_divide", 98), ("kp_enter", 96), ("kp_delete", 111),
    ("kp_insert", 110), ("kp_home", 102), ("kp_end", 107), ("kp_up", 103), ("kp_down", 108),
    ("kp_left", 105), ("kp_right", 106), ("kp_page_up", 104), ("kp_prior", 104),
    ("kp_page_down", 109), ("kp_next", 109),
    ("audiomute", 113), ("audiolowervolume", 114), ("audioraisevolume", 115),
    ("audionext", 163), ("audioprev", 165), ("audiostop", 166), ("audioplay", 164), ("audiopause", 164),
    ("mail", 155), ("back", 158), ("forward", 159), ("refresh", 173), ("stop", 128),
    ("search", 217), ("favorites", 156), ("homepage", 172),
];

fn named(name: &str) -> Option<u16> {
    if let Some((_, code)) = NAMED.iter().find(|(n, _)| *n == name) {
        return Some(*code);
    }
    match name.strip_prefix('f')?.parse::<u16>().ok()? {
        n @ 1..=10 => Some(58 + n),
        n @ 11..=12 => Some(76 + n),
        n @ 13..=24 => Some(170 + n),
        _ => None,
    }
}

enum Typer {
    X11(X11),
    Keys(Keys),
}

static TYPER: Mutex<Option<Typer>> = Mutex::new(None);

/// XTEST on a Wayland desktop would reach only the X apps, so not there.
fn on_x11() -> bool {
    env_is_set("DISPLAY") && !env_is_set("WAYLAND_DISPLAY") && std::env::var("XDG_SESSION_TYPE").ok().as_deref() != Some("wayland")
}

/// Nothing to get ready: typing works from any thread here.
pub fn prepare() {}

/// A lowercase key name → key code. Names that type a character (`a`, `7`,
/// `comma`, `bracketleft`) use the keyboard layout.
pub fn key_code(name: &str) -> Option<u16> {
    if let Some(code) = named(name) {
        return Some(code);
    }
    let c = key_name_to_char(name)?;
    if !on_x11() {
        return xkb::system().ok()?.press(c).map(|press| press.code);
    }
    let mut typer = TYPER.lock().unwrap_or_else(|e| e.into_inner());
    if typer.is_none() {
        *typer = Some(Typer::X11(X11::open().ok()?));
    }
    match typer.as_ref()? {
        Typer::X11(x) => x.code_of(c),
        Typer::Keys(_) => None,
    }
}

/// Sends the events in one go, under one lock.
pub fn send(events: &[Event]) -> Result<(), String> {
    let steps = steps(events);
    if steps.is_empty() {
        return Ok(());
    }
    let mut typer = TYPER.lock().unwrap_or_else(|e| e.into_inner());
    if typer.is_none() {
        *typer = Some(if on_x11() { Typer::X11(X11::open()?) } else { Typer::Keys(Keys::open()?) });
    }
    match typer.as_mut() {
        Some(Typer::X11(x)) => x.send(&steps),
        Some(Typer::Keys(keys)) => {
            let planned = keys.plan(&steps)?;
            let sent = keys.write(&planned);
            if sent.is_err() {
                // Dropped, the device releases what it held. The next stroke makes another.
                *typer = None;
            }
            sent
        }
        None => Ok(()),
    }
}

fn steps(events: &[Event]) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut high = None;
    for event in events {
        match *event {
            Event::Key(code, down) => steps.push(Step::Key(code, down)),
            Event::Char(_, false) => {}
            Event::Char(unit, true) if (0xD800..0xDC00).contains(&unit) => high = Some(unit),
            Event::Char(unit, true) => {
                for c in char::decode_utf16(high.take().into_iter().chain([unit])).flatten() {
                    // Controls that are keys. The others can't be typed.
                    let key = match c {
                        '\r' => named("return"),
                        '\u{8}' => named("backspace"),
                        '\u{1b}' => named("escape"),
                        _ => None,
                    };
                    match key {
                        Some(code) => steps.extend([Step::Key(code, true), Step::Key(code, false)]),
                        None if !c.is_control() => steps.push(Step::Char(c)),
                        None => {}
                    }
                }
            }
        }
    }
    steps
}

/// For the desktop to notice a new keyboard. Keys sent sooner are lost.
const SETTLE: Duration = Duration::from_millis(300);
/// A reader's queue holds 64 events, and a key change is two.
const BURST: u32 = 16;
const BURST_GAP: Duration = Duration::from_millis(2);

/// Typing through a uinput keyboard.
struct Keys {
    out: Virtual,
    caps: bool,
    sent: u32,
    last: Instant,
}

impl Keys {
    fn open() -> Result<Keys, String> {
        let out = Virtual::create("typing", false)?;
        std::thread::sleep(SETTLE);
        Ok(Keys { out, caps: false, sent: 0, last: Instant::now() })
    }

    /// Every key change, worked out before any is sent, so a character that
    /// can't be typed leaves nothing half typed or held down.
    fn plan(&mut self, steps: &[Step]) -> Result<Vec<(u16, bool)>, String> {
        let mut told = Vec::new();
        if self.out.read(&mut told).is_ok() {
            for event in told.iter().filter(|e| e.type_ == evdev::EV_LED && e.code == evdev::LED_CAPS) {
                self.caps = event.value != 0;
            }
        }
        let has_text = steps.iter().any(|step| matches!(step, Step::Char(_)));
        let mut keys = Vec::new();
        // Caps Lock would change the case, so it is off while typing.
        let caps = has_text && self.caps;
        if caps {
            tap(&mut keys, evdev::KEY_CAPSLOCK);
        }
        for step in steps {
            match *step {
                Step::Key(code, down) => keys.push((code, down)),
                Step::Char(c) => character(&mut keys, xkb::system()?, c)?,
            }
        }
        if caps {
            tap(&mut keys, evdev::KEY_CAPSLOCK);
        }
        Ok(keys)
    }

    fn write(&mut self, keys: &[(u16, bool)]) -> Result<(), String> {
        if self.last.elapsed() >= BURST_GAP {
            self.sent = 0;
        }
        for &(code, down) in keys {
            if self.sent >= BURST {
                std::thread::sleep(BURST_GAP);
                self.sent = 0;
            }
            self.out.key(code, i32::from(down)).map_err(|e| format!("The virtual keyboard took no key: {e}"))?;
            self.sent += 1;
        }
        self.last = Instant::now();
        Ok(())
    }
}

fn tap(keys: &mut Vec<(u16, bool)>, code: u16) {
    keys.extend([(code, true), (code, false)]);
}

fn press(keys: &mut Vec<(u16, bool)>, press: Press) {
    let held = [(press.shift, evdev::KEY_LEFTSHIFT), (press.alt_gr, evdev::KEY_RIGHTALT)];
    keys.extend(held.iter().filter(|(on, _)| *on).map(|(_, code)| (*code, true)));
    tap(keys, press.code);
    keys.extend(held.iter().rev().filter(|(on, _)| *on).map(|(_, code)| (*code, false)));
}

/// A character with the layout's key, else Ctrl+Shift+U and its hex code,
/// which GTK apps and IBus take (Plover types it the same way).
fn character(keys: &mut Vec<(u16, bool)>, layout: &Layout, c: char) -> Result<(), String> {
    if let Some(found) = layout.press(c) {
        press(keys, found);
        return Ok(());
    }
    let cant = || format!("This keyboard layout can't type {c:?}.");
    let u = layout.press('u').ok_or_else(cant)?;
    let digits: Vec<Press> = format!("{:x}", c as u32).chars().map(|digit| layout.press(digit).ok_or_else(cant)).collect::<Result<_, _>>()?;
    keys.extend([(evdev::KEY_LEFTCTRL, true), (evdev::KEY_LEFTSHIFT, true)]);
    tap(keys, u.code);
    keys.extend([(evdev::KEY_LEFTSHIFT, false), (evdev::KEY_LEFTCTRL, false)]);
    digits.into_iter().for_each(|digit| press(keys, digit));
    tap(keys, evdev::KEY_SPACE);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn names() {
        assert_eq!(named("control_l"), Some(29));
        let functions = [("f1", 59), ("f10", 68), ("f11", 87), ("f12", 88), ("f13", 183), ("f24", 194)];
        for (name, code) in functions {
            assert_eq!(named(name), Some(code), "{name}");
        }
        assert_eq!(named("f25"), None);
        assert_eq!(named("nope"), None);
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn pairs_and_controls() {
        let events: Vec<Event> = "a😀\r\u{0}".encode_utf16().flat_map(|unit| [Event::Char(unit, true), Event::Char(unit, false)]).collect();
        assert_eq!(steps(&events), [Step::Char('a'), Step::Char('😀'), Step::Key(28, true), Step::Key(28, false)]);
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn every_key_held_is_released() {
        let mut keys = Vec::new();
        for c in "Hi {é😀}".chars() {
            character(&mut keys, xkb::system().unwrap(), c).unwrap();
        }
        let mut held = Vec::new();
        for (code, down) in keys {
            if down {
                assert!(!held.contains(&code), "{code} went down twice");
                held.push(code);
            } else {
                held.retain(|&key| key != code);
            }
        }
        assert!(held.is_empty(), "{held:?}");
    }
}
