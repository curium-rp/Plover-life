//! Plover HID: steno keyboards that speak raw HID.
//!
//! Ported from FalcoType (app/logic/plover_hid.py and
//! native_api/native/plover_hid_win.c), which follows Plover's
//! plover/machine/plover_hid.py. The device has a vendor collection (usage
//! page 0xFF50, usage 0x4C56 "LV") that sends report 0x50 ("P") with an
//! 8-byte big-endian bitfield, 1 = pressed, bit 63 first in [`KEY_CHART`]
//! order. The keyboard streams its live key state, so chording happens here:
//! the stroke is every key seen down until all keys are up.
//!
//! The device list is scanned every second; each device has its own reader
//! thread, and the halves of a split keyboard share one chord.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use plover_backend::keymap::machine_key_position;
use plover_backend::PosSet;

use crate::chord::Chord;
use crate::gemini::sleep_while;
use crate::machine::{Connection, Machine, MachineEvent, MachineKind, MachineState, Sink};
use crate::sys::hid::{self as os, HidDevice, HidDeviceInfo};

pub const USAGE_PAGE: u16 = 0xFF50;
pub const USAGE: u16 = 0x4C56;
pub const REPORT_ID: u8 = 0x50;

/// The 64 bits of a report, in order. X1-X26 are macro keys and never chord.
pub const KEY_CHART: [&str; 64] = [
    "S1-", "T-", "K-", "P-", "W-", "H-", "R-", "A-",
    "O-", "*1", "-E", "-U", "-F", "-R", "-P", "-B",
    "-L", "-G", "-T", "-S", "-D", "-Z", "#1", "S2-",
    "*2", "*3", "*4", "#2", "#3", "#4", "#5", "#6",
    "#7", "#8", "#9", "#A", "#B", "#C", "X1", "X2",
    "X3", "X4", "X5", "X6", "X7", "X8", "X9", "X10",
    "X11", "X12", "X13", "X14", "X15", "X16", "X17", "X18",
    "X19", "X20", "X21", "X22", "X23", "X24", "X25", "X26",
];

/// The pressed keys of one report (ID byte first), in chart order. Another
/// report ID or a short report gives `None`.
pub fn parse_report(report: &[u8]) -> Option<Vec<&'static str>> {
    if report.len() < 9 || report[0] != REPORT_ID {
        return None;
    }
    let keys = KEY_CHART
        .iter()
        .enumerate()
        .filter(|(bit, key)| report[1 + (bit >> 3)] & (0x80 >> (bit & 7)) != 0 && !key.starts_with('X'))
        .map(|(_, key)| *key)
        .collect();
    Some(keys)
}

pub fn report_positions(report: &[u8]) -> Option<PosSet> {
    parse_report(report).map(|keys| keys.iter().filter_map(|k| machine_key_position(k)).collect())
}

/// A device's identity across launches (`vendor:product:name`), as FalcoType's
/// `ploverHidDeviceKey`. Both halves of a split keyboard share it.
pub fn device_key(info: &HidDeviceInfo) -> String {
    format!("{}:{}:{}", info.vendor_id, info.product_id, info.product)
}

pub fn list_devices() -> Vec<HidDeviceInfo> {
    os::scan()
}

const SCAN_INTERVAL: Duration = Duration::from_secs(1);
const READ_TIMEOUT_MS: u32 = 200;
/// A device that will not open waits this long before the next try.
const OPEN_RETRY: Duration = Duration::from_secs(2);

struct Open {
    name: String,
    thread: JoinHandle<()>,
}

struct Shared {
    running: AtomicBool,
    sink: Sink,
    chord: Mutex<ChordState>,
    devices: Mutex<HashMap<String, Open>>,
    /// Reader threads whose device left; joined on stop.
    ended: Mutex<Vec<JoinHandle<()>>>,
    /// path -> (when to try again, why it failed)
    failed: Mutex<HashMap<String, (Instant, String)>>,
    last_state: Mutex<Option<MachineState>>,
}

struct ChordState {
    chord: Chord<String>,
    shown: PosSet,
    /// The last `Held` sent.
    held: PosSet,
}

impl Shared {
    fn running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Sends the connection state when it changed.
    fn send_state(&self) {
        let mut names: Vec<String> = self.devices.lock().unwrap().values().map(|d| d.name.clone()).collect();
        names.sort();
        let error = self.failed.lock().unwrap().values().next().map(|(_, e)| e.clone()).unwrap_or_default();
        let state = if !self.running() {
            MachineState::new(Connection::Stopped, "")
        } else if names.is_empty() {
            let mut s = MachineState::failed(if error.is_empty() { "No Plover HID keyboard found. Plug one in.".to_string() } else { error });
            s.connection = Connection::Disconnected;
            s
        } else {
            let mut s = MachineState::new(Connection::Connected, names.join(", "));
            s.devices = names;
            s.error = error;
            s
        };
        let mut last = self.last_state.lock().unwrap();
        if last.as_ref() != Some(&state) {
            *last = Some(state.clone());
            drop(last);
            (self.sink)(MachineEvent::State(state));
        }
    }

    fn report(&self, path: &str, keys: PosSet) {
        let mut events = Vec::with_capacity(3);
        {
            let mut state = self.chord.lock().unwrap();
            let stroke = state.chord.report(path.to_string(), keys);
            push_held(&mut state, &mut events);
            if let Some(stroke) = stroke {
                state.shown = PosSet::EMPTY;
                events.push(MachineEvent::Keys(PosSet::EMPTY));
                events.push(MachineEvent::Stroke(stroke));
            } else {
                push_keys(&mut state, &mut events);
            }
        }
        // Send after releasing `self.chord` so sink callbacks cannot deadlock
        // with `Input::reset_chord` (which holds `Input::running` -> `self.chord`).
        for event in events {
            (self.sink)(event);
        }
    }

    fn forget(&self, path: &str) {
        let mut events = Vec::with_capacity(2);
        {
            let mut state = self.chord.lock().unwrap();
            state.chord.forget(&path.to_string());
            push_held(&mut state, &mut events);
            push_keys(&mut state, &mut events);
        }
        for event in events {
            (self.sink)(event);
        }
    }
}

/// The keys held now, sent only when they changed.
fn push_held(state: &mut ChordState, events: &mut Vec<MachineEvent>) {
    let held = state.chord.held();
    if held != state.held {
        state.held = held;
        events.push(MachineEvent::Held(held));
    }
}

/// The open chord's keys, sent only when they changed (a held chord repeats its report).
fn push_keys(state: &mut ChordState, events: &mut Vec<MachineEvent>) {
    let pressed = state.chord.pressed();
    if pressed != state.shown {
        state.shown = pressed;
        events.push(MachineEvent::Keys(pressed));
    }
}

pub struct HidMachine {
    shared: Arc<Shared>,
    scanner: Option<JoinHandle<()>>,
}

impl HidMachine {
    pub fn start(sink: Sink) -> Result<HidMachine, String> {
        os::available()?;
        let shared = Arc::new(Shared {
            running: AtomicBool::new(true),
            sink,
            chord: Mutex::new(ChordState { chord: Chord::new(), shown: PosSet::EMPTY, held: PosSet::EMPTY }),
            devices: Mutex::new(HashMap::new()),
            ended: Mutex::new(Vec::new()),
            failed: Mutex::new(HashMap::new()),
            last_state: Mutex::new(None),
        });
        (shared.sink)(MachineEvent::State(MachineState::new(Connection::Connecting, "Looking for Plover HID keyboards")));
        let scan = shared.clone();
        let scanner = std::thread::Builder::new()
            .name("plover-hid-scan".into())
            .spawn(move || {
                while scan.running() {
                    scan_once(&scan);
                    sleep_while(&scan.running, SCAN_INTERVAL);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(HidMachine { shared, scanner: Some(scanner) })
    }
}

fn scan_once(shared: &Arc<Shared>) {
    let found = os::scan();
    let now = Instant::now();
    // Reader threads whose device left are done; join them.
    let ended: Vec<JoinHandle<()>> = {
        let mut ended = shared.ended.lock().unwrap();
        let (done, live): (Vec<_>, Vec<_>) = ended.drain(..).partition(|t| t.is_finished());
        *ended = live;
        done
    };
    for thread in ended {
        let _ = thread.join();
    }
    for info in &found {
        if !shared.running() {
            return;
        }
        if shared.devices.lock().unwrap().contains_key(&info.path) {
            continue;
        }
        if shared.failed.lock().unwrap().get(&info.path).is_some_and(|(at, _)| now < *at) {
            continue;
        }
        match HidDevice::open(&info.path) {
            Ok(device) => {
                shared.failed.lock().unwrap().remove(&info.path);
                let reader = shared.clone();
                let path = info.path.clone();
                let thread = std::thread::Builder::new()
                    .name("plover-hid-read".into())
                    .spawn(move || read_loop(&reader, &path, device));
                match thread {
                    Ok(thread) => {
                        let name = if info.product.is_empty() { "Plover HID keyboard".to_string() } else { info.product.clone() };
                        shared.devices.lock().unwrap().insert(info.path.clone(), Open { name, thread });
                    }
                    Err(err) => {
                        shared.failed.lock().unwrap().insert(info.path.clone(), (now + OPEN_RETRY, err.to_string()));
                    }
                }
            }
            Err(err) => {
                let name = if info.product.is_empty() { "the device" } else { info.product.as_str() };
                shared.failed.lock().unwrap().insert(info.path.clone(), (now + OPEN_RETRY, format!("Could not open {name}: {err}")));
            }
        }
    }
    // A device no longer listed starts over when it comes back.
    shared.failed.lock().unwrap().retain(|path, _| found.iter().any(|f| &f.path == path));
    shared.send_state();
}

fn read_loop(shared: &Arc<Shared>, path: &str, mut device: HidDevice) {
    let mut buf = [0u8; 256];
    while shared.running() {
        match device.read(&mut buf, READ_TIMEOUT_MS) {
            Ok(0) => {}
            Ok(n) => {
                if let Some(keys) = report_positions(&buf[..n]) {
                    shared.report(path, keys);
                }
            }
            Err(_) => break, // gone; the scanner reopens it when it is back
        }
    }
    drop(device);
    shared.forget(path);
    // Leave the list now so the status bar shows it at once.
    if let Some(open) = shared.devices.lock().unwrap().remove(path) {
        shared.ended.lock().unwrap().push(open.thread);
    }
    if shared.running() {
        shared.send_state();
    }
}

impl Machine for HidMachine {
    fn kind(&self) -> MachineKind {
        MachineKind::PloverHid
    }

    fn stop(&mut self) {
        self.shared.running.store(false, Ordering::SeqCst);
        if let Some(scanner) = self.scanner.take() {
            let _ = scanner.join();
        }
        let mut readers: Vec<JoinHandle<()>> = self.shared.devices.lock().unwrap().drain().map(|(_, d)| d.thread).collect();
        readers.append(&mut self.shared.ended.lock().unwrap());
        for thread in readers {
            let _ = thread.join();
        }
        self.shared.chord.lock().unwrap().chord.clear();
    }

    fn reset_chord(&self) {
        let mut events = Vec::with_capacity(2);
        {
            let mut state = self.shared.chord.lock().unwrap();
            state.chord.reset();
            push_held(&mut state, &mut events);
            push_keys(&mut state, &mut events);
        }
        for event in events {
            (self.shared.sink)(event);
        }
    }
}

impl Drop for HidMachine {
    fn drop(&mut self) {
        self.stop();
    }
}
