//! The JSON that goes over the socket (`websocket.md` §6): requests read,
//! events and replies written.

use plover_backend::json::{self as reader, Value};

use super::{Allow, Streams};
use crate::json::{self, Object};
use crate::{EngineStatus, InputStatus, StrokeEvent, Translated};

/// The first message.
pub enum Hello {
    Key(String),
    Code(String),
}

/// A request after `hello`.
pub enum Request {
    /// Each `None` stays as it is.
    Subscribe { strokes: Option<bool>, output: Option<bool>, status: Option<bool> },
    GetStatus,
    Mute(bool),
    Lookup { text: String, limit: usize },
    Ping,
    /// A type this version doesn't know, or a request missing what it needs.
    Bad(String),
}

/// `hello`: the app's name and its key or code. Else the close code and why.
pub fn hello(text: &str) -> Result<(String, Hello), (u16, &'static str)> {
    let message = reader::parse(text).map_err(|_| (4000, "The first message is a hello object."))?;
    if field(&message, "type") != Some("hello") {
        return Err((4000, "The first message is a hello."));
    }
    if !matches!(message.get("v"), Some(Value::Number(n)) if n == "1") {
        return Err((4000, "Only version 1 is spoken here."));
    }
    let name = field(&message, "app").unwrap_or_default().chars().filter(|c| !c.is_control()).take(40).collect::<String>();
    let name = if name.trim().is_empty() { "Unnamed app".to_owned() } else { name.trim().to_owned() };
    match (field(&message, "key"), field(&message, "code")) {
        (Some(key), _) => Ok((name, Hello::Key(key.to_owned()))),
        (None, Some(code)) => Ok((name, Hello::Code(code.to_owned()))),
        _ => Err((4000, "A hello has a key or a pairing code.")),
    }
}

/// A request and its `req`, to answer with.
pub fn request(text: &str) -> (Option<String>, Request) {
    let Ok(message) = reader::parse(text) else { return (None, Request::Bad("A request is a JSON object.".into())) };
    let req = field(&message, "req").filter(|r| r.len() <= 32).map(str::to_owned);
    let flag = |key: &str| message.get(key).and_then(Value::as_bool);
    let request = match field(&message, "type").unwrap_or_default() {
        "subscribe" => Request::Subscribe { strokes: flag("strokes"), output: flag("output"), status: flag("status") },
        "get_status" => Request::GetStatus,
        "mute_os" => flag("muted").map_or(Request::Bad("mute_os needs muted: true or false.".into()), Request::Mute),
        "lookup" => match field(&message, "text").filter(|t| !t.trim().is_empty()) {
            Some(text) => {
                let limit = match message.get("limit") {
                    Some(Value::Number(n)) => n.parse::<usize>().unwrap_or(10).clamp(1, 50),
                    _ => 10,
                };
                Request::Lookup { text: text.to_owned(), limit }
            }
            None => Request::Bad("lookup needs text.".into()),
        },
        "ping" => Request::Ping,
        "hello" => Request::Bad("Already said hello.".into()),
        other => Request::Bad(format!("Unknown request: {other}")),
    };
    (req, request)
}

fn field<'a>(message: &'a Value, key: &str) -> Option<&'a str> {
    message.get(key).and_then(Value::as_str)
}

fn with_req(object: Object, req: Option<&str>) -> Object {
    match req {
        Some(req) => object.str("req", req),
        None => object,
    }
}

pub fn reply(req: Option<&str>, fields: impl FnOnce(Object) -> Object) -> String {
    fields(with_req(Object::new().str("type", "reply"), req).bool("ok", true)).build()
}

pub fn failed(req: Option<&str>, error: &str) -> String {
    with_req(Object::new().str("type", "reply"), req).bool("ok", false).str("error", error).build()
}

pub fn pong(req: Option<&str>) -> String {
    with_req(Object::new().str("type", "pong"), req).build()
}

pub fn paired(app_id: &str, key: &str) -> String {
    Object::new().str("type", "paired").str("appId", app_id).str("key", key).build()
}

pub fn streams(s: Streams) -> String {
    Object::new().bool("strokes", s.strokes).bool("output", s.output).bool("status", s.status).build()
}

pub fn allow_json(a: Allow) -> String {
    Object::new().bool("strokes", a.strokes).bool("output", a.output).bool("mute", a.mute).build()
}

pub fn welcome(app_id: &str, name: &str, allow: Allow, subscribed: Streams) -> String {
    Object::new()
        .str("type", "welcome")
        .num("v", 1)
        .str("appId", app_id)
        .str("app", name)
        .str("server", "plover-life")
        .str("version", env!("CARGO_PKG_VERSION"))
        .raw("allow", &allow_json(allow))
        .raw("subscribed", &streams(subscribed))
        .build()
}

/// The `allow` event: the user changed what this app may have.
pub fn allow(a: Allow) -> String {
    format!("{{\"type\":\"allow\",{}", &allow_json(a)[1..])
}

pub fn status(req: Option<&str>, engine: Option<&EngineStatus>, input: Option<&InputStatus>, muted_by: Option<&str>) -> String {
    let object = with_req(Object::new().str("type", "status"), req);
    object
        .str("theory", engine.and_then(|e| e.theory).map_or("", |t| t.id()))
        .str("engine", engine.map_or("idle", |e| e.state.id()))
        .bool("running", engine.is_some_and(|e| e.running))
        .str("machine", input.and_then(|i| i.machine).map_or("", |m| m.id()))
        .str("connection", input.map_or("disconnected", |i| i.state.connection.id()))
        .bool("muted", muted_by.is_some())
        .str("mutedBy", muted_by.unwrap_or(""))
        .build()
}

pub fn stroke(event: &StrokeEvent) -> String {
    Object::new()
        .str("type", "stroke")
        .num("id", event.id)
        .str("outline", &event.stroke.to_outline())
        .raw("keys", &json::strings(event.stroke.keys()))
        .str("source", event.source.id())
        .num("time", event.time_ms)
        .build()
}

/// `Translated` as the paper tape gets it, with its type in front.
pub fn output(translated: &Translated) -> String {
    format!("{{\"type\":\"output\",{}", &translated.to_json()[1..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_hello_and_requests() {
        let (name, hello) = hello(r#"{"type":"hello","v":1,"app":"Falco\u0007Type","key":"ab"}"#).unwrap();
        assert!(name == "FalcoType" && matches!(hello, Hello::Key(k) if k == "ab"));
        assert!(matches!(super::hello(r#"{"type":"hello","v":1,"code":"K7QM-2XPD"}"#), Ok((n, Hello::Code(_))) if n == "Unnamed app"));
        assert_eq!(super::hello(r#"{"type":"hello","v":2,"key":"x"}"#).err().map(|e| e.0), Some(4000));
        assert_eq!(super::hello(r#"{"type":"hello","v":1}"#).err().map(|e| e.0), Some(4000));
        assert_eq!(super::hello("[]").err().map(|e| e.0), Some(4000));

        assert!(matches!(request(r#"{"type":"mute_os","req":"m","muted":true}"#), (Some(r), Request::Mute(true)) if r == "m"));
        assert!(matches!(request(r#"{"type":"lookup","text":"cat","limit":500}"#), (None, Request::Lookup { limit: 50, .. })));
        assert!(matches!(request(r#"{"type":"subscribe","output":false}"#).1, Request::Subscribe { strokes: None, output: Some(false), status: None }));
        assert!(matches!(request(r#"{"type":"fly"}"#).1, Request::Bad(e) if e.contains("fly")));
        assert_eq!(failed(Some("x"), "no"), r#"{"type":"reply","req":"x","ok":false,"error":"no"}"#);
        assert_eq!(allow(Allow { strokes: true, output: false, mute: true }), r#"{"type":"allow","strokes":true,"output":false,"mute":true}"#);
    }
}
