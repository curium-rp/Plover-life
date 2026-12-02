//! No white flash: a window is created hidden with the theme's background,
//! and shown when its screen has drawn (`ui/js/shell/appearance.js`).
//!
//! Command: `window_paint`.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use plover_frontend::Store;
use tauri::window::Color;
use tauri::{AppHandle, Manager, Theme, WebviewWindow, WebviewWindowBuilder, Wry};

// `--bg` in ui/style.css.
const DARK: Color = Color(0x09, 0x09, 0x0b, 0xff);
const LIGHT: Color = Color(0xf4, 0xf4, 0xf5, 0xff);

/// Like pywebview's `debug=True`: opens the WebView inspector with every
/// window. F12, Ctrl+Shift+I and right-click > Inspect work either way.
#[cfg(debug_assertions)]
const DEBUG: bool = false;

/// A screen that failed still gets its window.
const SHOW_ANYWAY: Duration = Duration::from_secs(3);

#[derive(Default)]
struct ShownState {
    shown: HashSet<String>,
    generations: HashMap<String, u64>,
}

/// The windows that have been shown, with per-label generations so a stale
/// fallback timer from a destroyed headless window cannot affect a new one.
#[derive(Default)]
pub struct Shown(Mutex<ShownState>);

fn color(dark: bool) -> Color {
    if dark { DARK } else { LIGHT }
}

/// Builds the window hidden, in the saved theme's color.
/// When `show_on_ready` is false (e.g. "Tray with GUI" startup), the window
/// paints its background without popping up until explicitly shown.
pub fn build(app: &AppHandle, builder: WebviewWindowBuilder<'_, Wry, AppHandle>, show_on_ready: bool) -> tauri::Result<()> {
    let saved = app.state::<Arc<Store>>().value("app.theme", "theme");
    let theme = saved.as_ref().and_then(|value| value.as_str()).unwrap_or("dark");
    // Given to the builder too: WebView2 is white until it has a color.
    #[cfg(target_os = "windows")]
    let builder = match std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        Some(local) => builder.data_directory(std::path::PathBuf::from(local).join("Plover-life").join("webview")),
        None => builder,
    };
    let window = builder.visible(false).background_color(color(theme != "light")).build()?;
    if theme == "system" {
        window.set_background_color(Some(color(window.theme()? == Theme::Dark)))?;
    }
    #[cfg(debug_assertions)]
    if DEBUG {
        window.open_devtools();
    }
    let generation = {
        let shown = app.state::<Shown>();
        let mut state = shown.0.lock().unwrap();
        let entry = state.generations.entry(window.label().to_owned()).or_insert(0);
        *entry = entry.wrapping_add(1);
        *entry
    };
    if show_on_ready {
        std::thread::spawn(move || {
            std::thread::sleep(SHOW_ANYWAY);
            show_once(&window, Some(generation));
        });
    } else {
        mark_shown(app, window.label());
    }
    Ok(())
}

/// Marks a window as already shown so `window_paint` won't pop it up.
pub fn mark_shown(app: &AppHandle, label: &str) {
    app.state::<Shown>().0.lock().unwrap().shown.insert(label.to_owned());
}

/// Clears a destroyed window's label so rebuilding it later shows on first paint.
pub fn forget(app: &AppHandle, label: &str) {
    let shown = app.state::<Shown>();
    let mut state = shown.0.lock().unwrap();
    state.shown.remove(label);
    let entry = state.generations.entry(label.to_owned()).or_insert(0);
    *entry = entry.wrapping_add(1);
}

/// Only once, so a page reload doesn't bring back a window hidden to the tray.
fn show_once(window: &WebviewWindow, expected_gen: Option<u64>) {
    let label = window.label();
    if label == "main" && !crate::wants_main(window.app_handle()) {
        return;
    }
    let first = {
        let shown = window.state::<Shown>();
        let mut state = shown.0.lock().unwrap();
        if let Some(expected) = expected_gen
            && state.generations.get(label).copied() != Some(expected)
        {
            return;
        }
        state.shown.insert(label.to_owned())
    };
    if first {
        let _ = window.show();
        let _ = window.set_focus();
        if label == "main" {
            crate::update_window_state(window.app_handle(), plover_frontend::WindowState::Open);
        }
    }
}

/// The screen has drawn, or its theme changed.
#[tauri::command]
pub fn window_paint(window: WebviewWindow, dark: bool) -> Result<(), String> {
    show_once(&window, None);
    // After showing: this also paints the window at once.
    window.set_background_color(Some(color(dark))).map_err(|e| e.to_string())
}
