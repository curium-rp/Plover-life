//! Gemini PR: a serial steno protocol. Each stroke is one 6-byte packet.
//!
//! Ported from FalcoType (app/logic/gemini_pr.py), which follows Plover's
//! plover/machine/geminipr.py. The first byte has its top bit set; the other
//! five do not. The 7 low bits of each byte, high bit first, are 42 keys in
//! [`KEY_CHART`] order. The machine chords itself, so a packet is a finished
//! stroke.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use plover_backend::keymap::machine_key_position;
use plover_backend::PosSet;

use crate::machine::{Connection, Machine, MachineConfig, MachineEvent, MachineKind, MachineState, Sink};
use crate::sys::serial::SerialPort;

/// The 42 keys of a packet, in bit order.
pub const KEY_CHART: [&str; 42] = [
    "Fn", "#1", "#2", "#3", "#4", "#5", "#6",
    "S1-", "S2-", "T-", "K-", "P-", "W-", "H-",
    "R-", "A-", "O-", "*1", "*2", "res1", "res2",
    "pwr", "*3", "*4", "-E", "-U", "-F", "-R",
    "-P", "-B", "-L", "-G", "-T", "-S", "-D",
    "#7", "#8", "#9", "#A", "#B", "#C", "-Z",
];

pub const PACKET_LEN: usize = 6;

/// Reads packets out of a byte stream. A byte with its top bit set starts a
/// packet, so a stream joined mid-packet resyncs on the next stroke.
#[derive(Default, Debug)]
pub struct Decoder {
    packet: [u8; PACKET_LEN],
    len: usize,
}

impl Decoder {
    pub fn new() -> Decoder {
        Decoder::default()
    }

    /// Feeds one byte. Returns the keys of a packet once it is complete.
    pub fn push(&mut self, byte: u8) -> Option<Vec<&'static str>> {
        if byte & 0x80 != 0 {
            self.packet[0] = byte;
            self.len = 1;
        } else if self.len > 0 {
            self.packet[self.len] = byte;
            self.len += 1;
        }
        if self.len < PACKET_LEN {
            return None;
        }
        self.len = 0;
        Some(decode_packet(&self.packet))
    }
}

/// The keys pressed in one packet, in chart order.
pub fn decode_packet(packet: &[u8; PACKET_LEN]) -> Vec<&'static str> {
    let mut keys = Vec::new();
    for (i, byte) in packet.iter().enumerate() {
        for j in 1..8 {
            if byte & (0x80 >> j) != 0 {
                keys.push(KEY_CHART[i * 7 + j - 1]);
            }
        }
    }
    keys
}

/// Board positions of a packet's keys (Fn, pwr and the reserved keys have none).
pub fn positions(keys: &[&str]) -> PosSet {
    keys.iter().filter_map(|k| machine_key_position(k)).collect()
}

/// Wait between attempts to open a port that is missing or busy.
const RETRY: Duration = Duration::from_secs(2);

pub struct GeminiMachine {
    running: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl GeminiMachine {
    pub fn start(config: &MachineConfig, sink: Sink) -> Result<GeminiMachine, String> {
        let port = config.port.trim().to_string();
        if port.is_empty() {
            return Err("Choose a serial port for Gemini PR.".into());
        }
        let baud = if config.baud == 0 { 9600 } else { config.baud };
        let running = Arc::new(AtomicBool::new(true));
        let flag = running.clone();
        let thread = std::thread::Builder::new()
            .name("gemini-pr".into())
            .spawn(move || read_loop(&port, baud, &flag, &sink))
            .map_err(|e| e.to_string())?;
        Ok(GeminiMachine { running, thread: Some(thread) })
    }
}

/// Opens the port, reads strokes, and reopens it after a drop until stopped.
fn read_loop(port: &str, baud: u32, running: &AtomicBool, sink: &Sink) {
    let detail = format!("{port} at {baud} baud");
    let mut last_error = String::new();
    while running.load(Ordering::SeqCst) {
        sink(MachineEvent::State(MachineState::new(Connection::Connecting, detail.clone())));
        match SerialPort::open(port, baud) {
            Ok(mut serial) => {
                last_error.clear();
                sink(MachineEvent::State(MachineState::new(Connection::Connected, detail.clone())));
                let mut decoder = Decoder::new();
                let mut buf = [0u8; 64];
                while running.load(Ordering::SeqCst) {
                    match serial.read(&mut buf) {
                        Ok(n) => {
                            for &byte in &buf[..n] {
                                if let Some(keys) = decoder.push(byte) {
                                    let chord = positions(&keys);
                                    if !chord.is_empty() {
                                        sink(MachineEvent::Stroke(chord));
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            last_error = format!("Lost {port}: {err}");
                            break;
                        }
                    }
                }
            }
            Err(err) => last_error = format!("Could not open {port}: {err}"),
        }
        if !running.load(Ordering::SeqCst) {
            break;
        }
        let mut state = MachineState::failed(format!("{last_error}. Retrying…"));
        state.detail = detail.clone();
        sink(MachineEvent::State(state));
        sleep_while(running, RETRY);
    }
}

/// Sleeps up to `total`, waking early once `running` turns false.
pub(crate) fn sleep_while(running: &AtomicBool, total: Duration) {
    let step = Duration::from_millis(50);
    let mut slept = Duration::ZERO;
    while slept < total && running.load(Ordering::SeqCst) {
        std::thread::sleep(step);
        slept += step;
    }
}

impl Machine for GeminiMachine {
    fn kind(&self) -> MachineKind {
        MachineKind::GeminiPr
    }

    fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for GeminiMachine {
    fn drop(&mut self) {
        self.stop();
    }
}
