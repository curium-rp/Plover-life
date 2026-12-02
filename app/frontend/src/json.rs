//! A small JSON writer for the view models sent to the GUI. Standard library
//! only, so `frontend` keeps no dependencies.

use std::fmt::Write;

/// A JSON string literal.
pub use plover_backend::json::quote as string;

/// A JSON array of strings.
pub fn strings<S: AsRef<str>>(items: impl IntoIterator<Item = S>) -> String {
    let parts: Vec<String> = items.into_iter().map(|s| string(s.as_ref())).collect();
    format!("[{}]", parts.join(","))
}

/// Builds one JSON object, field by field.
#[derive(Default)]
pub struct Object {
    out: String,
}

impl Object {
    pub fn new() -> Object {
        Object::default()
    }

    fn key(&mut self, key: &str) {
        self.out.push(if self.out.is_empty() { '{' } else { ',' });
        self.out.push_str(&string(key));
        self.out.push(':');
    }

    pub fn str(mut self, key: &str, value: &str) -> Object {
        self.key(key);
        self.out.push_str(&string(value));
        self
    }

    pub fn num(mut self, key: &str, value: impl std::fmt::Display) -> Object {
        self.key(key);
        let _ = write!(self.out, "{value}");
        self
    }

    pub fn bool(mut self, key: &str, value: bool) -> Object {
        self.key(key);
        self.out.push_str(if value { "true" } else { "false" });
        self
    }

    /// A value that is already JSON.
    pub fn raw(mut self, key: &str, json: &str) -> Object {
        self.key(key);
        self.out.push_str(json);
        self
    }

    pub fn build(self) -> String {
        if self.out.is_empty() { "{}".into() } else { self.out + "}" }
    }
}
