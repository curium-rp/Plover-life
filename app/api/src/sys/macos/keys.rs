//! macOS's keycodes, and what is posted for a piece of output. It calls
//! nothing, so its tests run on every system.

use std::collections::HashMap;

use plover_backend::key_combo::key_name_to_char;

/// One key going down (`true`) or up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A virtual keycode.
    Key(u16, bool),
    /// A UTF-16 code unit, typed as a Unicode character.
    Char(u16, bool),
}

// The event's flags (IOLLEvent.h).
pub(super) const CAPS_LOCK: u64 = 0x0001_0000;
pub(super) const SHIFT: u64 = 0x0002_0000;
pub(super) const CONTROL: u64 = 0x0004_0000;
pub(super) const OPTION: u64 = 0x0008_0000;
pub(super) const COMMAND: u64 = 0x0010_0000;
pub(super) const FN: u64 = 0x0080_0000;

/// Taken off what is typed, so the user's held keys and Caps Lock don't change it.
pub(super) const NOT_THE_USERS: u64 = CAPS_LOCK | SHIFT | CONTROL | OPTION | COMMAND | FN;

const RETURN: u16 = 36;
const BACKSPACE: u16 = 51;
const ESCAPE: u16 = 53;
const RIGHT_SHIFT: u16 = 60;
const RIGHT_OPTION: u16 = 61;

/// `KeyboardEvent.code` name of a keycode, for the keys the steno layout
/// uses. Keycodes are positions, whatever the layout.
pub(super) fn code_name(code: u16) -> Option<&'static str> {
    Some(match code {
        18 => "Digit1", 19 => "Digit2", 20 => "Digit3", 21 => "Digit4", 23 => "Digit5",
        22 => "Digit6", 26 => "Digit7", 28 => "Digit8", 25 => "Digit9", 29 => "Digit0",
        27 => "Minus", 24 => "Equal",
        12 => "KeyQ", 13 => "KeyW", 14 => "KeyE", 15 => "KeyR", 17 => "KeyT",
        16 => "KeyY", 32 => "KeyU", 34 => "KeyI", 31 => "KeyO", 35 => "KeyP",
        33 => "BracketLeft", 30 => "BracketRight",
        0 => "KeyA", 1 => "KeyS", 2 => "KeyD", 3 => "KeyF", 5 => "KeyG",
        4 => "KeyH", 38 => "KeyJ", 40 => "KeyK", 37 => "KeyL",
        41 => "Semicolon", 39 => "Quote", 50 => "Backquote", 42 => "Backslash",
        6 => "KeyZ", 7 => "KeyX", 8 => "KeyC", 9 => "KeyV", 11 => "KeyB",
        45 => "KeyN", 46 => "KeyM", 43 => "Comma", 47 => "Period", 44 => "Slash",
        49 => "Space",
        _ => return None,
    })
}

/// The flags that stop a chord, each with the key `KeyboardState` knows it by.
pub(super) const SHORTCUT_KEYS: [(u64, u32); 3] = [(CONTROL, 0x11), (OPTION, 0x12), (COMMAND, 0x5B)];

/// Plover's key names (lowercase) and their keycodes.
const NAMED: &[(&str, u16)] = &[
    ("alt_l", 58), ("alt_r", 61), ("alt", 58), ("option", 58),
    ("control_l", 59), ("control_r", 62), ("control", 59),
    ("shift_l", 56), ("shift_r", 60), ("shift", 56),
    ("super_l", 55), ("super_r", 54), ("super", 55), ("command", 55), ("windows", 55),
    ("caps_lock", 57), ("fn", 63),
    ("return", 36), ("tab", 48), ("backspace", 51), ("delete", 117), ("escape", 53),
    ("space", 49), ("help", 114), ("clear", 71),
    ("up", 126), ("down", 125), ("left", 123), ("right", 124),
    ("page_up", 116), ("prior", 116), ("page_down", 121), ("next", 121), ("home", 115), ("end", 119),
    ("kp_0", 82), ("kp_1", 83), ("kp_2", 84), ("kp_3", 85), ("kp_4", 86),
    ("kp_5", 87), ("kp_6", 88), ("kp_7", 89), ("kp_8", 91), ("kp_9", 92),
    ("kp_multiply", 67), ("kp_add", 69), ("kp_subtract", 78), ("kp_decimal", 65),
    ("kp_divide", 75), ("kp_enter", 76), ("kp_equal", 81), ("kp_delete", 117),
    ("kp_home", 115), ("kp_end", 119), ("kp_up", 126), ("kp_down", 125),
    ("kp_left", 123), ("kp_right", 124), ("kp_page_up", 116), ("kp_prior", 116),
    ("kp_page_down", 121), ("kp_next", 121),
    ("f1", 122), ("f2", 120), ("f3", 99), ("f4", 118), ("f5", 96),
    ("f6", 97), ("f7", 98), ("f8", 100), ("f9", 101), ("f10", 109),
    ("f11", 103), ("f12", 111), ("f13", 105), ("f14", 107), ("f15", 113),
    ("f16", 106), ("f17", 64), ("f18", 79), ("f19", 80), ("f20", 90),
];

/// The flag of a modifier key.
fn flag_of(code: u16) -> Option<u64> {
    match code {
        54 | 55 => Some(COMMAND),
        56 | 60 => Some(SHIFT),
        58 | 61 => Some(OPTION),
        59 | 62 => Some(CONTROL),
        63 => Some(FN),
        _ => None,
    }
}

/// Arrows, navigation and F-keys don't work without the Fn flag (as Plover).
fn needs_fn(code: u16) -> bool {
    code >= ESCAPE && flag_of(code).is_none()
}

/// The keypad's keys type what main keys type, and shortcuts don't take them.
fn on_keypad(code: u16) -> bool {
    matches!(code, 65 | 67 | 69 | 71 | 75 | 76 | 78 | 81..=89 | 91 | 92 | 95)
}

/// A key and what is held with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Press {
    pub code: u16,
    pub shift: bool,
    pub option: bool,
}

/// The character each key types, the other way round.
#[derive(Clone, Debug, Default)]
pub(super) struct Table(HashMap<char, Press>);

impl Table {
    /// `types` says what a key types, and `None` for a dead key. The fewest
    /// held keys win.
    pub(super) fn read(mut types: impl FnMut(Press) -> Option<char>) -> Table {
        let mut found = HashMap::new();
        for (shift, option) in [(false, false), (true, false), (false, true), (true, true)] {
            for code in (0..128).filter(|&code| !on_keypad(code)) {
                let press = Press { code, shift, option };
                // Space is the one blank that is typed as a key.
                if let Some(c) = types(press).filter(|&c| c == ' ' || !(c.is_control() || c.is_whitespace())) {
                    found.entry(c).or_insert(press);
                }
            }
        }
        Table(found)
    }
}

/// The current keyboard layout, read on the main thread.
#[derive(Debug, Default)]
pub(super) struct Layout {
    /// Empty under an input method, which would take the keys for its own.
    pub text: Table,
    /// For combos: the layout under an input method.
    pub combos: Table,
    /// For combos on a layout without Latin letters.
    pub latin: Table,
}

/// A lowercase key name → keycode. A name that types a character uses the
/// layout. What to hold is the combo's to say, as on Windows.
pub(super) fn key_code(name: &str, layout: &Layout) -> Option<u16> {
    if let Some((_, code)) = NAMED.iter().find(|(named, _)| *named == name) {
        return Some(*code);
    }
    let c = key_name_to_char(name)?;
    layout.combos.0.get(&c).or_else(|| layout.latin.0.get(&c)).map(|press| press.code)
}

/// One event to post.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Post {
    /// `flags` replace [`NOT_THE_USERS`]. `None` leaves the event as it is.
    Key { code: u16, down: bool, flags: Option<u64> },
    /// Keycode 0 with this as its string.
    Text { c: char, down: bool },
}

impl Post {
    /// Plover waits after these, or apps lose keys.
    pub(super) fn needs_pause(self) -> bool {
        matches!(self, Post::Key { down: true, flags: Some(_), .. })
    }
}

/// Every event for `events`, worked out before any is posted.
pub(super) fn plan(events: &[Event], layout: &Layout) -> Vec<Post> {
    let mut planner = Planner::default();
    let mut high = None;
    for event in events {
        match *event {
            Event::Key(code, down) => {
                planner.hold(false, false);
                planner.key(code, down);
            }
            Event::Char(_, false) => {}
            Event::Char(unit, true) if (0xD800..0xDC00).contains(&unit) => high = Some(unit),
            Event::Char(unit, true) => {
                for c in char::decode_utf16(high.take().into_iter().chain([unit])).flatten() {
                    planner.character(c, layout);
                }
            }
        }
    }
    planner.hold(false, false);
    planner.posts
}

/// Keeps the modifier flags itself: macOS doesn't get them right from the
/// modifiers' own events.
#[derive(Default)]
struct Planner {
    posts: Vec<Post>,
    flags: u64,
    /// Held for text.
    shift: bool,
    option: bool,
}

impl Planner {
    fn key(&mut self, code: u16, down: bool) {
        let flags = match (flag_of(code), down) {
            (Some(flag), true) => {
                self.flags |= flag;
                None
            }
            (Some(flag), false) => {
                self.flags &= !flag;
                None
            }
            (None, true) => Some(if needs_fn(code) { self.flags | FN } else { self.flags }),
            (None, false) => None,
        };
        self.posts.push(Post::Key { code, down, flags });
    }

    fn tap(&mut self, code: u16) {
        self.key(code, true);
        self.key(code, false);
    }

    fn hold(&mut self, shift: bool, option: bool) {
        if self.shift != shift {
            self.key(RIGHT_SHIFT, shift);
            self.shift = shift;
        }
        if self.option != option {
            self.key(RIGHT_OPTION, option);
            self.option = option;
        }
    }

    fn character(&mut self, c: char, layout: &Layout) {
        // Controls that are keys. The others can't be typed.
        let control = match c {
            '\r' => Some(RETURN),
            '\u{8}' => Some(BACKSPACE),
            '\u{1b}' => Some(ESCAPE),
            _ if c.is_control() => return,
            _ => None,
        };
        if let Some(code) = control {
            self.hold(false, false);
            self.tap(code);
        } else if let Some(&press) = layout.text.0.get(&c) {
            self.hold(press.shift, press.option);
            self.tap(press.code);
        } else {
            self.hold(false, false);
            self.posts.extend([Post::Text { c, down: true }, Post::Text { c, down: false }]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A little of a US layout, and a keypad that types the same digit.
    fn us() -> Layout {
        let table = Table::read(|press| match (press.code, press.shift, press.option) {
            (0, shift, false) => Some(if shift { 'A' } else { 'a' }),
            (8, false, false) => Some('c'),
            (18, false, false) | (83, _, _) => Some('1'),
            (49, _, false) => Some(' '),
            (49, false, true) => Some('\u{a0}'),
            (18, false, true) => Some('¡'),
            _ => None,
        });
        Layout { text: table.clone(), combos: table, latin: Table::default() }
    }

    fn typed(text: &str, layout: &Layout) -> Vec<Post> {
        let events: Vec<Event> = text.encode_utf16().flat_map(|unit| [Event::Char(unit, true), Event::Char(unit, false)]).collect();
        plan(&events, layout)
    }

    fn down(code: u16, flags: u64) -> Post {
        Post::Key { code, down: true, flags: Some(flags) }
    }

    fn change(code: u16, down: bool) -> Post {
        Post::Key { code, down, flags: None }
    }

    /// A wrong keycode types wrongly, so this one is everyday.
    #[test]
    fn the_steno_keys_are_the_same_as_everywhere() {
        let name_of = |scancode| crate::keyboard::code_for_scancode(scancode, false);
        let mut everywhere: Vec<&str> = (0..0x80).filter_map(name_of).collect();
        let mut here: Vec<&str> = (0..128).filter_map(code_name).collect();
        everywhere.sort_unstable();
        here.sort_unstable();
        assert_eq!(here, everywhere);
        // The two that are easy to swap.
        assert_eq!((code_name(23), code_name(22)), (Some("Digit5"), Some("Digit6")));
    }

    #[test]
    fn text_holds_only_what_it_needs() {
        let wanted = [
            change(RIGHT_SHIFT, true),
            down(0, SHIFT),
            change(0, false),
            change(RIGHT_SHIFT, false),
            down(0, 0),
            change(0, false),
            change(RIGHT_OPTION, true),
            down(18, OPTION),
            change(18, false),
            change(RIGHT_OPTION, false),
        ];
        assert_eq!(typed("Aa¡", &us()), wanted);
    }

    #[test]
    fn what_the_layout_lacks_is_one_unicode_event() {
        let text = |c| [Post::Text { c, down: true }, Post::Text { c, down: false }];
        assert_eq!(typed("😀", &us()), text('😀'), "a pair was split");
        assert_eq!(typed("\u{a0}", &us()), text('\u{a0}'), "a blank that isn't Space went out as a key");
        // An input method: no key may reach it.
        let method = Layout { text: Table::default(), ..us() };
        assert_eq!(typed("a", &method), text('a'));
        assert!(typed("\0", &us()).is_empty());
        assert_eq!(typed("\r", &us()), [down(RETURN, 0), change(RETURN, false)]);
    }

    #[test]
    fn combos_carry_their_flags_and_let_go() {
        let combo = |text: &str| -> Vec<Post> {
            let events = plover_backend::key_combo::parse(text, |name| key_code(name, &us())).unwrap();
            plan(&events.into_iter().map(|(code, down)| Event::Key(code, down)).collect::<Vec<_>>(), &us())
        };
        assert_eq!(combo("command(c)"), [change(55, true), down(8, COMMAND), change(8, false), change(55, false)]);
        assert_eq!(combo("option(left)"), [change(58, true), down(123, OPTION | FN), change(123, false), change(58, false)]);
        assert_eq!(combo("control(a) a")[4], down(0, 0), "Control stayed down");
        assert_eq!(combo("backspace"), [down(BACKSPACE, 0), change(BACKSPACE, false)]);
        // The main key, not the keypad's.
        assert_eq!(key_code("1", &us()), Some(18));
        // A layout without Latin letters still has its shortcuts.
        let cyrillic = Layout { latin: us().combos, ..Layout::default() };
        assert_eq!(key_code("c", &cyrillic), Some(8));
        assert_eq!(key_code("nope", &us()), None);
    }
}
