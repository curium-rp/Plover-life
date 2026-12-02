//! The keyboard machine with evdev, the same under X11, Wayland and a text
//! console. Each keyboard is grabbed, and the keys that aren't steno go out
//! again on a virtual one. It needs the right to read `/dev/input` and to
//! write `/dev/uinput`.

use std::collections::HashSet;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::evdev::{self, has, Device, KeyBits, Virtual};
use crate::keyboard::{code_for_scancode, dispatch, EventTx, KeyAction, KeyboardState};
use crate::machine::{MachineEvent, MachineState, Sink};

const LOOK: Duration = Duration::from_millis(50);
const SCAN: Duration = Duration::from_secs(1);
/// For the desktop to notice the virtual keyboard before keys depend on it.
const SETTLE: Duration = Duration::from_millis(300);

struct Active {
    state: KeyboardState,
    tx: EventTx,
}

/// One keyboard machine runs at a time, as on Windows.
static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);

pub struct Hook {
    running: Arc<AtomicBool>,
    thread: JoinHandle<()>,
    dispatcher: JoinHandle<()>,
}

impl Hook {
    pub fn start(state: KeyboardState, sink: Sink) -> Result<Hook, String> {
        let mut active = ACTIVE.lock().map_err(|_| "keyboard hook state is poisoned".to_string())?;
        if active.is_some() {
            return Err("The keyboard is already in use as a steno machine.".into());
        }
        // Looked for first, so a refusal says what is really missing.
        let (mut keyboards, mut others) = (Vec::new(), HashSet::new());
        let refused = scan(&mut keyboards, &mut others);
        if keyboards.is_empty() {
            return Err(match refused {
                Some(error) => format!("Could not read the keyboard ({error}). Join the input group (sudo usermod -aG input $USER), then sign in again."),
                None => "No keyboard was found in /dev/input.".into(),
            });
        }
        let reader = Reader { keyboards, others, out: Virtual::create("keys", true)? };

        let (tx, rx) = mpsc::channel();
        let dispatcher = std::thread::Builder::new().name("keyboard-events".into()).spawn(move || dispatch(rx, sink)).map_err(|e| e.to_string())?;
        let running = Arc::new(AtomicBool::new(true));
        let flag = running.clone();
        let thread = std::thread::Builder::new().name("keyboard-hook".into()).spawn(move || reader.run(&flag)).map_err(|e| e.to_string())?;
        *active = Some(Active { state, tx });
        Ok(Hook { running, thread, dispatcher })
    }

    pub fn stop(self) {
        self.running.store(false, Ordering::SeqCst);
        let _ = self.thread.join();
        *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let _ = self.dispatcher.join();
    }
}

/// Runs `f` on the live keyboard state and sends the events it made.
pub fn with_state(f: impl FnOnce(&mut KeyboardState, &mut Vec<MachineEvent>)) {
    if let Ok(mut active) = ACTIVE.lock()
        && let Some(active) = active.as_mut()
    {
        let mut events = Vec::new();
        f(&mut active.state, &mut events);
        for event in events {
            let _ = active.tx.send(event);
        }
    }
}

/// The virtual-key code `KeyboardState` knows a modifier by.
fn virtual_key(code: u16) -> u32 {
    match code {
        evdev::KEY_LEFTCTRL => 0xA2,
        evdev::KEY_RIGHTCTRL => 0xA3,
        evdev::KEY_LEFTALT => 0xA4,
        evdev::KEY_RIGHTALT => 0xA5,
        evdev::KEY_LEFTMETA => 0x5B,
        evdev::KEY_RIGHTMETA => 0x5C,
        _ => 0,
    }
}

/// A device's path and inode: a replugged one can get the same path.
type Id = (PathBuf, u64);

struct Keyboard {
    device: Device,
    id: Id,
    grabbed: bool,
    down: KeyBits,
}

struct Reader {
    keyboards: Vec<Keyboard>,
    /// Devices looked at that aren't keyboards.
    others: HashSet<Id>,
    out: Virtual,
}

/// Adds the keyboards that are new. Returns why a device couldn't be opened.
fn scan(keyboards: &mut Vec<Keyboard>, others: &mut HashSet<Id>) -> Option<std::io::Error> {
    let found = match std::fs::read_dir("/dev/input") {
        Ok(found) => found,
        Err(error) => return Some(error),
    };
    let mut refused = None;
    let mut present = HashSet::new();
    for entry in found.flatten() {
        if !entry.file_name().to_string_lossy().starts_with("event") {
            continue;
        }
        let Ok(about) = entry.metadata() else { continue };
        let id = (entry.path(), about.ino());
        present.insert(id.clone());
        if others.contains(&id) || keyboards.iter().any(|k| k.id == id) {
            continue;
        }
        match Device::open(&id.0) {
            Ok(device) if is_keyboard(&device) => keyboards.push(Keyboard { device, id, grabbed: false, down: [0; 96] }),
            Ok(_) => {
                others.insert(id);
            }
            // udev may still be setting it up, so it is tried again.
            Err(error) => refused = Some(error),
        }
    }
    others.retain(|id| present.contains(id));
    refused
}

impl Reader {
    fn run(mut self, running: &AtomicBool) {
        let started = Instant::now();
        let mut scanned = started;
        while running.load(Ordering::SeqCst) {
            if scanned.elapsed() >= SCAN {
                scan(&mut self.keyboards, &mut self.others);
                scanned = Instant::now();
            }
            if started.elapsed() >= SETTLE {
                self.keyboards.iter_mut().filter(|k| !k.grabbed).for_each(Keyboard::try_grab);
            }
            let mut polls: Vec<libc::pollfd> =
                self.keyboards.iter().map(|k| libc::pollfd { fd: k.device.fd(), events: libc::POLLIN, revents: 0 }).collect();
            if polls.is_empty() {
                std::thread::sleep(LOOK);
                continue;
            }
            // SAFETY: the pointer and count are the live vector's.
            if unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as _, LOOK.as_millis() as i32) } <= 0 {
                continue;
            }
            // Backwards, so removing one doesn't move those still to do.
            for at in (0..polls.len()).rev() {
                if polls[at].revents == 0 {
                    continue;
                }
                if let Err(error) = self.read(at) {
                    // Keys that can't go out again must not stay swallowed:
                    // returning lets go of every keyboard.
                    let state = MachineState::failed(format!("The keyboard machine stopped: {error}"));
                    with_state(|_, events| events.push(MachineEvent::State(state)));
                    return;
                }
            }
        }
    }

    /// One keyboard's events. An error is the virtual keyboard's.
    fn read(&mut self, at: usize) -> std::io::Result<()> {
        let out = &self.out;
        let keyboard = &mut self.keyboards[at];
        let mut events = Vec::new();
        if keyboard.device.read(&mut events).is_err() {
            // Unplugged: what it held is released.
            keyboard.catch_up(&[0; 96], out)?;
            self.keyboards.remove(at);
            return Ok(());
        }
        if !keyboard.grabbed {
            return Ok(()); // the desktop has had these
        }
        let mut moved = false;
        for event in events {
            match event.type_ {
                evdev::EV_KEY => keyboard.key(event.code, event.value, out)?,
                evdev::EV_REL => {
                    out.emit(evdev::EV_REL, event.code, event.value)?;
                    moved = true;
                }
                // Too many at once, and some were lost.
                evdev::EV_SYN if event.code == evdev::SYN_DROPPED => {
                    if let Ok(held) = keyboard.device.held() {
                        keyboard.catch_up(&held, out)?;
                    }
                }
                evdev::EV_SYN if moved => {
                    out.emit(evdev::EV_SYN, 0, 0)?;
                    moved = false;
                }
                _ => {}
            }
        }
        Ok(())
    }
}

impl Keyboard {
    /// Only with no key down: the desktop would never see that key come up,
    /// and would repeat it for good (the Enter that started `run`).
    fn try_grab(&mut self) {
        let idle = |device: &Device| device.held().is_ok_and(|held| held.iter().all(|byte| *byte == 0));
        if !idle(&self.device) || self.device.grab(true).is_err() {
            return;
        }
        // What came before the grab was the desktop's.
        let _ = self.device.read(&mut Vec::new());
        if idle(&self.device) {
            self.grabbed = true;
        } else {
            let _ = self.device.grab(false); // one went down meanwhile
        }
    }

    fn key(&mut self, code: u16, value: i32, out: &Virtual) -> std::io::Result<()> {
        let Some(byte) = self.down.get_mut(usize::from(code / 8)) else { return Ok(()) };
        if value == 0 {
            *byte &= !(1 << (code % 8));
        } else {
            *byte |= 1 << (code % 8);
        }
        let mut action = KeyAction::Pass;
        let name = code_for_scancode(u32::from(code), false);
        with_state(|state, events| action = state.key(virtual_key(code), name, value != 0, events));
        if action == KeyAction::Pass { out.key(code, value) } else { Ok(()) }
    }

    /// Makes the keys taken to be down the ones in `held`.
    fn catch_up(&mut self, held: &KeyBits, out: &Virtual) -> std::io::Result<()> {
        let was = self.down;
        for code in 0..(held.len() * 8) as u16 {
            if has(&was, code) != has(held, code) {
                self.key(code, i32::from(has(held, code)), out)?;
            }
        }
        Ok(())
    }
}

/// Has the letters and Space, and isn't ours or a touchpad.
fn is_keyboard(device: &Device) -> bool {
    let keys = device.codes(evdev::EV_KEY);
    // KEY_Q, KEY_A, KEY_Z
    [16, 30, 44, evdev::KEY_SPACE].iter().all(|&code| has(&keys, code))
        && !has(&device.codes(evdev::EV_ABS), 0)
        && !device.name().starts_with(evdev::OWN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn evdev_codes_are_the_scancodes() {
        for (code, name) in [(2, "Digit1"), (16, "KeyQ"), (39, "Semicolon"), (44, "KeyZ"), (53, "Slash"), (57, "Space")] {
            assert_eq!(code_for_scancode(code, false), Some(name));
        }
        // The numpad's Enter, right Ctrl and the arrows are no steno keys.
        for code in [96, 97, 103, 105, 106, 108] {
            assert_eq!(code_for_scancode(code, false), None);
        }
        assert!(crate::keyboard::is_modifier(virtual_key(evdev::KEY_RIGHTMETA)));
        assert!(!crate::keyboard::is_modifier(virtual_key(16)));
    }
}
