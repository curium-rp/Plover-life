//! The console manager: `plover-life console`.
//!
//! With no command in a terminal it is the setup screen, with vim's keys,
//! and steno types behind it unless the GUI or another console types
//! already. With a command, or lines on stdin, it answers and exits, for
//! scripts and tests, and never types. It controls the running app, or works
//! alone when none is running (`frontend::control`). There is no WebView in
//! any of it.

mod link;
mod menu;
mod run;
mod screen;
mod text;

#[doc(hidden)]
pub mod hook {
    pub use crate::link::Link;

    pub fn connect(own: plover_frontend::Control) -> Link {
        Link::with(own, || false)
    }

    pub fn after_typing(link: &Link, typed: &[&str]) -> String {
        crate::screen::after_typing(link, typed)
    }
}

use std::ffi::OsString;
use std::io::{BufRead, ErrorKind, IsTerminal, Write};

use plover_frontend::control::{help_table, split_line, Reply, COMMANDS, FAILED};
use plover_frontend::reader::{self, Value};

use link::Link;
use text::{safe, width};

/// Runs the console. Returns the exit code: 0 done, 1 found nothing, 2 failed.
pub fn run(args: Vec<OsString>) -> i32 {
    let Ok(mut args) = args.into_iter().map(OsString::into_string).collect::<Result<Vec<String>, _>>() else {
        eprintln!("An argument is not valid Unicode.");
        return FAILED;
    };
    // Only before `--`: after it everything is text.
    let options_end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let json = args[..options_end].iter().any(|a| a == "--json");
    let mut at = 0;
    args.retain(|a| {
        at += 1;
        !(at <= options_end && a == "--json")
    });

    if matches!(args.first().map(String::as_str), Some("--help" | "-h" | "help")) {
        if json {
            return show(&help_table(), true);
        }
        write_out(&usage());
        return 0;
    }
    // `run` was steno with no screen. The screen now types itself.
    if args.first().is_some_and(|a| a == "run") {
        if json || args.len() > 1 {
            eprintln!("run takes nothing. It is now just: plover-life console");
            return FAILED;
        }
        args.clear();
    }
    if !args.is_empty() {
        return show(&Link::new(|| false).run(&args), json);
    }
    plover_frontend::terminal::ensure_console();
    if !std::io::stdin().is_terminal() {
        return script(&Link::new(|| false), json);
    }
    if json || !std::io::stdout().is_terminal() {
        eprintln!("Give a command, for example: search cat --json");
        return FAILED;
    }
    run::run()
}

/// One command a line on stdin. Returns the worst exit code.
fn script(link: &Link, json: bool) -> i32 {
    let mut code = 0;
    for (number, line) in std::io::stdin().lock().lines().enumerate() {
        let Ok(line) = line else {
            eprintln!("Line {} is not UTF-8.", number + 1);
            return FAILED;
        };
        let line = line.trim_start_matches('\u{feff}').trim_start().trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if matches!(line.trim_end(), "q" | "quit") {
            break;
        }
        let reply = split_line(line.trim_start_matches(':')).map_or_else(Reply::failed, |args| link.run(&args));
        code = code.max(show(&reply, json));
    }
    code
}

fn show(reply: &Reply, json: bool) -> i32 {
    for warning in &reply.warnings {
        eprintln!("warning: {}", safe(warning));
    }
    if reply.code == FAILED {
        eprintln!("{}", reply.message.lines().map(safe).collect::<Vec<_>>().join("\n"));
    } else if json {
        write_out(&format!("{}\n", text::ascii_json(&reply.data)));
    } else {
        write_out(&readable(reply));
    }
    reply.code
}

fn readable(reply: &Reply) -> String {
    let mut out = String::new();
    if let Some(table) = reply.table.as_ref().filter(|t| !t.rows.is_empty()) {
        out.push_str(&format!("{}\n\n", safe(&table.title)));
        let rows: Vec<Vec<String>> = table.rows.iter().map(|r| r.cells.iter().map(|c| safe(c)).collect()).collect();
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        // One long value doesn't push the next column away from every row.
        let widths: Vec<usize> = (0..columns).map(|i| rows.iter().filter_map(|r| r.get(i)).map(|c| width(c)).max().unwrap_or(0).min(40)).collect();
        for row in &rows {
            let mut line = String::new();
            for (i, cell) in row.iter().enumerate() {
                line.push_str(cell);
                line.push_str(&" ".repeat(widths[i].saturating_sub(width(cell)) + 2));
            }
            out.push_str(line.trim_end());
            out.push('\n');
        }
        if table.total > rows.len() {
            out.push_str(&format!("\n{} of {}. --limit shows more.\n", rows.len(), table.total));
        }
    }
    if !reply.message.is_empty() {
        out.push_str(&format!("{}\n", reply.message.lines().map(safe).collect::<Vec<_>>().join("\n")));
    } else if out.is_empty()
        && let Ok(Value::Object(fields)) = reader::parse(&reply.data)
    {
        for (key, value) in fields {
            out.push_str(&format!("{key}: {}\n", safe(&value.to_json())));
        }
    }
    out
}

fn write_out(text: &str) {
    let mut out = std::io::stdout().lock();
    if let Err(error) = out.write_all(text.as_bytes()).and_then(|()| out.flush())
        && error.kind() != ErrorKind::BrokenPipe
    {
        eprintln!("Could not write the output: {error}");
    }
}

fn usage() -> String {
    let mut out = String::from(
        "Plover-life console: controls the running app, or works alone when none is running.

  plover-life console                       the setup screen, and steno typing
                                            until it closes (unless the app types)
  plover-life console <command> [--json]    one command. It never types
  <lines> | plover-life console             a command on each line

Commands:
",
    );
    for command in COMMANDS {
        out.push_str(&format!("  {:<38} {}\n", command.usage, command.about));
    }
    out.push_str(
        "
Search knows dictionary entries only: not compounds, not the .py rules.
In PowerShell, quote what starts with # or has braces:
  plover-life console search '#KAT'
  plover-life console search '{PLOVER:TOGGLE}'
Put -- before text that starts with --.
On a piped line, options go before the outline or name, and the spaces
around the text are dropped unless -- comes first.
Windows PowerShell 5 pipes accents as ?, so there:
  $OutputEncoding = [System.Text.UTF8Encoding]::new($false)
  Get-Content -Encoding UTF8 cmds.txt | plover-life console

Exit code: 0 done, 1 found nothing, 2 failed.
",
    );
    out
}
