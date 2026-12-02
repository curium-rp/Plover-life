//! Translator commands and events for the JS screens.
//!
//! Commands: `engine_reload`, `engine_status`,
//! `engine_search`, `engine_search_advanced`, `engine_writes`, `engine_word`, `engine_shadows`. The theory and options come from the settings, through
//! the control center. Engine on/off is
//! `input_set_enabled` (in `input.rs`), since it also changes key capture.
//!
//! Events (payload is a JSON string):
//! - `engine:status`: dictionaries loading/ready/failed, output on/off (`EngineStatus::to_json`)
//! - `engine:translated`: what a stroke wrote (`Translated::to_json`)
//! - `engine:command`: a Plover command for the window (`"LOOKUP"`, `"CONFIGURE"`...)

use std::sync::Arc;

use plover_frontend::{EngineStatus, Library, QueryMode, Store, Translated, Translator, TranslatorListener};
use tauri::{AppHandle, Emitter, Manager, State};

/// Forwards translator events to the window, and runs the commands that
/// need the window itself.
pub struct WindowListener {
    pub app: AppHandle,
}

impl TranslatorListener for WindowListener {
    fn status(&self, status: &EngineStatus) {
        let _ = self.app.emit("engine:status", status.to_json());
    }

    fn translated(&self, translated: &Translated) {
        let _ = self.app.emit("engine:translated", translated.to_json());
    }

    fn command(&self, command: &str) {
        let name = command.split(':').next().unwrap_or("").to_uppercase();
        match name.as_str() {
            "QUIT" => crate::quit_app(&self.app),
            "FOCUS" | "CONFIGURE" | "LOOKUP" | "SUGGESTIONS" | "ADD_TRANSLATION" => {
                crate::show_main_with_command(&self.app, command.to_string());
            }
            _ => {
                let _ = self.app.emit("engine:command", command.to_string());
            }
        }
    }
}

#[tauri::command]
pub fn engine_reload(translator: State<'_, Arc<Translator>>) -> Result<String, String> {
    translator.reload()?;
    Ok(translator.status().to_json())
}

#[tauri::command]
pub fn engine_status(translator: State<'_, Arc<Translator>>) -> String {
    translator.status().to_json()
}

/// Search view: words or steno in the loaded dictionaries
/// (`Translator::search` has the JSON shape).
#[tauri::command]
pub fn engine_search(
    translator: State<'_, Arc<Translator>>,
    query: String,
    limit: Option<u32>,
    mode: Option<String>,
    exact_case: Option<bool>,
) -> Result<String, String> {
    let mode = QueryMode::from_id(mode.as_deref().unwrap_or("auto"));
    translator.search_with_options(&query, limit.unwrap_or(100).clamp(1, 1000) as usize, mode, exact_case.unwrap_or(false))
}

/// Word editor: every outline of one translation, by dictionary, shadowed
/// ones too (`Translator::word` has the JSON shape).
#[tauri::command]
pub fn engine_word(translator: State<'_, Arc<Translator>>, translation: String) -> Result<String, String> {
    translator.word(&translation)
}

/// Hidden outlines (reached from the Dictionaries screen): every entry a
/// higher dictionary hides (`Translator::shadow_report` has the JSON shape),
/// `limit` rows per pair. Off the UI thread: it reads every entry.
#[tauri::command(async)]
pub fn engine_shadows(translator: State<'_, Arc<Translator>>, limit: Option<u32>) -> Result<String, String> {
    translator.shadow_report(limit.unwrap_or(300).clamp(1, 5000) as usize)
}

/// Dictionaries screen: every dictionary on the stack that has a stroke, top
/// first, rule dictionaries included (`Translator::writes`).
#[tauri::command]
pub fn engine_writes(translator: State<'_, Arc<Translator>>, outline: String) -> String {
    translator.writes(&outline)
}

/// Advanced Search (`search-engine.md` §8): every way to write `text`, as
/// recipes (`Translator::advanced_search` has the JSON shape). Off the UI
/// thread: the first search builds the index. A newer search stops an older
/// one, which returns the error "retired".
#[tauri::command(async)]
pub fn engine_search_advanced(
    translator: State<'_, Arc<Translator>>,
    text: String,
    preference: Option<String>,
    mode: Option<String>,
) -> Result<String, String> {
    let mode = QueryMode::from_id(mode.as_deref().unwrap_or("auto"));
    translator.advanced_search_with_mode(&text, preference.as_deref().unwrap_or("short"), mode)
}

/// Releases cached search buffers (`search::Index` and rule-module `Written`)
/// when leaving the Search view.
#[tauri::command]
pub fn engine_release_search(translator: State<'_, Arc<Translator>>) {
    translator.release_search();
}

/// Called from `setup`: the translator joins the input as a listener.
pub fn setup(app: &AppHandle, input: &Arc<plover_frontend::Input>) {
    let translator = Arc::new(Translator::new(plover_frontend::find_dicts_folder()));
    translator.add_listener(Arc::new(WindowListener { app: app.clone() }));
    translator.attach(input);
    let store = app.state::<Arc<Store>>().inner().clone();
    translator.use_store(store.clone());
    app.manage(Arc::new(Library::new(store, translator.clone())));
    app.manage(translator);
}
