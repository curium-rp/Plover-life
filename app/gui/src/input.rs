//! Steno input commands and events for the JS screens.
//!
//! Commands: `input_restart`, `input_status`,
//! `input_set_enabled`, `serial_ports`. Results are JSON strings built by
//! `frontend`'s view models. The machine and keymap come from the settings,
//! through the control center.
//!
//! Events (payload is a JSON string):
//! - `input:status`: connection changed (`InputStatus::to_json`)
//! - `input:keys`: the chord being held (`LiveKeys::to_json`)
//! - `input:stroke`: a finished stroke (`StrokeEvent::to_json`)

use std::sync::Arc;

use plover_frontend::input::serial_ports_json;
use plover_frontend::{Control, Hold, Input, InputListener, InputStatus, LiveKeys, StrokeEvent, Translator};
use tauri::{AppHandle, Emitter, Manager, State};

/// Forwards input events to the window.
struct WindowListener {
    app: AppHandle,
}

impl InputListener for WindowListener {
    fn status(&self, status: &InputStatus) {
        let _ = self.app.emit("input:status", status.to_json());
    }
    fn keys(&self, keys: &LiveKeys) {
        let _ = self.app.emit("input:keys", keys.to_json());
    }
    fn stroke(&self, stroke: &StrokeEvent) {
        let _ = self.app.emit("input:stroke", stroke.to_json());
    }
}

pub fn setup(app: &AppHandle) {
    let input = Arc::new(Input::new());
    input.add_listener(Arc::new(WindowListener { app: app.clone() }));
    // The translator is the second listener: strokes become typed text.
    crate::engine::setup(app, &input);
    app.manage(input);
}

// Stop and restart run off the UI thread: stopping a machine joins its threads.

#[tauri::command(async)]
pub fn input_restart(center: State<'_, Arc<Control>>, input: State<'_, Arc<Input>>) -> Result<String, String> {
    center.reconnect().map(|()| input.status().to_json())
}

#[tauri::command]
pub fn input_status(input: State<'_, Arc<Input>>) -> String {
    input.status().to_json()
}

/// Engine on/off: off stops typing output and lets keyboard keys type.
/// A resume stroke still works.
#[tauri::command]
pub fn input_set_enabled(input: State<'_, Arc<Input>>, translator: State<'_, Arc<Translator>>, on: bool) -> String {
    translator.set_enabled(on);
    input.status().to_json()
}

/// The recorders (`search-engine.md` §7.2): "strokes" records a stroke
/// without typing it, "keys" lets a keyboard machine's keys reach the
/// window, "normal" puts the machine back as the on/off setting says.
#[tauri::command]
pub fn input_hold(input: State<'_, Arc<Input>>, translator: State<'_, Arc<Translator>>, mode: String) -> Result<String, String> {
    let hold = match mode.as_str() {
        "strokes" => Hold::Strokes,
        "keys" => Hold::Keys,
        "normal" => Hold::Normal,
        _ => return Err(format!("Unknown hold: {mode}")),
    };
    translator.hold(hold);
    Ok(input.status().to_json())
}

#[tauri::command]
pub fn serial_ports() -> String {
    serial_ports_json()
}
