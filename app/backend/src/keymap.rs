//! Board positions and keymaps.
//!
//! A machine reports which board *positions* are down (the upper S key, the
//! number bar, the left star...). A [`Keymap`] says which steno key each
//! position sends, so the same machine can serve Plover and Lapwing: by
//! default Lapwing's upper S sends `#` and it has no number bar.
//!
//! Position ids match the UI's board (`ui/js/steno/keyboard-layout.js`), so a
//! keymap saved by the UI can be passed here unchanged.

use crate::stroke::Stroke;

/// Board positions: (id, steno key it sends by default).
pub const POSITIONS: [(&str, &str); 27] = [
    ("numberBar", "#"),
    ("leftSUpper", "S-"), ("leftSLower", "S-"),
    ("leftT", "T-"), ("leftK", "K-"), ("leftP", "P-"), ("leftW", "W-"), ("leftH", "H-"), ("leftR", "R-"),
    ("leftStarUpper", "*"), ("leftStarLower", "*"),
    ("leftA", "A-"), ("leftO", "O-"),
    ("rightStarUpper", "*"), ("rightStarLower", "*"),
    ("rightE", "-E"), ("rightU", "-U"),
    ("rightF", "-F"), ("rightR", "-R"), ("rightP", "-P"), ("rightB", "-B"), ("rightL", "-L"),
    ("rightG", "-G"), ("rightT", "-T"), ("rightS", "-S"), ("rightD", "-D"), ("rightZ", "-Z"),
];

/// One board position (an index into [`POSITIONS`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Pos(u8);

impl Pos {
    pub fn from_id(id: &str) -> Option<Pos> {
        POSITIONS.iter().position(|(p, _)| *p == id).map(|i| Pos(i as u8))
    }
    pub fn id(self) -> &'static str {
        POSITIONS[self.0 as usize].0
    }
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// A set of board positions (the keys held, or a finished chord).
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
pub struct PosSet(u32);

impl PosSet {
    pub const EMPTY: PosSet = PosSet(0);
    pub fn insert(&mut self, pos: Pos) {
        self.0 |= 1 << pos.0;
    }
    pub fn remove(&mut self, pos: Pos) {
        self.0 &= !(1 << pos.0);
    }
    pub fn contains(self, pos: Pos) -> bool {
        self.0 & 1 << pos.0 != 0
    }
    pub fn union(self, other: PosSet) -> PosSet {
        PosSet(self.0 | other.0)
    }
    pub fn minus(self, other: PosSet) -> PosSet {
        PosSet(self.0 & !other.0)
    }
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
    pub fn iter(self) -> impl Iterator<Item = Pos> {
        (0..POSITIONS.len() as u8).filter(move |i| self.0 & 1 << i != 0).map(Pos)
    }
    pub fn ids(self) -> Vec<&'static str> {
        self.iter().map(Pos::id).collect()
    }
}

impl FromIterator<Pos> for PosSet {
    fn from_iter<I: IntoIterator<Item = Pos>>(iter: I) -> Self {
        let mut set = PosSet::EMPTY;
        for pos in iter {
            set.insert(pos);
        }
        set
    }
}

/// Which steno key each position sends, and which positions the board shows.
/// Hiding a star only stops the board drawing it: machines with star keys
/// (`*1`..`*4`, QMK's `STN_ST1`..`STN_ST4`) still send `*` from them. With no
/// number bar, the number bar position sends nothing (its `#` is elsewhere).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Keymap {
    pub has_number_bar: bool,
    pub hide_left_star: bool,
    pub hide_right_star: bool,
    /// What each position sends, by position index (an empty stroke sends nothing).
    sends: [Stroke; POSITIONS.len()],
}

impl Default for Keymap {
    fn default() -> Self {
        Keymap::plover()
    }
}

impl Keymap {
    /// Every position sends its own key; nothing is hidden.
    pub fn standard() -> Keymap {
        let mut sends = [Stroke::EMPTY; POSITIONS.len()];
        for (i, (_, key)) in POSITIONS.iter().enumerate() {
            sends[i] = Stroke::EMPTY.with(key);
        }
        Keymap { has_number_bar: true, hide_left_star: false, hide_right_star: false, sends }
    }

    /// Plover's default: number bar, left star hidden (the UI's default board).
    pub fn plover() -> Keymap {
        Keymap { hide_left_star: true, ..Keymap::standard() }
    }

    /// Lapwing's default: the upper S sends `#`, there is no number bar.
    pub fn lapwing() -> Keymap {
        let mut map = Keymap { has_number_bar: false, ..Keymap::plover() };
        map.set("leftSUpper", "#");
        map
    }

    /// Builds a keymap from the UI's profile. `overrides` maps a position id
    /// to the steno key it sends (`""` = nothing). Unknown ids or keys are skipped.
    pub fn from_profile<'a>(
        has_number_bar: bool,
        hide_left_star: bool,
        hide_right_star: bool,
        overrides: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Keymap {
        let mut map = Keymap { has_number_bar, hide_left_star, hide_right_star, ..Keymap::standard() };
        for (id, key) in overrides {
            map.set(id, key);
        }
        map
    }

    /// Gives a position another key (`""` = nothing). Returns false if the
    /// position or key is unknown.
    pub fn set(&mut self, position: &str, key: &str) -> bool {
        let Some(pos) = Pos::from_id(position) else { return false };
        if key.is_empty() {
            self.sends[pos.index()] = Stroke::EMPTY;
            return true;
        }
        if Stroke::key_index(key).is_none() {
            return false;
        }
        self.sends[pos.index()] = Stroke::EMPTY.with(key);
        true
    }

    pub fn is_hidden(&self, pos: Pos) -> bool {
        match pos.id() {
            "numberBar" => !self.has_number_bar,
            "leftStarUpper" | "leftStarLower" => self.hide_left_star,
            "rightStarUpper" | "rightStarLower" => self.hide_right_star,
            _ => false,
        }
    }

    /// What one position sends under this keymap (empty if off, or the
    /// number bar when there is none). Hidden stars still send.
    pub fn sends(&self, pos: Pos) -> Stroke {
        if pos.id() == "numberBar" && !self.has_number_bar { Stroke::EMPTY } else { self.sends[pos.index()] }
    }

    /// The positions that send something: the keys a keyboard machine captures.
    pub fn active(&self) -> PosSet {
        (0..POSITIONS.len() as u8).map(Pos).filter(|p| !self.sends(*p).is_empty()).collect()
    }

    /// The stroke a chord of positions makes.
    pub fn stroke(&self, chord: PosSet) -> Stroke {
        chord.iter().fold(Stroke::EMPTY, |s, p| s.union(self.sends(p)))
    }
}

/// Position of a key name sent by a Gemini PR or Plover HID machine
/// (`S1-`, `#3`, `*2`, `-E`...). Function and reserved keys have none.
pub fn machine_key_position(name: &str) -> Option<Pos> {
    let id = match name {
        "S1-" => "leftSUpper",
        "S2-" => "leftSLower",
        "*1" => "leftStarUpper",
        "*2" => "leftStarLower",
        "*3" => "rightStarUpper",
        "*4" => "rightStarLower",
        _ if name.starts_with('#') => "numberBar",
        _ => {
            return POSITIONS
                .iter()
                .position(|(id, key)| *key == name && !id.contains("Star") && !id.starts_with("leftS"))
                .map(|i| Pos(i as u8));
        }
    };
    Pos::from_id(id)
}

/// Position of a physical key on a QWERTY keyboard, by its layout-independent
/// code (`KeyQ`, `Digit1`, `Semicolon`; the names of `KeyboardEvent.code`).
/// Matches `QWERTY_STENO_MAP` in `ui/js/steno/qwerty.js`.
pub fn qwerty_position(code: &str) -> Option<Pos> {
    let id = match code {
        "Digit1" | "Digit2" | "Digit3" | "Digit4" | "Digit5" | "Digit6" | "Digit7" | "Digit8"
        | "Digit9" | "Digit0" | "Minus" | "Equal" => "numberBar",
        "KeyQ" => "leftSUpper", "KeyA" => "leftSLower",
        "KeyW" => "leftT", "KeyS" => "leftK", "KeyE" => "leftP", "KeyD" => "leftW",
        "KeyR" => "leftH", "KeyF" => "leftR",
        "KeyT" => "leftStarUpper", "KeyG" => "leftStarLower",
        "KeyY" => "rightStarUpper", "KeyH" => "rightStarLower",
        "KeyC" => "leftA", "KeyV" => "leftO", "KeyN" => "rightE", "KeyM" => "rightU",
        "KeyU" => "rightF", "KeyJ" => "rightR", "KeyI" => "rightP", "KeyK" => "rightB",
        "KeyO" => "rightL", "KeyL" => "rightG", "KeyP" => "rightT", "Semicolon" => "rightS",
        "BracketLeft" => "rightD", "Quote" => "rightZ",
        _ => return None,
    };
    Pos::from_id(id)
}

/// Keys inside the steno area that send nothing but are still swallowed while
/// the keyboard machine captures, so a slip does not type a letter.
pub fn qwerty_noop(code: &str) -> bool {
    matches!(code, "KeyZ" | "KeyX" | "KeyB" | "Comma" | "Period" | "Slash" | "BracketRight" | "Backslash")
}
