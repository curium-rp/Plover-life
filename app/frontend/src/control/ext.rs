//! `ext`: the local WebSocket for practice apps such as FalcoType
//! (`ALL_md/websocket.md` §11). The Extensions screen runs these too.

use std::sync::Arc;

use plover_backend::extensions::App;
use plover_backend::json::{self as reader, Value};

use super::args::Args;
use super::commands::changed_to;
use super::reply::{Reply, Row, Table};
use super::Control;
use crate::extensions::Extensions;
use crate::json::Object;

const HELP: &str = "ext                        the server, the pairing code and the paired apps
ext on | off               turn the server on or off
ext port <n>               its port on 127.0.0.1 (1024 to 65535)
ext pair                   a one-time code to type in the app (2 minutes)
ext cancel                 drop the code
ext approve | deny         answer an app that gave the right code
ext allow <app> strokes|output|mute on|off
ext pause | resume <app>   stop or let it connect
ext reset <app>            a new key: the app pairs again with a new code
ext forget <app>           delete it
ext unmute                 end practice mute";

impl Control {
    pub(super) fn ext(self: &Arc<Self>, args: &Args) -> Result<Reply, String> {
        let words: Vec<&str> = args.words.iter().map(String::as_str).collect();
        match words.as_slice() {
            [] | ["status"] => self.ext_status(),
            ["help"] => Ok(Reply::done(HELP)),
            [on @ ("on" | "off")] => {
                let on = *on == "on";
                self.save_command(&[changed_to("app.extensions", "enabled", Value::Bool(on))], |_| true)?;
                Ok(self.ext_done(if on { "Extensions are on." } else { "Extensions are off." }))
            }
            ["port", port] => {
                let port = port.parse::<u16>().ok().filter(|p| *p >= 1024).ok_or("The port is a number from 1024 to 65535.")?;
                self.save_command(&[changed_to("app.extensions", "port", Value::Number(port.to_string()))], |_| true)?;
                Ok(self.ext_done(&format!("Extensions use port {port}.")))
            }
            ["pair"] => {
                let (code, expires) = self.extensions()?.new_code(None)?;
                Ok(code_reply(&format!("Pairing code {code}. Type it in the app within 2 minutes."), &code, expires))
            }
            ["cancel"] => {
                let had = self.extensions()?.cancel_code();
                Ok(self.ext_done(if had { "The pairing code is gone." } else { "There was no pairing code." }))
            }
            [answer @ ("approve" | "deny")] => {
                let allow = *answer == "approve";
                let name = self.extensions()?.answer(allow)?;
                Ok(self.ext_done(&if allow { format!("{name} is paired.") } else { format!("{name} was not allowed.") }))
            }
            ["allow", app, what, on @ ("on" | "off")] => {
                let ext = self.extensions()?;
                let mut app = ext.app_named(app)?;
                let on = *on == "on";
                match *what {
                    "strokes" => app.allow_strokes = on,
                    "output" => app.allow_output = on,
                    "mute" => app.allow_mute = on,
                    _ => return Err("Allow strokes, output or mute.".into()),
                }
                ext.update(&app)?;
                Ok(self.ext_done(&format!("{}: {what} {}.", app.name, if on { "allowed" } else { "not allowed" })))
            }
            [pause @ ("pause" | "resume"), app] => {
                let ext = self.extensions()?;
                let app = App { enabled: *pause == "resume", ..ext.app_named(app)? };
                ext.update(&app)?;
                Ok(self.ext_done(&format!("{} is {}.", app.name, if app.enabled { "allowed to connect" } else { "paused" })))
            }
            ["reset", app] => {
                let ext = self.extensions()?;
                let app = ext.app_named(app)?;
                let (code, expires) = ext.reset(&app)?;
                Ok(code_reply(&format!("{}'s key is reset. To pair it again, type {code} in it within 2 minutes.", app.name), &code, expires))
            }
            ["forget", app] => {
                let ext = self.extensions()?;
                let app = ext.app_named(app)?;
                ext.forget(&app)?;
                Ok(self.ext_done(&format!("{} is forgotten.", app.name)))
            }
            ["unmute"] => {
                let had = self.extensions()?.release_mute();
                Ok(self.ext_done(if had { "Practice mute is off." } else { "Practice mute was off." }))
            }
            _ => Err(format!("Not an ext command. `ext help` lists them:\n{HELP}")),
        }
    }

    fn extensions(&self) -> Result<&Arc<Extensions>, String> {
        self.extensions.as_ref().ok_or_else(|| "That needs steno running. Start plover-life, or open plover-life console, then try again.".into())
    }

    fn ext_json(&self) -> String {
        match &self.extensions {
            Some(ext) => ext.status_json(),
            None => {
                let value = |key: &str| self.store.value("app.extensions", key).map(|v| v.to_json()).unwrap_or_else(|| "null".into());
                Object::new()
                    .raw("enabled", &value("enabled"))
                    .raw("port", &value("port"))
                    .bool("listening", false)
                    .str("error", "The app isn't running.")
                    .raw("pending", "null")
                    .raw("asking", "null")
                    .bool("muted", false)
                    .str("mutedBy", "")
                    .raw("apps", "[]")
                    .build()
            }
        }
    }

    /// A change's message, with the status as its data for the screen.
    fn ext_done(&self, message: &str) -> Reply {
        Reply { data: self.ext_json(), ..Reply::done(message) }
    }

    fn ext_status(&self) -> Result<Reply, String> {
        let data = self.ext_json();
        let status = reader::parse(&data).map_err(|e| e.to_string())?;
        let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
        let flag = |v: &Value, k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        let port = status.get("port").map(Value::to_json).unwrap_or_default();
        let row = |name: &str, value: String| Row { cells: vec![name.to_owned(), value, String::new()], id: name.to_owned(), ..Row::default() };
        let server = match (flag(&status, "listening"), flag(&status, "enabled"), text(&status, "error")) {
            (true, _, _) => format!("on, 127.0.0.1:{port}"),
            (false, true, error) if !error.is_empty() => format!("on, not listening: {error}"),
            (false, true, _) => "on, starting".into(),
            (false, false, _) => format!("off (port {port})"),
        };
        let mut rows = vec![row("server", server)];
        if let Some(pending) = status.get("pending").filter(|p| p.as_object().is_some()) {
            rows.push(row("pairing", format!("code {}", text(pending, "code"))));
        }
        if let Some(asking) = status.get("asking").filter(|a| a.as_object().is_some()) {
            rows.push(row("asking", format!("{} asks to pair: ext approve, or ext deny", text(asking, "app"))));
        }
        if flag(&status, "muted") {
            rows.push(row("muted", format!("by {}: ext unmute ends it", text(&status, "mutedBy"))));
        }
        let none = Vec::new();
        let apps = match status.get("apps") {
            Some(Value::Array(apps)) => apps,
            _ => &none,
        };
        for app in apps {
            let allow = app.get("allow");
            let allowed: Vec<&str> =
                ["strokes", "output", "mute"].into_iter().filter(|k| allow.and_then(|a| a.get(k)).and_then(Value::as_bool) == Some(true)).collect();
            let state = if !flag(app, "enabled") {
                "paused"
            } else if !flag(app, "hasKey") {
                "waiting to pair again"
            } else if flag(app, "connected") {
                "connected"
            } else {
                "offline"
            };
            let origin = text(app, "origin");
            rows.push(Row {
                cells: vec![text(app, "name"), state.into(), if allowed.is_empty() { "nothing allowed".into() } else { allowed.join(", ") }],
                id: text(app, "id"),
                detail: format!("id {}, {}", text(app, "id"), if origin.is_empty() { "native app".into() } else { format!("from {origin}") }),
                ..Row::default()
            });
        }
        let total = rows.len();
        Ok(Reply::table(Table { kind: "ext".into(), title: "Extensions".into(), total, rows, ..Table::default() }, data))
    }
}

fn code_reply(message: &str, code: &str, expires: u64) -> Reply {
    Reply { data: Object::new().str("message", message).str("code", code).num("expiresAt", expires).build(), ..Reply::done(message) }
}
