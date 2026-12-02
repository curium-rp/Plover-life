//! The window's side of the control center (`frontend::control`).
//!
//! Commands: `control_start`, `extensions_run`. Events:
//! - `settings:remote`: the console changed settings (`{zone: {key: value}}`)
//! - `dictionaries:remote`: the console changed that theory's stack or entries
//! - `settings:changed`: every setting, as after a save from the screens
//! - `control:problem`: something to show the user
//! - `extensions:changed`: the extensions' status (`ext` data, `websocket.md` §11)
//! - `extensions:ask`: `{ app, origin }` gave the right pairing code and waits
//!   for the user's answer (the window comes forward for it)

use std::path::Path;
use std::sync::Arc;

use plover_frontend::json::Object;
use plover_frontend::{control, Control, ControlListener, Input, Library, Store, Theory, Translator};
use tauri::{AppHandle, Emitter, Manager, State};

struct Screens {
    app: AppHandle,
    store: Arc<Store>,
}

impl ControlListener for Screens {
    fn settings(&self, patch: &str) {
        let _ = self.app.emit("settings:remote", patch.to_owned());
        let _ = self.app.emit("settings:changed", self.store.to_json());
        // If switched to headless (e.g. via console profile) while main is hidden in tray, free its WebView now.
        if self.store.value("app.startup", "app_mode").and_then(|v| v.as_str().map(str::to_owned)).as_deref() == Some("headless")
            && !crate::wants_main(&self.app)
            && self.app.get_webview_window("main").is_some_and(|w| !w.is_visible().unwrap_or(false))
        {
            crate::hide_main(&self.app);
        }
    }

    fn dictionaries(&self, theory: Theory) {
        let _ = self.app.emit("dictionaries:remote", theory.id());
    }

    fn problem(&self, message: &str) {
        let _ = self.app.emit("control:problem", message.to_owned());
    }

    fn quit(&self) {
        crate::quit_app(&self.app);
    }

    fn extensions(&self, status: &str) {
        let _ = self.app.emit("extensions:changed", status.to_owned());
    }

    fn pair_asked(&self, app: &str, origin: &str) {
        crate::show_main(&self.app);
        let _ = self.app.emit("extensions:ask", Object::new().str("app", app).str("origin", origin).build());
    }

    fn window(&self, show: bool) {
        if show {
            crate::show_main(&self.app);
        } else {
            crate::hide_main(&self.app);
        }
    }
}

/// After the input and engine exist.
pub fn setup(app: &AppHandle, userdata: &Path) {
    let store = app.state::<Arc<Store>>().inner().clone();
    let center = Arc::new(Control::hosted(
        store.clone(),
        app.state::<Arc<Translator>>().inner().clone(),
        app.state::<Arc<Library>>().inner().clone(),
        app.state::<Arc<Input>>().inner().clone(),
        userdata.to_owned(),
    ));
    center.add_listener(Arc::new(Screens { app: app.clone(), store }));
    if let Err(error) = control::remote::serve(&center, userdata) {
        // The app works without it: only the console's remote control doesn't.
        eprintln!("Remote control is off: {error}");
    }
    app.manage(center);
}

/// The screens have read the settings and are listening.
#[tauri::command(async)]
pub fn control_start(app: AppHandle, center: State<'_, Arc<Control>>) {
    center.start();
    let lifecycle = app.state::<crate::AppLifecycle>();
    lifecycle.set_main_ready(true);
    if let Some(nav) = lifecycle.take_pending_nav() {
        match nav {
            crate::PendingNav::EngineCommand(cmd) => {
                let _ = app.emit_to("main", "engine:command", cmd);
            }
            crate::PendingNav::TapeSettings => {
                let _ = app.emit_to("main", "tape:settings", ());
            }
        }
    }
}

/// `ext ...` for the Extensions screen: the reply's data, or why it failed.
#[tauri::command(async)]
pub fn extensions_run(center: State<'_, Arc<Control>>, args: Vec<String>) -> Result<String, String> {
    let words: Vec<String> = std::iter::once("ext".to_owned()).chain(args).collect();
    let reply = center.inner().execute(&words);
    if reply.code == control::FAILED { Err(reply.message) } else { Ok(reply.data) }
}
