//! GUI: Tauri window, tray icon, and the JS screens in `ui/`.
//!
//! TODO(wordlist): `ui/js/steno/english-wordlist-data.js` (5.1 MB) is vendored
//! as-is for now. Decide later: keep it out of git or load it from the bundle.
//! See Architecture.md §13, item 6.

mod control;
mod engine;
mod first_paint;
mod input;
mod library;
mod settings;
mod tape;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
#[cfg(target_os = "macos")]
use std::time::Instant;

use plover_frontend::control::{remote, DONE};
use plover_frontend::typing::{self, Claim, Runner};
use plover_frontend::{desktop, find_dicts_folder, userdata_folder, Control, DataLock, Store, Translator, WindowState};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WebviewWindowBuilder, WindowEvent};

/// Where the app's icon is, to quit it from.
const TRAY: &str = if cfg!(target_os = "macos") { "its icon in the menu bar" } else { "the tray" };

/// Navigation queued while lazily spawning the main WebView, drained in `control_start`.
#[derive(Clone)]
pub(crate) enum PendingNav {
    EngineCommand(String),
    TapeSettings,
}

/// Tracks explicit quit intent, lazy window creation, and queued navigation.
#[derive(Default)]
pub(crate) struct AppLifecycle {
    quitting: AtomicBool,
    creating_main: AtomicBool,
    want_main: AtomicBool,
    main_ready: AtomicBool,
    pending_nav: Mutex<Option<PendingNav>>,
    #[cfg(target_os = "macos")]
    last_tray_click: Mutex<Option<Instant>>,
}

impl AppLifecycle {
    pub(crate) fn set_pending_nav(&self, nav: PendingNav) {
        *self.pending_nav.lock().unwrap() = Some(nav);
    }

    pub(crate) fn take_pending_nav(&self) -> Option<PendingNav> {
        self.pending_nav.lock().unwrap().take()
    }

    pub(crate) fn set_main_ready(&self, ready: bool) {
        self.main_ready.store(ready, Ordering::Release);
    }

    pub(crate) fn is_main_ready(&self) -> bool {
        self.main_ready.load(Ordering::Acquire)
    }
}

pub(crate) fn wants_main(app: &AppHandle) -> bool {
    app.state::<AppLifecycle>().want_main.load(Ordering::Acquire)
}

/// Releases any transient UI recording hold when the main window hides or closes
/// so steno typing can never stay stranded in recording mode.
fn release_main_transient_state(app: &AppHandle) {
    if let Some(translator) = app.try_state::<Arc<Translator>>() {
        translator.hold(plover_frontend::Hold::Normal);
    }
}

fn setting_str(store: &Store, zone: &str, key: &str, default: &str) -> String {
    store.value(zone, key).and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_else(|| default.to_owned())
}

#[cfg(target_os = "macos")]
pub(crate) fn set_dock_regular(app: &AppHandle) {
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn set_dock_regular(_app: &AppHandle) {}

#[cfg(target_os = "macos")]
pub(crate) fn set_dock_accessory(app: &AppHandle) {
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn set_dock_accessory(_app: &AppHandle) {}

#[cfg(target_os = "macos")]
pub(crate) fn sync_dock(app: &AppHandle, excluding: Option<&str>) {
    let any_visible = app
        .webview_windows()
        .iter()
        .any(|(label, w)| excluding != Some(label.as_str()) && w.is_visible().unwrap_or(false));
    let policy = if any_visible {
        tauri::ActivationPolicy::Regular
    } else {
        tauri::ActivationPolicy::Accessory
    };
    let _ = app.set_activation_policy(policy);
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn sync_dock(_app: &AppHandle, _excluding: Option<&str>) {}

fn build_main_window(app: &AppHandle, show_on_ready: bool) -> tauri::Result<()> {
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .or_else(|| app.config().app.windows.first())
        .ok_or_else(|| tauri::Error::InvalidWebviewUrl("missing main window config"))?;
    let builder = WebviewWindowBuilder::from_config(app, config)?;
    first_paint::build(app, builder, show_on_ready)
}

pub(crate) fn update_window_state(app: &AppHandle, state: WindowState) {
    if let Some(center) = app.try_state::<Arc<Control>>() {
        center.set_window_state(state);
    }
}

/// Brings the main window back, from the tray, the Dock or another program.
/// In headless mode, spawns the main WebView on demand.
pub(crate) fn show_main(app: &AppHandle) {
    let lifecycle = app.state::<AppLifecycle>();
    lifecycle.want_main.store(true, Ordering::Release);
    set_dock_regular(app);
    if let Some(window) = app.get_webview_window("main") {
        first_paint::mark_shown(app, "main");
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        update_window_state(app, WindowState::Open);
        return;
    }
    if lifecycle.creating_main.swap(true, Ordering::AcqRel) {
        return;
    }
    lifecycle.set_main_ready(false);
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let result = build_main_window(&handle, true);
        let lifecycle = handle.state::<AppLifecycle>();
        lifecycle.creating_main.store(false, Ordering::Release);
        if let Err(err) = result {
            eprintln!("Could not open main window: {err}");
            sync_dock(&handle, None);
        } else if !lifecycle.want_main.load(Ordering::Acquire) {
            hide_main(&handle);
        }
    });
}

/// Shows the main window and delivers a Plover engine command (`LOOKUP`, `CONFIGURE`, ...).
pub(crate) fn show_main_with_command(app: &AppHandle, command: String) {
    if app.get_webview_window("main").is_some() && app.state::<AppLifecycle>().is_main_ready() {
        show_main(app);
        let _ = app.emit_to("main", "engine:command", command);
    } else {
        let name = command.split(':').next().unwrap_or("").to_uppercase();
        if name != "FOCUS" {
            app.state::<AppLifecycle>().set_pending_nav(PendingNav::EngineCommand(command));
        }
        show_main(app);
    }
}

/// Shows the main window and navigates to the Paper Tape settings screen.
pub(crate) fn show_main_for_tape_settings(app: &AppHandle) {
    if app.get_webview_window("main").is_some() && app.state::<AppLifecycle>().is_main_ready() {
        show_main(app);
        let _ = app.emit_to("main", "tape:settings", ());
    } else {
        app.state::<AppLifecycle>().set_pending_nav(PendingNav::TapeSettings);
        show_main(app);
    }
}

/// Hides the main window to the tray, or destroys its WebView in headless mode.
pub(crate) fn hide_main(app: &AppHandle) {
    let lifecycle = app.state::<AppLifecycle>();
    lifecycle.want_main.store(false, Ordering::Release);
    release_main_transient_state(app);
    let mode = setting_str(app.state::<Arc<Store>>().inner(), "app.startup", "app_mode", "gui");
    if let Some(window) = app.get_webview_window("main") {
        if mode == "headless" {
            lifecycle.set_main_ready(false);
            update_window_state(app, WindowState::TrayHeadless);
            let _ = window.destroy();
        } else {
            let _ = window.hide();
            update_window_state(app, WindowState::TrayGui);
            sync_dock(app, Some("main"));
        }
    }
}

/// Exits the app cleanly (from tray Quit, close button Quit, console `stop`, or `{PLOVER:QUIT}`).
pub(crate) fn quit_app(app: &AppHandle) {
    if !app.state::<AppLifecycle>().quitting.swap(true, Ordering::AcqRel) {
        app.exit(0);
    }
}

fn handle_tray_event(app: &AppHandle, event: TrayIconEvent) {
    let click_mode = setting_str(app.state::<Arc<Store>>().inner(), "app.startup", "tray_click", "double");
    match click_mode.as_str() {
        "single" => {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(app);
            }
        }
        _ => {
            #[cfg(not(target_os = "macos"))]
            if let TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } = event {
                show_main(app);
            }
            #[cfg(target_os = "macos")]
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let lifecycle = app.state::<AppLifecycle>();
                let mut last = lifecycle.last_tray_click.lock().unwrap();
                let now = Instant::now();
                if last.is_some_and(|prev| now.duration_since(prev) <= Duration::from_millis(500)) {
                    *last = None;
                    drop(last);
                    show_main(app);
                } else {
                    *last = Some(now);
                }
            }
        }
    }
}

/// Keep the main window above other windows (status bar pin button).
#[tauri::command]
fn set_always_on_top(app: AppHandle, on: bool) -> Result<(), String> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "main window not found".to_string())?;
    window.set_always_on_top(on).map_err(|e| e.to_string())
}

/// Runs the user's answer from the Close button "Ask" dialog (`"tray"` or `"quit"`).
#[tauri::command]
fn window_close_choice(app: AppHandle, action: String) -> Result<(), String> {
    match action.as_str() {
        "tray" => {
            hide_main(&app);
            Ok(())
        }
        "quit" => {
            quit_app(&app);
            Ok(())
        }
        _ => Err(format!("Unknown close action: {action}")),
    }
}

/// Opens the project's GitHub or Releases page in the OS default browser.
#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    if !url.starts_with("https://github.com/curium-rp/Plover-life") {
        return Err("URL is outside the allowed repository.".into());
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("cmd")
            .args(["/C", "start", "", &url])
            .creation_flags(0x0800_0000)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Could not open URL: {e}"))
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&url)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Could not open URL: {e}"))
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(&url)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Could not open URL: {e}"))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        Err("Opening URLs is not supported on this platform.".into())
    }
}

/// The app doesn't open beside another that types.
fn already_running(userdata: &Path, runner: Runner, force_tray: bool) {
    if runner == Runner::App {
        if force_tray {
            eprintln!("Plover-life is already running.");
            return;
        }
        desktop::let_others_take_focus();
        let shown = remote::send(userdata, &["show".to_owned()], Duration::from_secs(5), || false);
        if matches!(&shown, Ok(Some(reply)) if reply.code == DONE) {
            eprintln!("Plover-life is already running. Its window was shown.");
            return;
        }
    }
    let silent = format!("Plover-life is already running and doesn't answer.\n\nQuit it from {TRAY}, or end plover-life {}.", desktop::END_IT);
    let message = match runner {
        Runner::Headless => {
            "A console is typing steno, so the app didn't open.\n\n\
             Close that console, or run:\n\
             plover-life console stop\n\n\
             Then open the app again."
        }
        _ => silent.as_str(),
    };
    eprintln!("{message}");
    desktop::notice(message);
}

/// Start the app: tray icon, main window, and close-to-tray behaviour.
pub fn run() {
    run_with_options(false);
}

/// Start the app. When `force_tray` is true (`plover-life --tray`, e.g. handed off
/// from `plover-life console`), starts quietly in the tray respecting `app_mode`.
pub fn run_with_options(force_tray: bool) {
    let dicts = find_dicts_folder();
    let userdata = userdata_folder(dicts.as_deref());
    let _typing = match typing::claim(&userdata) {
        Ok(Claim::Ours(lock)) => Some(lock),
        Ok(Claim::Taken(runner)) => return already_running(&userdata, runner, force_tray),
        // As with the settings lock: the app still starts.
        Err(error) => {
            eprintln!("{error}");
            None
        }
    };
    // Held while the app runs, so a console sends its changes here.
    let _lock = DataLock::share(&userdata);
    let store = Arc::new(Store::open(&userdata));
    // The stock dictionaries, before any loads (git-history.md §7.3).
    plover_frontend::stock::on_start(&store, dicts.as_deref());
    tauri::Builder::default()
        // Before any window exists: the screens read settings as they load.
        .manage(store)
        .manage(first_paint::Shown::default())
        .manage(AppLifecycle::default())
        .invoke_handler(tauri::generate_handler![
            first_paint::window_paint,
            set_always_on_top,
            window_close_choice,
            open_url,
            control::control_start,
            control::extensions_run,
            input::input_restart,
            input::input_status,
            input::input_set_enabled,
            input::input_hold,
            input::serial_ports,
            engine::engine_reload,
            engine::engine_status,
            engine::engine_search,
            engine::engine_writes,
            engine::engine_word,
            engine::engine_shadows,
            engine::engine_search_advanced,
            engine::engine_release_search,
            settings::settings_get_all,
            settings::settings_save,
            settings::settings_import,
            library::dict_list,
            library::dict_set_stack,
            library::dict_add_file,
            library::dict_create,
            library::dict_duplicate,
            library::dict_rename,
            library::dict_reveal,
            library::dict_entries,
            library::dict_clear_cache,
            library::dict_edit,
            library::dict_history,
            library::dict_history_all,
            library::dict_reset_entry,
            library::dict_undo,
            library::dict_revert,
            library::dict_revert_many,
            library::dict_revert_group,
            library::dict_reset_entries,
            library::dict_change_everywhere,
            library::dict_go_back,
            library::dict_cleanup,
            library::dict_squash,
            library::dict_removed,
            library::dict_forget,
            library::dict_backups,
            library::dict_backup_restore,
            library::dict_restore,
            library::dict_keep,
            library::dict_updates,
            library::stock_decide,
            library::stock_diff,
            library::dict_export,
            library::dict_tables,
            library::dict_set_tables,
            tape::tape_open,
            tape::tape_set_on_top,
            tape::tape_settings,
            tape::tape_fit,
            tape::tape_hide,
            tape::tape_keep_size,
        ])
        .setup(move |app| {
            plover_frontend::prepare_typing(); // here, on the main thread
            input::setup(app.handle());
            control::setup(app.handle(), &userdata);

            let store_ref = app.state::<Arc<Store>>();
            let configured_startup = setting_str(store_ref.inner(), "app.startup", "startup_behavior", "open_gui");
            let app_mode = setting_str(store_ref.inner(), "app.startup", "app_mode", "gui");
            let startup = if force_tray {
                if app_mode == "headless" || configured_startup == "tray_headless" {
                    "tray_headless".to_owned()
                } else {
                    "tray_gui".to_owned()
                }
            } else {
                configured_startup
            };
            match startup.as_str() {
                "tray_headless" => {
                    app.state::<AppLifecycle>().want_main.store(false, Ordering::Release);
                    update_window_state(app.handle(), WindowState::TrayHeadless);
                    set_dock_accessory(app.handle());
                    // No WebView on launch: start the engine, machine, and remote control immediately.
                    let center = app.state::<Arc<Control>>().inner().clone();
                    if std::thread::Builder::new().name("control-start".into()).spawn(move || center.start()).is_err() {
                        app.state::<Arc<Control>>().start();
                    }
                }
                "tray_gui" => {
                    app.state::<AppLifecycle>().want_main.store(false, Ordering::Release);
                    update_window_state(app.handle(), WindowState::TrayGui);
                    set_dock_accessory(app.handle());
                    build_main_window(app.handle(), false)?;
                }
                _ => {
                    app.state::<AppLifecycle>().want_main.store(true, Ordering::Release);
                    update_window_state(app.handle(), WindowState::Open);
                    // tauri.conf.json has "create": false: the saved theme colors it first.
                    build_main_window(app.handle(), true)?;
                }
            }

            let show = MenuItem::with_id(app, "show", "Show", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &quit])?;

            let icon = app
                .default_window_icon()
                .cloned()
                .ok_or("missing default window icon")?;

            TrayIconBuilder::new()
                .tooltip("Plover-life")
                .icon(icon)
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show_main(app),
                    "quit" => quit_app(app),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| handle_tray_event(tray.app_handle(), event))
                .build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                let app = window.app_handle();
                if app.state::<AppLifecycle>().quitting.load(Ordering::Acquire) {
                    return;
                }
                if window.label() == "tape" {
                    api.prevent_close();
                    let _ = window.hide();
                    sync_dock(app, Some("tape"));
                    return;
                }
                if window.label() == "main" {
                    let store = app.state::<Arc<Store>>();
                    let close_action = setting_str(store.inner(), "app.startup", "close_action", "ask");
                    if close_action == "quit" {
                        api.prevent_close();
                        quit_app(app);
                        return;
                    }
                    let lifecycle = app.state::<AppLifecycle>();
                    if close_action == "ask" {
                        api.prevent_close();
                        if lifecycle.is_main_ready() {
                            let _ = app.emit_to("main", "window:close-ask", ());
                        } else {
                            hide_main(app);
                        }
                        return;
                    }
                    lifecycle.want_main.store(false, Ordering::Release);
                    release_main_transient_state(app);
                    let app_mode = setting_str(store.inner(), "app.startup", "app_mode", "gui");
                    if app_mode == "headless" {
                        lifecycle.set_main_ready(false);
                        update_window_state(app, WindowState::TrayHeadless);
                        // Allow the main WebView to close and free memory; ExitRequested keeps the tray app alive.
                        return;
                    }
                    api.prevent_close();
                    let _ = window.hide();
                    update_window_state(app, WindowState::TrayGui);
                    sync_dock(app, Some("main"));
                }
            }
            WindowEvent::Destroyed => {
                let app = window.app_handle();
                first_paint::forget(app, window.label());
                if window.label() == "main" {
                    let lifecycle = app.state::<AppLifecycle>();
                    lifecycle.set_main_ready(false);
                    release_main_transient_state(app);
                    if !lifecycle.quitting.load(Ordering::Acquire) {
                        lifecycle.want_main.store(false, Ordering::Release);
                        update_window_state(app, WindowState::TrayHeadless);
                    }
                    if let Some(translator) = app.try_state::<Arc<Translator>>() {
                        translator.release_search();
                    }
                }
                sync_dock(app, Some(window.label()));
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("error while starting Plover-life")
        .run(|app, event| match event {
            tauri::RunEvent::ExitRequested { code, api, .. } => {
                if code.is_none() && !app.state::<AppLifecycle>().quitting.load(Ordering::Acquire) {
                    api.prevent_exit();
                }
            }
            tauri::RunEvent::Exit => {
                if let Some(center) = app.try_state::<Arc<Control>>() {
                    center.shut_down();
                }
            }
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => {
                show_main(app);
            }
            _ => {}
        });
}
