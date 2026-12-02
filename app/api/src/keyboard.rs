//! The keyboard as a steno machine.
//!
//! A low-level keyboard hook (on Windows `WH_KEYBOARD_LL`, on Linux an evdev
//! grab, on macOS an event tap) sees every key before any window does. Keys in the steno area are chorded, like
//! FalcoType's keyboard mode: the stroke is every key pressed until all are
//! released. Captured keys are swallowed so they do not type; the other keys
//! pass through. With suppression off (the engine is off), keys type as usual
//! but strokes are still read, so a toggle stroke can turn the engine back on.
//!
//! Keys are read by scan code (the physical key), so the steno layout stays
//! put whatever layout the system is set to. Keys this app sends itself
//! (injected) are never read.

use std::sync::mpsc::Sender;

use plover_backend::keymap::{qwerty_noop, qwerty_position};
use plover_backend::PosSet;

use crate::chord::Chord;
use crate::machine::{Machine, MachineConfig, MachineEvent, MachineKind, MachineState, Sink};
use crate::sys::hook;

/// `KeyboardEvent.code` name of a set-1 scan code, for the keys the steno
/// layout uses. Extended keys (arrows, the numpad's Enter...) have none.
pub fn code_for_scancode(scancode: u32, extended: bool) -> Option<&'static str> {
    if extended {
        return None;
    }
    Some(match scancode {
        0x02 => "Digit1", 0x03 => "Digit2", 0x04 => "Digit3", 0x05 => "Digit4", 0x06 => "Digit5",
        0x07 => "Digit6", 0x08 => "Digit7", 0x09 => "Digit8", 0x0A => "Digit9", 0x0B => "Digit0",
        0x0C => "Minus", 0x0D => "Equal",
        0x10 => "KeyQ", 0x11 => "KeyW", 0x12 => "KeyE", 0x13 => "KeyR", 0x14 => "KeyT",
        0x15 => "KeyY", 0x16 => "KeyU", 0x17 => "KeyI", 0x18 => "KeyO", 0x19 => "KeyP",
        0x1A => "BracketLeft", 0x1B => "BracketRight",
        0x1E => "KeyA", 0x1F => "KeyS", 0x20 => "KeyD", 0x21 => "KeyF", 0x22 => "KeyG",
        0x23 => "KeyH", 0x24 => "KeyJ", 0x25 => "KeyK", 0x26 => "KeyL",
        0x27 => "Semicolon", 0x28 => "Quote", 0x29 => "Backquote", 0x2B => "Backslash",
        0x2C => "KeyZ", 0x2D => "KeyX", 0x2E => "KeyC", 0x2F => "KeyV", 0x30 => "KeyB",
        0x31 => "KeyN", 0x32 => "KeyM", 0x33 => "Comma", 0x34 => "Period", 0x35 => "Slash",
        0x39 => "Space",
        _ => return None,
    })
}

/// Ctrl, Alt and Windows keys (left and right virtual-key codes). While one is
/// held, a new chord does not start, so shortcuts like Ctrl+C still work.
pub fn is_modifier(vk: u32) -> bool {
    matches!(vk, 0x11 | 0x12 | 0x5B | 0x5C | 0xA2 | 0xA3 | 0xA4 | 0xA5)
}

/// What to do with a key event.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyAction {
    Pass,
    Swallow,
}

/// The keyboard machine's state, apart from the OS hook so it can be tested.
#[derive(Debug)]
pub struct KeyboardState {
    capture: PosSet,
    suppress: bool,
    arpeggiate: bool,
    /// Keys we took on key-down: (code, swallowed). Their key-up goes the same way.
    down: Vec<(&'static str, bool)>,
    modifiers: Vec<u32>,
    chord: Chord<()>,
    shown: PosSet,
    /// The last `Held` sent.
    sent_held: PosSet,
    /// Arpeggiate: keys pressed so far, sent by Space.
    arpeggio: PosSet,
}

impl KeyboardState {
    pub fn new(config: &MachineConfig) -> KeyboardState {
        KeyboardState {
            capture: config.capture,
            suppress: config.suppress,
            arpeggiate: config.arpeggiate,
            down: Vec::new(),
            modifiers: Vec::new(),
            chord: Chord::new(),
            shown: PosSet::EMPTY,
            sent_held: PosSet::EMPTY,
            arpeggio: PosSet::EMPTY,
        }
    }

    pub fn set_capture(&mut self, capture: PosSet, suppress: bool) {
        self.capture = capture;
        self.suppress = suppress;
    }

    pub fn reset(&mut self, events: &mut Vec<MachineEvent>) {
        self.chord.reset();
        self.down.clear();
        self.modifiers.clear();
        self.arpeggio = PosSet::EMPTY;
        self.send_held(events);
        self.show(PosSet::EMPTY, events);
    }

    /// Drops tracked modifiers that the OS reports are no longer physically
    /// down (recovers from modifier key-ups lost across lock screen, UAC, or
    /// elevated windows).
    pub fn sync_modifiers(&mut self, is_pressed: impl Fn(u32) -> bool) {
        if !self.modifiers.is_empty() {
            self.modifiers.retain(|&vk| is_pressed(vk));
        }
    }

    fn held(&self) -> PosSet {
        self.down.iter().filter_map(|(code, _)| qwerty_position(code)).filter(|p| self.capture.contains(*p)).collect()
    }

    fn show(&mut self, keys: PosSet, events: &mut Vec<MachineEvent>) {
        if keys != self.shown {
            self.shown = keys;
            events.push(MachineEvent::Keys(keys));
        }
    }

    /// The keys held now, for Hold-to-Move; sent when they changed.
    fn send_held(&mut self, events: &mut Vec<MachineEvent>) {
        let held = self.chord.held();
        if held != self.sent_held {
            self.sent_held = held;
            events.push(MachineEvent::Held(held));
        }
    }

    fn take(&self) -> KeyAction {
        if self.suppress { KeyAction::Swallow } else { KeyAction::Pass }
    }

    /// One key event from the hook. `vk` is the virtual-key code, `code` the
    /// physical key's name (from [`code_for_scancode`]).
    pub fn key(&mut self, vk: u32, code: Option<&'static str>, is_down: bool, events: &mut Vec<MachineEvent>) -> KeyAction {
        if is_modifier(vk) {
            if is_down {
                if !self.modifiers.contains(&vk) {
                    self.modifiers.push(vk);
                }
            } else {
                self.modifiers.retain(|m| *m != vk);
            }
            return KeyAction::Pass;
        }
        let Some(code) = code else { return KeyAction::Pass };

        if !is_down {
            let Some(at) = self.down.iter().position(|(c, _)| *c == code) else { return KeyAction::Pass };
            let (_, swallowed) = self.down.remove(at);
            if !self.arpeggiate {
                let stroke = self.chord.report((), self.held());
                self.send_held(events);
                if let Some(stroke) = stroke {
                    self.show(PosSet::EMPTY, events);
                    events.push(MachineEvent::Stroke(stroke));
                }
            }
            return if swallowed { KeyAction::Swallow } else { KeyAction::Pass };
        }

        // Key repeat: the key goes the way its first press went.
        if let Some((_, swallowed)) = self.down.iter().find(|(c, _)| *c == code) {
            return if *swallowed { KeyAction::Swallow } else { KeyAction::Pass };
        }

        let pos = qwerty_position(code).filter(|p| self.capture.contains(*p));
        let noop = pos.is_none() && qwerty_noop(code);
        let send = self.arpeggiate && code == "Space";
        if pos.is_none() && !noop && !send {
            return KeyAction::Pass;
        }
        // A shortcut (Ctrl+S) is not a chord, unless one is already under way.
        if !self.modifiers.is_empty() && self.down.is_empty() && self.arpeggio.is_empty() {
            return KeyAction::Pass;
        }
        let action = self.take();
        self.down.push((code, action == KeyAction::Swallow));

        if send {
            if !self.arpeggio.is_empty() {
                let stroke = std::mem::take(&mut self.arpeggio);
                self.show(PosSet::EMPTY, events);
                events.push(MachineEvent::Stroke(stroke));
            }
        } else if let Some(pos) = pos {
            if self.arpeggiate {
                self.arpeggio.insert(pos);
                let keys = self.arpeggio;
                self.show(keys, events);
            } else {
                self.chord.report((), self.held());
                self.send_held(events);
                let keys = self.chord.pressed();
                self.show(keys, events);
            }
        }
        action
    }
}

pub struct KeyboardMachine {
    hook: Option<hook::Hook>,
}

impl KeyboardMachine {
    pub fn start(config: &MachineConfig, sink: Sink) -> Result<KeyboardMachine, String> {
        let state = KeyboardState::new(config);
        let hook = hook::Hook::start(state, sink.clone())?;
        sink(MachineEvent::State(MachineState::new(crate::machine::Connection::Connected, "Keyboard")));
        Ok(KeyboardMachine { hook: Some(hook) })
    }
}

impl Machine for KeyboardMachine {
    fn kind(&self) -> MachineKind {
        MachineKind::Keyboard
    }

    fn stop(&mut self) {
        if let Some(hook) = self.hook.take() {
            hook.stop();
        }
    }

    fn set_capture(&self, capture: PosSet, suppress: bool) {
        hook::with_state(|state, _| state.set_capture(capture, suppress));
    }

    fn reset_chord(&self) {
        hook::with_state(|state, events| state.reset(events));
    }
}

impl Drop for KeyboardMachine {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Forwards events from the hook thread, which must return fast, to the sink.
pub(crate) fn dispatch(rx: std::sync::mpsc::Receiver<MachineEvent>, sink: Sink) {
    for event in rx {
        sink(event);
    }
}

pub(crate) type EventTx = Sender<MachineEvent>;
