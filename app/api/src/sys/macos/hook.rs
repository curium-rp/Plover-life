//! The keyboard machine: an event tap on a thread of its own, and a watcher.
//!
//! A tap that outlives its permission can freeze the whole Mac's input
//! (MacOS.md, trap 3). So the watcher asks every second, and the tap's
//! thread ends the tap as soon as the answer is no. The tap is only ever
//! touched on its own thread.

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::keyboard::{dispatch, EventTx, KeyAction, KeyboardState};
use crate::machine::{Connection, MachineEvent, MachineState, Sink};

use super::cf::{Owned, Pool};
use super::{ffi, keys, output, permission};

/// How often the tap's thread looks at whether it should end.
const TURN: Duration = Duration::from_millis(100);
/// How often the permission and Secure Input are looked at.
const WATCH: Duration = Duration::from_secs(1);

const SECURE_INPUT: &str = "Secure Input is on (a password field, or an app that asks for it), \
so macOS keeps the keys from steno and they type as they are.";

struct Active {
    state: KeyboardState,
    tx: EventTx,
}

/// One keyboard machine runs at a time, as on Windows.
static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);

struct Flags {
    running: AtomicBool,
    permitted: AtomicBool,
    secure: AtomicBool,
}

pub struct Hook {
    flags: Arc<Flags>,
    tap: JoinHandle<()>,
    watcher: JoinHandle<()>,
    dispatcher: JoinHandle<()>,
}

impl Hook {
    pub fn start(state: KeyboardState, sink: Sink) -> Result<Hook, String> {
        let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        if active.is_some() {
            return Err("The keyboard is already in use as a steno machine.".into());
        }
        let (tx, rx) = mpsc::channel();
        let dispatcher = std::thread::Builder::new().name("keyboard-events".into()).spawn(move || dispatch(rx, sink)).map_err(|e| e.to_string())?;
        let flags = Arc::new(Flags { running: AtomicBool::new(true), permitted: AtomicBool::new(true), secure: AtomicBool::new(false) });

        let (ready_tx, ready) = mpsc::channel();
        let shared = flags.clone();
        let tap = std::thread::Builder::new().name("keyboard-hook".into()).spawn(move || run(&shared, ready_tx)).map_err(|e| e.to_string())?;
        match ready.recv() {
            Ok(true) => {}
            made => {
                let _ = tap.join();
                if made.is_err() {
                    return Err("The keyboard hook thread stopped.".into());
                }
                permission::ask();
                return Err(format!("macOS doesn't let Plover-life read the keyboard. {}", permission::HOW));
            }
        }
        // No tap without its watcher.
        let shared = flags.clone();
        let watcher = match std::thread::Builder::new().name("keyboard-watch".into()).spawn(move || watch(&shared)) {
            Ok(watcher) => watcher,
            Err(error) => {
                flags.running.store(false, Ordering::SeqCst);
                drop(active); // the tap's thread may be waiting for it
                let _ = tap.join();
                return Err(error.to_string());
            }
        };
        *active = Some(Active { state, tx });
        Ok(Hook { flags, tap, watcher, dispatcher })
    }

    pub fn stop(self) {
        self.flags.running.store(false, Ordering::SeqCst);
        self.watcher.thread().unpark();
        let _ = self.tap.join();
        let _ = self.watcher.join();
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

fn report(state: MachineState) {
    with_state(|_, events| events.push(MachineEvent::State(state)));
}

/// What the tap's thread keeps for its callback. No other thread sees it.
struct Seen {
    disabled: Cell<bool>,
    /// The shortcut keys' flags, as last told to `KeyboardState`.
    held: Cell<u64>,
    /// Steno keys whose key-down came and whose key-up hasn't.
    down: [Cell<bool>; 128],
}

impl Seen {
    fn new() -> Seen {
        Seen { disabled: Cell::new(false), held: Cell::new(0), down: std::array::from_fn(|_| Cell::new(false)) }
    }

    /// Whether the event is to be swallowed.
    fn key(&self, code: u16, flags: u64, is_down: bool) -> bool {
        let name = keys::code_name(code);
        if name.is_some()
            && let Some(down) = self.down.get(usize::from(code))
        {
            down.set(is_down);
        }
        let mut action = KeyAction::Pass;
        with_state(|state, events| {
            // From the flags on each key, so no modifier can stick.
            let was = self.held.get();
            let mut held = 0;
            for (flag, key) in keys::SHORTCUT_KEYS {
                let now = flags & flag;
                held |= now;
                if now != was & flag {
                    state.key(key, None, now != 0, events);
                }
            }
            self.held.set(held);
            action = state.key(0, name, is_down, events);
        });
        action == KeyAction::Swallow
    }

    /// Lets go of the keys whose key-up was missed, or the chord never ends.
    /// What is left of that chord is dropped, not typed.
    fn catch_up(&self) {
        let missed: Vec<u16> = (0..self.down.len() as u16)
            .filter(|&code| {
                // SAFETY: it takes no pointers.
                self.down[usize::from(code)].get()
                    && !unsafe { ffi::CGEventSourceKeyState(ffi::kCGEventSourceStateHIDSystemState, code) }
            })
            .collect();
        if missed.is_empty() {
            return;
        }
        with_state(|state, events| {
            state.reset(events);
            for code in missed {
                self.down[usize::from(code)].set(false);
                state.key(0, keys::code_name(code), false, events);
            }
        });
    }
}

extern "C" fn on_event(_proxy: ffi::CGEventTapProxy, kind: u32, event: ffi::CGEventRef, info: *mut c_void) -> ffi::CGEventRef {
    // SAFETY: `info` is the `Seen` in `run`'s frame, which outlives the tap.
    // The tap's run loop calls this, on that same thread.
    let seen = unsafe { &*info.cast::<Seen>() };
    match kind {
        ffi::kCGEventKeyDown | ffi::kCGEventKeyUp => {}
        ffi::kCGEventTapDisabledByTimeout | ffi::kCGEventTapDisabledByUserInput => {
            seen.disabled.set(true);
            return event;
        }
        _ => return event,
    }
    // SAFETY: the event is live for the call.
    let (tag, sender, code, flags) = unsafe {
        (
            ffi::CGEventGetIntegerValueField(event, ffi::kCGEventSourceUserData),
            ffi::CGEventGetIntegerValueField(event, ffi::kCGEventSourceUnixProcessID),
            ffi::CGEventGetIntegerValueField(event, ffi::kCGKeyboardEventKeycode),
            ffi::CGEventGetFlags(event),
        )
    };
    // What programs send, this one too, is never steno.
    if tag == output::TAG || sender != 0 {
        return event;
    }
    let Ok(code) = u16::try_from(code) else { return event };
    if seen.key(code, flags, kind == ffi::kCGEventKeyDown) { null_mut() } else { event }
}

/// The tap, disabled and ended when dropped.
struct Tap {
    port: Owned<c_void>,
    source: Option<Owned<c_void>>,
}

impl Tap {
    /// # Safety
    /// `seen` outlives the tap, and both stay on this thread.
    unsafe fn new(seen: &Seen) -> Option<Tap> {
        // SAFETY: the references are ours, and `Owned` releases them. The
        // run loop is this thread's own.
        unsafe {
            let port = Owned::new(ffi::CGEventTapCreate(
                ffi::kCGSessionEventTap,
                ffi::kCGHeadInsertEventTap,
                ffi::kCGEventTapOptionDefault,
                1 << ffi::kCGEventKeyDown | 1 << ffi::kCGEventKeyUp,
                on_event,
                (seen as *const Seen).cast_mut().cast(),
            ))?;
            let mut tap = Tap { port, source: None }; // from here Drop ends it
            let source = Owned::new(ffi::CFMachPortCreateRunLoopSource(null(), tap.port.get(), 0))?;
            ffi::CFRunLoopAddSource(ffi::CFRunLoopGetCurrent(), source.get(), ffi::kCFRunLoopCommonModes);
            tap.source = Some(source);
            Some(tap)
        }
    }

    fn enable(&self) {
        // SAFETY: the port is live.
        unsafe { ffi::CGEventTapEnable(self.port.get(), true) };
    }

    fn is_enabled(&self) -> bool {
        // SAFETY: the port is live.
        unsafe { ffi::CGEventTapIsEnabled(self.port.get()) }
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        // SAFETY: the port is live until `Owned` releases it, after this.
        unsafe {
            ffi::CGEventTapEnable(self.port.get(), false);
            ffi::CFMachPortInvalidate(self.port.get());
        }
        self.source = None; // released before its port
    }
}

fn run(flags: &Flags, ready: mpsc::Sender<bool>) {
    let _pool = Pool::new();
    let seen = Seen::new();
    // SAFETY: `seen` is declared first, so it is dropped after the tap.
    let Some(tap) = (unsafe { Tap::new(&seen) }) else {
        let _ = ready.send(false);
        return;
    };
    let _ = ready.send(true);
    let failed = turn(&tap, &seen, flags);
    drop(tap); // first of all: the keys must flow again
    flags.running.store(false, Ordering::SeqCst);
    if let Some(error) = failed {
        report(MachineState::failed(error));
    }
}

/// Runs the tap until it is stopped. Returns why, if that was a failure.
fn turn(tap: &Tap, seen: &Seen, flags: &Flags) -> Option<String> {
    let mut looked = Instant::now();
    let mut secure = false;
    loop {
        if !flags.running.load(Ordering::SeqCst) {
            return None;
        }
        if !flags.permitted.load(Ordering::SeqCst) {
            return Some(format!("The keyboard machine stopped: its permission was taken away. {}", permission::HOW));
        }
        let _pool = Pool::new();
        // SAFETY: it runs this thread's loop, in a mode that is a constant.
        // It returns after each event, so a disabled tap is seen at once.
        let ended = unsafe { ffi::CFRunLoopRunInMode(ffi::kCFRunLoopDefaultMode, TURN.as_secs_f64(), 1) };
        if ended == ffi::kCFRunLoopRunFinished {
            return Some("The keyboard machine stopped: macOS closed its event tap. Press Reconnect.".into());
        }
        // Secure Input hides key-ups. It just ended.
        let secure_now = flags.secure.load(Ordering::SeqCst);
        if secure && !secure_now {
            seen.catch_up();
        }
        secure = secure_now;

        let mut disabled = seen.disabled.replace(false);
        if looked.elapsed() >= WATCH {
            looked = Instant::now();
            disabled |= !tap.is_enabled();
        }
        if disabled {
            if !permission::can_tap() {
                flags.permitted.store(false, Ordering::SeqCst);
                continue;
            }
            tap.enable();
            seen.catch_up();
        }
    }
}

fn watch(flags: &Flags) {
    let mut looked = Instant::now();
    while flags.running.load(Ordering::SeqCst) {
        let left = WATCH.saturating_sub(looked.elapsed());
        if !left.is_zero() {
            std::thread::park_timeout(left); // `stop` unparks it
            continue;
        }
        looked = Instant::now();
        let _pool = Pool::new();
        if !permission::can_tap() {
            flags.permitted.store(false, Ordering::SeqCst);
            return;
        }
        // SAFETY: it takes nothing.
        let secure = unsafe { ffi::IsSecureEventInputEnabled() } != 0;
        if secure != flags.secure.swap(secure, Ordering::SeqCst) && flags.running.load(Ordering::SeqCst) {
            let mut state = MachineState::new(Connection::Connected, "Keyboard");
            if secure {
                state.error = SECURE_INPUT.into();
            }
            report(state);
        }
    }
}
