//! What a command answers. The same shape in this process and over the link.

use plover_backend::json::{self as reader, Value};

use crate::json::{self, Object};

/// The command worked.
pub const DONE: i32 = 0;
/// It worked, and found nothing.
pub const NOTHING: i32 = 1;
/// It could not be done.
pub const FAILED: i32 = 2;

#[derive(Clone, Debug, Default)]
pub struct Row {
    pub cells: Vec<String>,
    /// What a command would name this row by: a file, a key, a setting.
    pub id: String,
    /// The value behind the row, as a command takes it.
    pub value: String,
    /// All of it, for the line under the table.
    pub detail: String,
    /// The values it can take, if those are few.
    pub options: Vec<String>,
    pub dim: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Table {
    /// `search`, `stack`, `entries`, `settings`, `status` or `help`.
    pub kind: String,
    pub title: String,
    /// The theory the rows belong to, when that matters.
    pub theory: String,
    /// The dictionary the rows are from, for `entries`.
    pub file: String,
    /// What the rows show, as `--expected` takes it, for `stack`.
    pub shows: String,
    pub rows: Vec<Row>,
    /// How many there are, shown or not.
    pub total: usize,
}

#[derive(Clone, Debug)]
pub struct Reply {
    pub code: i32,
    pub message: String,
    pub warnings: Vec<String>,
    pub table: Option<Table>,
    /// The result as data, for `--json`.
    pub data: String,
    /// The command that takes this change back; empty if there is none.
    pub undo: Vec<String>,
    /// The program ends once this is sent. Not part of what is sent.
    pub then_quit: bool,
}

impl Reply {
    pub fn done(message: impl Into<String>) -> Reply {
        let message = message.into();
        let data = Object::new().str("message", &message).build();
        Reply { code: DONE, message, warnings: Vec::new(), table: None, data, undo: Vec::new(), then_quit: false }
    }

    pub fn failed(message: impl Into<String>) -> Reply {
        Reply { code: FAILED, ..Reply::done(message) }
    }

    pub fn table(table: Table, data: String) -> Reply {
        Reply { table: Some(table), data, ..Reply::done("") }
    }

    /// With the command that takes it back.
    pub fn undo<S: AsRef<str>>(mut self, args: &[S]) -> Reply {
        self.undo = args.iter().map(|a| a.as_ref().to_owned()).collect();
        self
    }

    pub(crate) fn to_json(&self) -> String {
        let table = self.table.as_ref().map_or_else(
            || "null".to_owned(),
            |t| {
                let rows: Vec<String> = t
                    .rows
                    .iter()
                    .map(|r| {
                        Object::new()
                            .raw("cells", &json::strings(&r.cells))
                            .str("id", &r.id)
                            .str("value", &r.value)
                            .str("detail", &r.detail)
                            .raw("options", &json::strings(&r.options))
                            .bool("dim", r.dim)
                            .build()
                    })
                    .collect();
                Object::new()
                    .str("kind", &t.kind)
                    .str("title", &t.title)
                    .str("theory", &t.theory)
                    .str("file", &t.file)
                    .str("shows", &t.shows)
                    .num("total", t.total)
                    .raw("rows", &format!("[{}]", rows.join(",")))
                    .build()
            },
        );
        Object::new()
            .num("code", self.code)
            .str("message", &self.message)
            .raw("warnings", &json::strings(&self.warnings))
            .raw("table", &table)
            .raw("data", &self.data)
            .raw("undo", &json::strings(&self.undo))
            .build()
    }

    pub(crate) fn from_json(text: &str) -> Option<Reply> {
        let v = reader::parse(text).ok()?;
        let table = match v.get("table")? {
            Value::Null => None,
            t => Some(Table {
                kind: text_of(t, "kind"),
                title: text_of(t, "title"),
                theory: text_of(t, "theory"),
                file: text_of(t, "file"),
                shows: text_of(t, "shows"),
                total: number(t, "total"),
                rows: items(t, "rows")
                    .iter()
                    .map(|r| Row {
                        cells: texts(r, "cells"),
                        id: text_of(r, "id"),
                        value: text_of(r, "value"),
                        detail: text_of(r, "detail"),
                        options: texts(r, "options"),
                        dim: flag(r, "dim"),
                    })
                    .collect(),
            }),
        };
        Some(Reply {
            code: match v.get("code")? {
                Value::Number(n) => n.parse().ok()?,
                _ => return None,
            },
            message: text_of(&v, "message"),
            warnings: texts(&v, "warnings"),
            table,
            data: v.get("data")?.to_json(),
            undo: texts(&v, "undo"),
            then_quit: false,
        })
    }
}

pub(crate) fn text_of(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or("").to_owned()
}

pub(crate) fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

pub(crate) fn number(value: &Value, key: &str) -> usize {
    match value.get(key) {
        Some(Value::Number(n)) => n.parse().unwrap_or(0),
        _ => 0,
    }
}

pub(crate) fn items<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    match value.get(key) {
        Some(Value::Array(items)) => items,
        _ => &[],
    }
}

pub(crate) fn texts(value: &Value, key: &str) -> Vec<String> {
    items(value, key).iter().filter_map(Value::as_str).map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "retired: end_to_end covers it, run when this changes"]
    fn survives_the_link() {
        let row = Row { cells: vec!["KAT".into(), "line\nbreak".into()], id: "KAT".into(), options: vec!["on".into()], ..Row::default() };
        let mut reply = Reply::table(Table { kind: "entries".into(), shows: "[]".into(), total: 7, rows: vec![row], ..Table::default() }, r#"{"n":7}"#.into());
        reply.undo = vec!["del".into(), "KAT".into()];
        let wire = reply.to_json();
        assert!(!wire.contains('\n'), "a reply is one line");
        let back = Reply::from_json(&wire).unwrap();
        assert_eq!(back.to_json(), wire);
        assert_eq!(back.table.unwrap().shows, "[]");
    }
}
