//! The app's settings and dictionary edits, shared by the screens, the
//! translator and the dictionary manager: `userdata/settings.db` and
//! `userdata/dict_edits.db`, one copy of the settings in memory.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use plover_backend::databases::{self, Files};
use plover_backend::extensions::App;
use plover_backend::json::{self as reader, Value};
use plover_backend::overlay::Overlay;
use plover_backend::settings::{Change, Settings};
use plover_backend::{StackItem, Theory};

use crate::json::{self, Object};

/// One setting, for a manager to list.
pub struct Setting {
    pub zone: &'static str,
    pub key: &'static str,
    pub value: Value,
    pub default: Value,
    pub changed: bool,
    pub choices: &'static [&'static str],
}

pub struct Store {
    settings: Mutex<Settings>,
    /// Dictionary edits (`backend::overlay`), in their own database.
    overlay: Mutex<Arc<Overlay>>,
    /// Why `plover.db` could not be split, if it couldn't.
    split_error: Mutex<Option<String>>,
}

impl Store {
    /// Opens `userdata/settings.db` and `userdata/dict_edits.db` for saving,
    /// moving an older `plover.db` into them first (`backend::databases`).
    pub fn open(userdata: &Path) -> Store {
        let split_error = Mutex::new(databases::split_old(userdata).err());
        let files = Files::in_folder(userdata);
        Store { settings: Mutex::new(Settings::open(&files.settings)), overlay: Mutex::new(Arc::new(Overlay::open(&files.edits))), split_error }
    }

    pub fn in_memory() -> Store {
        Store { settings: Mutex::new(Settings::in_memory()), overlay: Mutex::new(Arc::new(Overlay::in_memory())), split_error: Mutex::new(None) }
    }

    /// For tools that look at the settings while the app may be running.
    pub fn open_read_only(userdata: &Path) -> Store {
        let files = Files::in_folder(userdata);
        Store {
            settings: Mutex::new(Settings::open_read_only(&files.settings)),
            overlay: Mutex::new(Arc::new(Overlay::open_read_only(&files.edits))),
            split_error: Mutex::new(None),
        }
    }

    /// Reads the files again, changing nothing. Saving is refused afterwards.
    pub fn read_again(&self, userdata: &Path) {
        let files = Files::in_folder(userdata);
        *self.settings.lock().unwrap() = Settings::open_read_only(&files.settings);
        *self.overlay.lock().unwrap() = Arc::new(Overlay::open_read_only(&files.edits));
    }

    /// Opens the files again for saving, with what is in them now. An older
    /// `plover.db` is split first; if that fails it is used as it is, and
    /// [`warnings`](Self::warnings) says why.
    pub fn open_again(&self, userdata: &Path) -> Result<(), String> {
        let mut settings = self.settings.lock().unwrap();
        // Closed first: Windows can't rename a file this process has open.
        *settings = Settings::unavailable(String::new());
        *self.overlay.lock().unwrap() = Arc::new(Overlay::unavailable(String::new()));
        *self.split_error.lock().unwrap() = databases::split_old(userdata).err();
        let files = Files::in_folder(userdata);
        *settings = Settings::open(&files.settings);
        *self.overlay.lock().unwrap() = Arc::new(Overlay::open(&files.edits));
        if settings.error().is_empty() { Ok(()) } else { Err(settings.error().to_owned()) }
    }

    /// The dictionary edit history.
    pub fn overlay(&self) -> Arc<Overlay> {
        self.overlay.lock().unwrap().clone()
    }

    /// What went wrong opening the settings or the edit history, then what
    /// opening had to do.
    pub fn warnings(&self) -> Vec<String> {
        let settings = self.settings.lock().unwrap();
        let error = Some(settings.error().to_owned()).filter(|e| !e.is_empty());
        let edits = Some(self.overlay().error().to_owned()).filter(|e| !e.is_empty());
        let split = self.split_error.lock().unwrap().clone();
        split.into_iter().chain(error).chain(edits).chain(settings.notes().iter().cloned()).collect()
    }

    pub fn theory(&self) -> Theory {
        let settings = self.settings.lock().unwrap();
        settings.get("app.steno_theory", "theory").and_then(Value::as_str).and_then(Theory::from_id).unwrap_or(Theory::Lapwing)
    }

    /// Every setting, in schema order.
    pub fn list(&self) -> Vec<Setting> {
        let settings = self.settings.lock().unwrap();
        settings
            .iter()
            .map(|(key, value)| Setting {
                zone: key.zone,
                key: key.key,
                value: value.clone(),
                default: key.default.clone(),
                changed: !settings.is_default(key.zone, key.key),
                choices: key.choices(),
            })
            .collect()
    }

    /// For the window at start-up:
    /// `{ values: {zone: {key: value}}, defaults: {zone: {key: value}}, error, notes }`.
    pub fn to_json(&self) -> String {
        let settings = self.settings.lock().unwrap();
        let mut zones: Vec<(&str, Object, Object)> = Vec::new();
        for (key, value) in settings.iter() {
            let i = zones.iter().position(|z| z.0 == key.zone).unwrap_or_else(|| {
                zones.push((key.zone, Object::new(), Object::new()));
                zones.len() - 1
            });
            let (values, defaults) = (std::mem::take(&mut zones[i].1), std::mem::take(&mut zones[i].2));
            zones[i].1 = values.raw(key.key, &value.to_json());
            zones[i].2 = defaults.raw(key.key, &key.default.to_json());
        }
        let (mut values, mut defaults) = (Object::new(), Object::new());
        for (zone, zone_values, zone_defaults) in zones {
            values = values.raw(zone, &zone_values.build());
            defaults = defaults.raw(zone, &zone_defaults.build());
        }
        Object::new()
            .raw("values", &values.build())
            .raw("defaults", &defaults.build())
            .str("error", settings.error())
            .raw("notes", &json::strings(settings.notes()))
            .build()
    }

    /// Saves `{zone: {key: value}}` from the screens, all or nothing.
    /// Dictionary stacks are refused: those go through the manager, which
    /// checks what files they name.
    pub fn save(&self, patch: &str) -> Result<(), String> {
        self.change(&read_patch(patch)?, |_| true).map(|_| ())
    }

    /// Saves `changes` if `allowed` accepts what those settings are now, with
    /// nothing able to get in between. Returns what they were.
    pub(crate) fn change(&self, changes: &[Change], allowed: impl FnOnce(&[Change]) -> bool) -> Result<Vec<Change>, String> {
        if let Some(c) = changes.iter().find(|c| c.zone.starts_with("app.dicts_") || c.zone == "app.meta") {
            return Err(format!("{} can't be set from here.", c.zone));
        }
        let mut settings = self.settings.lock().unwrap();
        let mut before = Vec::new();
        for c in changes {
            Settings::check(c)?;
            let value = settings.get(&c.zone, &c.key).cloned().ok_or_else(|| format!("Unknown setting: {}.{}", c.zone, c.key))?;
            before.push(Change { value, ..c.clone() });
        }
        if !allowed(&before) {
            return Err("That setting changed since, so it was left as it is.".into());
        }
        settings.set(changes)?;
        Ok(before)
    }

    /// After a failed [`save`](Self::save): the screens' change still holds
    /// for this run.
    pub fn keep_unsaved(&self, patch: &str) {
        let Ok(changes) = read_patch(patch) else { return };
        let changes: Vec<Change> = changes.into_iter().filter(|c| !c.zone.starts_with("app.dicts_") && c.zone != "app.meta").collect();
        self.settings.lock().unwrap().keep(&changes);
    }

    /// One setting's value.
    pub fn value(&self, zone: &str, key: &str) -> Option<Value> {
        self.settings.lock().unwrap().get(zone, key).cloned()
    }

    /// Takes over what the window used to keep in localStorage. Runs once,
    /// when there is something to take: localStorage is per page address
    /// (`cargo tauri dev` and a built app differ), so finding none here does
    /// not mean there is none. A setting changed in the database since is
    /// newer and stays; a value that no longer fits is skipped, not fatal.
    pub fn import_ui(&self, patch: &str) -> Result<(), String> {
        let mut settings = self.settings.lock().unwrap();
        if settings.get("app.meta", "imported_ui").and_then(Value::as_bool) == Some(true) {
            return Ok(());
        }
        let found = read_patch(patch)?;
        if found.is_empty() {
            return Ok(());
        }
        let mut changes: Vec<Change> = found
            .into_iter()
            .filter(|c| !c.zone.starts_with("app.dicts_") && c.zone != "app.meta" && Settings::check(c).is_ok())
            .filter(|c| settings.is_default(&c.zone, &c.key))
            .collect();
        changes.push(Change { zone: "app.meta".into(), key: "imported_ui".into(), value: Value::Bool(true) });
        settings.set(&changes)
    }

    pub fn stack(&self, theory: Theory) -> Vec<StackItem> {
        self.settings.lock().unwrap().stack(theory)
    }

    pub fn set_stack(&self, theory: Theory, items: &[StackItem]) -> Result<(), String> {
        self.settings.lock().unwrap().set_stack(theory, items)
    }
    /// The apps paired with the local WebSocket (`websocket.md` §10).
    pub fn apps(&self) -> Result<Vec<App>, String> {
        self.settings.lock().unwrap().apps()
    }

    pub fn save_app(&self, app: &App) -> Result<(), String> {
        self.settings.lock().unwrap().save_app(app)
    }

    pub fn forget_app(&self, id: &str) -> Result<(), String> {
        self.settings.lock().unwrap().forget_app(id)
    }
}

/// `{zone: {key: value}}`.
pub(crate) fn patch_of(changes: &[Change]) -> String {
    let mut zones: Vec<(&str, Object)> = Vec::new();
    for c in changes {
        let at = zones.iter().position(|z| z.0 == c.zone).unwrap_or_else(|| {
            zones.push((&c.zone, Object::new()));
            zones.len() - 1
        });
        zones[at].1 = std::mem::take(&mut zones[at].1).raw(&c.key, &c.value.to_json());
    }
    zones.into_iter().fold(Object::new(), |all, (zone, fields)| all.raw(zone, &fields.build())).build()
}

pub(crate) fn read_patch(patch: &str) -> Result<Vec<Change>, String> {
    let patch = reader::parse(patch).map_err(|e| format!("Bad settings patch: {e}"))?;
    let mut changes = Vec::new();
    for (zone, fields) in patch.as_object().ok_or("A settings patch is an object of zones.")? {
        for (key, value) in fields.as_object().ok_or("A zone is an object of settings.")? {
            changes.push(Change { zone: zone.clone(), key: key.clone(), value: value.clone() });
        }
    }
    Ok(changes)
}

/// The `userdata/` folder: `PLOVERRS_USERDATA` if set, else in the app's own
/// data folder where there is one, else beside `dicts/` (or holding it, for
/// `userdata/dicts`), else beside the app.
pub fn userdata_folder(dicts: Option<&Path>) -> PathBuf {
    if let Some(dir) = std::env::var_os("PLOVERRS_USERDATA") {
        return dir.into();
    }
    if let Some(data) = plover_api::files::data_folder() {
        return data.join("userdata");
    }
    let beside_dicts = dicts.and_then(Path::parent).map(|up| if up.ends_with("userdata") { up.parent().unwrap_or(up) } else { up }).map(Path::to_path_buf);
    let beside_app = || std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    beside_dicts.or_else(beside_app).unwrap_or_default().join("userdata")
}
