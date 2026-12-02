//! Settings in SQLite (`userdata/settings.db`, Architecture.md §10a).
//!
//! [`schema`] is the only list of settings: zone, key, accepted values and
//! default. The database holds only what differs from a default, so a changed
//! default reaches everyone who did not change that setting.
//!
//! **Adding, renaming or retiring a setting, or widening what one accepts,
//! needs a [`VERSION`] bump.** An older build only leaves rows it does not
//! know alone when the database says a newer build wrote it.

use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use rusqlite::{params, Connection, OpenFlags};

use crate::json::{self, Value};
use crate::theory::{StackItem, Theory};

/// The database's `user_version`.
pub const VERSION: i64 = 1;

/// Default hold-before-repeat delay (ms) for the MO hold layer:
/// 400 ms on Windows, 225 ms on macOS and Linux.
pub const DEFAULT_HOLD_REPEAT_DELAY_MS: u64 = if cfg!(windows) { 400 } else { 225 };

/// Settings no longer used: their rows go without a note.
const RETIRED: &[(&str, &str)] = &[];

fn retired(zone: &str, key: &str) -> bool {
    RETIRED.iter().any(|(z, k)| *z == zone && *k == key)
}

/// The zone holding a theory's dictionary stack.
pub fn dictionary_zone(theory: Theory) -> &'static str {
    match theory {
        Theory::Plover => "app.dicts_plover",
        Theory::Lapwing => "app.dicts_lapwing",
    }
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Bool,
    Int(i64, i64),
    Choice(&'static [&'static str]),
    Text,
    TextList,
    /// An object of strings.
    TextMap,
    /// An object of whole numbers.
    IntMap,
    /// `[{"file": "user.json", "enabled": true}]`
    Stack,
}

pub struct Key {
    pub zone: &'static str,
    pub key: &'static str,
    pub default: Value,
    kind: Kind,
}

impl Key {
    /// The values it takes, if it is a choice.
    pub fn choices(&self) -> &'static [&'static str] {
        match self.kind {
            Kind::Choice(allowed) => allowed,
            _ => &[],
        }
    }

    fn accepts(&self, value: &Value) -> bool {
        let whole = |v: &Value| match v {
            Value::Number(n) => n.parse::<i64>().ok(),
            _ => None,
        };
        match (self.kind, value) {
            (Kind::Bool, Value::Bool(_)) | (Kind::Text, Value::String(_)) => true,
            (Kind::Int(min, max), v) => whole(v).is_some_and(|n| (min..=max).contains(&n)),
            (Kind::Choice(allowed), Value::String(s)) => allowed.contains(&s.as_str()),
            (Kind::TextList, Value::Array(items)) => items.iter().all(|v| v.as_str().is_some()),
            (Kind::TextMap, Value::Object(fields)) => fields.iter().all(|(_, v)| v.as_str().is_some()),
            (Kind::IntMap, Value::Object(fields)) => fields.iter().all(|(_, v)| whole(v).is_some()),
            (Kind::Stack, v) => StackItem::list_from_json(v).is_some(),
            _ => false,
        }
    }
}

/// Every setting.
pub fn schema() -> &'static [Key] {
    static SCHEMA: OnceLock<Vec<Key>> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        use Kind::*;
        let key = |zone, key, kind, default: &str| Key { zone, key, kind, default: json::parse(default).expect("a setting's default is JSON") };
        let mut keys = vec![
            key("app.startup", "launch_at_login", Bool, "false"),
            key("app.startup", "engine_on_launch", Bool, "true"),
            key("app.startup", "startup_behavior", Choice(&["open_gui", "tray_gui", "tray_headless"]), r#""open_gui""#),
            key("app.startup", "landing", Choice(&["home", "tape", "last"]), r#""home""#),
            key("app.startup", "app_mode", Choice(&["gui", "headless"]), r#""gui""#),
            key("app.startup", "close_action", Choice(&["ask", "tray", "quit"]), r#""ask""#),
            key("app.startup", "tray_click", Choice(&["double", "single"]), r#""double""#),
            key("app.startup", "console_exit", Choice(&["ask", "tray", "quit"]), r#""ask""#),
            key("app.steno_input", "protocol", Choice(&["plover-hid", "gemini-pr", "keyboard"]), r#""plover-hid""#),
            key("app.steno_input", "serial_port", Text, r#""""#),
            key("app.steno_input", "baud", Choice(&["9600", "19200", "38400", "57600", "115200"]), r#""9600""#),
            key("app.steno_input", "arpeggiate", Bool, "false"),
            key("app.steno_input", "physical_layout", Choice(&["qwerty-us", "qwerty-uk", "azerty", "qwertz", "dvorak", "colemak"]), r#""qwerty-us""#),
            // The MO hold layer (Hold-to-Move and Hold-to-Repeat), on or off.
            key("app.steno_input", "hold_layer", Bool, "true"),
            key("app.steno_input", "hold_repeat_delay", Int(0, 2000), if cfg!(windows) { "400" } else { "225" }),
            key("app.steno_engine", "space_placement", Choice(&["before", "after"]), r#""before""#),
            key("app.steno_engine", "undo_levels", Int(1, 1000), "100"),
            key("app.steno_engine", "start_attached", Bool, "false"),
            key("app.steno_engine", "start_capitalized", Bool, "false"),
            key("app.steno_theory", "theory", Choice(&["plover", "lapwing"]), r#""lapwing""#),
            key("app.keys_plover", "has_number_bar", Bool, "true"),
            key("app.keys_plover", "hide_left_star", Bool, "true"),
            key("app.keys_plover", "hide_right_star", Bool, "false"),
            key("app.keys_plover", "idle_labels", Choice(&["show", "dim", "hide"]), r#""dim""#),
            key("app.keys_plover", "key_map", TextMap, "{}"),
            key("app.keys_lapwing", "has_number_bar", Bool, "false"),
            key("app.keys_lapwing", "hide_left_star", Bool, "true"),
            key("app.keys_lapwing", "hide_right_star", Bool, "false"),
            key("app.keys_lapwing", "idle_labels", Choice(&["show", "dim", "hide"]), r#""dim""#),
            key("app.keys_lapwing", "key_map", TextMap, r##"{"leftSUpper":"#"}"##),
            key("app.theme", "theme", Choice(&["dark", "light", "system"]), r#""dark""#),
            key("app.theme", "accent", Choice(&["blue", "violet", "green", "amber", "rose"]), r#""blue""#),
            key("app.theme", "scale", Choice(&["90", "100", "110", "125"]), r#""100""#),
            key("app.theme", "compact", Bool, "false"),
            key("app.view", "last_view", Text, r#""home""#),
            key("app.view", "pinned", Bool, "false"),
            // The rail's screens top to bottom; "-" starts the bottom group. Ctrl+1..9 follow it.
            key("app.view", "rail_order", TextList, r#"["home","tape","search","dictionaries","words","history","theories","-","extensions"]"#),
            key("app.view", "home_tiles", TextList, r#"["add-entry","paper-tape","search","reload","keymap"]"#),
            key("app.view", "split", IntMap, "{}"),
            key("app.view", "keymap_view", Choice(&["steno", "both"]), r#""steno""#),
            key("app.view", "search_mode", Choice(&["normal", "advanced"]), r#""normal""#),
            // Normal search `Aa`: only exact, case-sensitive matches.
            key("app.view", "search_exact_case", Bool, "false"),
            // Dictionary & Advanced editor: save edits on blur/Enter, or wait for Save / Ctrl+S.
            key("app.view", "editor_auto_save", Bool, "false"),
            // Dictionary & Advanced editor: only save when both stroke and translation are filled in.
            key("app.view", "editor_require_both", Bool, "true"),
            key("app.shortcuts", "toggle_engine", Text, r#""Ctrl+Alt+P""#),
            key("app.shortcuts", "quick_search", Text, r#""Ctrl+Alt+F""#),
            key("app.shortcuts", "quick_add", Text, r#""Ctrl+Alt+A""#),
            // The paper tape window (`Ui.md` §3.2): it only draws these.
            key("app.tape", "show_output", Bool, "false"),
            key("app.tape", "colors", Choice(&["off", "bank", "custom"]), r#""bank""#),
            key("app.tape", "gaps", Bool, "false"),
            key("app.tape", "idle_keys", Choice(&["blank", "faint"]), r#""blank""#),
            key("app.tape", "text_size", Choice(&["80", "90", "100", "115", "130", "150", "175", "200"]), r#""115""#),
            key("app.tape", "font", Choice(&["default", "consolas", "courier", "lucida", "jetbrains", "menlo"]), r#""default""#),
            key("app.tape", "key_colors", TextMap, "{}"),
            // The tape window's size as the user left it: `{"width": 350, "height": 360}`.
            key("app.tape", "size", IntMap, "{}"),
            key("app.log", "enabled", Bool, "false"),
            key("app.log", "path", Text, r#""%APPDATA%/Plover-life/strokes.log""#),
            key("app.log", "retention", Choice(&["7", "30", "90", "0"]), r#""30""#),
            // The local WebSocket for practice apps (`websocket.md`): off until turned on.
            key("app.extensions", "enabled", Bool, "false"),
            key("app.extensions", "port", Int(1024, 65535), "8765"),
            key("app.meta", "imported_ui", Bool, "false"),
        ];
        // The default is the theory's own stack, so it lives in theory.rs only.
        for theory in Theory::ALL {
            keys.push(Key { zone: dictionary_zone(theory), key: "stack", kind: Stack, default: StackItem::list_to_json(&theory.default_stack()) });
        }
        keys
    })
}

fn position(zone: &str, key: &str) -> Option<usize> {
    schema().iter().position(|k| k.zone == zone && k.key == key)
}

/// One value to save.
#[derive(Clone, Debug)]
pub struct Change {
    pub zone: String,
    pub key: String,
    pub value: Value,
}

pub struct Settings {
    /// Also holds the paired apps (`crate::extensions`).
    pub(crate) db: Option<Connection>,
    /// In [`schema`] order.
    values: Vec<Value>,
    error: String,
    notes: Vec<String>,
}

impl Settings {
    /// Opens or creates the database. It never fails: if the file can't be
    /// used, the settings are the defaults, [`error`](Self::error) says why,
    /// saving is refused, and the file is left as it is.
    pub fn open(path: &Path) -> Settings {
        let opened = (|| -> Result<Connection, String> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            }
            Connection::open(path).map_err(|e| e.to_string())
        })();
        match opened.and_then(|db| Settings::load(db).map_err(|e| e.to_string())) {
            Ok(settings) => settings,
            Err(e) => Settings::unavailable(format!("Could not open {}: {e}. Using defaults; changes can't be saved.", path.display())),
        }
    }

    /// Reads without changing anything: no new file, no cleanup, and saving
    /// is refused. SQLite may still put its -wal and -shm files beside it.
    pub fn open_read_only(path: &Path) -> Settings {
        let mut settings = Settings::unavailable(String::new());
        if !path.exists() {
            return settings; // nothing saved yet
        }
        let read = (|| -> rusqlite::Result<(i64, Vec<Row>)> {
            let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
            db.busy_timeout(Duration::from_secs(2))?;
            let found: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            // Version 0 is a file that has no settings table yet.
            let rows = if found == 0 { Vec::new() } else { read_rows(&db)? };
            Ok((found, rows))
        })();
        match read {
            Ok((found, rows)) => {
                let (values, unusable) = overlay(rows);
                settings.values = values;
                if found > VERSION {
                    settings.notes.push(NEWER.to_owned());
                } else {
                    settings.notes.extend(unusable.iter().filter(|(z, k)| !retired(z, k)).map(|(zone, key)| format!("Ignored a setting that could not be read: {zone}.{key}")));
                }
            }
            Err(e) => settings.error = format!("Could not read {}: {e}. Using defaults.", path.display()),
        }
        settings
    }

    /// For tests and tools: nothing reaches the disk.
    pub fn in_memory() -> Settings {
        Connection::open_in_memory().and_then(Settings::load).unwrap_or_else(|e| Settings::unavailable(e.to_string()))
    }

    /// The defaults, with saving refused.
    pub fn unavailable(error: String) -> Settings {
        Settings { db: None, values: schema().iter().map(|k| k.default.clone()).collect(), error, notes: Vec::new() }
    }

    fn load(mut db: Connection) -> rusqlite::Result<Settings> {
        db.busy_timeout(Duration::from_secs(2))?;
        // These return rows or change nothing, so the version can be read first.
        let found: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let newer = found > VERSION;
        db.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
        db.execute_batch("PRAGMA synchronous = NORMAL")?;
        if found < VERSION {
            let tx = db.transaction()?;
            tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS settings (
                     zone  TEXT NOT NULL,
                     key   TEXT NOT NULL,
                     value TEXT NOT NULL CHECK (json_valid(value)),
                     PRIMARY KEY (zone, key)
                 ) STRICT, WITHOUT ROWID;",
            )?;
            // The apps paired with the local WebSocket.
            tx.execute_batch(crate::extensions::TABLE)?;
            tx.pragma_update(None, "user_version", VERSION)?;
            tx.commit()?;
        }

        let (values, unusable) = overlay(read_rows(&db)?);

        let mut notes = Vec::new();
        if newer {
            notes.push(NEWER.to_owned());
        } else if !unusable.is_empty() {
            let tx = db.transaction()?;
            for (zone, key) in &unusable {
                tx.execute("DELETE FROM settings WHERE zone = ?1 AND key = ?2", params![zone, key])?;
                if !retired(zone, key) {
                    notes.push(format!("Reset a setting that could not be read: {zone}.{key}"));
                }
            }
            tx.commit()?;
        }
        Ok(Settings { db: Some(db), values, error: String::new(), notes })
    }

    /// Why settings can't be saved, or empty.
    pub fn error(&self) -> &str {
        &self.error
    }

    /// What opening had to do (reset values, a newer database).
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    pub fn get(&self, zone: &str, key: &str) -> Option<&Value> {
        position(zone, key).map(|i| &self.values[i])
    }

    /// Nobody changed this setting from its default.
    pub fn is_default(&self, zone: &str, key: &str) -> bool {
        position(zone, key).is_some_and(|i| same(&self.values[i], &schema()[i].default))
    }

    /// Every setting with its current value.
    pub fn iter(&self) -> impl Iterator<Item = (&'static Key, &Value)> {
        schema().iter().zip(&self.values)
    }

    /// Why `change` can't be saved, if it can't.
    pub fn check(change: &Change) -> Result<(), String> {
        let Change { zone, key, value } = change;
        let i = position(zone, key).ok_or_else(|| format!("Unknown setting: {zone}.{key}"))?;
        if schema()[i].accepts(value) { Ok(()) } else { Err(format!("Invalid value for {zone}.{key}: {}", value.to_json())) }
    }

    /// Saves all the changes or none. A value equal to its default deletes
    /// the row.
    pub fn set(&mut self, changes: &[Change]) -> Result<(), String> {
        changes.iter().try_for_each(Settings::check)?;
        let Some(db) = self.db.as_mut() else {
            return Err(if self.error.is_empty() { "These settings are open read-only.".to_owned() } else { self.error.clone() });
        };
        let failed = |e: rusqlite::Error| format!("Could not save settings: {e}");
        let tx = db.transaction().map_err(failed)?;
        for Change { zone, key, value } in changes {
            let default = position(zone, key).map(|i| &schema()[i].default);
            if default.is_some_and(|d| same(d, value)) {
                tx.execute("DELETE FROM settings WHERE zone = ?1 AND key = ?2", params![zone, key])
            } else {
                tx.execute(
                    "INSERT INTO settings (zone, key, value) VALUES (?1, ?2, ?3)
                     ON CONFLICT (zone, key) DO UPDATE SET value = excluded.value",
                    params![zone, key, value.to_json()],
                )
            }
            .map_err(failed)?;
        }
        tx.commit().map_err(failed)?;
        for Change { zone, key, value } in changes {
            if let Some(i) = position(zone, key) {
                self.values[i] = value.clone();
            }
        }
        Ok(())
    }

    /// Uses `changes` for this run without saving them: for when saving
    /// failed and the user should still get what they chose.
    pub fn keep(&mut self, changes: &[Change]) {
        for c in changes.iter().filter(|c| Settings::check(c).is_ok()) {
            if let Some(i) = position(&c.zone, &c.key) {
                self.values[i] = c.value.clone();
            }
        }
    }

    /// The theory's dictionary stack, highest priority first.
    pub fn stack(&self, theory: Theory) -> Vec<StackItem> {
        self.get(dictionary_zone(theory), "stack").and_then(StackItem::list_from_json).unwrap_or_else(|| theory.default_stack())
    }

    pub fn set_stack(&mut self, theory: Theory, items: &[StackItem]) -> Result<(), String> {
        self.set(&[Change { zone: dictionary_zone(theory).into(), key: "stack".into(), value: StackItem::list_to_json(items) }])
    }
}

const NEWER: &str = "These settings were saved by a newer version. What this version doesn't know is left as it is.";

/// Zone, key and JSON value, as stored.
type Row = (String, String, String);

fn read_rows(db: &Connection) -> rusqlite::Result<Vec<Row>> {
    let mut query = db.prepare("SELECT zone, key, value FROM settings")?;
    let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    rows.collect()
}

/// The defaults with the usable rows over them, and the rows that aren't.
fn overlay(rows: Vec<Row>) -> (Vec<Value>, Vec<(String, String)>) {
    let mut values: Vec<Value> = schema().iter().map(|k| k.default.clone()).collect();
    let mut unusable = Vec::new();
    for (zone, key, text) in rows {
        let usable = position(&zone, &key).and_then(|i| json::parse(&text).ok().filter(|v| schema()[i].accepts(v)).map(|v| (i, v)));
        match usable {
            Some((i, value)) => values[i] = value,
            None => unusable.push((zone, key)),
        }
    }
    (values, unusable)
}

/// Equal, whatever order objects list their keys in.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| b.get(k).is_some_and(|w| same(v, w))),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(v, w)| same(v, w)),
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        for key in schema() {
            assert!(key.accepts(&key.default), "{}.{}", key.zone, key.key);
        }
    }
}
