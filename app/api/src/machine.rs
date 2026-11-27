//! The steno machines and what they report.

use std::sync::Arc;

use plover_backend::PosSet;

/// Which input a machine reads.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum MachineKind {
    Keyboard,
    GeminiPr,
    PloverHid,
}

impl MachineKind {
    /// The id the UI uses (`keyboard`, `gemini-pr`, `plover-hid`).
    pub fn id(self) -> &'static str {
        match self {
            MachineKind::Keyboard => "keyboard",
            MachineKind::GeminiPr => "gemini-pr",
            MachineKind::PloverHid => "plover-hid",
        }
    }

    pub fn from_id(id: &str) -> Option<MachineKind> {
        match id {
            "keyboard" => Some(MachineKind::Keyboard),
            "gemini-pr" | "gemini_pr" => Some(MachineKind::GeminiPr),
            "plover-hid" | "plover_hid" => Some(MachineKind::PloverHid),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            MachineKind::Keyboard => "Keyboard",
            MachineKind::GeminiPr => "Gemini PR",
            MachineKind::PloverHid => "Plover HID",
        }
    }
}

/// How to start a machine.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MachineConfig {
    pub kind: MachineKind,
    /// Gemini PR: serial port name, e.g. `COM3`.
    pub port: String,
    /// Gemini PR: baud rate.
    pub baud: u32,
    /// Keyboard: press keys one at a time, then Space sends the stroke.
    pub arpeggiate: bool,
    /// Keyboard: positions that send a key (the rest pass through to the OS).
    pub capture: PosSet,
    /// Keyboard: swallow captured keys so they do not type. When off, keys
    /// still pass through and strokes are still read (to catch a toggle stroke).
    pub suppress: bool,
}

impl MachineConfig {
    pub fn new(kind: MachineKind) -> MachineConfig {
        MachineConfig { kind, port: String::new(), baud: 9600, arpeggiate: false, capture: PosSet::EMPTY, suppress: true }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Connection {
    Connecting,
    Connected,
    Disconnected,
    Stopped,
}

impl Connection {
    pub fn id(self) -> &'static str {
        match self {
            Connection::Connecting => "connecting",
            Connection::Connected => "connected",
            Connection::Disconnected => "disconnected",
            Connection::Stopped => "stopped",
        }
    }
}

/// A machine's connection, for the status bar and Settings.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MachineState {
    pub connection: Connection,
    /// What is connected: `COM3 at 9600 baud`, a device name...
    pub detail: String,
    /// Plover HID: the devices in use.
    pub devices: Vec<String>,
    /// Why it is not connected (empty when it is).
    pub error: String,
}

impl MachineState {
    pub fn new(connection: Connection, detail: impl Into<String>) -> MachineState {
        MachineState { connection, detail: detail.into(), devices: Vec::new(), error: String::new() }
    }
    pub fn failed(error: impl Into<String>) -> MachineState {
        MachineState { connection: Connection::Disconnected, detail: String::new(), devices: Vec::new(), error: error.into() }
    }
}

/// What a machine reports.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum MachineEvent {
    State(MachineState),
    /// The positions gathered so far in the open chord (for the live board).
    /// Sent when they change; empty once the chord is done or dropped.
    Keys(PosSet),
    /// The keys held right now, for Hold-to-Move (`search-engine.md` §9).
    /// Sent when they change, before `Keys` and `Stroke`, by the machines
    /// that stream their key state (Plover HID, Keyboard). Keys dropped by
    /// a reset are left out.
    Held(PosSet),
    /// A finished chord: every key was released.
    Stroke(PosSet),
}

/// Receives a machine's events, on the machine's own threads.
pub type Sink = Arc<dyn Fn(MachineEvent) + Send + Sync>;

/// A running machine. Dropping it stops it.
pub trait Machine: Send {
    fn kind(&self) -> MachineKind;

    /// Stops reading and joins the machine's threads. No event is sent after
    /// this returns. Call it without holding a lock the sink takes.
    fn stop(&mut self);

    /// Keyboard only: which positions to capture, and whether to swallow them.
    fn set_capture(&self, _capture: PosSet, _suppress: bool) {}

    /// Drops the open chord; keys still held stay out until released.
    fn reset_chord(&self) {}
}

/// Starts the machine `config` names. Status, live keys and strokes go to `sink`.
pub fn start(config: &MachineConfig, sink: Sink) -> Result<Box<dyn Machine>, String> {
    match config.kind {
        MachineKind::Keyboard => crate::keyboard::KeyboardMachine::start(config, sink).map(|m| Box::new(m) as Box<dyn Machine>),
        MachineKind::GeminiPr => crate::gemini::GeminiMachine::start(config, sink).map(|m| Box::new(m) as Box<dyn Machine>),
        MachineKind::PloverHid => crate::hid::HidMachine::start(sink).map(|m| Box::new(m) as Box<dyn Machine>),
    }
}
