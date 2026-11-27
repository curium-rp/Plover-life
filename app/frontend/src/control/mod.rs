//! The control center. The screens and the console both come through here.
//!
//! ```text
//!            ┌─────────────────────────────┐
//! backend ◄──┤ Control                     │◄── Tauri ──► JS screens
//!            │ settings take effect here   │
//!            │ commands, change events     │◄── remote ─► console
//!            └─────────────────────────────┘
//! ```
//!
//! In the app, with a window or without (`plover-life console`), it owns the
//! machine and the engine ([`Control::hosted`]). With
//! no app running, the console makes its own ([`Control::standalone`]): that
//! one reads and edits, and never types or listens to a machine.

mod args;
mod commands;
mod ext;
mod pack;
pub mod remote;
mod reply;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use plover_api::{MachineConfig, MachineKind};
use plover_backend::json::Value;
use plover_backend::{EngineConfig, Keymap, Output, Theory};

pub use args::{first_word_at, split_line};
pub use commands::{help_table, Help, COMMANDS};
pub use reply::{Reply, Row, Table, DONE, FAILED, NOTHING};

use crate::extensions::{Extensions, Listeners};
use crate::translator::{engine_config, find_dicts_folder, LoadState};
use crate::{userdata_folder, DataLock, Input, Library, Store, Translator};

/// How long a command waits for dictionaries that are loading.
const LOAD_WAIT: Duration = Duration::from_secs(15);

/// Hears what the center changed, for the screens.
pub trait ControlListener: Send + Sync {
    /// A command changed these settings: `{zone: {key: value}}`.
    fn settings(&self, _patch: &str) {}
    /// A command changed this theory's stack or entries.
    fn dictionaries(&self, _theory: Theory) {}
    /// Something the user should see.
    fn problem(&self, _message: &str) {}
    /// `show` or `hide` the window.
    fn window(&self, _show: bool) {}
    /// `stop`: end the program. The console has its answer by now.
    fn quit(&self) {}
    /// The extensions server or its apps changed: `ext` status JSON
    /// (`websocket.md` §11).
    fn extensions(&self, _status: &str) {}
    /// An app gave the right pairing code and waits for the user to allow it
    /// (`ext approve`) or not (`ext deny`). `origin` is empty for a native app.
    fn pair_asked(&self, _app: &str, _origin: &str) {}
}

/// The settings that were last made to take effect.
#[derive(Clone, PartialEq, Eq)]
struct Applied {
    theory: Theory,
    config: (bool, bool, bool, usize),
    keys: (bool, bool, bool, Vec<(String, String)>),
    machine: (String, String, u32, bool),
    /// The MO hold layer (Hold-to-Move and Hold-to-Repeat) is on.
    hold_layer: bool,
    /// The extensions server: on, and its port.
    extensions: (bool, u16),
}

pub struct Control {
    store: Arc<Store>,
    translator: Arc<Translator>,
    library: Arc<Library>,
    /// Only in the app.
    input: Option<Arc<Input>>,
    /// The local WebSocket for practice apps. Only in the app.
    extensions: Option<Arc<Extensions>>,
    /// False when the console hosts steno.
    has_window: bool,
    userdata: PathBuf,
    listeners: Listeners,
    /// `None` until [`start`](Control::start).
    applied: Mutex<Option<Applied>>,
    /// Standalone: what the dictionaries were loaded from.
    loaded_from: Mutex<String>,
}

impl Control {
    /// The center of a running app.
    pub fn hosted(store: Arc<Store>, translator: Arc<Translator>, library: Arc<Library>, input: Arc<Input>, userdata: PathBuf) -> Control {
        let listeners = Listeners::default();
        let extensions = Extensions::new(store.clone(), translator.clone(), input.clone(), listeners.clone());
        Control {
            store,
            translator,
            library,
            input: Some(input),
            extensions: Some(extensions),
            has_window: true,
            userdata,
            listeners,
            applied: Mutex::new(None),
            loaded_from: Mutex::new(String::new()),
        }
    }

    /// For the console that types: no window to show or hide.
    pub(crate) fn without_window(mut self) -> Control {
        self.has_window = false;
        self
    }

    /// The console's own, for when no app is running.
    pub fn standalone() -> Control {
        let dicts = find_dicts_folder();
        let userdata = userdata_folder(dicts.as_deref());
        Control::standalone_at(dicts, userdata)
    }

    pub(crate) fn standalone_at(dicts: Option<PathBuf>, userdata: PathBuf) -> Control {
        let store = Arc::new(Store::open_read_only(&userdata));
        let no_typing = Arc::new(|_: &Output| Err("The console doesn't type.".to_owned()));
        let translator = Arc::new(Translator::with_output(dicts, no_typing));
        translator.use_store(store.clone());
        let library = Arc::new(Library::new(store.clone(), translator.clone()));
        Control {
            store,
            translator,
            library,
            input: None,
            extensions: None,
            has_window: false,
            userdata,
            listeners: Listeners::default(),
            applied: Mutex::new(None),
            loaded_from: Mutex::new(String::new()),
        }
    }

    pub fn userdata(&self) -> &Path {
        &self.userdata
    }

    pub fn is_hosted(&self) -> bool {
        self.input.is_some()
    }

    pub fn add_listener(&self, listener: Arc<dyn ControlListener>) {
        self.listeners.write().unwrap().push(listener);
    }

    pub(crate) fn translator(&self) -> &Arc<Translator> {
        &self.translator
    }

    pub(crate) fn input(&self) -> Option<&Arc<Input>> {
        self.input.as_ref()
    }

    pub(crate) fn warnings(&self) -> Vec<String> {
        self.store.warnings()
    }

    /// Stops the machine for good, and lets a dictionary write finish.
    pub(crate) fn shut_down(&self) {
        // With nothing applied, a late command can't start the machine again.
        let mut applied = self.applied.lock().unwrap();
        *applied = None;
        if let Some(input) = &self.input {
            input.stop();
        }
        if let Some(extensions) = &self.extensions {
            extensions.stop();
        }
        drop(self.translator.lock_files());
    }

    fn tell(&self, event: impl Fn(&dyn ControlListener)) {
        let listeners = self.listeners.read().unwrap().clone();
        for listener in &listeners {
            event(listener.as_ref());
        }
    }

    // ---------- settings take effect ----------

    /// Starts the engine and machine from the settings. The window calls it
    /// once it has read them, and moved old ones over. Safe to call again.
    pub fn start(&self) {
        let mut applied = self.applied.lock().unwrap();
        if applied.is_none() {
            let on = self.store.value("app.startup", "engine_on_launch").and_then(|v| v.as_bool()).unwrap_or(true);
            self.translator.set_enabled(on);
            if let Some(input) = &self.input {
                input.set_enabled(on);
            }
            *applied = Some(self.take_effect(None));
        }
    }

    /// Makes the settings as they are now take effect. Nothing before
    /// [`start`](Self::start).
    fn apply(&self) {
        let mut applied = self.applied.lock().unwrap();
        if let Some(before) = applied.take() {
            *applied = Some(self.take_effect(Some(&before)));
        }
    }

    /// `apply` off this thread: stopping a machine joins its threads.
    fn apply_soon(self: &Arc<Self>) {
        let control = self.clone();
        if std::thread::Builder::new().name("control-apply".into()).spawn(move || control.apply()).is_err() {
            self.apply();
        }
    }

    fn wanted(&self) -> Applied {
        let value = |zone: &str, key: &str| self.store.value(zone, key);
        let flag = |zone: &str, key: &str| value(zone, key).and_then(|v| v.as_bool()).unwrap_or(false);
        let text = |zone: &str, key: &str| value(zone, key).and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
        let theory = self.store.theory();
        let keys = match theory {
            Theory::Plover => "app.keys_plover",
            Theory::Lapwing => "app.keys_lapwing",
        };
        let key_map = match value(keys, "key_map") {
            Some(Value::Object(pairs)) => pairs.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned()))).collect(),
            _ => Vec::new(),
        };
        let undo = match value("app.steno_engine", "undo_levels") {
            Some(Value::Number(n)) => n.parse().unwrap_or(100),
            _ => 100,
        };
        Applied {
            theory,
            config: (
                text("app.steno_engine", "space_placement") == "after",
                flag("app.steno_engine", "start_attached"),
                flag("app.steno_engine", "start_capitalized"),
                undo,
            ),
            keys: (flag(keys, "has_number_bar"), flag(keys, "hide_left_star"), flag(keys, "hide_right_star"), key_map),
            machine: (
                text("app.steno_input", "protocol"),
                text("app.steno_input", "serial_port"),
                text("app.steno_input", "baud").parse().unwrap_or(9600),
                flag("app.steno_input", "arpeggiate"),
            ),
            hold_layer: flag("app.steno_input", "hold_layer"),
            extensions: (
                flag("app.extensions", "enabled"),
                match value("app.extensions", "port") {
                    Some(Value::Number(n)) => n.parse().unwrap_or(8765),
                    _ => 8765,
                },
            ),
        }
    }

    /// Only what differs from `before`.
    fn take_effect(&self, before: Option<&Applied>) -> Applied {
        let now = self.wanted();
        if before.is_none_or(|b| b.config != now.config) {
            let (space_after, attached, capitalized, undo) = now.config;
            let config: EngineConfig = engine_config(space_after, attached, capitalized, undo);
            self.translator.set_config(config);
        }
        if before.is_none_or(|b| b.keys != now.keys)
            && let Some(input) = &self.input
        {
            let (bar, left, right, map) = &now.keys;
            input.set_keymap(Keymap::from_profile(*bar, *left, *right, map.iter().map(|(k, v)| (k.as_str(), v.as_str()))));
        }
        if before.is_none_or(|b| b.theory != now.theory) {
            self.translator.set_theory(now.theory);
        }
        if before.is_none_or(|b| b.hold_layer != now.hold_layer)
            && let Some(input) = &self.input
        {
            input.set_hold_layer(now.hold_layer);
        }
        if before.is_none_or(|b| b.machine != now.machine)
            && let Err(error) = self.start_machine(&now)
        {
            self.tell(|l| l.problem(&error));
        }
        if before.is_none_or(|b| b.extensions != now.extensions)
            && let Some(extensions) = &self.extensions
            && let Err(error) = extensions.apply(now.extensions.0, now.extensions.1)
        {
            self.tell(|l| l.problem(&error));
        }
        now
    }

    fn start_machine(&self, settings: &Applied) -> Result<(), String> {
        let Some(input) = &self.input else { return Ok(()) };
        let (protocol, port, baud, arpeggiate) = &settings.machine;
        let kind = MachineKind::from_id(protocol).ok_or_else(|| format!("Unknown machine: {protocol}"))?;
        let mut config = MachineConfig::new(kind);
        config.port = port.clone();
        config.baud = *baud;
        config.arpeggiate = *arpeggiate;
        input.start(config).map(|_| ())
    }

    /// Starts the machine in the settings again.
    pub fn reconnect(&self) -> Result<(), String> {
        let applied = self.applied.lock().unwrap();
        match applied.as_ref() {
            Some(settings) => self.start_machine(settings),
            None => Err("The app is still starting.".into()),
        }
    }

    // ---------- the screens' door ----------

    /// A save from the screens, which then takes effect. If it can't be
    /// saved it still takes effect for this run, and the error says so.
    pub fn save(self: &Arc<Self>, patch: &str) -> Result<(), String> {
        let saved = self.store.save(patch);
        if saved.is_err() {
            self.store.keep_unsaved(patch);
        }
        self.apply_soon();
        saved
    }

    /// The one-time move from localStorage.
    pub fn import(self: &Arc<Self>, patch: &str) -> Result<(), String> {
        self.store.import_ui(patch)?;
        self.apply_soon();
        Ok(())
    }

    // ---------- for commands ----------

    /// Standalone: reads the settings again, since anyone can have changed
    /// them since the last command.
    fn look_again(&self) {
        if !self.is_hosted() {
            self.store.read_again(&self.userdata);
        }
    }

    /// Runs one change. Standalone, it takes the lock and opens the settings
    /// for saving only meanwhile.
    fn change<T>(&self, work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        if self.is_hosted() {
            return work();
        }
        let _lock = DataLock::to_change(&self.userdata)?;
        let result = self.store.open_again(&self.userdata).and_then(|()| work());
        self.store.read_again(&self.userdata);
        result
    }

    /// What the standalone engine's dictionaries depend on.
    fn source_stamp(&self, theory: Theory) -> String {
        let folder = self.translator.folder().map(|root| root.join(theory.id())).unwrap_or_default();
        let mut stamp = theory.id().to_owned();
        for item in self.store.stack(theory) {
            let file = std::fs::metadata(folder.join(&item.file)).ok().map(|m| (m.modified().ok(), m.len()));
            // An edit is a commit, not a file change (backend::overlay).
            let edits = self.store.overlay().revision(&crate::library::dict_id(theory, &item.file));
            stamp.push_str(&format!("\n{}|{}|{file:?}|{edits}", item.file, item.enabled));
        }
        stamp
    }

    /// Has the active theory's dictionaries loaded and current. Their state
    /// can still be a failure: the stack has to be fixable then.
    fn prepare(&self) -> Theory {
        let theory = self.store.theory();
        if self.is_hosted() {
            let started = Instant::now();
            while started.elapsed() < LOAD_WAIT {
                let status = self.translator.status();
                if status.state != LoadState::Loading && status.theory.is_none_or(|t| t == theory) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            return theory;
        }
        let mut loaded = self.loaded_from.lock().unwrap();
        let now = self.source_stamp(theory);
        if *loaded != now {
            self.translator.set_theory_blocking(theory);
            *loaded = now;
        }
        theory
    }

    /// After a dictionary change, which is already swapped in: the screens
    /// hear of it, or standalone it is noted as loaded.
    fn took_in(&self, theory: Theory) {
        if self.is_hosted() {
            self.tell(|l| l.dictionaries(theory));
            return;
        }
        let status = self.translator.status();
        // A failed stack reloads on another thread, so load it here instead.
        let current = status.state == LoadState::Ready && status.theory == Some(theory);
        *self.loaded_from.lock().unwrap() = if current { self.source_stamp(theory) } else { String::new() };
    }

    /// An error if there is nothing sound to search. Lapwing's built-in rules
    /// load with no files at all, so "ready" alone is not enough.
    fn searchable(translator: &Translator) -> Result<(), String> {
        let status = translator.status();
        let problems = status.problems.join("\n");
        match status.state {
            LoadState::Ready if status.entries == 0 && !problems.is_empty() => Err(format!("No dictionaries could be loaded.\n{problems}")),
            LoadState::Ready => Ok(()),
            LoadState::Failed if problems.is_empty() => Err(status.error),
            LoadState::Failed => Err(format!("{}\n{problems}", status.error)),
            _ => Err("Dictionaries are still loading.".into()),
        }
    }
}
