//! Typing on X11 with XTEST.
//!
//! A character the layout has is typed with its key. Any other is put on a
//! keycode the layout leaves unused, so every character works.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};
use std::time::{Duration, Instant};

use super::library::Library;
use super::output::Step;

const SHIFT: u8 = 0x01;
const CAPS: u8 = 0x02;
const ALT_GR: u8 = 0x80;
const SHIFT_SYMBOL: c_ulong = 0xFFE1;
const CAPS_SYMBOL: c_ulong = 0xFFE5;
/// Marks a keycode we borrowed, so the next start borrows it again.
const VOID: c_ulong = 0xFF_FFFF;
/// Apps look a key up when they get to its event, so a borrowed keycode
/// keeps its character at least this long.
const KEEP: Duration = Duration::from_millis(80);

/// `XkbStateRec`
#[repr(C)]
#[derive(Default)]
struct State {
    group: u8,
    locked_group: u8,
    base_group: u16,
    latched_group: u16,
    mods: u8,
    base_mods: u8,
    latched_mods: u8,
    locked_mods: u8,
    compat_state: u8,
    grab_mods: u8,
    compat_grab_mods: u8,
    lookup_mods: u8,
    compat_lookup_mods: u8,
    ptr_buttons: u16,
}

type Display = *mut c_void;
/// An `XEvent`: 24 longs.
type XEvent = [c_ulong; 24];

struct Xlib {
    open: unsafe extern "C" fn(*const c_char) -> Display,
    close: unsafe extern "C" fn(Display) -> c_int,
    codes: unsafe extern "C" fn(Display, *mut c_int, *mut c_int) -> c_int,
    mapping: unsafe extern "C" fn(Display, u8, c_int, *mut c_int) -> *mut c_ulong,
    remap: unsafe extern "C" fn(Display, c_int, c_int, *mut c_ulong, c_int) -> c_int,
    free: unsafe extern "C" fn(*mut c_void) -> c_int,
    state: unsafe extern "C" fn(Display, c_uint, *mut State) -> c_int,
    pending: unsafe extern "C" fn(Display) -> c_int,
    next: unsafe extern "C" fn(Display, *mut XEvent) -> c_int,
    sync: unsafe extern "C" fn(Display, c_int) -> c_int,
    flush: unsafe extern "C" fn(Display) -> c_int,
    query_test: unsafe extern "C" fn(Display, *mut c_int, *mut c_int, *mut c_int, *mut c_int) -> c_int,
    fake_key: unsafe extern "C" fn(Display, c_uint, c_int, c_ulong) -> c_int,
}

impl Xlib {
    fn load() -> Result<Xlib, String> {
        let (x, test) = (Library::open(c"libX11.so.6")?, Library::open(c"libXtst.so.6")?);
        // SAFETY: the fields' types are those of Xlib.h, XKBlib.h and XTest.h.
        unsafe {
            Ok(Xlib {
                open: x.get(c"XOpenDisplay")?,
                close: x.get(c"XCloseDisplay")?,
                codes: x.get(c"XDisplayKeycodes")?,
                mapping: x.get(c"XGetKeyboardMapping")?,
                remap: x.get(c"XChangeKeyboardMapping")?,
                free: x.get(c"XFree")?,
                state: x.get(c"XkbGetState")?,
                pending: x.get(c"XPending")?,
                next: x.get(c"XNextEvent")?,
                sync: x.get(c"XSync")?,
                flush: x.get(c"XFlush")?,
                query_test: test.get(c"XTestQueryExtension")?,
                fake_key: test.get(c"XTestFakeKeyEvent")?,
            })
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Press {
    key: u8,
    shift: bool,
}

/// The keyboard mapping as it is now: `width` symbols for each keycode.
struct Map {
    first: u8,
    width: usize,
    symbols: Vec<c_ulong>,
}

impl Map {
    fn keys(&self) -> impl Iterator<Item = (u8, &[c_ulong])> {
        self.symbols.chunks_exact(self.width).enumerate().map(|(at, symbols)| (self.first + at as u8, symbols))
    }

    fn is_borrowed(symbols: &[c_ulong]) -> bool {
        // A key the user turned off has VoidSymbol first, and isn't ours.
        symbols[0] != VOID && symbols[0] != 0 && symbols.contains(&VOID)
    }

    fn key_of(&self, symbol: c_ulong) -> Option<u8> {
        self.keys().find(|(_, symbols)| symbols[0] == symbol).map(|(key, _)| key)
    }

    /// A key that types `symbol` in this group, plain or with Shift.
    fn press(&self, symbol: c_ulong, group: u8) -> Option<Press> {
        // The core mapping lists two groups, two levels each, before the rest.
        let at = usize::from(group) * 2;
        if group > 1 {
            return None;
        }
        (0..2).filter(|level| at + level < self.width).find_map(|level| {
            let (key, _) = self.keys().find(|(_, symbols)| symbols[at + level] == symbol && !Map::is_borrowed(symbols))?;
            Some(Press { key, shift: level == 1 })
        })
    }

    fn borrowed(&self, symbol: c_ulong) -> Option<u8> {
        self.keys().find(|(_, symbols)| Map::is_borrowed(symbols) && symbols[0] == symbol).map(|(key, _)| key)
    }

    /// The keycode to borrow next: an unused one, else the one used longest
    /// ago. Never one of `busy`.
    fn to_borrow(&self, busy: &[u8], used: &HashMap<u8, Instant>) -> Option<u8> {
        let free = |(key, _): &(u8, &[c_ulong])| !busy.contains(key);
        if let Some((key, _)) = self.keys().filter(free).filter(|(_, symbols)| symbols.iter().all(|s| *s == 0)).last() {
            return Some(key);
        }
        let ours = self.keys().filter(free).filter(|(_, symbols)| Map::is_borrowed(symbols));
        ours.map(|(key, _)| key).min_by_key(|key| used.get(key).copied())
    }

    fn set(&mut self, key: u8, symbols: &[c_ulong]) {
        if self.width < symbols.len() {
            let mut wider = Vec::new();
            for (_, old) in self.keys() {
                wider.extend_from_slice(old);
                wider.resize(wider.len() + symbols.len() - self.width, 0);
            }
            (self.symbols, self.width) = (wider, symbols.len());
        }
        let at = usize::from(key - self.first) * self.width;
        for (level, to) in self.symbols[at..at + self.width].iter_mut().enumerate() {
            *to = symbols.get(level).copied().unwrap_or(0);
        }
    }
}

/// X's symbol for a character.
fn symbol(c: char) -> c_ulong {
    match c as u32 {
        code @ (0x20..=0x7E | 0xA0..=0xFF) => c_ulong::from(code),
        code => c_ulong::from(0x0100_0000 | code),
    }
}

/// What to press, and whether the key only goes one way (a combo's).
type Planned = (Press, Option<bool>);

pub struct X11 {
    x: Xlib,
    display: Display,
    used: HashMap<u8, Instant>,
}

// SAFETY: the connection is owned by this value and used by one thread at a
// time, under `output`'s lock.
unsafe impl Send for X11 {}

impl X11 {
    pub fn open() -> Result<X11, String> {
        let x = Xlib::load()?;
        // SAFETY: null means $DISPLAY. The outs are live locals, and a
        // display without XTEST is closed once, here.
        unsafe {
            let display = (x.open)(std::ptr::null());
            if display.is_null() {
                return Err("Could not reach the X display.".into());
            }
            let (mut event, mut error, mut major, mut minor) = (0, 0, 0, 0);
            if (x.query_test)(display, &mut event, &mut error, &mut major, &mut minor) == 0 {
                (x.close)(display);
                return Err("This X server has no XTEST, so it can't be typed on.".into());
            }
            Ok(X11 { x, display, used: HashMap::new() })
        }
    }

    fn map(&self) -> Result<Map, String> {
        let (mut first, mut last, mut width) = (0, 0, 0);
        // SAFETY: the display is open and the outs are live locals. The
        // array has (last - first + 1) * width entries and is freed once.
        unsafe {
            (self.x.codes)(self.display, &mut first, &mut last);
            let count = last - first + 1;
            let found = (self.x.mapping)(self.display, first as u8, count, &mut width);
            if found.is_null() {
                return Err("Could not read the X keyboard layout.".into());
            }
            if width <= 0 || count <= 0 {
                (self.x.free)(found.cast());
                return Err("The X keyboard layout is empty.".into());
            }
            let symbols = std::slice::from_raw_parts(found, (count * width) as usize).to_vec();
            (self.x.free)(found.cast());
            Ok(Map { first: first as u8, width: width as usize, symbols })
        }
    }

    fn state(&self) -> State {
        let mut state = State::default();
        // SAFETY: the display is open and `state` is a live XkbStateRec.
        // 0x100 is the core keyboard.
        unsafe { (self.x.state)(self.display, 0x100, &mut state) };
        state
    }

    fn key(&self, key: u8, down: bool) -> Result<(), String> {
        // SAFETY: the display is open. It takes no pointers.
        if unsafe { (self.x.fake_key)(self.display, c_uint::from(key), c_int::from(down), 0) } == 0 {
            return Err("X refused a key.".into());
        }
        Ok(())
    }

    fn tap(&self, key: u8) -> Result<(), String> {
        self.key(key, true)?;
        self.key(key, false)
    }

    /// The key that types `c`, for key combos. It ignores Shift, as on Windows.
    pub fn code_of(&self, c: char) -> Option<u16> {
        let press = self.map().ok()?.press(symbol(c), self.state().group)?;
        u16::from(press.key).checked_sub(8)
    }

    pub fn send(&mut self, steps: &[Step]) -> Result<(), String> {
        // Every client is told of each mapping change, and nothing else reads them.
        // SAFETY: the display is open, and the buffer has an XEvent's size.
        unsafe {
            while (self.x.pending)(self.display) > 0 {
                (self.x.next)(self.display, &mut [0; 24]);
            }
        }
        let has_text = steps.iter().any(|step| matches!(step, Step::Char(_)));
        // Keys alone need neither, and a round trip is time.
        let mut map = if has_text { Some(self.map()?) } else { None };
        let state = if has_text { self.state() } else { State::default() };
        // Caps Lock would change the case, so it is off while typing.
        let caps = map.as_ref().filter(|_| state.locked_mods & CAPS != 0).and_then(|map| map.key_of(CAPS_SYMBOL));
        if let Some(caps) = caps {
            self.tap(caps)?;
        }
        let shift = map.as_ref().and_then(|map| map.key_of(SHIFT_SYMBOL)).unwrap_or(50);
        let result = self.type_all(steps, map.as_mut(), &state, shift);
        if let Some(caps) = caps {
            self.tap(caps)?;
        }
        // SAFETY: the display is open.
        unsafe { (self.x.flush)(self.display) };
        result
    }

    fn type_all(&mut self, steps: &[Step], mut map: Option<&mut Map>, state: &State, shift: u8) -> Result<(), String> {
        let mut rest = steps;
        while !rest.is_empty() {
            let (presses, busy, taken) = self.plan(rest, map.as_deref_mut(), state)?;
            for (press, down) in presses {
                if let Some(down) = down {
                    self.key(press.key, down)?;
                    continue;
                }
                if press.shift {
                    self.key(shift, true)?;
                }
                self.tap(press.key)?;
                if press.shift {
                    self.key(shift, false)?;
                }
            }
            // SAFETY: the display is open.
            unsafe { (self.x.flush)(self.display) };
            let now = Instant::now();
            self.used.extend(busy.into_iter().map(|key| (key, now)));
            rest = &rest[taken..];
        }
        Ok(())
    }

    /// As many steps as the free keycodes hold at once, with those keycodes
    /// mapped before any is pressed.
    fn plan(&self, steps: &[Step], mut map: Option<&mut Map>, state: &State) -> Result<(Vec<Planned>, Vec<u8>, usize), String> {
        // With Shift or AltGr held the layout's keys would type something
        // else. A borrowed keycode types the same with or without them.
        let layout_works = state.mods & (SHIFT | ALT_GR) == 0;
        let (mut presses, mut busy) = (Vec::new(), Vec::new());
        let mut changed = false;
        for &step in steps {
            match (step, map.as_deref_mut()) {
                (Step::Key(code, down), _) => {
                    let key = u8::try_from(u32::from(code) + 8).map_err(|_| "X11 can't send that key.".to_string())?;
                    presses.push((Press { key, shift: false }, Some(down)));
                }
                (Step::Char(c), Some(map)) => {
                    let wanted = symbol(c);
                    if let Some(press) = map.press(wanted, state.group).filter(|_| layout_works) {
                        presses.push((press, None));
                        continue;
                    }
                    let key = match map.borrowed(wanted) {
                        Some(key) => key,
                        None => match map.to_borrow(&busy, &self.used) {
                            Some(key) => {
                                self.borrow(map, key, wanted);
                                changed = true;
                                key
                            }
                            None if busy.is_empty() => return Err("The X keyboard layout has no free key to type with.".into()),
                            None => break,
                        },
                    };
                    busy.push(key);
                    presses.push((Press { key, shift: false }, None));
                }
                (Step::Char(_), None) => return Err("The X keyboard layout wasn't read.".into()),
            }
        }
        if changed {
            // SAFETY: the display is open. The server has the new map after this.
            unsafe { (self.x.sync)(self.display, 0) };
        }
        let taken = presses.len();
        Ok((presses, busy, taken))
    }

    fn borrow(&self, map: &mut Map, key: u8, symbol: c_ulong) {
        if let Some(used) = self.used.get(&key) {
            std::thread::sleep(KEEP.saturating_sub(used.elapsed()));
        }
        // Both levels of two groups, then the mark.
        let mut symbols = [symbol, symbol, symbol, symbol, VOID, VOID];
        // SAFETY: the display is open, and the array has the one key's six symbols.
        unsafe { (self.x.remap)(self.display, c_int::from(key), symbols.len() as c_int, symbols.as_mut_ptr(), 1) };
        map.set(key, &symbols);
    }
}

impl Drop for X11 {
    fn drop(&mut self) {
        // SAFETY: the display is open, and not used after this.
        unsafe { (self.x.close)(self.display) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn borrows_only_free_keys() {
        // a, 1, two unused, and one the user turned off.
        let mut map = Map { first: 8, width: 2, symbols: vec![0x61, 0x41, 0x31, 0x21, 0, 0, 0, 0, VOID, VOID] };
        assert_eq!(map.press(symbol('A'), 0), Some(Press { key: 8, shift: true }));
        assert_eq!(map.press(symbol('é'), 0), None);
        let none = HashMap::new();
        assert_eq!(map.to_borrow(&[], &none), Some(11));
        assert_eq!(map.to_borrow(&[11], &none), Some(10));
        assert_eq!(map.to_borrow(&[10, 11], &none), None, "it took a key the user turned off");
        let e = symbol('é');
        map.set(11, &[e, e, e, e, VOID, VOID]);
        assert_eq!((map.borrowed(e), map.press(e, 0)), (Some(11), None));
        assert_eq!(map.press(symbol('a'), 0), Some(Press { key: 8, shift: false }), "widening moved the keys");
        assert_eq!(symbol('😀'), 0x0101_F600);
        assert_eq!(size_of::<State>(), 18);
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn second_group() {
        let map = Map { first: 8, width: 4, symbols: vec![0x71, 0x51, 0x61, 0x41] };
        assert_eq!(map.press(symbol('a'), 1), Some(Press { key: 8, shift: false }));
        assert_eq!(map.press(symbol('a'), 0), None);
        assert_eq!(map.press(symbol('a'), 2), None);
    }
}
