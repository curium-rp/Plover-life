//! The commands. They are the same in a running app and standalone.

use std::path::Path;
use std::sync::Arc;

use plover_backend::databases;
use plover_backend::dictionary::Edit;
use plover_backend::json::{self as reader, Value};
use plover_backend::settings::Change;
use plover_backend::{Output, StackItem, Theory};

use super::args::Args;
use super::reply::{flag, items, number, text_of, Reply, Row, Table, NOTHING};
use super::{Control, WindowState};
use crate::json::{self, Object};
use crate::library::unchanged;
use crate::store::{patch_of, read_patch, Setting};
use crate::translator::{LoadState, Translator};

pub struct Help {
    pub name: &'static str,
    pub usage: &'static str,
    pub about: &'static str,
}

const fn help(name: &'static str, usage: &'static str, about: &'static str) -> Help {
    Help { name, usage, about }
}

/// Every command, as `help` lists them.
pub const COMMANDS: &[Help] = &[
    help("search", "search <word or outline>", "find outlines (--theory, --limit; --advanced: every way to write it)"),
    help("stack", "stack", "the theory's dictionaries, top first"),
    help("entries", "entries <dict> [filter]", "the entries in one dictionary"),
    help("shadows", "shadows", "the outlines a higher dictionary hides, by pair (--limit rows each, in --json)"),
    help("add", "add [--in <dict>] <outline> <text>", "new entry, in user.json unless --in"),
    help("change", "change [--in <dict>] <outline> <text>", "change the entry that answers"),
    help("del", "del [--in <dict>] <outline>", "delete the entry that answers"),
    help("dict", "dict <log|diff|reset|undo|revert|goto|restore|cleanup|squash|forget|backups|keep|updates|export|tables|table> ...", "edit history and module tables: `dict help`"),
    help("stock", "stock <status|accept|reject|rollback|diff> ...", "the stock dictionaries and their updates: `stock help`"),
    help("pack", "pack <build|verify|diff|patch|fold> ...", "make the stock packs (for developers): `pack help`"),
    help("enable", "enable <dict>", "turn a dictionary on"),
    help("disable", "disable <dict>", "turn a dictionary off"),
    help("move", "move <dict> <place>", "1 is the top"),
    help("include", "include <file>", "put a .json or .modal file on the stack"),
    help("remove", "remove <dict>", "take it off the stack, keep the file"),
    help("theory", "theory [plover|lapwing]", "show or switch the theory"),
    help("protocol", "protocol <hid|gemini|keyboard> [port]", "switch the machine"),
    help("ports", "ports", "the serial ports plugged in"),
    help("settings", "settings [filter]", "every setting"),
    help("set", "set <setting> <value>", "change a setting"),
    help("reset", "reset <setting>", "back to its default"),
    help("status", "status", "what is running"),
    help("ext", "ext [on|off|pair|approve|deny|...]", "apps on the local WebSocket, such as FalcoType: `ext help`"),
    help("reload", "reload", "read the dictionary files again"),
    help("on", "on", "engine on (app running)"),
    help("off", "off", "engine off (app running)"),
    help("reconnect", "reconnect", "restart the steno machine (app running)"),
    help("show", "show", "show the app's window (GUI running)"),
    help("hide", "hide", "hide it to the tray (GUI running)"),
    help("stop", "stop", "quit the GUI, or the console that types (app running)"),
    help("help", "help", "this list"),
];

/// Outlines listed on a search row; the detail line has them all.
const OUTLINES_SHOWN: usize = 5;

impl Control {
    /// Runs one command: its name, then its arguments.
    pub fn execute(self: &Arc<Self>, args: &[String]) -> Reply {
        let args = match Args::parse(args) {
            Ok(args) => args,
            Err(error) => return Reply::failed(error),
        };
        self.look_again();
        let mut reply = self.run(&args).unwrap_or_else(Reply::failed);
        reply.warnings.extend(self.store.warnings());
        if matches!(args.name.as_str(), "search" | "stack" | "entries") && args.theory.is_none() {
            reply.warnings.extend(self.translator.status().problems);
        }
        reply.warnings.dedup();
        reply
    }

    fn run(self: &Arc<Self>, args: &Args) -> Result<Reply, String> {
        let name = args.name.as_str();
        const FOR_A_THEORY: [&str; 12] = ["search", "s", "add", "change", "del", "enable", "disable", "move", "remove", "include", "restore", "dict"];
        const GUARDED: [&str; 13] = ["change", "del", "enable", "disable", "move", "remove", "restore", "theory", "protocol", "set", "reset", "on", "off"];
        if args.expected.is_some() && !GUARDED.contains(&name) {
            return Err(format!("`{name}` doesn't take --expected."));
        }
        if args.theory.is_some() && !FOR_A_THEORY.contains(&name) {
            return Err("--theory is for search and dictionary changes. Switch with `theory <name>`.".into());
        }
        match name {
            "search" | "s" => self.search(args),
            "stack" | "dicts" => self.stack(),
            "shadows" => self.shadows(args),
            "entries" => self.entries(args),
            "add" => self.add(args),
            "change" => self.edit_found(args, false),
            "del" => self.edit_found(args, true),
            "dict" => self.dict(args),
            "stock" => self.stock(args),
            "pack" => super::pack::run(args),
            "enable" | "disable" => self.change_stack(args, 1, |stack, at| {
                stack[at].enabled = name == "enable";
                Ok(format!("{} is {}.", short_name(&stack[at].file), if stack[at].enabled { "on" } else { "off" }))
            }),
            "move" => self.change_stack(args, 2, |stack, at| {
                let last = stack.len();
                let place = args.words.get(1).and_then(|w| w.parse::<usize>().ok()).filter(|n| (1..=last).contains(n));
                let place = place.ok_or_else(|| format!("The place is a number from 1 to {last}."))?;
                let item = stack.remove(at);
                let message = format!("{} is number {place}.", short_name(&item.file));
                stack.insert(place - 1, item);
                Ok(message)
            }),
            "remove" => self.change_stack(args, 1, |stack, at| {
                Ok(format!("{} is off the stack. The file is still there.", short_name(&stack.remove(at).file)))
            }),
            "include" => self.include(args),
            "restore" => self.restore(args), // how undo puts a stack back
            "theory" => self.switch_theory(args),
            "protocol" => self.protocol(args),
            "ports" => Ok(ports()),
            "settings" => self.settings(args),
            "set" => self.set(args, false),
            "reset" => self.set(args, true),
            "status" => self.status(),
            "ext" => self.ext(args),
            "reload" => self.reload(),
            "on" | "off" => {
                self.needs_app()?;
                let was_on = self.translator.status().running;
                if args.expected.as_deref().is_some_and(|seen| seen != if was_on { "on" } else { "off" }) {
                    return Err("The engine was switched since, so it was left as it is.".into());
                }
                self.translator.set_enabled(name == "on");
                let reply = Reply::done(format!("Engine {name}."));
                let back = if was_on { "on" } else { "off" };
                Ok(if was_on == (name == "on") { reply } else { reply.undo(&[back, "--expected", name]) })
            }
            "reconnect" => {
                self.needs_app()?;
                self.reconnect()?;
                Ok(Reply::done("Reconnecting the machine."))
            }
            "show" | "hide" => {
                self.needs_app()?;
                if !self.has_window {
                    return Err("Steno is running without a window. For the window: stop, then start plover-life.".into());
                }
                self.tell(|l| l.window(name == "show"));
                Ok(Reply::done(if name == "show" { "The window is showing." } else { "The window is in the tray." }))
            }
            "stop" => {
                self.needs_app()?;
                if !args.words.is_empty() {
                    return Err("Usage: stop".into());
                }
                let mut reply = Reply::done("Steno is stopping.");
                reply.then_quit = true;
                Ok(reply)
            }
            "run" => Err("Steno types while the setup screen is open: plover-life console".into()),
            "help" => Ok(help_table()),
            _ => Err(format!("There is no `{name}` command. `help` lists them.")),
        }
    }

    fn needs_app(&self) -> Result<(), String> {
        if self.is_hosted() { Ok(()) } else { Err("That needs steno running. Start plover-life, or open plover-life console, then try again.".into()) }
    }

    // ---------- looking ----------

    fn search(&self, args: &Args) -> Result<Reply, String> {
        let query = args.words.join(" ");
        if query.trim().is_empty() {
            return Err("Search for what? For example: search cat".into());
        }
        let asked = args.theory.as_deref().map(theory_named).transpose()?;
        // Another theory is loaded beside the active one, never instead of it.
        let other = asked.filter(|&t| t != self.store.theory()).map(|theory| {
            let no_typing = Arc::new(|_: &Output| Err("Search doesn't type.".to_owned()));
            let translator = Translator::with_output(self.translator.folder(), no_typing);
            translator.use_store(self.store.clone());
            translator.set_theory_blocking(theory);
            (theory, translator)
        });
        let (theory, translator) = match &other {
            Some((theory, translator)) => (*theory, translator),
            None => (self.prepare(), self.translator.as_ref()),
        };
        Control::searchable(translator)?;
        if args.advanced {
            return advanced_reply(translator, theory, &query, args.limit);
        }
        let data = translator.search(&query, args.limit.unwrap_or(20))?;
        let found = parsed(&data)?;
        let rows: Vec<Row> = items(&found, "found")
            .iter()
            .map(|f| {
                let outlines = items(f, "outlines");
                let names: Vec<String> = outlines.iter().map(|o| text_of(o, "outline")).collect();
                let mut shown = names.iter().take(OUTLINES_SHOWN).cloned().collect::<Vec<_>>().join(", ");
                let more = names.len().saturating_sub(OUTLINES_SHOWN);
                if more > 0 {
                    shown.push_str(&format!(" +{more}"));
                }
                let all: Vec<String> = outlines.iter().map(|o| format!("{} ({})", text_of(o, "outline"), text_of(o, "dictionary"))).collect();
                let kind = text_of(f, "kind");
                let tag = if kind == "word" { text_of(f, "match") } else { kind };
                Row {
                    cells: vec![text_of(f, "text"), tag, shown, outlines.first().map(|o| text_of(o, "dictionary")).unwrap_or_default()],
                    id: names.first().cloned().unwrap_or_default(),
                    value: text_of(f, "translation"),
                    detail: all.join(", "),
                    ..Row::default()
                }
            })
            .collect();
        let mut title = format!("{theory}: {query}");
        if let Some(from) = found.get("fromOutline").filter(|f| !matches!(f, Value::Null)) {
            title.push_str(&format!(" writes {}", text_of(from, "translation")));
        }
        let empty = rows.is_empty();
        let mut reply = Reply::table(Table { kind: "search".into(), theory: theory.id().into(), title, total: number(&found, "total"), rows, ..Table::default() }, data);
        if empty {
            reply.code = NOTHING;
            reply.message = "Nothing found. Search knows the dictionaries' entries and what the rule modules write, not compounds: try --advanced.".into();
        }
        Ok(reply)
    }

    fn stack(&self) -> Result<Reply, String> {
        let theory = self.prepare();
        let data = self.library.list(theory)?;
        let list = parsed(&data)?;
        let rows: Vec<Row> = items(&list, "items")
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let on = flag(item, "enabled");
                let error = text_of(item, "error");
                let count = match item.get("count") {
                    Some(Value::Number(n)) => n.clone(),
                    _ => String::new(),
                };
                let note = if !error.is_empty() { error } else if count.is_empty() { text_of(item, "kind") } else { format!("{count} entries") };
                Row {
                    cells: vec![format!("{}", i + 1), if on { "on" } else { "off" }.into(), text_of(item, "name"), note],
                    id: text_of(item, "file"),
                    value: if on { "on" } else { "off" }.into(),
                    detail: text_of(item, "path"),
                    options: if flag(item, "editable") { vec!["edit".into()] } else { Vec::new() },
                    dim: !on,
                }
            })
            .collect();
        // From the same list as the rows, so it is exactly what they show.
        let shown: Vec<StackItem> =
            items(&list, "items").iter().map(|item| StackItem { file: text_of(item, "file"), enabled: flag(item, "enabled") }).collect();
        let table = Table {
            kind: "stack".into(),
            theory: theory.id().into(),
            title: format!("{theory} dictionaries, top first"),
            shows: StackItem::list_to_json(&shown).to_json(),
            total: rows.len(),
            rows,
            ..Table::default()
        };
        Ok(Reply::table(table, data))
    }

    /// What each dictionary hides below it: one row per pair, the winner's
    /// place first (`Translator::shadow_report`; `--json` is what the GUI gets).
    fn shadows(&self, args: &Args) -> Result<Reply, String> {
        let theory = self.prepare();
        Control::searchable(self.translator.as_ref())?;
        let data = self.translator.shadow_report(args.limit.unwrap_or(300).clamp(1, 5000))?;
        let report = parsed(&data)?;
        let rows: Vec<Row> = items(&report, "pairs")
            .iter()
            .map(|p| {
                let (hidden, repeats) = (number(p, "hidden"), number(p, "repeats"));
                let sample: Vec<String> = items(p, "rows")
                    .iter()
                    .filter(|r| !flag(r, "repeat"))
                    .take(OUTLINES_SHOWN)
                    .map(|r| format!("{} {} (wins: {})", text_of(r, "outline"), text_of(r, "text"), text_of(r, "byText").trim()))
                    .collect();
                Row {
                    cells: vec![text_of(p, "by"), format!("hides {hidden} in {}", text_of(p, "dictionary")), if repeats > 0 { format!("{repeats} repeat it") } else { String::new() }],
                    id: text_of(p, "file"),
                    value: text_of(p, "byFile"),
                    detail: sample.join(", "),
                    dim: hidden == 0,
                    ..Row::default()
                }
            })
            .collect();
        let empty = rows.is_empty();
        let table = Table { kind: "shadows".into(), theory: theory.id().into(), title: format!("{theory}: outlines a higher dictionary hides"), total: rows.len(), rows, ..Table::default() };
        let mut reply = Reply::table(table, data);
        if empty {
            reply.code = NOTHING;
            reply.message = "Nothing is hidden: no dictionary has an outline of one below it.".into();
        }
        Ok(reply)
    }

    fn entries(&self, args: &Args) -> Result<Reply, String> {
        let name = args.words.first().ok_or("Which dictionary? For example: entries user.json")?;
        let theory = self.prepare();
        let file = self.file_named(theory, name)?;
        let data = self.library.entries(theory, &file, &args.words[1..].join(" "), 0, args.limit.unwrap_or(200))?;
        let list = parsed(&data)?;
        let rows: Vec<Row> = items(&list, "rows")
            .iter()
            .map(|entry| {
                let (key, translation, above) = (text_of(entry, "key"), text_of(entry, "translation"), text_of(entry, "shadowedBy"));
                let note = if !flag(entry, "valid") {
                    "not steno".to_owned()
                } else if above.is_empty() {
                    String::new()
                } else {
                    format!("{above} wins")
                };
                Row {
                    cells: vec![key.clone(), translation.clone(), note.clone()],
                    detail: format!("{key}  {translation}"),
                    id: key,
                    value: translation,
                    dim: !note.is_empty(),
                    ..Row::default()
                }
            })
            .collect();
        let empty = rows.is_empty();
        let table = Table { kind: "entries".into(), theory: theory.id().into(), title: short_name(&file), total: number(&list, "matched"), file, rows, ..Table::default() };
        let mut reply = Reply::table(table, data);
        if empty {
            reply.code = NOTHING;
            reply.message = "No entries.".into();
        }
        Ok(reply)
    }

    fn settings(&self, args: &Args) -> Result<Reply, String> {
        let wanted = args.words.join(" ").trim().to_lowercase();
        let found: Vec<Setting> = self.store.list().into_iter().filter(|s| full_name(s).contains(&wanted)).collect();
        let data: Vec<String> = found
            .iter()
            .map(|s| {
                Object::new()
                    .str("key", &full_name(s))
                    .raw("value", &s.value.to_json())
                    .raw("default", &s.default.to_json())
                    .bool("changed", s.changed)
                    .build()
            })
            .collect();
        let rows: Vec<Row> = found
            .iter()
            .map(|s| {
                let options: Vec<String> = match &s.value {
                    Value::Bool(_) => vec!["on".into(), "off".into()],
                    _ => s.choices.iter().map(|&c| c.to_owned()).collect(),
                };
                let detail = if options.is_empty() { format!("default {}", shown(&s.default)) } else { options.join(" | ") };
                Row {
                    cells: vec![full_name(s), shown(&s.value), if s.changed { "changed" } else { "" }.into()],
                    id: full_name(s),
                    value: shown(&s.value),
                    detail,
                    options,
                    ..Row::default()
                }
            })
            .collect();
        let empty = rows.is_empty();
        let table = Table { kind: "settings".into(), title: "Settings".into(), total: rows.len(), rows, ..Table::default() };
        let mut reply = Reply::table(table, format!("[{}]", data.join(",")));
        if empty {
            reply.code = NOTHING;
            reply.message = "No setting has that in its name.".into();
        }
        Ok(reply)
    }

    /// Cheap: it loads nothing. The console asks every second.
    fn status(&self) -> Result<Reply, String> {
        let theory = self.store.theory();
        let status = self.translator.status();
        let app = self.is_hosted();
        let engine = if !app { "no app" } else if status.running { "on" } else { "off" };
        let (machine, machine_error) = match &self.input {
            Some(input) => {
                let input = input.status();
                let machine = format!("{} {}", input.machine.map_or("no machine", |m| m.id()), input.state.connection.id());
                (machine, input.state.error)
            }
            None => ("not running".to_owned(), String::new()),
        };
        let window_state = self.window_state();
        // Differs whenever anything the console shows could differ.
        let mut stamp = self.store.to_json();
        stamp.push_str(&format!("{}{}{}{}", status.revision, status.state.id(), status.running, window_state.id()));
        if !app {
            stamp.push_str(&self.source_stamp(theory));
        }
        let stamp = stamp.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
        let data = Object::new()
            .str("mode", if !app { "standalone" } else if self.has_window { "app" } else { "headless" })
            .str("window", window_state.id())
            .str("theory", theory.id())
            .str("engine", engine)
            .str("machine", &machine)
            .str("machine_error", &machine_error)
            .num("entries", status.entries)
            .str("state", status.state.id())
            .str("stamp", &format!("{stamp:016x}"))
            .build();
        let row = |name: &str, value: String| Row { cells: vec![name.to_owned(), value], id: name.to_owned(), ..Row::default() };
        let rows = vec![
            row("control", match (app, self.has_window, window_state) {
                (false, _, _) => "this console, no app running",
                (true, true, WindowState::TrayHeadless) => "the running app (in tray, headless)",
                (true, true, WindowState::TrayGui) => "the running app (in tray)",
                (true, true, _) => "the running app (window open)",
                (true, false, _) => "steno running with no window",
            }.into()),
            row("theory", theory.to_string()),
            row("engine", engine.into()),
            Row { detail: machine_error, ..row("machine", machine) },
            row("dictionaries", match status.state {
                LoadState::Idle => "not loaded until something needs them".into(),
                state => format!("{}, {} entries", state.id(), status.entries),
            }),
            row("settings", databases::Files::in_folder(&self.userdata).settings.display().to_string()),
            row("edits", databases::Files::in_folder(&self.userdata).edits.display().to_string()),
        ];
        Ok(Reply::table(Table { kind: "status".into(), title: "Status".into(), total: rows.len(), rows, ..Table::default() }, data))
    }

    // ---------- entries ----------

    /// The active theory, unless the change was meant for the other one:
    /// both can have a user.json.
    fn prepare_for(&self, args: &Args) -> Result<Theory, String> {
        let active = self.prepare();
        match args.theory.as_deref().map(theory_named).transpose()? {
            Some(meant) if meant != active => Err(format!("That was for {meant}, and {active} is active now. Nothing was changed.")),
            _ => Ok(active),
        }
    }

    fn add(&self, args: &Args) -> Result<Reply, String> {
        let (stroke, text) = outline_and_text(args)?;
        let theory = self.prepare_for(args)?;
        let file = self.file_named(theory, args.file.as_deref().unwrap_or("user.json"))?;
        let saved = self.change(|| self.library.edit(theory, &file, Edit::Add { stroke, translation: &text }))?;
        self.took_in(theory);
        let saved = parsed(&saved)?;
        let key = text_of(&saved, "key");
        let mut message = format!("Added {key} = {text} in {}.", short_name(&file));
        message.push_str(&self.hidden_by(theory, &file, &text_of(&saved, "shadowedBy")));
        Ok(Reply::done(message).undo(&["del", "--theory", theory.id(), "--in", &file, "--expected", &text, "--", &key]))
    }

    /// `change` and `del` act on the entry that answers, or the one `--in` names.
    fn edit_found(&self, args: &Args, delete: bool) -> Result<Reply, String> {
        let (stroke, text) = if delete {
            match args.words.as_slice() {
                [stroke] => (stroke.as_str(), String::new()),
                _ => return Err("For example: del TEFT".into()),
            }
        } else {
            outline_and_text(args)?
        };
        let theory = self.prepare_for(args)?;
        let file = args.file.as_deref().map(|name| self.file_named(theory, name)).transpose()?;
        let (found, saved) = self.change(|| {
            let found = self.library.find(theory, file.as_deref(), stroke)?;
            let expected = args.expected.as_deref().unwrap_or(&found.translation);
            let edit = if delete {
                Edit::Delete { key: &found.key, expected }
            } else {
                Edit::Change { key: &found.key, expected, stroke: &found.key, translation: &text }
            };
            let saved = self.library.edit(theory, &found.file, edit)?;
            Ok((found, saved))
        })?;
        self.took_in(theory);
        let place = short_name(&found.file);
        if delete {
            let undo = ["restore", "entry", "--theory", theory.id(), "--in", &found.file, "--", &found.key, &found.translation];
            return Ok(Reply::done(format!("Deleted {} = {} from {place}.", found.key, found.translation)).undo(&undo));
        }
        let mut message = format!("{} is now {text} in {place}.", found.key);
        message.push_str(&self.hidden_by(theory, &found.file, &text_of(&parsed(&saved)?, "shadowedBy")));
        let undo = ["restore", "entry", "--theory", theory.id(), "--in", &found.file, "--expected", &text, "--", &found.key, &found.translation];
        Ok(Reply::done(message).undo(&undo))
    }

    /// `dict ...`: the edit history (`backend::overlay`). Edits are commits;
    /// the dictionary files are never written. One function per subcommand.
    fn dict(&self, args: &Args) -> Result<Reply, String> {
        let words: Vec<&str> = args.words.iter().map(String::as_str).collect();
        let Some((&action, rest)) = words.split_first() else { return Err(format!("Usage: {DICT_USAGE}")) };
        if action == "help" {
            return Ok(Reply::done(DICT_USAGE.replace(" · ", "\n")));
        }
        let d = DictCall { theory: self.prepare_for(args)?, rest, args };
        match action {
            "log" => self.dict_log(&d),
            "diff" => self.dict_diff(&d),
            "reset" => self.dict_reset(&d),
            "change" => self.dict_change(&d),
            "undo" => self.dict_undo(&d),
            "revert" if args.group.is_some() => self.dict_revert_group(&d),
            "goto" => self.dict_goto(&d),
            "cleanup" => self.dict_cleanup(&d),
            "squash" => self.dict_squash(&d),
            "removed" => self.dict_removed(&d),
            "forget" => self.dict_forget(&d),
            "backups" => self.dict_backups(&d),
            "backup" => self.dict_backup(&d),
            "revert" => self.dict_revert(&d),
            "restore" => self.dict_restore(&d),
            "keep" => self.dict_keep(&d),
            "updates" => self.dict_updates(&d),
            "tables" => self.dict_tables(&d),
            "table" => self.dict_table(&d),
            "export" => self.dict_export(&d),
            _ => Err(format!("There is no `dict {action}`. Usage: {DICT_USAGE}")),
        }
    }

    /// The dictionary named by the `i`th word after a `dict` subcommand.
    fn dict_file(&self, theory: Theory, rest: &[&str], i: usize) -> Result<String, String> {
        let name = rest.get(i).ok_or_else(|| format!("Which dictionary? Usage: {DICT_USAGE}"))?;
        self.file_named(theory, name)
    }

    /// `dict log [dict]`: one dictionary's edits, or every one's on one timeline.
    fn dict_log(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { theory, rest, args } = *d;
        // No dictionary: every one of the theory on one timeline.
        let every = rest.is_empty();
        let file = if every { String::new() } else { self.dict_file(theory, rest, 0)? };
        let limit = args.limit.unwrap_or(50);
        let data = if every { self.library.history_all(theory, limit)? } else { self.library.history(theory, &file, limit)? };
        let list = parsed(&data)?;
        let rows: Vec<Row> = items(&list, "rows")
            .iter()
            .map(|c| {
                let (id, key, op) = (number(c, "id").to_string(), text_of(c, "key"), text_of(c, "op"));
                let now = text_of(c, "translation");
                let note = text_of(c, "note");
                let undone = flag(c, "undone");
                let dropped = flag(c, "dropped");
                let shown = |k: &str| c.get(k).and_then(Value::as_str).map_or("·".to_owned(), str::to_owned);
                let change = format!("{} → {}", shown("before"), shown("after"));
                // git-history.md §6.1: live, reverted, dropped, or an undo line.
                let state = if undone {
                    "reverted".to_owned()
                } else if dropped {
                    "dropped by restore".to_owned()
                } else if flag(c, "redoable") {
                    format!("{} (redo: dict revert #{id})", if note.is_empty() { "undo" } else { note.as_str() })
                } else {
                    note.clone()
                };
                let mut cells = vec![format!("#{id}"), op.clone(), key.clone(), change, state];
                if every {
                    cells.insert(1, short_name(&text_of(c, "file")));
                }
                Row {
                    cells,
                    detail: format!("#{id} {op} {key} {now} (file: {}; sitting {})", text_of(c, "baseBefore"), number(c, "group")),
                    id: key,
                    value: now,
                    dim: undone || dropped,
                    ..Row::default()
                }
            })
            .collect();
        let table = Table { kind: "dict-log".into(), theory: theory.id().into(), title: if every { "Edit history".into() } else { format!("{} history", short_name(&file)) }, total: number(&list, "total"), file, rows, ..Table::default() };
        Ok(table_or(table, data, "No edits yet."))
    }

    /// `dict diff <dict>`: each entry an edit changes, file value to now.
    fn dict_diff(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { theory, rest, .. } = *d;
        let file = self.dict_file(theory, rest, 0)?;
        let data = self.library.diff(theory, &file)?;
        let list = parsed(&data)?;
        let rows: Vec<Row> = items(&list, "rows")
            .iter()
            .map(|c| {
                let (key, status, base, now) = (text_of(c, "key"), text_of(c, "status"), text_of(c, "base"), text_of(c, "now"));
                Row { cells: vec![status.clone(), key.clone(), base.clone(), now.clone()], detail: format!("{status} {key}: {base} → {now}"), id: key, value: now, ..Row::default() }
            })
            .collect();
        let table = Table { kind: "dict-diff".into(), theory: theory.id().into(), title: format!("{} edits", short_name(&file)), total: rows.len(), file, rows, ..Table::default() };
        Ok(table_or(table, data, "Same as the file: no edits."))
    }

    /// `dict reset <dict> <outline>`: one entry back to its file's value.
    fn dict_reset(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { theory, rest, .. } = *d;
        words(rest, 2)?;
        let file = self.dict_file(theory, rest, 0)?;
        let done = self.change(|| self.library.reset_entry(theory, &file, rest[1]))?;
        self.took_in(theory);
        let done = parsed(&done)?;
        let key = text_of(&done, "key");
        // `now` is null when the file has no such entry; "" is an empty translation.
        let message = match done.get("now").and_then(Value::as_str) {
            None => format!("{key} is gone from {}, as in its file.", short_name(&file)),
            Some(now) => format!("{key} = {now} again, as in {}.", short_name(&file)),
        };
        Ok(undo_by_revert(Reply::done(message), theory, &file, number(&done, "batch")))
    }

    /// `dict change <text> <new text>`: Change everywhere, in each dictionary that can be edited.
    fn dict_change(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { theory, rest, .. } = *d;
        // Change everywhere: every outline that writes the text, in each dictionary that can be edited.
        words(rest, 2)?;
        let done = parsed(&self.change(|| self.library.change_everywhere(theory, rest[0], rest[1]))?)?;
        self.took_in(theory);
        let n = number(&done, "changed");
        let files = items(&done, "files");
        let reply = Reply::done(format!(
            "{n} {} now {} {}{}.",
            if n == 1 { "outline" } else { "outlines" },
            if n == 1 { "writes" } else { "write" },
            rest[1],
            if files.len() > 1 { format!(" in {} dictionaries", files.len()) } else { String::new() }
        ));
        // The console keeps one undo: there is one when one dictionary changed.
        Ok(undo_if_one(reply, theory, files))
    }

    /// `dict undo <dict>`: the newest edit not undone yet.
    fn dict_undo(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { theory, rest, .. } = *d;
        words(rest, 1)?;
        let file = self.dict_file(theory, rest, 0)?;
        let done = parsed(&self.change(|| self.library.undo(theory, &file))?)?;
        self.took_in(theory);
        let key = text_of(&done, "key");
        let what = if key == "*" { "the restore".to_owned() } else { format!("the last {} of {key}", text_of(&done, "op")) };
        Ok(Reply::done(format!("Undid {what} in {}.", short_name(&file))))
    }

    /// `dict revert --group <n> [dict]`: a sitting, as `dict log` groups them, over one dictionary or all.
    fn dict_revert_group(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { theory, rest, args } = *d;
        // A sitting, as `dict log` groups them: over one dictionary, or all.
        let group = args.group.unwrap_or_default();
        let file = if rest.is_empty() { None } else { Some(self.dict_file(theory, rest, 0)?) };
        let done = parsed(&self.change(|| self.library.revert_group(theory, file.as_deref(), group))?)?;
        self.took_in(theory);
        let n = number(&done, "reverted");
        let files = items(&done, "files");
        let reply = Reply::done(format!("Reverted {n} {} of sitting {group}{}.", if n == 1 { "change" } else { "changes" }, if files.len() > 1 { format!(" in {} dictionaries", files.len()) } else { String::new() }));
        // The console keeps one undo: there is one when one dictionary changed.
        Ok(undo_if_one(reply, theory, files))
    }

    /// `dict goto <dict> <edit id>`: every edit after that one reverted, as one revert.
    fn dict_goto(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { theory, rest, .. } = *d;
        words(rest, 2)?;
        let file = self.dict_file(theory, rest, 0)?;
        let id = edit_id(rest[1])?;
        let done = parsed(&self.change(|| self.library.go_back(theory, &file, id))?)?;
        self.took_in(theory);
        let n = number(&done, "reverted");
        Ok(undo_by_revert(Reply::done(format!("{} is back as it was at #{id}: {n} {} reverted.", short_name(&file), if n == 1 { "change" } else { "changes" })), theory, &file, number(&done, "batch")))
    }

    /// `dict cleanup [dict] [--dry]`: takes out the lines that no longer change anything.
    fn dict_cleanup(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { theory, rest, args } = *d;
        let file = if rest.is_empty() { None } else { words(rest, 1).and_then(|()| self.dict_file(theory, rest, 0)).map(Some)? };
        let dry = args.dry_run;
        let done = parsed(&self.change(|| self.library.cleanup(theory, file.as_deref(), dry))?)?;
        let n = number(&done, "lines");
        let mut message = if n == 0 {
            "Nothing to clean up: every line still changes something.".to_owned()
        } else if dry {
            format!("Clean up would remove {n} {} that no longer change anything. Your dictionaries stay as they are.", if n == 1 { "line" } else { "lines" })
        } else {
            format!("Removed {n} {} that no longer changed anything. Your dictionaries are as they were. Backup: {}.", if n == 1 { "line" } else { "lines" }, text_of(&done, "backup"))
        };
        for problem in items(&done, "problems").iter().filter_map(Value::as_str) {
            message.push_str(&format!("\nSkipped {problem}"));
        }
        let mut reply = Reply::done(message);
        if n == 0 {
            reply.code = NOTHING;
        }
        Ok(reply)
    }

    /// `dict squash <dict> <edit id>`: the lines up to that edit become one per entry.
    fn dict_squash(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { theory, rest, .. } = *d;
        words(rest, 2)?;
        let file = self.dict_file(theory, rest, 0)?;
        let id = edit_id(rest[1])?;
        let done = parsed(&self.change(|| self.library.squash(theory, &file, id))?)?;
        let (n, kept) = (number(&done, "lines"), number(&done, "kept"));
        Ok(Reply::done(format!(
            "{n} {} up to #{id} of {} became {kept}, one per entry. Your dictionary is as it was. Backup: {}.",
            if n == 1 { "line" } else { "lines" },
            short_name(&file),
            text_of(&done, "backup")
        )))
    }

    /// `dict removed`: removed dictionaries that still have history.
    fn dict_removed(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { theory, rest, .. } = *d;
        words(rest, 0)?;
        let data = format!("{{\"rows\":{}}}", self.library.removed(theory));
        let list = parsed(&data)?;
        let rows: Vec<Row> = items(&list, "rows")
            .iter()
            .map(|r| {
                let (file, n) = (text_of(r, "file"), number(r, "lines"));
                Row { cells: vec![short_name(&file), n.to_string()], detail: format!("{file}: {n} lines. `dict forget {file}` deletes them."), id: file, ..Row::default() }
            })
            .collect();
        let table = Table { kind: "dict-removed".into(), theory: theory.id().into(), title: "Removed dictionaries with history".into(), total: rows.len(), rows, ..Table::default() };
        Ok(table_or(table, data, "No removed dictionary has history left."))
    }

    /// `dict forget <dict>`: a removed dictionary's history deleted, after a backup.
    fn dict_forget(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { theory, rest, .. } = *d;
        words(rest, 1)?;
        // Not in the stack, so by its name in the history as written.
        let file = rest[0].to_owned();
        let done = parsed(&self.change(|| self.library.forget(theory, &file))?)?;
        let n = number(&done, "lines");
        Ok(Reply::done(format!("Forgot {n} {} of {file}. Backup: {}.", if n == 1 { "line" } else { "lines" }, text_of(&done, "backup"))))
    }

    /// `dict backups`: the edit history backups.
    fn dict_backups(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { rest, .. } = *d;
        words(rest, 0)?;
        let data = format!("{{\"rows\":{}}}", self.library.backups());
        let list = parsed(&data)?;
        let rows: Vec<Row> = items(&list, "rows")
            .iter()
            .map(|b| {
                let (file, size) = (text_of(b, "file"), number(b, "size"));
                Row { cells: vec![file.clone(), format!("{} KB", size.div_ceil(1024))], detail: format!("`dict backup restore {file}` puts its edits back."), id: file, ..Row::default() }
            })
            .collect();
        let table = Table { kind: "dict-backups".into(), title: "Edit history backups".into(), total: rows.len(), rows, ..Table::default() };
        Ok(table_or(table, data, "No backups yet: one is made before Clean up, Squash or Forget."))
    }

    /// `dict backup restore <file>`: a backup's edits put back.
    fn dict_backup(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { theory, rest, .. } = *d;
        let ["restore", file] = rest else { return Err(format!("Usage: {DICT_USAGE}")) };
        let done = parsed(&self.change(|| self.library.restore_backup(file))?)?;
        self.took_in(theory);
        Ok(Reply::done(format!("Put back the {} lines of {file}. The history as it was is in a backup too.", number(&done, "lines"))))
    }

    /// `dict revert <dict> <edit id>...`: any edits taken back, by any commit id of each.
    fn dict_revert(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { theory, rest, .. } = *d;
        // By any commit id of an edit: the whole edit (its batch) goes.
        let file = self.dict_file(theory, rest, 0)?;
        let ids: Vec<i64> = rest[1..].iter().map(|w| edit_id(w)).collect::<Result<_, _>>()?;
        if ids.is_empty() {
            return Err(format!("Which edits? Their ids are in `dict log {}`.", short_name(&file)));
        }
        let log = parsed(&self.library.history(theory, &file, usize::MAX)?)?;
        let batch_of = |id: i64| {
            let row = items(&log, "rows").iter().find(|c| number(c, "id") as i64 == id);
            row.map(|c| number(c, "batch") as i64).ok_or_else(|| format!("#{id} is not an edit of {}.", short_name(&file)))
        };
        let batches: Vec<i64> = ids.into_iter().map(batch_of).collect::<Result<_, _>>()?;
        let done = parsed(&self.change(|| self.library.revert(theory, &file, &batches))?)?;
        self.took_in(theory);
        let n = number(&done, "reverted");
        Ok(undo_by_revert(Reply::done(format!("Reverted {n} {} in {}.", if n == 1 { "change" } else { "changes" }, short_name(&file))), theory, &file, number(&done, "batch")))
    }

    /// `dict restore <dict>`: every edit dropped, the dictionary as its file.
    fn dict_restore(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { theory, rest, .. } = *d;
        words(rest, 1)?;
        let file = self.dict_file(theory, rest, 0)?;
        let done = parsed(&self.change(|| self.library.restore_dict(theory, &file))?)?;
        self.took_in(theory);
        let n = number(&done, "dropped");
        let message = format!("{} is as its file again: {n} {} dropped. `dict undo` brings them back.", short_name(&file), if n == 1 { "edit" } else { "edits" });
        Ok(undo_by_revert(Reply::done(message), theory, &file, number(&done, "batch")))
    }

    /// `dict keep <dict> <outline>`: keeps your edit after its file changed.
    fn dict_keep(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { theory, rest, .. } = *d;
        words(rest, 2)?;
        let file = self.dict_file(theory, rest, 0)?;
        let done = parsed(&self.change(|| self.library.keep_mine(theory, &file, rest[1]))?)?;
        self.took_in(theory);
        Ok(Reply::done(format!("Kept your {} in {}.", text_of(&done, "key"), short_name(&file))))
    }

    /// `dict updates`: edits whose file entry changed since.
    fn dict_updates(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { theory, rest, .. } = *d;
        words(rest, 0)?;
        let data = self.library.updates(theory)?;
        let list = parsed(&data)?;
        let rows: Vec<Row> = items(&list, "rows")
            .iter()
            .map(|u| {
                let (file, key) = (text_of(u, "file"), text_of(u, "key"));
                let (was, now, mine) = (text_of(u, "baseBefore"), text_of(u, "baseNow"), text_of(u, "mine"));
                Row {
                    cells: vec![short_name(&file), key.clone(), was.clone(), now.clone(), mine.clone()],
                    detail: format!("{key} in {}: the file had {was:?}, now {now:?}; yours is {mine:?}. `dict reset` takes the file's, `dict keep` yours.", short_name(&file)),
                    id: key,
                    value: mine,
                    ..Row::default()
                }
            })
            .collect();
        let table = Table { kind: "dict-updates".into(), theory: theory.id().into(), title: "Edits whose file changed".into(), total: rows.len(), rows, ..Table::default() };
        Ok(table_or(table, data, "No edit has a changed file under it."))
    }

    /// `dict tables <module>`: a built-in module's table edits.
    fn dict_tables(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { theory, rest, .. } = *d;
        words(rest, 1)?;
        let file = self.dict_file(theory, rest, 0)?;
        let data = self.library.tables(theory, &file)?;
        let list = parsed(&data)?;
        let now = list.get("now").cloned().unwrap_or(Value::Null);
        let rows: Vec<Row> = items(&list, "edits")
            .iter()
            .filter_map(Value::as_str)
            .map(|key| {
                let path = plover_backend::lapwing::table_path(key).unwrap_or_default();
                let value = path.iter().try_fold(&now, |at, step| match (at, step) {
                    (Value::Object(_), Value::String(k)) => at.get(k),
                    (Value::Array(items), Value::Number(n)) => n.parse::<usize>().ok().and_then(|i| items.get(i)),
                    _ => None,
                });
                let value = value.map_or_else(|| "(removed)".to_owned(), Value::to_json);
                let base = plover_backend::lapwing::table_base(&file, key).unwrap_or_else(|| "(none)".into());
                let place = key[1..].to_owned();
                Row { cells: vec![place.clone(), base.clone(), value.clone()], detail: format!("{place}: {base} → {value}"), id: place, value, ..Row::default() }
            })
            .collect();
        let table = Table { kind: "dict-tables".into(), theory: theory.id().into(), title: format!("{} table edits", short_name(&file)), total: rows.len(), file, rows, ..Table::default() };
        Ok(table_or(table, data, "The tables are as built in."))
    }

    /// `dict table <module> <path> <value|remove>`: changes a module's tables.
    fn dict_table(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { theory, rest, .. } = *d;
        if rest.len() < 3 {
            return Err(format!("Usage: {DICT_USAGE}"));
        }
        let file = self.dict_file(theory, rest, 0)?;
        // The words after the module, put back together: a path or a
        // value may have spaces (["structures", "I have"]).
        let line = rest[1..].join(" ");
        let (path_text, value_text) = split_list(&line).ok_or_else(|| format!("The path is a JSON list, like [\"starter\"]. Usage: {DICT_USAGE}"))?;
        let path = parsed(path_text).map_err(|_| format!("The path is a JSON list, like [\"starter\"]. Usage: {DICT_USAGE}"))?;
        let remove = value_text == "remove";
        let edit = if remove {
            format!("[{{\"path\":{},\"remove\":true}}]", path.to_json())
        } else if value_text.is_empty() {
            return Err(format!("Usage: {DICT_USAGE}"));
        } else {
            // The console takes the quotes off a quoted word: a value
            // that isn't JSON is text.
            let value = parsed(value_text).unwrap_or_else(|_| Value::String(value_text.to_owned()));
            format!("[{{\"path\":{},\"value\":{}}}]", path.to_json(), value.to_json())
        };
        self.change(|| self.library.set_tables(theory, &file, &edit))?;
        self.took_in(theory);
        Ok(Reply::done(format!("{} {} in {}.", path.to_json(), if remove { "removed".to_owned() } else { format!("= {value_text}") }, short_name(&file)))
            .undo(&["dict", "undo", "--theory", theory.id(), "--", &file]))
    }

    /// `dict export <dict> <file>`: the dictionary with its edits as one plain .json.
    fn dict_export(&self, d: &DictCall<'_>) -> Result<Reply, String> {
        let DictCall { theory, rest, .. } = *d;
        words(rest, 2)?;
        let file = self.dict_file(theory, rest, 0)?;
        let done = parsed(&self.library.export(theory, &file, Path::new(rest[1]))?)?;
        Ok(Reply::done(format!("Wrote {} entries to {}.", number(&done, "entries"), text_of(&done, "path"))))
    }

    fn hidden_by(&self, theory: Theory, file: &str, above: &str) -> String {
        if !above.is_empty() {
            format!(" {above} is higher and wins.")
        } else if self.store.stack(theory).iter().any(|i| i.file == file && !i.enabled) {
            " That dictionary is off.".to_owned()
        } else {
            String::new()
        }
    }

    // ---------- the stack ----------

    /// A dictionary in the stack by file, name, or name without extension.
    fn file_named(&self, theory: Theory, name: &str) -> Result<String, String> {
        let stack = self.store.stack(theory);
        if let Some(item) = stack.iter().find(|i| i.file == name) {
            return Ok(item.file.clone());
        }
        let stem = |n: &str| n.rsplit_once('.').map_or(n.to_owned(), |(stem, _)| stem.to_owned());
        let named: Vec<&StackItem> = stack.iter().filter(|i| short_name(&i.file).eq_ignore_ascii_case(name)).collect();
        let found = if named.is_empty() { stack.iter().filter(|i| stem(&short_name(&i.file)).eq_ignore_ascii_case(name)).collect() } else { named };
        match found.as_slice() {
            [one] => Ok(one.file.clone()),
            [] => Err(format!("{name} is not in the {theory} stack. `stack` lists it.")),
            _ => Err(format!("More than one dictionary is called {name}. Use its full path.")),
        }
    }

    fn change_stack(&self, args: &Args, words: usize, alter: impl FnOnce(&mut Vec<StackItem>, usize) -> Result<String, String>) -> Result<Reply, String> {
        if args.words.len() != words {
            let usage = COMMANDS.iter().find(|c| c.name == args.name).map_or("", |c| c.usage);
            return Err(format!("Usage: {usage}"));
        }
        let theory = self.prepare_for(args)?;
        let done = self.change(|| {
            self.library.alter_stack(theory, |stack| {
                unchanged(stack, args.expected.as_deref())?;
                let file = self.file_named(theory, &args.words[0])?;
                let at = stack.iter().position(|i| i.file == file).ok_or("That dictionary left the stack.")?;
                alter(stack, at)
            })
        })?;
        self.took_in(theory);
        Ok(Reply::done(done.value).undo(&undo_stack(theory, &done.before, &done.after)))
    }

    fn include(&self, args: &Args) -> Result<Reply, String> {
        let [typed] = args.words.as_slice() else { return Err("Which file? Put a path with spaces in quotes.".into()) };
        let theory = self.prepare_for(args)?;
        let folder = self.translator.folder().ok_or("No dictionaries folder found.")?;
        let path = Path::new(typed);
        // The console sends full paths. A bare name is in the theory's folder.
        let path = if path.is_absolute() { path.to_owned() } else { folder.join(theory.id()).join(path) };
        let done = self.change(|| self.library.include(theory, &path))?;
        self.took_in(theory);
        let message = format!("{} is on top of the stack.", short_name(&done.value));
        Ok(Reply::done(message).undo(&undo_stack(theory, &done.before, &done.after)))
    }

    // ---------- putting back ----------

    /// How undo puts back exactly what was there, and only over what the
    /// change left:
    /// - `restore stack --theory <t> --expected <after> -- <before>`
    /// - `restore entry --theory <t> --in <dict> [--expected <text>] -- <key> <text>`,
    ///   with no `--expected` for an entry that was deleted
    /// - `restore settings --expected <after> -- <before>`
    ///
    /// It isn't held to what typed commands take: the old text can be empty.
    fn restore(self: &Arc<Self>, args: &Args) -> Result<Reply, String> {
        let nothing = || "Nothing to put back.".to_owned();
        match (args.words.iter().map(String::as_str).collect::<Vec<_>>().as_slice(), args.expected.as_deref()) {
            (["stack", before], Some(expected)) if args.theory.is_some() => {
                let items = StackItem::list_from_json(&parsed(before)?).ok_or_else(nothing)?;
                let theory = self.prepare_for(args)?;
                self.change(|| {
                    self.library.alter_stack(theory, |stack| {
                        unchanged(stack, Some(expected))?;
                        *stack = items;
                        Ok(())
                    })
                })?;
                self.took_in(theory);
                Ok(Reply::done("The stack is back as it was."))
            }
            (["entry", key, text], expected) if args.theory.is_some() => {
                let theory = self.prepare_for(args)?;
                let file = self.file_named(theory, args.file.as_deref().ok_or_else(nothing)?)?;
                let edit = match expected {
                    Some(expected) => Edit::Change { key, expected, stroke: key, translation: text },
                    None => Edit::Restore { key, translation: text },
                };
                self.change(|| self.library.edit(theory, &file, edit))?;
                self.took_in(theory);
                Ok(Reply::done(format!("{key} = {text} is back in {}.", short_name(&file))))
            }
            (["settings", before], Some(expected)) => {
                let (before, expected) = (read_patch(before)?, read_patch(expected)?);
                self.save_command(&before, |now| same_settings(now, &expected))?;
                let names: Vec<String> = before.iter().map(|c| format!("{}.{} = {}", c.zone, c.key, shown(&c.value))).collect();
                Ok(Reply::done(format!("Back to {}.", names.join(", "))))
            }
            _ => Err(nothing()),
        }
    }

    // ---------- stock dictionaries (git-history.md §7) ----------

    fn stock(&self, args: &Args) -> Result<Reply, String> {
        const USAGE: &str =
            "stock status · stock unpack · stock accept <pack> · stock reject <pack> · stock rollback <pack> · stock diff <dict path>";
        let words: Vec<&str> = args.words.iter().map(String::as_str).collect();
        match words.as_slice() {
            ["help"] => Ok(Reply::done(USAGE.replace(" · ", "\n"))),
            ["status"] | [] => {
                let data = self.library.stock_status();
                let status = parsed(&data)?;
                let mut lines = Vec::new();
                for p in items(&status, "packs") {
                    let problem = text_of(p, "problem");
                    let problem = if problem.is_empty() { String::new() } else { format!(": {problem}") };
                    lines.push(format!("{} {}{problem}", text_of(p, "pack"), text_of(p, "version")));
                    for f in items(p, "files") {
                        let mut notes = vec![text_of(f, "state")];
                        if flag(f, "handEdited") {
                            notes.push("edited by hand".into());
                        }
                        if flag(f, "missing") {
                            notes.push("missing".into());
                        }
                        lines.push(format!("  {}  {}  {}", text_of(f, "file"), text_of(f, "version"), notes.join(", ")));
                    }
                }
                if lines.is_empty() {
                    lines.push("No packs found.".into());
                }
                let mut reply = Reply::done(lines.join("\n"));
                reply.data = data;
                reply.warnings.extend(crate::stock::problems());
                Ok(reply)
            }
            ["unpack"] => {
                let problems = self.change(|| self.library.stock_unpack())?;
                if !problems.is_empty() {
                    return Err(problems.join("\n"));
                }
                Ok(Reply::done("The stock dictionaries are unpacked. `stock status` shows them."))
            }
            [decision @ ("accept" | "reject" | "rollback"), pack] => {
                let data = self.change(|| self.library.stock_decide(pack, decision))?;
                let files = number(&parsed(&data)?, "files");
                let done = match *decision {
                    "accept" => "taken in",
                    "reject" => "left as they are",
                    _ => "rolled back",
                };
                let mut reply = Reply::done(format!("{pack}: {files} file(s) {done}."));
                reply.data = data;
                Ok(reply)
            }
            ["diff", file] => {
                let data = self.library.stock_diff(file, args.limit.unwrap_or(50))?;
                let diff = parsed(&data)?;
                let shown = |c: &Value, k: &str| c.get(k).and_then(Value::as_str).map_or("·".to_owned(), str::to_owned);
                let mut lines: Vec<String> =
                    items(&diff, "rows").iter().map(|r| format!("{}  {} → {}", text_of(r, "key"), shown(r, "before"), shown(r, "after"))).collect();
                lines.push(format!("{} change(s).", number(&diff, "total")));
                let mut reply = Reply::done(lines.join("\n"));
                reply.data = data;
                Ok(reply)
            }
            _ => Err(format!("Usage: {USAGE}")),
        }
    }

    fn reload(&self) -> Result<Reply, String> {
        if self.is_hosted() {
            self.translator.reload()?;
        } else {
            self.loaded_from.lock().unwrap().clear();
        }
        let theory = self.prepare();
        Control::searchable(&self.translator)?;
        Ok(Reply::done(format!("{theory}: {} entries.", self.translator.status().entries)))
    }

    // ---------- settings ----------

    fn switch_theory(self: &Arc<Self>, args: &Args) -> Result<Reply, String> {
        let to = match args.words.as_slice() {
            [] => {
                let theory = self.store.theory();
                let mut reply = Reply::done(format!("The theory is {theory}."));
                reply.data = Object::new().str("theory", theory.id()).build();
                return Ok(reply);
            }
            [name] => theory_named(name)?,
            _ => return Err("For example: theory plover".into()),
        };
        let changes = [changed_to("app.steno_theory", "theory", Value::String(to.id().into()))];
        let before = self.save_command(&changes, |now| as_expected(now, args.expected.as_deref()))?;
        Ok(undoable(Reply::done(format!("The theory is {to}.")), &before, &changes))
    }

    fn protocol(self: &Arc<Self>, args: &Args) -> Result<Reply, String> {
        let (name, port) = match args.words.as_slice() {
            [name] => (name.as_str(), None),
            [name, port] => (name.as_str(), Some(port.as_str())),
            _ => return Err(format!("For example: protocol hid, or protocol gemini {}", plover_api::EXAMPLE_PORT)),
        };
        let id = match name.to_ascii_lowercase().as_str() {
            "hid" | "plover-hid" => "plover-hid",
            "gemini" | "gemini-pr" => "gemini-pr",
            "keyboard" | "kb" => "keyboard",
            _ => return Err("The protocol is hid, gemini or keyboard.".into()),
        };
        if port.is_some() && id != "gemini-pr" {
            return Err("Only gemini takes a port.".into());
        }
        let mut changes = vec![changed_to("app.steno_input", "protocol", Value::String(id.into()))];
        let port = port.map(plover_api::port_name);
        if let Some(port) = &port {
            changes.push(changed_to("app.steno_input", "serial_port", Value::String(port.clone())));
        }
        let before = self.save_command(&changes, |now| as_expected(now, args.expected.as_deref()))?;
        let reply = Reply::done(format!("The machine is {id}{}.", port.map(|p| format!(" on {p}")).unwrap_or_default()));
        Ok(undoable(reply, &before, &changes))
    }

    fn set(self: &Arc<Self>, args: &Args, reset: bool) -> Result<Reply, String> {
        let name = args.words.first().ok_or("Which setting? `settings` lists them.")?;
        let setting = self.setting_named(name)?;
        let full = full_name(&setting);
        let value = if reset {
            setting.default.clone()
        } else if args.words.len() < 2 {
            let mut reply = Reply::done(format!("{full} = {}", shown(&setting.value)));
            reply.data = Object::new().str("key", &full).raw("value", &setting.value.to_json()).build();
            return Ok(reply);
        } else {
            read_value(&setting, &args.words[1..].join(" "))?
        };
        let changes = [changed_to(setting.zone, setting.key, value)];
        let before = self.save_command(&changes, |now| as_expected(now, args.expected.as_deref()))?;
        Ok(undoable(Reply::done(format!("{full} = {}", shown(&changes[0].value))), &before, &changes))
    }

    /// By `zone.key`, or the key alone if only one zone has it.
    fn setting_named(&self, name: &str) -> Result<Setting, String> {
        let mut found: Vec<Setting> = self
            .store
            .list()
            .into_iter()
            .filter(|s| {
                let full = full_name(s);
                full == name || full.strip_prefix("app.") == Some(name) || s.key == name
            })
            .collect();
        match found.len() {
            0 => Err(format!("There is no setting {name}. `settings` lists them.")),
            1 => Ok(found.remove(0)),
            _ => Err(format!("Which one? {}", found.iter().map(full_name).collect::<Vec<_>>().join(", "))),
        }
    }

    /// Saves if `allowed` accepts what is there now, makes it take effect, and
    /// tells the screens. Returns what was there.
    pub(super) fn save_command(self: &Arc<Self>, changes: &[Change], allowed: impl FnOnce(&[Change]) -> bool) -> Result<Vec<Change>, String> {
        let before = self.change(|| self.store.change(changes, allowed))?;
        if self.is_hosted() {
            let patch = patch_of(changes);
            self.tell(|l| l.settings(&patch));
            self.apply();
        }
        Ok(before)
    }
}

pub(super) fn changed_to(zone: &str, key: &str, value: Value) -> Change {
    Change { zone: zone.into(), key: key.into(), value }
}

/// Every `dict` subcommand, ` · ` between them (`dict help`: one a line).
const DICT_USAGE: &str = "dict log [dict] · dict diff <dict> · dict reset <dict> <outline> · dict change <text> <new text> · dict undo <dict> · \
                             dict revert <dict> <edit id>... · dict revert --group <n> [dict] · dict goto <dict> <edit id> · \
                             dict restore <dict> · dict cleanup [dict] [--dry] · dict squash <dict> <edit id> · \
                             dict removed · dict forget <dict> · dict backups · dict backup restore <file> · \
                             dict keep <dict> <outline> · dict updates · dict export <dict> <file> · \
                             dict tables <module> · dict table <module> <path> <value|remove>";

/// A `dict` subcommand's input: the theory, the words after its name, the line.
#[derive(Clone, Copy)]
struct DictCall<'a> {
    theory: Theory,
    rest: &'a [&'a str],
    args: &'a Args,
}

/// Exactly `n` words after a `dict` subcommand, or its usage.
fn words(rest: &[&str], n: usize) -> Result<(), String> {
    if rest.len() == n { Ok(()) } else { Err(format!("Usage: {DICT_USAGE}")) }
}

/// A table reply; with no rows, `empty` is its message and its code NOTHING.
fn table_or(table: Table, data: String, empty: &str) -> Reply {
    let none = table.rows.is_empty();
    let mut reply = Reply::table(table, data);
    if none {
        reply.code = NOTHING;
        reply.message = empty.into();
    }
    reply
}

/// `u` for a change to `file`: reverting its own batch, never "the newest edit".
fn undo_by_revert(reply: Reply, theory: Theory, file: &str, batch: usize) -> Reply {
    reply.undo(&["dict", "revert", "--theory", theory.id(), "--", file, &format!("#{batch}")])
}

/// `u` for a change made in several dictionaries (`files`: `[{ file, batch }]`).
/// The console keeps one undo, so there is one when one dictionary changed.
fn undo_if_one(reply: Reply, theory: Theory, files: &[Value]) -> Reply {
    match files {
        [only] => undo_by_revert(reply, theory, &text_of(only, "file"), number(only, "batch")),
        _ => reply,
    }
}

/// `--expected` is the first setting's value, as it is typed.
fn as_expected(now: &[Change], expected: Option<&str>) -> bool {
    expected.is_none_or(|seen| now.first().is_some_and(|c| shown(&c.value) == seen))
}

fn same_settings(a: &[Change], b: &[Change]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (&a.zone, &a.key, &a.value) == (&b.zone, &b.key, &b.value))
}

/// With the command that puts back each value this changed, and only those.
/// An edit id as `dict log` shows it: `#12` or `12`.
fn edit_id(word: &str) -> Result<i64, String> {
    word.trim_start_matches('#').parse().map_err(|_| format!("{word} is not an edit id: see `dict log`."))
}

fn undoable(reply: Reply, before: &[Change], after: &[Change]) -> Reply {
    let (old, new): (Vec<Change>, Vec<Change>) =
        before.iter().cloned().zip(after.iter().cloned()).filter(|(old, new)| old.value != new.value).unzip();
    if old.is_empty() { reply } else { reply.undo(&["restore", "settings", "--expected", &patch_of(&new), "--", &patch_of(&old)]) }
}

fn undo_stack(theory: Theory, before: &[StackItem], after: &[StackItem]) -> Vec<String> {
    let json = |stack: &[StackItem]| StackItem::list_to_json(stack).to_json();
    ["restore", "stack", "--theory", theory.id(), "--expected", &json(after), "--", &json(before)].map(str::to_owned).to_vec()
}

/// What `help` answers. It needs no center.
pub fn help_table() -> Reply {
    let rows: Vec<Row> =
        COMMANDS.iter().map(|c| Row { cells: vec![c.usage.into(), c.about.into()], id: c.name.into(), ..Row::default() }).collect();
    let data = json::strings(COMMANDS.iter().map(|c| c.usage));
    Reply::table(Table { kind: "help".into(), title: "Commands".into(), total: rows.len(), rows, ..Table::default() }, data)
}

/// Read where the machine is plugged in: the app and its console share the computer.
fn ports() -> Reply {
    let found = plover_api::list_ports();
    let data: Vec<String> = found.iter().map(|p| Object::new().str("name", &p.name).str("description", &p.description).build()).collect();
    let rows: Vec<Row> = found
        .into_iter()
        .map(|port| Row { cells: vec![port.name.clone(), port.description.clone()], id: port.name.clone(), value: port.name, detail: port.description, ..Row::default() })
        .collect();
    let table = Table { kind: "ports".into(), title: "Serial ports".into(), total: rows.len(), rows, ..Table::default() };
    let mut reply = Reply::table(table, format!("[{}]", data.join(",")));
    if reply.table.as_ref().is_some_and(|table| table.rows.is_empty()) {
        reply.code = NOTHING;
        reply.message = "No serial ports found.".into();
    }
    reply
}

/// A JSON list at the start of `text`, and the rest after it, trimmed.
fn split_list(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    if !text.starts_with('[') {
        return None;
    }
    let (mut depth, mut quoted, mut escaped) = (0usize, false, false);
    for (at, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '[' if !quoted => depth += 1,
            ']' if !quoted => {
                depth -= 1;
                if depth == 0 {
                    return Some((&text[..=at], text[at + 1..].trim()));
                }
            }
            _ => {}
        }
    }
    None
}

fn parsed(text: &str) -> Result<Value, String> {
    reader::parse(text).map_err(|e| e.to_string())
}

fn theory_named(name: &str) -> Result<Theory, String> {
    Theory::from_id(&name.to_ascii_lowercase()).ok_or_else(|| format!("There is no {name} theory. It is plover or lapwing."))
}

fn short_name(file: &str) -> String {
    Path::new(file).file_name().map_or_else(|| file.to_owned(), |n| n.to_string_lossy().into_owned())
}

fn full_name(setting: &Setting) -> String {
    format!("{}.{}", setting.zone, setting.key)
}

/// A setting's value as it is typed.
fn shown(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Bool(on) => if *on { "on" } else { "off" }.to_owned(),
        other => other.to_json(),
    }
}

/// What was typed, as that setting's kind of value.
fn read_value(setting: &Setting, typed: &str) -> Result<Value, String> {
    let wrong = |takes: &str| format!("{} takes {takes}.", full_name(setting));
    // Only free text can have spaces around it.
    let free_text = matches!(setting.default, Value::String(_)) && setting.choices.is_empty();
    let typed = if free_text { typed } else { typed.trim() };
    match &setting.default {
        Value::String(_) => {
            let text = if typed == "\"\"" { "" } else { typed };
            if !setting.choices.is_empty() && !setting.choices.contains(&text) {
                return Err(wrong(&setting.choices.join(", ")));
            }
            Ok(Value::String(text.to_owned()))
        }
        Value::Bool(_) => match typed.to_ascii_lowercase().as_str() {
            "on" | "true" | "yes" | "1" => Ok(Value::Bool(true)),
            "off" | "false" | "no" | "0" => Ok(Value::Bool(false)),
            _ => Err(wrong("on or off")),
        },
        Value::Number(_) => reader::parse(typed).ok().filter(|v| matches!(v, Value::Number(_))).ok_or_else(|| wrong("a number")),
        _ => reader::parse(typed).map_err(|_| wrong("JSON")),
    }
}

fn outline_and_text(args: &Args) -> Result<(&str, String), String> {
    let stroke = args.words.first().map(String::as_str);
    let text = args.words.get(1..).map(|words| words.join(" ")).unwrap_or_default();
    match stroke {
        Some(stroke) if !text.is_empty() => Ok((stroke, text)),
        _ => Err(format!("For example: {} TEFT test", args.name)),
    }
}

/// `search --advanced`: one row per way to write the text, its pieces in
/// order (`search-engine.md` §8.4). `--json` gives the recipe as it is.
fn advanced_reply(translator: &Translator, theory: Theory, query: &str, limit: Option<usize>) -> Result<Reply, String> {
    let data = translator.advanced_search(query, "short")?;
    let found = parsed(&data)?;
    let rows: Vec<Row> = items(&found, "rows")
        .iter()
        .take(limit.unwrap_or(usize::MAX))
        .map(|row| {
            let parts = items(row, "parts");
            let is_active = |p: &Value| p.get("active").and_then(Value::as_bool).unwrap_or(true);
            let recipe: Vec<String> = parts
                .iter()
                .filter(|p| is_active(p))
                .map(|p| {
                    let kind = text_of(p, "kind");
                    let shown = if kind == "command" || kind == "shortcut" { text_of(p, "note") } else { text_of(p, "text") };
                    format!("{shown} ({kind})")
                })
                .collect();
            let mut sources: Vec<String> = parts.iter().filter(|p| is_active(p)).map(|p| text_of(p, "source")).collect();
            sources.dedup();
            let detail: Vec<String> = parts
                .iter()
                .map(|p| {
                    let choices: Vec<String> = items(p, "choices").iter().map(|c| c.as_str().unwrap_or_default().to_owned()).collect();
                    let prefix = if is_active(p) { "" } else { "alt " };
                    format!("{prefix}{}: {} ({})", text_of(p, "kind"), choices.join(" "), text_of(p, "source"))
                })
                .collect();
            Row {
                cells: vec![text_of(row, "outline"), text_of(row, "kind"), recipe.join(" + "), sources.join(", ")],
                id: text_of(row, "outline"),
                value: text_of(row, "outline"),
                detail: detail.join("; "),
                ..Row::default()
            }
        })
        .collect();
    let status = text_of(&found, "status");
    let total = items(&found, "rows").len();
    let title = match found.get("fromOutline").filter(|f| !matches!(f, Value::Null)) {
        Some(from) => format!("{theory}: {query} writes {} (advanced)", text_of(from, "translation")),
        None => format!("{theory}: {query} (advanced)"),
    };
    let mut reply = Reply::table(
        Table { kind: "search".into(), theory: theory.id().into(), title, total, rows, ..Table::default() },
        data,
    );
    if total == 0 {
        reply.code = NOTHING;
        reply.message = match status.as_str() {
            "long" => "Too long: Advanced Search takes up to 128 characters in one run of text.".into(),
            "limit" => "Nothing found before the search ran out of budget.".into(),
            _ => "No way to write that was found.".into(),
        };
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Library, Store};
    use std::sync::Mutex;

    /// A standalone center over dictionaries of its own.
    struct Place {
        dir: std::path::PathBuf,
        control: Arc<Control>,
        /// Last, so the database is closed before its folder goes.
        _cleanup: Cleanup,
    }

    struct Cleanup(std::path::PathBuf);

    impl Place {
        fn new(name: &str, files: &[(&str, &str)]) -> Place {
            let dir = std::env::temp_dir().join(format!("ploverrs-control-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            for theory in ["plover", "lapwing"] {
                std::fs::create_dir_all(dir.join("dicts").join(theory)).unwrap();
            }
            for (file, text) in files {
                std::fs::write(dir.join("dicts").join(file), text).unwrap();
            }
            let userdata = dir.join("userdata");
            let store = Arc::new(Store::open_read_only(&userdata));
            let translator = Arc::new(Translator::with_output(Some(dir.join("dicts")), Arc::new(|_: &Output| Err("test".to_owned()))));
            translator.use_store(store.clone());
            let library = Arc::new(Library::new(store.clone(), translator.clone()));
            let control = Control {
                store,
                translator,
                library,
                input: None,
                extensions: None,
                has_window: false,
                window_state: Mutex::new(WindowState::None),
                manage_autostart: false,
                userdata,
                listeners: Default::default(),
                applied: Mutex::new(None),
                loaded_from: Mutex::new(String::new()),
            };
            Place { _cleanup: Cleanup(dir.clone()), dir, control: Arc::new(control) }
        }

        /// The center of a running app, on Plover and with no machine.
        fn hosted(name: &str, files: &[(&str, &str)]) -> Place {
            let mut place = Place::new(name, files);
            let userdata = place.dir.join("userdata");
            let store = Arc::new(Store::open(&userdata));
            store.save(r#"{"app.steno_theory": {"theory": "plover"}}"#).unwrap();
            let translator = Arc::new(Translator::with_output(Some(place.dir.join("dicts")), Arc::new(|_: &Output| Err("test".to_owned()))));
            translator.use_store(store.clone());
            translator.set_theory_blocking(Theory::Plover);
            let library = Arc::new(Library::new(store.clone(), translator.clone()));
            place.control = Arc::new(Control::hosted(store, translator, library, Arc::new(crate::Input::new()), userdata));
            place
        }

        fn run(&self, line: &str) -> Reply {
            super::super::split_line(line).map_or_else(Reply::failed, |args| self.control.execute(&args))
        }

        fn stack_now(&self) -> Table {
            self.run("stack").table.unwrap()
        }
    }

    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const PLOVER: &[(&str, &str)] =
        &[("plover/main.json", r#"{"KAT": "cat", "TKOG": "dog"}"#), ("plover/commands.json", r#"{"PHROLG": "{PLOVER:TOGGLE}"}"#)];

    #[test]
    fn looking_creates_nothing() {
        let place = Place::new("looking", PLOVER);
        assert_eq!(place.run("search cat --theory plover").code, 0);
        assert_eq!(place.run("search zebra --theory plover").code, NOTHING);
        for line in ["settings theme", "status", "theory", "help"] {
            assert_eq!(place.run(line).code, 0, "{line}");
        }
        assert!(!place.dir.join("userdata").exists());
    }

    #[test]
    fn missing_dictionaries_are_not_no_match() {
        let place = Place::new("missing", &[]);
        assert_eq!(place.run("search cat").code, super::super::FAILED, "Lapwing's rules alone looked like a load");
    }

    #[test]
    fn edits_and_their_undo() {
        let place = Place::new("edits", PLOVER);
        assert_eq!(place.run("theory plover").code, 0);

        let added = place.run("add -- TEFT  a test");
        assert_eq!(added.code, 0, "{}", added.message);
        let found = place.run("search TEFT");
        assert!(found.data.contains(r#""translation":" a test""#), "{}", found.data);
        assert_eq!(place.control.execute(&added.undo).code, 0);
        assert_eq!(place.run("search TEFT").code, NOTHING);

        // `change` finds the dictionary that answers.
        let changed = place.run("change KAT kitten");
        assert!(changed.message.contains("main.json"), "{}", changed.message);
        assert_eq!(place.run("search kitten").code, 0);
        // An undo never overwrites what changed since.
        assert_eq!(place.run("change KAT tiger").code, 0);
        assert_ne!(place.control.execute(&changed.undo).code, 0);
        assert_eq!(place.run("search tiger").code, 0);

        let deleted = place.run("del TKOG");
        assert_eq!(place.run("search dog").code, NOTHING);
        assert_eq!(place.control.execute(&deleted.undo).code, 0);
        assert_eq!(place.run("search dog").code, 0);
    }

    #[test]
    fn keys_that_are_not_steno() {
        let place = Place::new("not-steno", &[("plover/main.json", r#"{"KAT": "cat", "qqq!": "lower", "QQQ!": "bad", "QQQ!": "worse"}"#)]);
        place.run("theory plover");
        let file = || std::fs::read_to_string(place.dir.join("dicts/plover/main.json")).unwrap();
        let original = file();
        // Edits are commits: the entries as used are the file with them on top.
        let main = || place.run("entries main.json").data;
        let has = |key: &str, text: &str| main().contains(&format!(r#""key":{},"translation":{}"#, crate::json::string(key), crate::json::string(text)));

        let deleted = place.run("del --in main.json qqq!");
        assert_eq!(deleted.code, 0, "{}", deleted.message);
        assert!(has("QQQ!", "worse") && !main().contains(r#""qqq!""#), "{}", main());
        assert_ne!(place.run("del --in main.json qqq!").code, 0, "it isn't steno, so QQQ! is another key");
        assert_eq!(place.control.execute(&deleted.undo).code, 0);
        assert!(has("qqq!", "lower"), "{}", main());

        let changed = place.run("change --in main.json QQQ! better");
        assert_eq!(changed.code, 0, "{}", changed.message);
        assert!(has("QQQ!", "better") && !main().contains("worse"), "{}", main());
        assert_eq!(place.control.execute(&changed.undo).code, 0);
        assert!(has("QQQ!", "worse"), "{}", main());

        assert!(place.run("del QQQ!").message.contains("--in"));
        // Steno is the same in small letters.
        assert_eq!(place.run("change kat kitten").code, 0);
        assert_eq!(place.run("change --in main.json --expected kitten kat puss").code, 0);
        assert!(has("KAT", "puss"), "{}", main());
        assert_eq!(file(), original, "the file was written");
    }

    #[test]
    fn spaces_around_a_value() {
        let place = Place::new("spaces", PLOVER);
        for line in ["set theme light ", "set -- theme dark ", "set -- compact on ", "set -- undo_levels 250 "] {
            assert_eq!(place.run(line).code, 0, "{line}");
        }
        let filter = ["settings", "--", " theme"].map(str::to_owned);
        assert_eq!(place.control.execute(&filter).code, 0);
    }

    #[test]
    fn the_stack_and_its_undo() {
        let place = Place::new("stack", PLOVER);
        place.run("theory plover");
        let off = place.run("disable main");
        assert_eq!(off.code, 0, "{}", off.message);
        assert_eq!(place.run("search cat").code, NOTHING);
        assert_eq!(place.control.execute(&off.undo).code, 0);
        assert_eq!(place.run("search cat").code, 0);

        assert_eq!(place.run("move main.json 1").code, 0);
        assert_eq!(place.run("stack").table.unwrap().rows[0].id, "main.json");
        assert_ne!(place.run("move main.json 9").code, 0);
    }

    #[test]
    fn a_change_never_lands_in_the_other_theory() {
        let mut files = PLOVER.to_vec();
        files.push(("lapwing/lapwing-base.json", r#"{"KAT": "cat"}"#));
        files.push(("lapwing/user.json", r#"{"TEFT": "a test"}"#));
        let place = Place::new("theories", &files);
        place.run("theory plover");
        let added = place.run("add TEFT a test");
        place.run("theory lapwing");
        // The same key and text are in this theory's user.json too.
        assert_ne!(place.control.execute(&added.undo).code, 0);
        assert_eq!(place.run("search TEFT").code, 0);
        assert_ne!(place.run("del --theory plover --in user.json TEFT").code, 0);
    }

    #[test]
    fn changes_at_once_are_all_kept() {
        let mut files = PLOVER.to_vec();
        files.extend([("plover/a.json", "{}"), ("plover/b.json", "{}"), ("plover/c.json", "{}"), ("plover/d.json", "{}")]);
        let place = Place::hosted("at-once", &files);
        for file in ["a.json", "b.json", "c.json", "d.json"] {
            assert_eq!(place.run(&format!("include {file}")).code, 0);
        }
        let on: Vec<String> = place.stack_now().rows.into_iter().map(|row| row.id).collect();
        for round in 0..20 {
            let (command, value) = if round % 2 == 0 { ("disable", "off") } else { ("enable", "on") };
            let start = std::sync::Barrier::new(on.len());
            std::thread::scope(|scope| {
                for file in &on {
                    let (control, start) = (&place.control, &start);
                    scope.spawn(move || {
                        start.wait();
                        assert_eq!(control.execute(&[command.to_owned(), file.clone()]).code, 0);
                    });
                }
            });
            let now = place.stack_now();
            assert!(now.rows.iter().all(|row| row.value == value), "round {round} lost a change");
        }
    }

    #[test]
    fn a_position_from_an_older_screen_moves_nothing() {
        let place = Place::new("older-screen", PLOVER);
        place.run("theory plover");
        let shown = place.stack_now();
        let top = shown.rows[0].id.clone();
        assert_eq!(place.run(&format!("move {top} {}", shown.rows.len())).code, 0);
        // `J` on what was the top row: "down one" was place 2.
        let stale = ["move", "--expected", &shown.shows, "--", &top, "2"].map(str::to_owned);
        assert_ne!(place.control.execute(&stale).code, 0);
        assert_eq!(place.stack_now().rows.last().unwrap().id, top);
    }

    #[test]
    fn an_option_after_the_text_saves_nothing() {
        let place = Place::new("late-option", PLOVER);
        place.run("theory plover");
        assert_ne!(place.run("add PEUG piggy --in main.json").code, 0);
        assert_eq!(place.run("search piggy").code, NOTHING);
        assert_eq!(place.run("add --in main.json PEUG piggy").code, 0);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_port_keeps_its_capitals() {
        let place = Place::new("port", PLOVER);
        assert_eq!(place.run("protocol gemini /dev/ttyACM0").code, 0);
        assert!(place.run("set serial_port").message.ends_with("/dev/ttyACM0"));
    }

    #[test]
    fn settings_undo_puts_back_all_of_it_and_never_over_a_newer_choice() {
        let place = Place::new("settings-undo", PLOVER);
        place.run("set serial_port COM3");
        let switched = place.run("protocol gemini COM7");
        assert_eq!(place.control.execute(&switched.undo).code, 0);
        assert!(place.run("set protocol").message.ends_with("plover-hid"));
        assert!(place.run("set serial_port").message.ends_with("COM3"), "the port stayed");

        let switched = place.run("protocol gemini COM7");
        place.run("protocol keyboard");
        assert_ne!(place.control.execute(&switched.undo).code, 0);
        assert!(place.run("set protocol").message.ends_with("keyboard"));

        assert_ne!(place.run("theory plover --expected plover").code, 0, "Lapwing is active");
        let to_plover = place.run("theory plover");
        assert_eq!(place.control.execute(&to_plover.undo).code, 0);
        assert!(place.run("theory").message.contains("Lapwing"));
        assert_ne!(place.control.execute(&to_plover.undo).code, 0, "it was already undone");
    }

    #[test]
    fn engine_undo_never_over_a_newer_switch() {
        let place = Place::hosted("engine-undo", PLOVER);
        let off = place.run("off");
        assert_eq!(off.code, 0);
        place.run("on");
        let off_again = place.run("off");
        place.run("on");
        assert_ne!(place.control.execute(&off_again.undo).code, 0);
        assert!(place.control.translator.status().running);
    }

    #[test]
    fn empty_translations_can_be_put_back() {
        let place = Place::new("empty", &[("plover/main.json", r#"{"KAT": "cat", "TPH-T": ""}"#)]);
        place.run("theory plover");
        let main = || std::fs::read_to_string(place.dir.join("dicts/plover/main.json")).unwrap();

        let deleted = place.run("del TPH-T");
        assert_eq!(deleted.code, 0, "{}", deleted.message);
        assert_eq!(place.control.execute(&deleted.undo).code, 0);
        assert!(main().contains(r#""TPH-T": """#), "{}", main());

        let changed = place.run("change TPH-T not");
        assert_eq!(place.control.execute(&changed.undo).code, 0);
        assert!(main().contains(r#""TPH-T": """#), "{}", main());
    }

    #[test]
    fn a_removed_file_from_elsewhere_comes_back_in_another_process() {
        let place = Place::new("elsewhere", PLOVER);
        place.run("theory plover");
        let outside = place.dir.join("mine.json");
        std::fs::write(&outside, r#"{"TEFT": "test"}"#).unwrap();
        let args = ["include".to_owned(), outside.display().to_string()];
        assert_eq!(place.control.execute(&args).code, 0);
        let removed = place.run("remove mine.json");
        // A new center has seen none of that, as when the app has started since.
        let store = Arc::new(Store::open_read_only(&place.dir.join("userdata")));
        let translator = Arc::new(Translator::with_output(Some(place.dir.join("dicts")), Arc::new(|_: &Output| Err("test".to_owned()))));
        translator.use_store(store.clone());
        let library = Arc::new(Library::new(store.clone(), translator.clone()));
        let later = Arc::new(Control {
            store,
            translator,
            library,
            input: None,
            extensions: None,
            has_window: false,
            window_state: Mutex::new(WindowState::None),
            manage_autostart: false,
            userdata: place.dir.join("userdata"),
            listeners: Default::default(),
            applied: Mutex::new(None),
            loaded_from: Mutex::new(String::new()),
        });
        assert_eq!(later.execute(&removed.undo).code, 0);
    }

    #[test]
    fn settings_by_name() {
        let place = Place::new("settings", PLOVER);
        let set = place.run("set undo_levels 250");
        assert_eq!(set.code, 0, "{}", set.message);
        assert_eq!(place.run("set undo_levels").message, "app.steno_engine.undo_levels = 250");
        assert_eq!(place.control.execute(&set.undo).code, 0);
        assert_eq!(place.run("set undo_levels").message, "app.steno_engine.undo_levels = 100");

        assert_ne!(place.run("set theme puce").code, 0);
        assert_ne!(place.run("set key_map {}").code, 0, "two zones have key_map");
        assert_ne!(place.run("set imported_ui on").code, 0, "the import's mark is not a setting to change");
        assert_ne!(place.run("on").code, 0, "there is no engine to turn on");
    }
}
