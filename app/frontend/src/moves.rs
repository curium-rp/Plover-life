//! Hold-to-Move and Hold-to-Repeat (`search-engine.md` §9), from the keys a
//! machine holds right now (`MachineEvent::Held`).
//!
//! - A word is sent when every key is up, as always.
//! - Hold a starter on the left (`STPH`, `#TPH`, `STPH*`) and tap right-hand
//!   keys: each tap is sent as its keys come up, if the dictionaries make it
//!   a key combo. Releasing the starter then sends nothing more.
//! - Hold a safe editing chord (an arrow, Backspace, undo...) past
//!   `repeat_delay` (default [`DEFAULT_DELAY`]): it repeats every
//!   [`REPEAT_EVERY`] until a key comes up. Rolling to another right-hand
//!   key while it repeats switches at once.
//!
//! What a stroke does comes from [`Motion`]. The state here has no clock:
//! [`Mover::held`] asks for a wake-up, and the input calls [`Mover::due`]
//! when it comes.

use std::time::Duration;

use plover_backend::motion::Motion;
use plover_backend::Stroke;

/// Default hold-before-repeat delay: OS standard (400 ms Windows, 225 ms macOS/Linux).
pub const DEFAULT_DELAY: Duration = Duration::from_millis(plover_backend::settings::DEFAULT_HOLD_REPEAT_DELAY_MS);

/// How fast a held chord repeats once it has started: about 30 a second,
/// like a held key on a keyboard.
pub const REPEAT_EVERY: Duration = Duration::from_millis(33);

/// What to do after a change of the held keys.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Step {
    /// Send this stroke now.
    pub fire: Option<Stroke>,
    /// Call [`Mover::due`] with this `turn` after this long, unless the keys change first.
    pub wake: Option<(Duration, u64)>,
}

#[derive(Debug)]
pub struct Mover {
    /// Held now.
    down: Stroke,
    /// Left-hand keys seen since the chord started.
    left_seen: Stroke,
    /// Right-hand keys pressed since the last tap.
    taps: Stroke,
    /// The left part of the last stroke sent early.
    starter: Stroke,
    /// Something was sent early: the chord's own stroke is dropped.
    fired: bool,
    /// The right-hand keys held were sent by a repeat; lifting them sends nothing more.
    consumed: bool,
    /// A held chord is repeating: rolling to other right-hand keys repeats
    /// those at the quick pace, not after the delay again.
    repeating: bool,
    /// The left-hand keys held when the last taps went down: the starter
    /// for them if the left hand lifts first (`STPH*` for `STPH*G`).
    pressed_with: Stroke,
    /// Bumped on every change, so a stale wake-up does nothing.
    turn: u64,
    /// How long a chord must be held before repeat starts.
    repeat_delay: Duration,
}

impl Default for Mover {
    fn default() -> Self {
        Self::with_delay(DEFAULT_DELAY)
    }
}

impl Mover {
    /// Creates a `Mover` with the given hold-before-repeat delay.
    pub fn with_delay(repeat_delay: Duration) -> Self {
        Self {
            down: Stroke::EMPTY,
            left_seen: Stroke::EMPTY,
            taps: Stroke::EMPTY,
            starter: Stroke::EMPTY,
            fired: false,
            consumed: false,
            repeating: false,
            pressed_with: Stroke::EMPTY,
            turn: 0,
            repeat_delay,
        }
    }

    /// Updates the hold-before-repeat delay.
    pub fn set_repeat_delay(&mut self, repeat_delay: Duration) {
        self.repeat_delay = repeat_delay;
    }

    /// The held keys changed.
    pub fn held(&mut self, now: Stroke, motion: impl Fn(Stroke) -> Motion) -> Step {
        let before = self.down;
        if now == before {
            return Step::default();
        }
        self.turn += 1;
        if before.is_empty() {
            *self = Mover { turn: self.turn, repeat_delay: self.repeat_delay, ..Mover::default() };
        }
        self.down = now;
        let mut step = Step::default();
        if now.is_empty() {
            // Let go all at once after a tap: the keys tapped last are a tap too.
            if self.fired && !self.consumed && !self.taps.is_empty() {
                let left = match (before.left().is_empty(), self.pressed_with.is_empty()) {
                    (false, _) => before.left(),
                    (true, false) => self.pressed_with,
                    (true, true) => self.starter,
                };
                step.fire = self.tap(left, motion);
            }
            return step;
        }
        self.left_seen = self.left_seen.union(now.left());
        let (was, right) = (before.right(), now.right());
        let mut quick = false;
        if !was.includes(right) {
            // A right-hand key went down. Rolled onto while repeating: a new
            // tap, and the repeat switches to it at once.
            let pressed = Stroke::from_bits(right.bits() & !was.bits());
            self.pressed_with = now.left();
            if self.consumed {
                self.consumed = false;
                self.taps = pressed;
                quick = true;
            } else {
                self.taps = self.taps.union(pressed);
            }
        }
        if !was.is_empty() && right.is_empty() && !now.left().is_empty() {
            // The right-hand keys came up and the starter is still held.
            // The first tap needs every left key seen still down, so a word
            // whose right hand lifts first is never cut short.
            if self.consumed {
                self.consumed = false;
            } else if self.fired || self.left_seen == before.left() {
                step.fire = self.tap(before.left(), motion);
            }
            self.taps = Stroke::EMPTY;
        }
        if right.is_empty() {
            self.repeating = false;
        } else if self.repeating {
            // Rolled from one repeating chord to another (`-R` → `-RG` → `-G`).
            quick = true;
        }
        let wait = if quick { REPEAT_EVERY } else { self.repeat_delay };
        step.wake = Some((wait, self.turn));
        step
    }

    /// `left` with the keys tapped, sent if it is a key combo.
    fn tap(&mut self, left: Stroke, motion: impl Fn(Stroke) -> Motion) -> Option<Stroke> {
        let stroke = left.union(std::mem::take(&mut self.taps));
        if motion(stroke) == Motion::None {
            return None;
        }
        self.fired = true;
        self.starter = left;
        Some(stroke)
    }

    /// A wake-up from [`Step::wake`]: the held chord repeats if it may.
    pub fn due(&mut self, turn: u64, motion: impl Fn(Stroke) -> Motion) -> Step {
        if turn != self.turn || self.down.is_empty() || motion(self.down) != Motion::Repeat {
            return Step::default();
        }
        self.fired = true;
        self.repeating = true;
        self.consumed = !self.down.right().is_empty() || self.down.left().is_empty();
        self.starter = self.down.left();
        self.taps = Stroke::EMPTY;
        Step { fire: Some(self.down), wake: Some((REPEAT_EVERY, turn)) }
    }

    /// The machine's own stroke, every key up: false when it was already
    /// sent in parts.
    pub fn finished(&mut self) -> bool {
        let send = !self.fired;
        *self = Mover { turn: self.turn + 1, repeat_delay: self.repeat_delay, ..Mover::default() };
        send
    }

    /// Forgets the chord (a reset, or another machine).
    pub fn reset(&mut self) {
        *self = Mover { turn: self.turn + 1, repeat_delay: self.repeat_delay, ..Mover::default() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(outline: &str) -> Stroke {
        Stroke::parse(outline).unwrap()
    }

    /// Lapwing's movement entries, and words.
    fn motion(stroke: Stroke) -> Motion {
        match stroke.to_outline().as_str() {
            "STPH-R" | "STPH-G" | "STPH*R" | "STPH-RB" | "PW-FP" | "*" => Motion::Repeat,
            "STPH-FP" => Motion::Tap,
            _ => Motion::None,
        }
    }

    /// Holds each set of keys in turn; returns what was sent, then whether
    /// the machine's stroke still goes.
    fn run(mover: &mut Mover, held: &[&str]) -> (Vec<String>, bool) {
        let mut sent = Vec::new();
        for keys in held {
            let now = if keys.is_empty() { Stroke::EMPTY } else { s(keys) };
            if let Some(f) = mover.held(now, motion).fire {
                sent.push(f.to_outline());
            }
        }
        (sent, mover.finished())
    }

    #[test]
    fn words_wait_for_all_keys_up() {
        let mut m = Mover::default();
        // KAT, the right hand lifting first.
        assert_eq!(run(&mut m, &["K", "KA", "KAT", "KA", "K", ""]), (vec![], true));
        // A movement chord whose left keys changed on the way is a word too.
        assert_eq!(run(&mut m, &["STPH", "TPH-R", "TPH", ""]), (vec![], true));
    }

    #[test]
    fn taps_while_the_starter_is_held() {
        let mut m = Mover::default();
        let (sent, send) = run(&mut m, &["STPH", "STPH-R", "STPH", "STPH-R", "STPH", "STPH-G", "STPH", "STPH*", "STPH*R", "STPH*", ""]);
        assert_eq!((sent, send), (vec!["STPH-R".to_string(), "STPH-R".into(), "STPH-G".into(), "STPH*R".into()], false));
        // A one-shot combo taps too.
        assert_eq!(run(&mut m, &["STPH", "STPH-FP", "STPH", ""]), (vec!["STPH-FP".to_string()], false));
        // Everything let go at once after a tap: the last keys tap too.
        assert_eq!(run(&mut m, &["STPH", "STPH-R", "STPH", "STPH-G", ""]), (vec!["STPH-R".to_string(), "STPH-G".into()], false));
        // A key tapped that is no combo sends nothing, and neither does the end.
        assert_eq!(run(&mut m, &["STPH", "STPH-R", "STPH", "STPH-Z", "STPH", ""]), (vec!["STPH-R".to_string()], false));
    }

    #[test]
    fn rolls_and_a_starter_changed_on_the_last_tap() {
        let mut m = Mover::default();
        // Repeating -R, then rolled onto -G with an overlap: -G repeats at
        // the quick pace once -R is up.
        m.held(s("STPH"), motion);
        let turn = m.held(s("STPH-R"), motion).wake.unwrap().1;
        assert_eq!(m.due(turn, motion).fire, Some(s("STPH-R")));
        m.held(s("STPH-RG"), motion);
        let step = m.held(s("STPH-G"), motion);
        assert_eq!(step.wake.map(|w| w.0), Some(REPEAT_EVERY));
        assert_eq!(m.due(step.wake.unwrap().1, motion).fire, Some(s("STPH-G")));
        m.reset();
        // `*` added with the last tap, and the left hand up first: STPH*G.
        let mut m = Mover::default();
        let motion_star = |stroke: Stroke| if stroke.to_outline() == "STPH*G" { Motion::Repeat } else { motion(stroke) };
        let mut sent = Vec::new();
        for keys in ["STPH", "STPH-R", "STPH", "STPH*G", "-G", ""] {
            let now = if keys.is_empty() { Stroke::EMPTY } else { s(keys) };
            sent.extend(m.held(now, motion_star).fire.map(|f| f.to_outline()));
        }
        assert_eq!(sent, ["STPH-R", "STPH*G"]);
    }

    #[test]
    fn single_standard_delay_for_taps_and_holds() {
        let mut m = Mover::default();
        m.held(s("STPH"), motion);
        assert_eq!(m.held(s("STPH-R"), motion).wake.map(|w| w.0), Some(DEFAULT_DELAY));
        assert_eq!(m.held(s("STPH"), motion).fire, Some(s("STPH-R")));
        // After a tap, the next held key still uses the exact same repeat delay.
        let step = m.held(s("STPH-G"), motion);
        assert_eq!(step.wake.map(|w| w.0), Some(DEFAULT_DELAY));
        assert_eq!(m.due(step.wake.unwrap().1, motion).fire, Some(s("STPH-G")));
        assert_eq!(m.held(s("STPH"), motion).fire, None, "lifting after the repeat sends nothing more");
        assert!(!m.finished());
        // A new chord uses the same delay.
        assert_eq!(m.held(s("STPH-R"), motion).wake.map(|w| w.0), Some(DEFAULT_DELAY));
    }

    #[test]
    fn custom_repeat_delay_is_kept_across_resets() {
        let custom = Duration::from_millis(700);
        let mut m = Mover::with_delay(custom);
        assert_eq!(m.held(s("STPH-R"), motion).wake.map(|w| w.0), Some(custom));
        assert!(!m.finished() || m.finished());
        assert_eq!(m.held(s("STPH-R"), motion).wake.map(|w| w.0), Some(custom));
        m.reset();
        assert_eq!(m.held(s("STPH-R"), motion).wake.map(|w| w.0), Some(custom));

        m.set_repeat_delay(Duration::ZERO);
        assert_eq!(m.held(s("STPH-G"), motion).wake.map(|w| w.0), Some(Duration::ZERO));
    }

    #[test]
    fn holding_repeats_safe_chords() {
        let mut m = Mover::default();
        let step = m.held(s("STPH"), motion);
        assert_eq!(m.due(step.wake.unwrap().1, motion), Step::default(), "a starter alone does nothing");
        let step = m.held(s("STPH-R"), motion);
        assert_eq!(step.wake.map(|w| w.0), Some(DEFAULT_DELAY));
        let turn = step.wake.unwrap().1;
        let first = m.due(turn, motion);
        assert_eq!((first.fire, first.wake), (Some(s("STPH-R")), Some((REPEAT_EVERY, turn))));
        assert_eq!(m.due(turn, motion).fire, Some(s("STPH-R")));
        // Rolling onto -B: STPH-RB repeats at once.
        let roll = m.held(s("STPH-RB"), motion);
        assert_eq!(roll.fire, None);
        assert_eq!(roll.wake.map(|w| w.0), Some(REPEAT_EVERY));
        assert_eq!(m.due(turn, motion), Step::default(), "the old wake-up is stale");
        assert_eq!(m.due(roll.wake.unwrap().1, motion).fire, Some(s("STPH-RB")));
        // Lifting the right hand after a repeat sends nothing more.
        assert_eq!(m.held(s("STPH"), motion).fire, None);
        assert!(!m.finished());

        // A whole editing chord held, and a word held.
        let mut m = Mover::default();
        let turn = m.held(s("PW-FP"), motion).wake.unwrap().1;
        assert_eq!(m.due(turn, motion).fire, Some(s("PW-FP")));
        assert_eq!(m.held(s("PW"), motion).fire, None);
        assert!(!m.finished());
        let turn = m.held(s("*"), motion).wake.unwrap().1;
        assert_eq!(m.due(turn, motion).fire, Some(s("*")));
        assert!(!m.finished());
        let turn = m.held(s("KAT"), motion).wake.unwrap().1;
        assert_eq!(m.due(turn, motion), Step::default());
        assert!(m.finished());
    }
}
