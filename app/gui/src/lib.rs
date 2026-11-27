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
use std::sync::Arc;
use std::time::Duration;

use plover_frontend::control::{remote, DONE};
use plover_frontend::typing::{self, Claim, Runner};
use plover_frontend::{desktop, find_dicts_folder, userdata_folder, DataLock, Store};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, WebviewWindowBuilder, WindowEvent};

/// Where the app's icon is, to quit it from.
const TRAY: &str = if cfg!(target_os = "macos") { "its icon in the menu bar" } else { "the tray" };

/// Brings the main window back, from the tray, the Dock or another program.
pub(crate) fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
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
fn already_running(userdata: &Path, runner: Runner) {
    if runner == Runner::App {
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
    let dicts = find_dicts_folder();
    let userdata = userdata_folder(dicts.as_deref());
    let _typing = match typing::claim(&userdata) {
        Ok(Claim::Ours(lock)) => Some(lock),
        Ok(Claim::Taken(runner)) => return already_running(&userdata, runner),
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
    plover_frontend::stock::on_start(&store.overlay(), dicts.as_deref());
    tauri::Builder::default()
        // Before any window exists: the screens read settings as they load.
        .manage(store)
        .manage(first_paint::Shown::default())
        .invoke_handler(tauri::generate_handler![
            first_paint::window_paint,
            set_always_on_top,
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
            // tauri.conf.json has "create": false: the saved theme colors it first.
            for config in &app.config().app.windows {
                first_paint::build(app.handle(), WebviewWindowBuilder::from_config(app.handle(), config)?)?;
            }
            plover_frontend::prepare_typing(); // here, on the main thread
            input::setup(app.handle());
            control::setup(app.handle(), &userdata);

            let show = MenuItem::with_id(app, "show", "Show", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &quit])?;

            let icon = app
                .default_window_icon()
                .cloned()
                .ok_or("missing default window icon")?;

            TrayIconBuilder::new()
                .icon(icon)
                .menu(&menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show_main(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            // Close hides the window instead of quitting. Quit is in the tray menu.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!())
        .expect("error while starting Plover-life")
        .run(|_app, _event| {
            // A click on the Dock icon brings the window back.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = _event {
                show_main(_app);
            }
        });
}
