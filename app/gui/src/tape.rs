//! The paper tape: its own small window (`ui/tape.html`) that lists every
//! stroke in steno-order columns next to what it wrote. It listens to
//! `engine:translated` like the main window does. It has no frame: its own
//! top bar has the pin, a place to drag it by and ✕ (`tape_hide`).

use std::sync::Arc;

use plover_frontend::reader::Value;
use plover_frontend::Store;
use tauri::{AppHandle, LogicalSize, Manager, State, WebviewUrl, WebviewWindowBuilder};

const LABEL: &str = "tape";
/// The first size, and the smallest it goes while it shows the output.
const WIDTH: f64 = 350.0;
const HEIGHT: f64 = 360.0;
const MIN_WIDTH: f64 = 260.0;
const MIN_HEIGHT: f64 = 160.0;

/// The size the user left the tape at (`app.tape.size`), or the first size.
/// The width is the one with the output showing; keys only fits its own.
fn kept_size(store: &Store) -> (f64, f64) {
    let size = store.value("app.tape", "size");
    let get = |name: &str| match size.as_ref().and_then(|s| s.get(name)) {
        Some(Value::Number(n)) => n.parse::<f64>().ok(),
        _ => None,
    };
    (get("width").unwrap_or(WIDTH).clamp(MIN_WIDTH, 4000.0), get("height").unwrap_or(HEIGHT).clamp(MIN_HEIGHT, 4000.0))
}

/// Opens the paper tape window, or brings it back if it is already open
/// (closing it only hides it, so the tape keeps its lines).
///
/// Async: on Windows, building a window from a sync command can deadlock.
#[tauri::command]
pub async fn tape_open(app: AppHandle, store: State<'_, Arc<Store>>) -> Result<(), String> {
    crate::set_dock_regular(&app);
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.unminimize();
        window.show().map_err(|e| e.to_string())?;
        return window.set_focus().map_err(|e| e.to_string());
    }
    let (width, height) = kept_size(&store);
    let builder = WebviewWindowBuilder::new(&app, LABEL, WebviewUrl::App("tape.html".into()))
        .title("Paper Tape")
        .decorations(false)
        .inner_size(width, height)
        .min_inner_size(MIN_WIDTH, MIN_HEIGHT);
    crate::first_paint::build(&app, builder, true).map_err(|e| e.to_string())
}

/// The tape's ⚙ menu > More tape settings: the main window, on its Paper Tape screen.
#[tauri::command]
pub fn tape_settings(app: AppHandle) {
    crate::show_main_for_tape_settings(&app);
}

/// Settings > Paper tape > Show output off: the window is just as wide as
/// the keys and the pin (`width`, as the page measured it) and stays so.
/// Back on: the width the user left it at, and free to resize again.
#[tauri::command]
pub fn tape_fit(app: AppHandle, store: State<'_, Arc<Store>>, keys_only: bool, width: f64) -> Result<(), String> {
    let window = app.get_webview_window(LABEL).ok_or_else(|| "paper tape window not found".to_string())?;
    let err = |e: tauri::Error| e.to_string();
    let height = window.inner_size().map_err(err)?.to_logical::<f64>(window.scale_factor().map_err(err)?).height;
    if keys_only {
        let width = width.clamp(120.0, 1000.0);
        // Free the old limits first: growing past the old max, or shrinking
        // below the old min, would otherwise be held back.
        window.set_max_size(None::<LogicalSize<f64>>).map_err(err)?;
        window.set_min_size(Some(LogicalSize::new(120.0, MIN_HEIGHT))).map_err(err)?;
        window.set_size(LogicalSize::new(width, height)).map_err(err)?;
        window.set_min_size(Some(LogicalSize::new(width, MIN_HEIGHT))).map_err(err)?;
        window.set_max_size(Some(LogicalSize::new(width, 100_000.0))).map_err(err)
    } else {
        window.set_max_size(None::<LogicalSize<f64>>).map_err(err)?;
        window.set_min_size(Some(LogicalSize::new(MIN_WIDTH, MIN_HEIGHT))).map_err(err)?;
        window.set_size(LogicalSize::new(kept_size(&store).0, height)).map_err(err)
    }
}

/// After the user resizes the tape: keeps its size for next time
/// (`app.tape.size`). Keys only keeps just the height; its width is fitted.
/// Saved quietly: no other window needs to follow it.
#[tauri::command]
pub fn tape_keep_size(app: AppHandle, store: State<'_, Arc<Store>>, keys_only: bool) -> Result<(), String> {
    let window = app.get_webview_window(LABEL).ok_or_else(|| "paper tape window not found".to_string())?;
    let err = |e: tauri::Error| e.to_string();
    let size = window.inner_size().map_err(err)?.to_logical::<f64>(window.scale_factor().map_err(err)?);
    let width = if keys_only { kept_size(&store).0 } else { size.width };
    store.save(&format!(r#"{{"app.tape":{{"size":{{"width":{},"height":{}}}}}}}"#, width.round(), size.height.round()))
}

/// The tape's ✕: hides it, so it keeps its lines (like closing the main window).
#[tauri::command]
pub fn tape_hide(app: AppHandle) -> Result<(), String> {
    let window = app.get_webview_window(LABEL).ok_or_else(|| "paper tape window not found".to_string())?;
    window.hide().map_err(|e| e.to_string())?;
    crate::sync_dock(&app, Some(LABEL));
    Ok(())
}

/// The tape's pin button: keep the tape above other windows.
#[tauri::command]
pub fn tape_set_on_top(app: AppHandle, on: bool) -> Result<(), String> {
    let window = app.get_webview_window(LABEL).ok_or_else(|| "paper tape window not found".to_string())?;
    window.set_always_on_top(on).map_err(|e| e.to_string())
}
