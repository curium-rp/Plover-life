//! Steno keys and strokes.
//!
//! A [`Stroke`] is a set of the 23 steno keys in steno order. It is what every
//! machine produces (after the keymap) and what the translator reads.

use std::fmt;

/// The steno keys in steno order. Left-hand keys end in `-`, right-hand keys
/// start with `-`; `#` and `*` have no side.
pub const KEYS: [&str; 23] = [
    "#", "S-", "T-", "K-", "P-", "W-", "H-", "R-", "A-", "O-", "*", "-E", "-U", "-F", "-R", "-P", "-B",
    "-L", "-G", "-T", "-S", "-D", "-Z",
];

const NUMBER: u32 = 1;
const MIDDLE: u32 = 0b1_1111 << 8; // A- O- * -E -U
const RIGHT: u32 = 0b11_1111_1111 << 13; // -F .. -Z
const KEY_CHARS: [u8; 23] = *b"#STKPWHRAO*EUFRPBLGTSDZ";

/// Key index of the first key that can follow a `-` in an outline.
const FIRST_AFTER_HYPHEN: usize = 11;

/// Digits as Plover writes them with the number key: `1` is `#S-`, `6` is `#-F`.
const DIGITS: [(char, &str); 10] = [
    ('1', "S-"), ('2', "T-"), ('3', "P-"), ('4', "H-"), ('5', "A-"),
    ('0', "O-"), ('6', "-F"), ('7', "-P"), ('8', "-L"), ('9', "-T"),
];

/// One stroke: the steno keys pressed together.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Stroke(u32);

impl Stroke {
    pub const EMPTY: Stroke = Stroke(0);
    pub const STAR: Stroke = Stroke(1 << 10);
    pub const SUFFIX_S: Stroke = Stroke(1 << 20);
    pub const SUFFIX_D: Stroke = Stroke(1 << 21);
    pub const SUFFIX_Z: Stroke = Stroke(1 << 22);
    pub const SUFFIX_G: Stroke = Stroke(1 << 18);

    /// Index of a steno key name in [`KEYS`].
    #[inline]
    pub fn key_index(key: &str) -> Option<usize> {
        let b = key.as_bytes();
        Some(match b {
            b"#" => 0,
            b"S-" => 1,
            b"T-" => 2,
            b"K-" => 3,
            b"P-" => 4,
            b"W-" => 5,
            b"H-" => 6,
            b"R-" => 7,
            b"A-" => 8,
            b"O-" => 9,
            b"*" => 10,
            b"-E" => 11,
            b"-U" => 12,
            b"-F" => 13,
            b"-R" => 14,
            b"-P" => 15,
            b"-B" => 16,
            b"-L" => 17,
            b"-G" => 18,
            b"-T" => 19,
            b"-S" => 20,
            b"-D" => 21,
            b"-Z" => 22,
            _ => return None,
        })
    }

    /// The stroke with these keys. Unknown key names are ignored.
    pub fn from_keys<'a>(keys: impl IntoIterator<Item = &'a str>) -> Stroke {
        keys.into_iter().fold(Stroke::EMPTY, |s, k| s.with(k))
    }

    /// This stroke plus one key (unknown names leave it unchanged).
    #[inline]
    pub fn with(self, key: &str) -> Stroke {
        match Stroke::key_index(key) {
            Some(i) => Stroke(self.0 | 1 << i),
            None => self,
        }
    }

    #[inline]
    pub const fn union(self, other: Stroke) -> Stroke {
        Stroke(self.0 | other.0)
    }

    #[inline]
    pub fn contains(self, key: &str) -> bool {
        Stroke::key_index(key).is_some_and(|i| self.0 & 1 << i != 0)
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Every key of `other` is in this stroke.
    #[inline]
    pub const fn includes(self, other: Stroke) -> bool {
        self.0 & other.0 == other.0
    }

    /// The right-hand consonants, `-F` to `-Z`: what Hold-to-Move taps
    /// while a starter is held (`search-engine.md` §9).
    #[inline]
    pub const fn right(self) -> Stroke {
        Stroke(self.0 & RIGHT)
    }

    /// Everything but the right-hand consonants: a starter such as `STPH`,
    /// `#TPH` or `STPH*`.
    #[inline]
    pub const fn left(self) -> Stroke {
        Stroke(self.0 & !RIGHT)
    }

    /// Raw bits, key `i` of [`KEYS`] at bit `i`.
    #[inline]
    pub const fn bits(self) -> u32 {
        self.0
    }

    #[inline]
    pub const fn from_bits(bits: u32) -> Stroke {
        Stroke(bits & ((1 << KEYS.len()) - 1))
    }

    /// The keys in steno order.
    pub fn keys(self) -> Vec<&'static str> {
        KEYS.iter().enumerate().filter(|(i, _)| self.0 & 1 << i != 0).map(|(_, k)| *k).collect()
    }

    /// One character per key in steno order (`#STKPWHRAO*EUFRPBLGTSDZ`),
    /// a space for each key not pressed. The paper tape lines these up in
    /// columns, so `KAT` puts K, A and T under their own keys.
    pub fn to_tape(self) -> String {
        let mut buf = [b' '; 23];
        let mut bits = self.0;
        while bits != 0 {
            let i = bits.trailing_zeros() as usize;
            buf[i] = KEY_CHARS[i];
            bits &= bits - 1;
        }
        String::from_utf8(buf.to_vec()).unwrap()
    }

    /// Appends this stroke's RTF/CRE outline to `out`.
    #[inline]
    pub(crate) fn write_outline_to(self, out: &mut String) {
        let bits = self.0;
        if bits == 0 {
            return;
        }
        if bits & NUMBER != 0 {
            out.push('#');
        }
        let mut need_hyphen = (bits & MIDDLE) == 0;
        let mut rem = bits & !NUMBER;
        while rem != 0 {
            let i = rem.trailing_zeros() as usize;
            rem &= rem - 1;
            if i >= 13 && need_hyphen {
                out.push('-');
                need_hyphen = false;
            }
            out.push(KEY_CHARS[i] as char);
        }
    }

    /// The outline as written in dictionaries (RTF/CRE steno order), e.g.
    /// `STKPW`, `-FRP`, `#S`, `KWR-B`. The number key stays as `#`; turning
    /// `#S` into `1` is the translator's choice.
    pub fn to_outline(self) -> String {
        let mut out = String::with_capacity(self.0.count_ones() as usize + 1);
        self.write_outline_to(&mut out);
        out
    }

    /// Parses one outline (`STKPW`, `-T`, `#S`, `1`, `KWR-B`). `None` when a
    /// letter is out of steno order or unknown. Strokes joined by `/` are
    /// not one stroke; split them first.
    pub fn parse(outline: &str) -> Option<Stroke> {
        if outline.is_empty() || outline.contains('/') {
            return None;
        }
        let mut bits = 0u32;
        let mut next = 1usize; // first key index the next letter may be
        for ch in outline.chars() {
            match ch {
                '#' => bits |= NUMBER,
                '-' => next = next.max(FIRST_AFTER_HYPHEN),
                _ => {
                    let (letter, number) = match DIGITS.iter().find(|(d, _)| *d == ch) {
                        Some((_, key)) => (*key, true),
                        None => ("", false),
                    };
                    let i = if number {
                        let i = Stroke::key_index(letter)?;
                        if i < next { return None; }
                        bits |= NUMBER;
                        i
                    } else {
                        if !(ch.is_ascii_uppercase() || ch == '*') {
                            return None;
                        }
                        (next..KEYS.len()).find(|&i| KEYS[i].trim_matches('-').starts_with(ch) && KEYS[i].trim_matches('-').len() == 1)?
                    };
                    bits |= 1 << i;
                    next = i + 1;
                }
            }
        }
        (bits != 0).then_some(Stroke(bits))
    }
}

impl fmt::Display for Stroke {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_outline())
    }
}

impl fmt::Debug for Stroke {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Stroke({})", self.to_outline())
    }
}
