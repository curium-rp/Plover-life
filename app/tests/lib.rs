//! Shared helpers for the catalog test targets in `app/tests/`.

use plover_api::MachineKind;
use plover_backend::Stroke;
use plover_console::hook::{self, Link};
use plover_frontend::control::{split_line, Reply};
use plover_frontend::hook::Hook;
use plover_frontend::StrokeEvent;

/// Builds a stroke event from an outline in Plover notation.
pub fn stroke_event(id: u64, outline: &str) -> StrokeEvent {
    StrokeEvent {
        id,
        stroke: Stroke::parse(outline).unwrap(),
        positions: Default::default(),
        source: MachineKind::Keyboard,
        time_ms: 0,
    }
}

/// Connects a console [`Link`] to the test [`Hook`].
pub fn console(hook: &Hook) -> Link {
    hook::connect(hook.standalone())
}

/// Runs a single console command line against `link`.
pub fn run(link: &Link, line: &str) -> Reply {
    split_line(line).map_or_else(Reply::failed, |args| link.run(&args))
}

/// Runs `line` and asserts that it succeeded (`code == 0`).
pub fn done(link: &Link, line: &str) -> Reply {
    let reply = run(link, line);
    assert_eq!(reply.code, 0, "{line}: {}", reply.message);
    reply
}
