//! Apps paired with the local WebSocket (`ALL_md/websocket.md` §10): the
//! `ws_apps` table in `settings.db`, beside the settings and on the same
//! connection. Only a hash of each app's key is kept.

use rusqlite::{params, Row};

use crate::settings::Settings;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// 16 hex characters.
    pub id: String,
    pub name: String,
    /// The browser origin it paired from; empty for a native app.
    pub origin: String,
    /// Hex SHA-256 of its key. Empty after a reset: no key works.
    pub key_hash: String,
    pub allow_strokes: bool,
    pub allow_output: bool,
    pub allow_mute: bool,
    /// False while the user has it paused.
    pub enabled: bool,
    /// Unix seconds.
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
}

/// Made with the settings table (`settings::VERSION` 4).
pub(crate) const TABLE: &str = "CREATE TABLE IF NOT EXISTS ws_apps (
    id            TEXT PRIMARY KEY,
    name          TEXT NOT NULL,
    origin        TEXT NOT NULL DEFAULT '',
    key_hash      TEXT NOT NULL,
    allow_strokes INTEGER NOT NULL DEFAULT 1,
    allow_output  INTEGER NOT NULL DEFAULT 1,
    allow_mute_os INTEGER NOT NULL DEFAULT 1,
    enabled       INTEGER NOT NULL DEFAULT 1,
    created_at    INTEGER NOT NULL,
    last_seen_at  INTEGER
) STRICT;";

fn app(row: &Row) -> rusqlite::Result<App> {
    Ok(App {
        id: row.get(0)?,
        name: row.get(1)?,
        origin: row.get(2)?,
        key_hash: row.get(3)?,
        allow_strokes: row.get::<_, i64>(4)? != 0,
        allow_output: row.get::<_, i64>(5)? != 0,
        allow_mute: row.get::<_, i64>(6)? != 0,
        enabled: row.get::<_, i64>(7)? != 0,
        created_at: row.get(8)?,
        last_seen_at: row.get(9)?,
    })
}

impl Settings {
    /// Every paired app, oldest first. None when the settings are read-only.
    pub fn apps(&self) -> Result<Vec<App>, String> {
        let Some(db) = self.db.as_ref() else { return Ok(Vec::new()) };
        let read = || -> rusqlite::Result<Vec<App>> {
            let mut query = db.prepare(
                "SELECT id, name, origin, key_hash, allow_strokes, allow_output, allow_mute_os, enabled, created_at, last_seen_at
                 FROM ws_apps ORDER BY created_at, id",
            )?;
            query.query_map([], app)?.collect()
        };
        read().map_err(|e| format!("Could not read the paired apps: {e}"))
    }

    /// Adds the app, or replaces the one with its id.
    pub fn save_app(&mut self, a: &App) -> Result<(), String> {
        let db = self.db.as_ref().ok_or("These settings are open read-only.")?;
        db.execute(
            "INSERT INTO ws_apps (id, name, origin, key_hash, allow_strokes, allow_output, allow_mute_os, enabled, created_at, last_seen_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT (id) DO UPDATE SET name = excluded.name, origin = excluded.origin, key_hash = excluded.key_hash,
                 allow_strokes = excluded.allow_strokes, allow_output = excluded.allow_output, allow_mute_os = excluded.allow_mute_os,
                 enabled = excluded.enabled, created_at = excluded.created_at, last_seen_at = excluded.last_seen_at",
            params![a.id, a.name, a.origin, a.key_hash, a.allow_strokes, a.allow_output, a.allow_mute, a.enabled, a.created_at, a.last_seen_at],
        )
        .map(|_| ())
        .map_err(|e| format!("Could not save the app: {e}"))
    }

    pub fn forget_app(&mut self, id: &str) -> Result<(), String> {
        let db = self.db.as_ref().ok_or("These settings are open read-only.")?;
        db.execute("DELETE FROM ws_apps WHERE id = ?1", params![id]).map(|_| ()).map_err(|e| format!("Could not forget the app: {e}"))
    }
}
