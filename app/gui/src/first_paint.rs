//! No white flash: a window is created hidden with the theme's background,
//! and shown when its screen has drawn (`ui/js/shell/appearance.js`).
//!
//! Command: `window_paint`.

use std::collections::HashSet;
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

/// The windows that have been shown.
#[derive(Default)]
pub struct Shown(Mutex<HashSet<String>>);

fn color(dark: bool) -> Color {
    if dark { DARK } else { LIGHT }
}

/// Builds the window hidden, in the saved theme's color.
pub fn build(app: &AppHandle, builder: WebviewWindowBuilder<'_, Wry, AppHandle>) -> tauri::Result<()> {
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
    std::thread::spawn(move || {
        std::thread::sleep(SHOW_ANYWAY);
        show_once(&window);
    });
    Ok(())
}

/// Only once, so a page reload doesn't bring back a window hidden to the tray.
fn show_once(window: &WebviewWindow) {
    let first = window.state::<Shown>().0.lock().unwrap().insert(window.label().to_owned());
    if first {
        let _ = window.show();
    }
}

/// The screen has drawn, or its theme changed.
#[tauri::command]
pub fn window_paint(window: WebviewWindow, dark: bool) -> Result<(), String> {
    show_once(&window);
    // After showing: this also paints the window at once.
    window.set_background_color(Some(color(dark))).map_err(|e| e.to_string())
}
