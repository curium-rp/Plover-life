//! Steno input: runs one machine at a time, turns its chords into strokes
//! with the active keymap, and hands them on.
//!
//! Flow: machine (`api`) → board positions → [`Keymap`] → [`Stroke`] →
//! every [`InputListener`]. The GUI is one listener (live board, status bar);
//! the [`Translator`](crate::Translator) is another, and gets each
//! [`StrokeEvent`] in order, on the machine's thread.
//!
//! Machines that stream their keys (Plover HID, Keyboard) also say which are
//! held right now. Hold-to-Move ([`crate::moves`]) may then send a movement
//! chord in parts, or repeat it, from the machine's thread or its own timer.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use plover_api::{Connection, Machine, MachineConfig, MachineEvent, MachineKind, MachineState};
use plover_backend::motion::Motion;
use plover_backend::{Keymap, PosSet, Stroke};

use crate::moves::{Mover, Step};

use crate::json::{self, Object};

/// One stroke, ready for the translator.
#[derive(Clone, Debug)]
pub struct StrokeEvent {
    /// Counts up from 1 for the life of the app.
    pub id: u64,
    pub stroke: Stroke,
    /// The board positions pressed (before the keymap).
    pub positions: PosSet,
    pub source: MachineKind,
    /// Milliseconds since the Unix epoch.
    pub time_ms: u64,
}

impl StrokeEvent {
    pub fn to_json(&self) -> String {
        Object::new()
            .num("id", self.id)
            .str("outline", &self.stroke.to_outline())
            .raw("keys", &json::strings(self.stroke.keys()))
            .raw("positions", &json::strings(self.positions.ids()))
            .str("source", self.source.id())
            .num("time", self.time_ms)
            .build()
    }
}

/// The keys of the chord being held, for the live board.
#[derive(Clone, Debug)]
pub struct LiveKeys {
    pub positions: PosSet,
    pub stroke: Stroke,
}

impl LiveKeys {
    pub fn to_json(&self) -> String {
        Object::new()
            .raw("positions", &json::strings(self.positions.ids()))
            .str("outline", &self.stroke.to_outline())
            .build()
    }
}

/// The input's state, for the status bar and Settings.
#[derive(Clone, Debug)]
pub struct InputStatus {
    /// `None` when no machine is running.
    pub machine: Option<MachineKind>,
    pub state: MachineState,
    /// Captured keys are swallowed (the engine is on).
    pub enabled: bool,
}

impl InputStatus {
    pub fn to_json(&self) -> String {
        Object::new()
            .str("machine", self.machine.map(MachineKind::id).unwrap_or(""))
            .str("connection", self.state.connection.id())
            .str("detail", &self.state.detail)
            .raw("devices", &json::strings(&self.state.devices))
            .str("error", &self.state.error)
            .bool("enabled", self.enabled)
            .build()
    }
}

/// Hears what the input does. Called on machine threads: keep it quick.
pub trait InputListener: Send + Sync {
    fn status(&self, _status: &InputStatus) {}
    fn keys(&self, _keys: &LiveKeys) {}
    fn stroke(&self, stroke: &StrokeEvent);
}

/// What a stroke does when held, for Hold-to-Move: the translator, which
/// knows the dictionaries.
pub trait Motions: Send + Sync {
    fn motion(&self, stroke: Stroke) -> Motion;
}

/// Hold-to-Move's state. Its lock is held while strokes are sent, so those
/// from the machine and those from the timer stay in order.
struct Moves {
    mover: Mover,
    /// The MO hold layer is on: held keys may send early and repeat.
    on: bool,
    /// When the timer calls [`Mover::due`], and with which turn.
    due: Option<(Instant, u64)>,
    /// The machine the held keys come from, and its run.
    kind: MachineKind,
    generation: u64,
    timer: bool,
    closed: bool,
}

struct Shared {
    keymap: RwLock<Keymap>,
    listeners: RwLock<Vec<Arc<dyn InputListener>>>,
    status: Mutex<InputStatus>,
    /// Bumped on every start and stop, so a late event from an old machine is dropped.
    generation: AtomicU64,
    next_id: AtomicU64,
    moves: Mutex<Moves>,
    /// Wakes the timer.
    wake: Condvar,
    motions: RwLock<Option<Arc<dyn Motions>>>,
}

struct Running {
    config: MachineConfig,
    machine: Box<dyn Machine>,
}

/// The steno input. Cheap to share: clone the `Arc` it lives in.
pub struct Input {
    shared: Arc<Shared>,
    running: Mutex<Option<Running>>,
    /// False in tests: a keyboard machine would take the user's own keys.
    opens_machines: bool,
}

impl Default for Input {
    fn default() -> Self {
        Input::new()
    }
}

impl Input {
    pub fn new() -> Input {
        Input {
            shared: Arc::new(Shared {
                keymap: RwLock::new(Keymap::default()),
                listeners: RwLock::new(Vec::new()),
                status: Mutex::new(InputStatus {
                    machine: None,
                    state: MachineState::new(Connection::Stopped, ""),
                    enabled: true,
                }),
                generation: AtomicU64::new(0),
                next_id: AtomicU64::new(1),
                moves: Mutex::new(Moves {
                    mover: Mover::default(),
                    on: true,
                    due: None,
                    kind: MachineKind::Keyboard,
                    generation: 0,
                    timer: false,
                    closed: false,
                }),
                wake: Condvar::new(),
                motions: RwLock::new(None),
            }),
            running: Mutex::new(None),
            opens_machines: !cfg!(test),
        }
    }

    /// For the tests' hook: no machine is ever opened.
    pub(crate) fn without_machines() -> Input {
        let mut input = Input::new();
        input.opens_machines = false;
        input
    }

    pub fn add_listener(&self, listener: Arc<dyn InputListener>) {
        self.shared.listeners.write().unwrap().push(listener);
    }

    /// Heard before the others: the extensions tell a stroke before the
    /// translator tells what it typed.
    pub(crate) fn add_first_listener(&self, listener: Arc<dyn InputListener>) {
        self.shared.listeners.write().unwrap().insert(0, listener);
    }

    /// Who says what a held stroke does. Without one, nothing is sent early.
    pub fn set_motions(&self, motions: Arc<dyn Motions>) {
        *self.shared.motions.write().unwrap() = Some(motions);
    }

    /// Turns the MO hold layer on or off and sets its hold-before-repeat delay.
    /// Off, every stroke waits for all keys up, as on a plain steno machine.
    pub fn set_hold_layer(&self, on: bool, repeat_delay: Duration) {
        let mut moves = self.shared.moves.lock().unwrap();
        moves.on = on;
        moves.mover.set_repeat_delay(repeat_delay);
        moves.mover.reset();
        moves.due = None;
    }

    pub fn status(&self) -> InputStatus {
        self.shared.status.lock().unwrap().clone()
    }

    pub fn keymap(&self) -> Keymap {
        self.shared.keymap.read().unwrap().clone()
    }

    /// Starts `config`'s machine, stopping the one running. A machine that
    /// cannot start (no hook, unsupported system) reports why in the status.
    pub fn start(&self, mut config: MachineConfig) -> Result<InputStatus, String> {
        self.stop_machine();
        config.capture = self.shared.keymap.read().unwrap().active();
        config.suppress = self.shared.status.lock().unwrap().enabled;
        let generation = self.shared.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.set_state(Some(config.kind), MachineState::new(Connection::Connecting, ""));

        let weak = Arc::downgrade(&self.shared);
        let kind = config.kind;
        let sink: plover_api::Sink = Arc::new(move |event| on_event(&weak, generation, kind, event));
        let opened = if self.opens_machines { plover_api::start(&config, sink) } else { Err("Tests open no machine.".into()) };
        match opened {
            Ok(machine) => {
                *self.running.lock().unwrap() = Some(Running { config, machine });
                Ok(self.status())
            }
            Err(error) => {
                self.set_state(Some(kind), MachineState::failed(error.clone()));
                Err(error)
            }
        }
    }

    /// Stops the machine (keys type normally again).
    pub fn stop(&self) -> InputStatus {
        self.stop_machine();
        self.set_state(None, MachineState::new(Connection::Stopped, ""));
        self.status()
    }

    /// Stops and starts the same machine again (the Reconnect button).
    pub fn restart(&self) -> Result<InputStatus, String> {
        let config = self.running.lock().unwrap().as_ref().map(|r| r.config.clone());
        match config {
            Some(config) => self.start(config),
            None => Err("No machine is running.".into()),
        }
    }

    fn stop_machine(&self) {
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
        self.shared.moves.lock().unwrap().mover.reset();
        // Taken out first: stopping joins machine threads, which may be
        // waiting on a lock this would otherwise hold.
        let old = self.running.lock().unwrap().take();
        if let Some(mut running) = old {
            running.machine.stop();
        }
    }

    /// The active theory's keymap. The keyboard machine captures only the
    /// keys it uses.
    pub fn set_keymap(&self, keymap: Keymap) {
        let active = keymap.active();
        *self.shared.keymap.write().unwrap() = keymap;
        let enabled = self.shared.status.lock().unwrap().enabled;
        if let Some(running) = self.running.lock().unwrap().as_mut() {
            running.config.capture = active;
            running.machine.set_capture(active, enabled);
        }
    }

    /// Engine on/off. Off: the keyboard machine lets keys type, but strokes
    /// are still read and sent (the translator watches for a toggle stroke).
    pub fn set_enabled(&self, enabled: bool) -> InputStatus {
        let status = {
            let mut status = self.shared.status.lock().unwrap();
            status.enabled = enabled;
            status.clone()
        };
        let capture = self.shared.keymap.read().unwrap().active();
        if let Some(running) = self.running.lock().unwrap().as_mut() {
            running.config.suppress = enabled;
            running.machine.set_capture(capture, enabled);
        }
        self.shared.notify_status(&status);
        status
    }

    /// Drops the chord being held (keys still down stay out until released).
    pub fn reset_chord(&self) {
        // Not held across the machine's reset, whose events take it.
        self.shared.moves.lock().unwrap().mover.reset();
        if let Some(running) = self.running.lock().unwrap().as_ref() {
            running.machine.reset_chord();
        }
    }

    /// A chord, as a machine would send it. For the tests' hook.
    pub(crate) fn press(&self, positions: PosSet) {
        let generation = self.shared.generation.load(Ordering::SeqCst);
        on_event(&Arc::downgrade(&self.shared), generation, MachineKind::Keyboard, MachineEvent::Stroke(positions));
    }

    /// The keys a streaming machine holds now. For the tests' hook.
    pub(crate) fn held(&self, positions: PosSet) {
        let generation = self.shared.generation.load(Ordering::SeqCst);
        on_event(&Arc::downgrade(&self.shared), generation, MachineKind::Keyboard, MachineEvent::Held(positions));
    }

    pub(crate) fn has_machine(&self) -> bool {
        self.running.lock().unwrap().is_some()
    }

    fn set_state(&self, machine: Option<MachineKind>, state: MachineState) {
        let status = {
            let mut status = self.shared.status.lock().unwrap();
            status.machine = machine;
            status.state = state;
            status.clone()
        };
        self.shared.notify_status(&status);
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        self.stop_machine();
        self.shared.moves.lock().unwrap().closed = true;
        self.shared.wake.notify_all();
    }
}

impl Shared {
    fn listeners(&self) -> Vec<Arc<dyn InputListener>> {
        self.listeners.read().unwrap().clone()
    }

    fn notify_status(&self, status: &InputStatus) {
        for listener in self.listeners() {
            listener.status(status);
        }
    }

    fn motion(&self, stroke: Stroke) -> Motion {
        let motions = self.motions.read().unwrap().clone();
        motions.map_or(Motion::None, |m| m.motion(stroke))
    }

    /// Hands a stroke to every listener.
    fn send(&self, stroke: Stroke, positions: PosSet, source: MachineKind) {
        let event = StrokeEvent { id: self.next_id.fetch_add(1, Ordering::SeqCst), stroke, positions, source, time_ms: now_ms() };
        for listener in self.listeners() {
            listener.stroke(&event);
        }
    }

    /// Sends what Hold-to-Move says, and sets its timer.
    fn take_step(self: &Arc<Self>, moves: &mut MutexGuard<'_, Moves>, step: Step) {
        if let Some(stroke) = step.fire {
            // The board positions that make up the stroke.
            let positions = {
                let keymap = self.keymap.read().unwrap();
                keymap.active().iter().filter(|p| !keymap.sends(*p).is_empty() && stroke.includes(keymap.sends(*p))).collect()
            };
            self.send(stroke, positions, moves.kind);
        }
        if let Some((after, turn)) = step.wake {
            moves.due = Some((Instant::now() + after, turn));
            if !moves.timer {
                let weak = Arc::downgrade(self);
                moves.timer = std::thread::Builder::new().name("hold-to-move".into()).spawn(move || timer(weak)).is_ok();
            }
            self.wake.notify_all();
        }
    }
}

/// Hold-to-Move's timer: calls [`Mover::due`] when it is time. Ends when
/// the input is dropped.
fn timer(weak: Weak<Shared>) {
    let Some(shared) = weak.upgrade() else { return };
    let mut moves = shared.moves.lock().unwrap();
    loop {
        if moves.closed {
            return;
        }
        let Some((at, turn)) = moves.due else {
            moves = shared.wake.wait(moves).unwrap();
            continue;
        };
        let now = Instant::now();
        if now < at {
            moves = shared.wake.wait_timeout(moves, at - now).unwrap().0;
            continue;
        }
        moves.due = None;
        if shared.generation.load(Ordering::SeqCst) != moves.generation {
            continue; // the machine stopped
        }
        let step = moves.mover.due(turn, |s| shared.motion(s));
        shared.take_step(&mut moves, step);
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// A machine event, on the machine's thread.
fn on_event(shared: &Weak<Shared>, generation: u64, kind: MachineKind, event: MachineEvent) {
    let Some(shared) = shared.upgrade() else { return };
    if shared.generation.load(Ordering::SeqCst) != generation {
        return; // from a machine that was stopped
    }
    match event {
        MachineEvent::State(state) => {
            let status = {
                let mut status = shared.status.lock().unwrap();
                status.machine = Some(kind);
                status.state = state;
                status.clone()
            };
            shared.notify_status(&status);
        }
        MachineEvent::Keys(positions) => {
            let stroke = shared.keymap.read().unwrap().stroke(positions);
            let keys = LiveKeys { positions, stroke };
            for listener in shared.listeners() {
                listener.keys(&keys);
            }
        }
        MachineEvent::Held(positions) => {
            let stroke = shared.keymap.read().unwrap().stroke(positions);
            let mut moves = shared.moves.lock().unwrap();
            if !moves.on {
                return;
            }
            if moves.generation != generation || moves.kind != kind {
                moves.generation = generation;
                moves.kind = kind;
                moves.mover.reset();
            }
            let step = moves.mover.held(stroke, |s| shared.motion(s));
            shared.take_step(&mut moves, step);
        }
        MachineEvent::Stroke(positions) => {
            let stroke = shared.keymap.read().unwrap().stroke(positions);
            // Held while sending, so the timer's strokes stay in order.
            let mut moves = shared.moves.lock().unwrap();
            // False when Hold-to-Move already sent it in parts.
            let whole = moves.mover.finished();
            if whole && !stroke.is_empty() {
                shared.send(stroke, positions, kind);
            }
        }
    }
}

/// The serial ports, as JSON: `[{ "name": "COM3", "description": "..." }]`.
pub fn serial_ports_json() -> String {
    let rows: Vec<String> = plover_api::list_ports()
        .iter()
        .map(|p| Object::new().str("name", &p.name).str("description", &p.description).build())
        .collect();
    format!("[{}]", rows.join(","))
}
