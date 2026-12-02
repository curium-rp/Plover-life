//! Settings commands for the JS screens (`ui/js/core/settings-store.js`).
//!
//! Commands: `settings_get_all`, `settings_save`, `settings_import`.
//! Event `settings:changed` has `settings_get_all`'s payload, so the paper
//! tape window follows the main one. A save from the tape window (its ⚙ menu)
//! also goes to the main window as `settings:remote`, so its screens follow.

use std::sync::Arc;

use plover_frontend::{Control, Store};
use tauri::{AppHandle, Emitter, State, Window};

#[tauri::command]
pub fn settings_get_all(store: State<'_, Arc<Store>>) -> String {
    store.to_json()
}

/// `{zone: {key: value}}`, saved all or nothing. Sync, so saves stay in the
/// order the screens made them.
#[tauri::command]
pub fn settings_save(app: AppHandle, window: Window, center: State<'_, Arc<Control>>, store: State<'_, Arc<Store>>, patch: String) -> Result<(), String> {
    center.save(&patch)?;
    if window.label() != "main" {
        let _ = app.emit_to("main", "settings:remote", patch);
    }
    let _ = app.emit("settings:changed", store.to_json());
    Ok(())
}

/// The one-time move from localStorage. Returns the settings afterwards.
#[tauri::command]
pub fn settings_import(center: State<'_, Arc<Control>>, store: State<'_, Arc<Store>>, patch: String) -> Result<String, String> {
    center.import(&patch)?;
    Ok(store.to_json())
}
