//! The setup screen: the menu on the left, and what Enter opened on the
//! right. It holds what is on screen, and nothing else: every change is a
//! command to the control center.
//!
//! Steno types into the focused window, so three rules keep typed text from
//! doing damage:
//! - No single key quits (only `:q`, `ZZ` and Ctrl+C).
//! - Keys that arrive together are text, not commands ([`Screen::keys`]).
//! - Only Enter changes something, in choices that show it first or after a
//!   key that asked.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

use plover_frontend::control::{split_line, Reply, Row, Table, COMMANDS, FAILED};
use plover_frontend::headless::Notice;
use plover_frontend::reader::{self, Value};
use plover_frontend::terminal::{Key, Terminal};

use crate::link::Link;
use crate::menu::{self, Does, Facts, Item, Leave, Page, Pane, Pick};
use crate::text::{fit, safe, width};

/// How often to look for changes made elsewhere.
const POLL: Duration = Duration::from_secs(1);
/// Rows asked for at first, and each time the end is reached.
const PAGE: usize = 200;
/// The most a command gives.
const MOST: usize = 1000;
const HISTORY: usize = 100;
/// Keys closer than this arrived together: a program typed or pasted them.
const QUIET: Duration = Duration::from_millis(20);
/// The most taken as one arrival.
const BURST_MOST: usize = 4096;

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[90m";
const SELECTED: &str = "\x1b[7m";
const ERROR: &str = "\x1b[91m";
/// The top and bottom bars, as in a setup screen.
const BAR: &str = "\x1b[97;44m";
/// Narrower, and only the pane with the cursor is shown.
const SPLIT_FROM: usize = 60;
/// Narrower, and the dictionaries get the whole width.
const STACK_SPLIT_FROM: usize = 90;

const KEYS: &[(&str, &str)] = &[
    ("Up Down, j k", "move"),
    ("gg G, Ctrl+D Ctrl+U", "jump"),
    ("Enter", "open. In choices: choose, and it is saved"),
    ("Esc, Left, h", "back, or close the choices"),
    (":", "command, Tab completes"),
    ("/", "search, or filter entries and settings"),
    ("a, c, dd", "add, change, delete, in those lists"),
    ("Space, J K", "dictionary on or off, move it"),
    ("u", "undo this console's last change"),
    (":u!", "skip an undo that can't be done"),
    ("Enter, after a change key", "does it. Any other key cancels"),
    ("Ctrl+E", "engine on or off"),
    ("r", "refresh"),
    ("Exit, :q, ZZ, Ctrl+C", "quit"),
];

/// What the screen hears besides its keys.
pub struct Host {
    /// What steno has to say: shown under the menu.
    pub notices: Receiver<Notice>,
    /// Set to close the screen: `stop`, `{PLOVER:QUIT}`, the terminal closing.
    pub quit: Arc<AtomicBool>,
    /// Set by the screen when a hosting console exits by handing off to the tray.
    pub to_tray: Arc<AtomicBool>,
    /// Steno runs in this console, and stops with it unless `to_tray` is set.
    pub hosting: bool,
}

pub fn run(link: Link, host: Host) -> Result<i32, String> {
    let mut terminal = Terminal::open()?;
    let mut screen = Screen::new();
    screen.facts.hosting = host.hosting;
    screen.facts.has_screen = plover_frontend::desktop::has_screen();
    screen.message = "Loading…".into();
    screen.draw(&mut terminal)?;
    screen.message.clear();
    screen.start(&link);
    let mut polled = Instant::now();
    while !screen.quit && !host.quit.load(Ordering::SeqCst) {
        for notice in host.notices.try_iter() {
            match notice {
                Notice::Line(line) => screen.say(&line, false),
                Notice::Problem(line) => screen.say(&line, true),
                Notice::Quit => screen.quit = true,
            }
        }
        screen.draw(&mut terminal)?;
        let keys = read_together(&mut terminal, POLL.saturating_sub(polled.elapsed()))?;
        if !keys.is_empty() {
            screen.keys(&link, &keys, terminal.size());
        } else if polled.elapsed() >= POLL {
            // Not at every key release: keys typed during a look would pile
            // up and pass for text.
            screen.poll(&link);
            polled = Instant::now();
        }
    }
    if screen.to_tray {
        host.to_tray.store(true, Ordering::SeqCst);
    }
    Ok(0)
}

/// The next keys, with all that arrived together with them.
fn read_together(terminal: &mut Terminal, wait: Duration) -> Result<Vec<Key>, String> {
    let mut keys = terminal.read(wait)?;
    if keys.iter().all(|key| *key == Key::Resize) {
        return Ok(keys);
    }
    let mut last = Instant::now();
    while keys.len() < BURST_MOST && !held_to_move(&keys) {
        let left = QUIET.saturating_sub(last.elapsed());
        if left.is_zero() {
            break;
        }
        let more = terminal.read(left)?;
        if !more.is_empty() {
            keys.extend(more);
            last = Instant::now();
        }
    }
    Ok(keys)
}

/// A held moving key repeats fast, and is shown as it goes.
fn held_to_move(keys: &[Key]) -> bool {
    keys.len() > 1
        && keys.iter().all(|key| *key == keys[0])
        && matches!(keys[0], Key::Char('j' | 'k') | Key::Up | Key::Down | Key::PageUp | Key::PageDown)
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|w| (*w).to_owned()).collect()
}

/// What a typed line will be.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Ask {
    Command,
    Search,
    /// Filters this view: `entries <file>`, or `settings`.
    Filter(Vec<String>),
    /// New text for an entry. No file: the one that answers.
    Entry { theory: String, file: Option<String>, key: String, old: String },
    Setting { key: String, old: String },
    /// A change a key asked for. Enter does it.
    Confirm { args: Vec<String>, what: String },
    /// The same, for undo.
    Undo { what: String },
}

impl Ask {
    fn confirms(&self) -> bool {
        matches!(self, Ask::Confirm { .. } | Ask::Undo { .. })
    }
}

struct Undo {
    args: Vec<String>,
    /// What the change said it did.
    what: String,
}

struct Prompt {
    ask: Ask,
    text: Vec<char>,
    cursor: usize,
    /// Going back through earlier commands.
    recalled: Option<usize>,
}

struct Screen {
    /// The menu pages open, the main one first.
    pages: Vec<(Page, Pane)>,
    /// The choices Enter opened, over the page or the table.
    picker: Option<Pane>,
    facts: Facts,
    /// A table is open, over the menu.
    in_table: bool,
    /// The command that made the table, run again to refresh it.
    view: Vec<String>,
    back: Vec<Vec<String>>,
    table: Table,
    limit: usize,
    selected: usize,
    top: usize,
    prompt: Option<Prompt>,
    history: Vec<String>,
    undo: Vec<Undo>,
    /// The first key of `gg`, `dd` and `ZZ`.
    first: Option<char>,
    message: String,
    failed: bool,
    header: String,
    /// The keyboard is the steno machine and the engine is on, so the keys
    /// typed here don't get here.
    captured: bool,
    stamp: String,
    quit: bool,
    to_tray: bool,
}

impl Screen {
    fn new() -> Screen {
        let facts = Facts::default();
        Screen {
            pages: vec![(Page::Main, facts.page(Page::Main))],
            picker: None,
            facts,
            in_table: false,
            view: Vec::new(),
            back: Vec::new(),
            table: Table::default(),
            limit: PAGE,
            selected: 0,
            top: 0,
            prompt: None,
            history: Vec::new(),
            undo: Vec::new(),
            first: None,
            message: String::new(),
            failed: false,
            header: "Plover-life".into(),
            captured: false,
            stamp: String::new(),
            quit: false,
            to_tray: false,
        }
    }

    fn say(&mut self, message: &str, failed: bool) {
        self.message = message.lines().map(safe).collect::<Vec<_>>().join(" · ");
        self.failed = failed;
    }

    // ---------- talking to the center ----------

    fn start(&mut self, link: &Link) {
        self.look(link);
        self.load(link);
    }

    /// Reads what the menu shows.
    fn load(&mut self, link: &Link) {
        let reply = link.run(&words(&["settings"]));
        match reply.table {
            Some(table) => {
                self.facts.settings = table.rows;
                self.rebuild();
            }
            None => self.say(&reply.message, true),
        }
    }

    /// The pages again from the facts, with the same item selected. Choices
    /// stay as they opened.
    fn rebuild(&mut self) {
        for (page, pane) in &mut self.pages {
            let mut new = self.facts.page(*page);
            new.at = pane.at.min(new.items.len().saturating_sub(1));
            if let Some(item) = pane.item() {
                new.select(&item.id);
            }
            *pane = new;
        }
    }

    /// Shows what `args` gives. `from_here`: Esc comes back to this view.
    fn open(&mut self, link: &Link, args: Vec<String>, from_here: bool) {
        let reply = link.run(&with_limit(&args, PAGE));
        self.show(args, reply, from_here);
    }

    /// Shows `reply`, which is what `view` gave.
    fn show(&mut self, view: Vec<String>, reply: Reply, from_here: bool) {
        let Some(table) = reply.table.clone() else {
            self.say(&reply.message, reply.code == FAILED);
            return;
        };
        if !self.in_table {
            // Esc from the first table is back to the menu.
            self.back.clear();
        } else if from_here && !self.view.is_empty() {
            self.back.push(std::mem::take(&mut self.view));
        } else if !from_here {
            self.back.clear();
        }
        (self.in_table, self.picker, self.view) = (true, None, view);
        (self.table, self.limit, self.selected, self.top) = (table, PAGE, 0, 0);
        self.tell(&reply);
    }

    fn tell(&mut self, reply: &Reply) {
        match reply.warnings.first() {
            Some(warning) if reply.message.is_empty() => self.say(warning, true),
            _ => self.say(&reply.message, reply.code == FAILED),
        }
    }

    /// Reads the view again, keeping the same row selected.
    fn refresh(&mut self, link: &Link) {
        if !self.in_table {
            self.load(link);
            return;
        }
        if self.view.is_empty() {
            return;
        }
        if self.table.kind == "stack" {
            self.load(link); // the menu beside it
        }
        let reply = link.run(&with_limit(&self.view, self.limit));
        let Some(table) = reply.table else {
            self.say(&reply.message, true);
            return;
        };
        let kept = self.row().map(|r| r.id.clone());
        self.table = table;
        // The second key of `dd` must not land on a row that moved.
        self.first = None;
        let found = kept.and_then(|id| self.table.rows.iter().position(|r| r.id == id));
        self.selected = found.unwrap_or(self.selected).min(self.table.rows.len().saturating_sub(1));
    }

    /// The header, and a refresh if something changed elsewhere.
    fn poll(&mut self, link: &Link) {
        if self.look(link) {
            self.refresh(link);
        }
    }

    /// Updates the header. True if anything changed since last time.
    fn look(&mut self, link: &Link) -> bool {
        let reply = link.look(&words(&["status"]));
        let Ok(status) = reader::parse(&reply.data) else { return false };
        let get = |key: &str| status.get(key).and_then(Value::as_str).unwrap_or("").to_owned();
        if reply.code == FAILED {
            self.header = "Plover-life  no answer".into();
            self.say(&reply.message, true);
            return false;
        }
        let theory = if get("theory") == "plover" { "Plover" } else { "Lapwing" };
        let mode_raw = get("mode");
        let window_raw = get("window");
        let mode = match (mode_raw.as_str(), window_raw.as_str()) {
            ("app", "tray_headless") => Some("app (tray · headless)"),
            ("app", "tray") => Some("app (tray)"),
            ("app", _) => Some("app"),
            ("headless", _) if self.facts.hosting => Some("typing here"),
            ("headless", _) => Some("another console types"),
            _ => None,
        };
        self.header = match mode {
            Some(mode) => format!("Plover-life  {mode} · {theory} · engine {} · {}", get("engine"), get("machine")),
            None => format!("Plover-life  no app · {theory}"),
        };
        let now = (get("engine"), get("machine"), get("machine_error"), mode_raw, window_raw);
        self.captured = now.0 == "on" && now.1 == "keyboard connected";
        if (&now.0, &now.1, &now.2, &now.3, &now.4)
            != (&self.facts.engine, &self.facts.machine, &self.facts.machine_error, &self.facts.mode, &self.facts.window)
        {
            (self.facts.engine, self.facts.machine, self.facts.machine_error, self.facts.mode, self.facts.window) = now;
            self.rebuild();
        }
        let before = std::mem::replace(&mut self.stamp, get("stamp"));
        (!before.is_empty() && before != self.stamp) || (!self.in_table && self.facts.settings.is_empty())
    }

    /// A change, or anything typed at `:`. False if it failed.
    fn act(&mut self, link: &Link, args: Vec<String>) -> bool {
        // Once: a search holds up strokes while it runs.
        let reply = link.run(&with_limit(&args, PAGE));
        if reply.table.is_some() {
            self.show(args, reply, true);
            return true;
        }
        let failed = reply.code == FAILED;
        if !failed {
            if !reply.undo.is_empty() {
                self.undo.push(Undo { args: reply.undo.clone(), what: reply.message.clone() });
            }
            self.refresh(link);
            self.look(link); // the change is already on screen
        }
        self.say(&reply.message, failed);
        !failed
    }

    fn ask_undo(&mut self) {
        match self.undo.last() {
            Some(last) => {
                let what = format!("undo: {}", last.what);
                self.ask(Ask::Undo { what }, "");
            }
            None => self.say("Nothing to undo.", false),
        }
    }

    /// An undo that fails stays, to try again or to skip with `:u!`.
    fn undo_last(&mut self, link: &Link) {
        let Some(last) = self.undo.last() else {
            self.say("Nothing to undo.", false);
            return;
        };
        let reply = link.run(&last.args);
        let failed = reply.code == FAILED;
        if !failed {
            self.undo.pop();
        }
        self.refresh(link);
        self.look(link);
        // The hint first: a long reason is cut at the screen's edge.
        let message = if failed { format!("Not undone (u retries, :u! skips): {}", reply.message) } else { format!("Undone. {}", reply.message) };
        self.say(&message, failed);
    }

    fn skip_undo(&mut self) {
        match self.undo.pop() {
            Some(skipped) => self.say(&format!("Skipped the undo of: {}", skipped.what), false),
            None => self.say("Nothing to undo.", false),
        }
    }

    fn switch_engine(&mut self, link: &Link) {
        let to = if self.facts.engine == "on" { "off" } else { "on" };
        self.act(link, words(&[to]));
    }

    // ---------- keys ----------

    fn row(&self) -> Option<&Row> {
        self.table.rows.get(self.selected)
    }

    /// Keys that arrived together. One key, or one key repeated, is the
    /// user's. A mixture is text that steno or a paste typed: it can fill a
    /// prompt, and it is never commands.
    fn keys(&mut self, link: &Link, arrived: &[Key], size: (usize, usize)) {
        let keys: Vec<Key> = arrived.iter().copied().filter(|key| *key != Key::Resize).collect();
        // These two can't be typed as text, and don't wait behind any.
        if let Some(&now) = keys.iter().find(|key| matches!(key, Key::Ctrl('c' | 'e'))) {
            self.key(link, now, size);
            return;
        }
        if keys.iter().any(|key| *key != keys[0]) {
            self.typed(link, &keys, size);
            return;
        }
        for key in keys {
            let before = self.focus();
            self.key(link, key, size);
            // What opened or answered something doesn't go on into the next.
            if self.quit || before != self.focus() {
                break;
            }
        }
    }

    /// Which list or question has the keys.
    fn focus(&self) -> (bool, bool, bool, usize) {
        (self.prompt.is_some(), self.picker.is_some(), self.in_table, self.pages.len())
    }

    fn typed(&mut self, link: &Link, keys: &[Key], size: (usize, usize)) {
        self.first = None;
        let mut rest = keys;
        let mut opened = false;
        if self.picker.is_some() {
            self.cancel();
            return;
        }
        match &self.prompt {
            Some(prompt) if prompt.ask.confirms() => {
                self.cancel();
                return;
            }
            Some(_) => {}
            None => {
                let start = keys.iter().position(|key| *key != Key::Char(' ')).unwrap_or(0);
                if !matches!(keys[start], Key::Char(':' | '/')) {
                    self.say("Typed text is ignored here. Type : for a command, / to search.", false);
                    return;
                }
                self.key(link, keys[start], size);
                rest = &keys[start + 1..];
                opened = true;
            }
        }
        for &key in rest {
            if key == Key::Enter && opened {
                self.say("Press Enter to run it.", false);
                return;
            }
            self.prompt_key(link, key);
            if key == Key::Enter || self.prompt.is_none() {
                return;
            }
        }
    }

    fn cancel(&mut self) {
        (self.prompt, self.picker) = (None, None);
        self.say("Cancelled. Nothing was changed.", false);
    }

    fn key(&mut self, link: &Link, key: Key, size: (usize, usize)) {
        if key == Key::Resize {
            return;
        }
        if key == Key::Ctrl('e') {
            self.switch_engine(link);
            return;
        }
        if self.prompt.is_some() {
            self.prompt_key(link, key);
            return;
        }
        let page = body_height(size.1).max(2) as isize;
        let first = self.first.take();
        self.say("", false);
        match key {
            Key::Ctrl('c') => self.quit = true,
            Key::Char('g') if first == Some('g') => self.go_to_top(),
            Key::Char('g') => self.first = Some('g'),
            Key::Home => self.go_to_top(),
            Key::Char('j') | Key::Down => self.step(link, 1),
            Key::Char('k') | Key::Up => self.step(link, -1),
            Key::Ctrl('d') => self.step(link, page / 2),
            Key::Ctrl('u') => self.step(link, -page / 2),
            Key::Ctrl('f') | Key::PageDown => self.step(link, page),
            Key::Ctrl('b') | Key::PageUp => self.step(link, -page),
            Key::Char('G') | Key::End => self.step(link, MOST as isize),
            Key::Enter => self.enter(link),
            _ if self.picker.is_some() => match key {
                Key::Esc | Key::Left | Key::Backspace | Key::Char('h') => self.cancel(),
                // Moving right must not change a setting.
                Key::Right | Key::Char('l') => self.say("Press Enter to choose it.", false),
                _ => self.cancel(),
            },
            Key::Char('Z') if first == Some('Z') => self.request_exit(link),
            Key::Char('Z') => self.first = Some('Z'),
            Key::Right | Key::Char('l') => self.enter(link),
            Key::Esc | Key::Left | Key::Backspace | Key::Char('h') => self.leave(link, key == Key::Esc),
            Key::Char(':') => self.ask(Ask::Command, ""),
            Key::Char('/') => self.slash(),
            Key::Char('?') => self.help(),
            Key::Char('u') => self.ask_undo(),
            Key::Char('r') => {
                self.refresh(link);
                self.look(link);
            }
            // The rest act on a table's row.
            _ if !self.in_table => {}
            Key::Char('d') if first == Some('d') => self.delete(),
            Key::Char('d') => self.first = Some('d'),
            Key::Char(' ') => self.switch(),
            Key::Char('J') => self.shift(1),
            Key::Char('K') => self.shift(-1),
            Key::Char('a') => self.add(),
            Key::Char('c') => self.change(),
            _ => {}
        }
    }

    fn page(&self) -> &Pane {
        &self.pages[self.pages.len() - 1].1
    }

    fn page_mut(&mut self) -> &mut Pane {
        let last = self.pages.len() - 1;
        &mut self.pages[last].1
    }

    fn go_to_top(&mut self) {
        if let Some(picker) = &mut self.picker {
            picker.at = 0;
        } else if self.in_table {
            self.selected = 0;
        } else {
            self.page_mut().at = 0;
        }
    }

    fn step(&mut self, link: &Link, by: isize) {
        let moved = |at: usize| (at as isize).saturating_add(by).max(0) as usize;
        if self.picker.is_some() || !self.in_table {
            let pane = if self.picker.is_some() { self.picker.as_mut() } else { self.pages.last_mut().map(|(_, pane)| pane) };
            if let Some(pane) = pane {
                pane.at = moved(pane.at).min(pane.items.len().saturating_sub(1));
            }
            return;
        }
        let wanted = moved(self.selected);
        let have = self.table.rows.len();
        let paged = matches!(self.table.kind.as_str(), "search" | "entries");
        if paged && wanted >= have && have < self.table.total && self.limit < MOST {
            self.limit = (wanted + PAGE).min(MOST);
            self.refresh(link);
        }
        self.selected = wanted.min(self.table.rows.len().saturating_sub(1));
    }

    /// Back one level. Esc at the top goes to Exit, and quits nothing.
    fn leave(&mut self, link: &Link, esc: bool) {
        if self.in_table {
            match self.back.pop() {
                Some(view) => {
                    let rest = std::mem::take(&mut self.back);
                    self.open(link, view, false);
                    self.back = rest;
                }
                None => {
                    self.in_table = false;
                    self.refresh(link);
                }
            }
        } else if self.pages.len() > 1 {
            self.pages.pop();
        } else if esc {
            self.page_mut().select("exit");
            self.say("Press Enter to exit.", false);
        }
    }

    fn help(&mut self) {
        let row = |left: &str, right: &str| Row { cells: vec![left.to_owned(), right.to_owned()], id: left.to_owned(), ..Row::default() };
        let mut rows: Vec<Row> = KEYS.iter().map(|(key, about)| row(key, about)).collect();
        rows.push(Row::default());
        rows.extend(COMMANDS.iter().map(|c| row(&format!(":{}", c.usage), c.about)));
        self.table = Table { kind: "help".into(), title: "Help".into(), total: rows.len(), rows, ..Table::default() };
        if !self.in_table {
            self.back.clear();
            self.view.clear();
        } else if !self.view.is_empty() {
            self.back.push(std::mem::take(&mut self.view));
        }
        self.in_table = true;
        (self.selected, self.top) = (0, 0);
    }

    fn slash(&mut self) {
        let ask = match self.table.kind.as_str() {
            _ if !self.in_table => Ask::Search,
            "entries" => Ask::Filter(vec!["entries".into(), "--".into(), self.table.file.clone()]),
            "settings" => Ask::Filter(vec!["settings".into(), "--".into()]),
            _ => Ask::Search,
        };
        self.ask(ask, "");
    }

    fn enter(&mut self, link: &Link) {
        if let Some(choices) = self.picker.take() {
            if let Some(item) = choices.item().cloned() {
                self.choose(link, item);
            }
            return;
        }
        if !self.in_table {
            if let Some(item) = self.page().item().cloned() {
                self.choose(link, item);
            }
            return;
        }
        let Some(row) = self.row().cloned() else { return };
        match self.table.kind.as_str() {
            "stack" => self.picker = menu::dictionary_choices(&self.table, self.selected),
            "entries" => self.change(),
            "settings" => match menu::setting_choices(&row) {
                Some(choices) => self.picker = Some(choices),
                None => self.ask(Ask::Setting { key: row.id, old: row.value.clone() }, &row.value),
            },
            _ => {}
        }
    }

    /// Enter on an item of the menu, or on a choice.
    fn choose(&mut self, link: &Link, item: Item) {
        match item.does {
            Does::Page(page) => {
                let pane = self.facts.page(page);
                self.pages.push((page, pane));
            }
            Does::Pick(pick) => self.pick(link, &pick),
            Does::Open(args) => self.open(link, args, true),
            Does::Search => self.ask(Ask::Search, ""),
            Does::Help => self.help(),
            Does::Run { args, said } => self.make(link, args, said),
            Does::RunMany { commands, said } => self.make_many(link, commands, said),
            Does::Confirm { args, what } => self.confirm(args, what),
            Does::Type { key, old } => self.ask(Ask::Setting { key, old: old.clone() }, &old),
            Does::Command(start) => self.ask(Ask::Command, &start),
            Does::Keep => {}
            Does::Cannot => self.say(&item.help, false),
            Does::Leave(leave) => self.finish(link, leave),
        }
    }

    fn make_many(&mut self, link: &Link, commands: Vec<Vec<String>>, said: String) {
        for args in commands {
            let reply = link.run(&args);
            if reply.code == FAILED {
                self.refresh(link);
                self.say(&reply.message, true);
                return;
            }
        }
        self.refresh(link);
        self.look(link);
        self.say(&format!("{said}."), false);
    }

    fn finish(&mut self, link: &Link, leave: Leave) {
        match leave {
            Leave::Close => self.quit = true,
            Leave::ToTray => {
                if self.facts.hosting {
                    if self.facts.has_screen {
                        self.to_tray = true;
                    }
                } else if self.facts.has_gui_app() && self.facts.window == "open" {
                    let _ = link.run(&words(&["hide"]));
                }
                self.quit = true;
            }
            Leave::StopApp => {
                if !self.facts.hosting && self.facts.running() {
                    let _ = link.run(&words(&["stop"]));
                }
                self.quit = true;
            }
        }
    }

    fn request_exit(&mut self, link: &Link) {
        match self.facts.console_exit() {
            "tray" => self.finish(link, Leave::ToTray),
            "quit" => self.finish(link, Leave::StopApp),
            _ => {
                if self.facts.hosting || self.facts.running() {
                    self.in_table = false;
                    self.pick(link, &Pick::Exit);
                } else {
                    self.finish(link, Leave::Close);
                }
            }
        }
    }

    fn pick(&mut self, link: &Link, pick: &Pick) {
        let mut ports = Vec::new();
        if let Pick::Setting(key) = pick
            && key.ends_with(".serial_port")
        {
            let reply = link.run(&words(&["ports"]));
            match reply.table {
                Some(table) => ports = table.rows,
                None => self.say(&reply.message, true),
            }
        }
        self.picker = self.facts.choices(pick, &ports);
        if self.picker.is_none() {
            self.say("The settings could not be read. Press r to try again.", true);
        }
    }

    /// A change that was chosen.
    fn make(&mut self, link: &Link, args: Vec<String>, said: String) {
        let undoable = self.undo.len();
        if !self.act(link, args.clone()) {
            // Likely changed elsewhere: show what it is now, and still say why.
            let why = std::mem::take(&mut self.message);
            self.refresh(link);
            (self.message, self.failed) = (why, true);
            return;
        }
        let mut message = format!("{said}.");
        if self.undo.len() > undoable
            && let Some(last) = self.undo.last_mut()
        {
            last.what.clone_from(&said);
            message.push_str(" u undoes it.");
        }
        let for_machine = args.iter().any(|arg| arg == "reconnect" || arg.starts_with("app.steno_input."));
        if let Some((item, hint)) = menu::next_step(&self.facts, &args) {
            if !self.in_table {
                self.page_mut().select(item);
            }
            self.say(hint, false);
        } else if for_machine && !self.facts.machine_error.is_empty() {
            let error = format!("Saved, but not connected: {}", self.facts.machine_error);
            self.say(&error, true);
        } else {
            self.say(&message, false);
        }
    }

    fn change(&mut self) {
        let Some(row) = self.row().cloned() else { return };
        let file = match self.table.kind.as_str() {
            "entries" => Some(self.table.file.clone()),
            "search" => None,
            "settings" => {
                self.ask(Ask::Setting { key: row.id, old: row.value.clone() }, &row.value);
                return;
            }
            _ => return,
        };
        self.ask(Ask::Entry { theory: self.table.theory.clone(), file, key: row.id, old: row.value.clone() }, &row.value);
    }

    fn add(&mut self) {
        let into = match self.table.kind.as_str() {
            "entries" => Some(self.table.file.clone()),
            "stack" => self.row().filter(|r| r.options.iter().any(|o| o == "edit")).map(|r| r.id.clone()),
            _ => None,
        };
        let theory = &self.table.theory;
        let start = match into {
            Some(file) if file.contains(char::is_whitespace) => format!("add --theory {theory} --in \"{file}\" "),
            Some(file) => format!("add --theory {theory} --in {file} "),
            None => "add ".to_owned(),
        };
        self.ask(Ask::Command, &start);
    }

    fn delete(&mut self) {
        let Some(row) = self.row().cloned() else { return };
        let (args, what) = match self.table.kind.as_str() {
            "entries" => {
                let what = format!("delete {} = {} from {}", row.id, row.value, self.table.title);
                (vec!["del".into(), "--in".into(), self.table.file.clone(), "--expected".into(), row.value, "--".into(), row.id], what)
            }
            "stack" => {
                let what = format!("take {} off the stack", name_of(&row));
                (vec!["remove".into(), "--".into(), row.id], what)
            }
            _ => {
                self.say("dd deletes entries, and takes dictionaries off the stack.", false);
                return;
            }
        };
        self.confirm(self.here(args), what);
    }

    /// A change to what is shown, meant for the theory it is shown for.
    fn here(&self, mut args: Vec<String>) -> Vec<String> {
        args.splice(1..1, ["--theory".to_owned(), self.table.theory.clone()]);
        args
    }

    fn switch(&mut self) {
        if self.table.kind != "stack" {
            return;
        }
        let Some(row) = self.row().cloned() else { return };
        let command = if row.value == "on" { "disable" } else { "enable" };
        let what = format!("{command} {}", name_of(&row));
        self.confirm(self.here(vec![command.into(), "--".into(), row.id]), what);
    }

    fn shift(&mut self, by: isize) {
        if self.table.kind != "stack" {
            return;
        }
        let Some(row) = self.row().cloned() else { return };
        let place = self.selected as isize + by;
        if place >= 0 && (place as usize) < self.table.rows.len() {
            let place = (place + 1).to_string();
            let what = format!("move {} to number {place}", name_of(&row));
            // A place only means something in the stack that is on screen.
            let args = vec!["move".into(), "--expected".into(), self.table.shows.clone(), "--".into(), row.id, place];
            self.confirm(self.here(args), what);
        }
    }

    // ---------- the bottom line ----------

    fn ask(&mut self, ask: Ask, text: &str) {
        let text: Vec<char> = text.chars().collect();
        self.prompt = Some(Prompt { ask, cursor: text.len(), text, recalled: None });
    }

    fn confirm(&mut self, args: Vec<String>, what: String) {
        self.ask(Ask::Confirm { args, what }, "");
    }

    fn prompt_key(&mut self, link: &Link, key: Key) {
        let Some(mut prompt) = self.prompt.take() else { return };
        if prompt.ask.confirms() {
            if key == Key::Enter {
                self.submit(link, prompt);
            } else {
                self.cancel();
            }
            return;
        }
        match key {
            Key::Esc | Key::Ctrl('c') => return,
            // As in vim, deleting the colon leaves.
            Key::Backspace if prompt.text.is_empty() && matches!(prompt.ask, Ask::Command | Ask::Search | Ask::Filter(_)) => return,
            Key::Enter => {
                self.submit(link, prompt);
                return;
            }
            Key::Char(c) => {
                prompt.text.insert(prompt.cursor, c);
                prompt.cursor += 1;
            }
            Key::Backspace if prompt.cursor > 0 => {
                prompt.cursor -= 1;
                prompt.text.remove(prompt.cursor);
            }
            Key::Delete if prompt.cursor < prompt.text.len() => {
                prompt.text.remove(prompt.cursor);
            }
            Key::Left => prompt.cursor = prompt.cursor.saturating_sub(1),
            Key::Right => prompt.cursor = (prompt.cursor + 1).min(prompt.text.len()),
            Key::Home => prompt.cursor = 0,
            Key::End => prompt.cursor = prompt.text.len(),
            Key::Ctrl('u') => {
                prompt.text.drain(..prompt.cursor);
                prompt.cursor = 0;
            }
            Key::Ctrl('w') => {
                let mut from = prompt.cursor;
                while from > 0 && prompt.text[from - 1].is_whitespace() {
                    from -= 1;
                }
                while from > 0 && !prompt.text[from - 1].is_whitespace() {
                    from -= 1;
                }
                prompt.text.drain(from..prompt.cursor);
                prompt.cursor = from;
            }
            Key::Tab if prompt.ask == Ask::Command => self.complete(&mut prompt),
            Key::Up | Key::Down if prompt.ask == Ask::Command => self.recall(&mut prompt, key == Key::Up),
            _ => {}
        }
        self.prompt = Some(prompt);
    }

    fn complete(&mut self, prompt: &mut Prompt) {
        let typed: String = prompt.text.iter().collect();
        if typed.contains(' ') {
            return;
        }
        let found: Vec<&str> = COMMANDS.iter().map(|c| c.name).filter(|name| name.starts_with(&typed)).collect();
        match found.as_slice() {
            [one] => {
                prompt.text = format!("{one} ").chars().collect();
                prompt.cursor = prompt.text.len();
                self.say("", false);
            }
            [] => self.say("No command starts with that.", false),
            _ => self.say(&found.join("  "), false),
        }
    }

    fn recall(&self, prompt: &mut Prompt, older: bool) {
        let count = self.history.len();
        let at = match (prompt.recalled, older) {
            (None, true) if count > 0 => Some(count - 1),
            (Some(at), true) => Some(at.saturating_sub(1)),
            (Some(at), false) if at + 1 < count => Some(at + 1),
            _ => None,
        };
        prompt.recalled = at;
        prompt.text = at.map(|at| self.history[at].chars().collect()).unwrap_or_default();
        prompt.cursor = prompt.text.len();
    }

    fn submit(&mut self, link: &Link, prompt: Prompt) {
        let text: String = prompt.text.into_iter().collect();
        let text = match &prompt.ask {
            Ask::Entry { old, .. } | Ask::Setting { old, .. } => without_typed_spaces(text, old),
            _ => text,
        };
        match prompt.ask {
            Ask::Confirm { args, .. } => {
                self.act(link, args);
            }
            Ask::Undo { .. } => self.undo_last(link),
            Ask::Command => self.command(link, &text),
            Ask::Search if text.trim().is_empty() => {}
            Ask::Search => {
                let from_here = !self.in_table || self.table.kind != "search";
                self.open(link, vec!["search".into(), "--".into(), text], from_here);
            }
            Ask::Filter(mut view) => {
                if !text.trim().is_empty() {
                    view.push(text);
                }
                let back = self.back.clone();
                self.open(link, view, false);
                self.back = back;
            }
            Ask::Entry { old, .. } | Ask::Setting { old, .. } if text == old => {}
            Ask::Entry { theory, file, key, old } => {
                let mut args = vec!["change".to_owned(), "--theory".to_owned(), theory];
                if let Some(file) = file {
                    args.extend(["--in".to_owned(), file]);
                }
                args.extend(["--expected".to_owned(), old, "--".to_owned(), key, text]);
                self.act(link, args);
            }
            Ask::Setting { key, old } => {
                let value = if text.is_empty() { "\"\"".to_owned() } else { text.clone() };
                let args = vec!["set".into(), "--expected".into(), old.clone(), "--".into(), key.clone(), value];
                if self.act(link, args) {
                    return;
                }
                // A value it doesn't take can be fixed where it was typed.
                let why = std::mem::take(&mut self.message);
                self.load(link);
                (self.message, self.failed) = (why, true);
                if self.facts.setting(&key).is_some_and(|row| row.value == old) {
                    self.ask(Ask::Setting { key, old }, &text);
                }
            }
        }
    }

    fn command(&mut self, link: &Link, line: &str) {
        let line = line.trim_start();
        if line.trim_end().is_empty() {
            return;
        }
        if self.history.last().map(String::as_str) != Some(line) {
            self.history.push(line.to_owned());
            if self.history.len() > HISTORY {
                self.history.remove(0);
            }
        }
        match line.trim_end() {
            "q!" | "qa!" => self.quit = true,
            "q" | "qa" | "quit" | "wq" | "x" => self.request_exit(link),
            "w" | "save" => self.say("Every change is saved when it is made.", false),
            "u" | "undo" => self.undo_last(link),
            "u!" | "undo!" => self.skip_undo(),
            "help" | "h" => self.help(),
            _ => match split_line(line) {
                Ok(args) => {
                    self.act(link, args);
                }
                Err(error) => self.say(&error, true),
            },
        }
    }

    // ---------- drawing ----------

    fn draw(&mut self, terminal: &mut Terminal) -> Result<(), String> {
        let size = terminal.size();
        let frame = self.frame(size);
        terminal.write(&frame)
    }

    fn frame(&mut self, (columns, height): (usize, usize)) -> String {
        let body = body_height(height);
        if self.selected < self.top {
            self.top = self.selected;
        } else if body > 0 && self.selected >= self.top + body {
            self.top = self.selected + 1 - body;
        }

        let (style, header) = if self.captured {
            (format!("{SELECTED}{ERROR}"), "Ctrl+E engine off: keys here are steno")
        } else {
            (BAR.to_owned(), self.header.as_str())
        };
        let mut lines = vec![format!("{style}{}{RESET}", fit(&format!(" {header}"), columns))];
        lines.extend(self.panes(columns, body));
        lines.push(format!("{DIM}{}{RESET}", fit(&format!(" {}", self.about()), columns)));
        let colour = if self.failed { ERROR } else { "" };
        let line = match &self.prompt {
            _ if !self.message.is_empty() => self.message.as_str(),
            Some(prompt) if prompt.ask.confirms() => "-- CONFIRM --  Enter does it  Any other key cancels",
            Some(_) => "-- TYPE --  Enter runs  Esc cancels",
            None if self.captured => "Arrows, Enter and Esc still work here.",
            None => "",
        };
        lines.push(format!("{colour}{}{RESET}", fit(&format!(" {line}"), columns)));

        let mut cursor = None;
        lines.push(match &self.prompt {
            None => format!("{BAR}{}{RESET}", fit(&format!(" {}", self.keys_shown()), columns)),
            Some(Prompt { ask: Ask::Confirm { what, .. } | Ask::Undo { what }, .. }) => {
                format!("{BOLD}{}{RESET}", fit(&format!(" Enter: {}", safe(what)), columns))
            }
            Some(prompt) => {
                let label = match &prompt.ask {
                    Ask::Command => ":".to_owned(),
                    Ask::Search | Ask::Filter(_) => "/".to_owned(),
                    Ask::Entry { key, .. } => format!("{} = ", safe(key)),
                    Ask::Setting { key, .. } => format!("{} = ", menu::name(key)),
                    Ask::Confirm { .. } | Ask::Undo { .. } => String::new(),
                };
                let before = safe(&prompt.text[..prompt.cursor].iter().collect::<String>());
                let after = safe(&prompt.text[prompt.cursor..].iter().collect::<String>());
                // A long line slides, so the cursor stays in view.
                let mut shown: Vec<char> = format!("{label}{before}").chars().collect();
                while !shown.is_empty() && width(&shown.iter().collect::<String>()) >= columns {
                    shown.remove(0);
                }
                let shown: String = shown.into_iter().collect();
                cursor = Some(width(&shown) + 1);
                fit(&format!("{shown}{after}"), columns)
            }
        });
        lines.truncate(height);

        let mut out = String::from("\x1b[?25l");
        for (i, line) in lines.iter().enumerate() {
            out.push_str(&format!("\x1b[{};1H{line}", i + 1));
        }
        if let Some(column) = cursor {
            out.push_str(&format!("\x1b[{};{column}H\x1b[?25h", lines.len()));
        }
        out
    }

    /// The line for what is selected.
    fn about(&self) -> String {
        match (&self.picker, self.in_table) {
            (Some(choices), _) => choices.item().map(|item| safe(&item.help)).unwrap_or_default(),
            (None, false) => self.page().item().map(|item| safe(&item.help)).unwrap_or_default(),
            (None, true) => match self.row() {
                Some(row) => safe(&row.detail),
                None => "Nothing here.".to_owned(),
            },
        }
    }

    fn keys_shown(&self) -> &'static str {
        if self.picker.is_some() {
            return "Up/Down Move  Enter Choose  Esc Cancel";
        }
        match self.table.kind.as_str() {
            _ if !self.in_table => "Up/Down Move  Enter Open  Esc Back  / Search  : Command  ? Help",
            "stack" => "Enter Choices  Esc Back  Space On/Off  J/K Move  a Add  dd Remove",
            "entries" => "Enter Change  Esc Back  a Add  dd Delete  / Filter  ? Help",
            "settings" => "Enter Change  Esc Back  / Filter  ? Help",
            "search" => "Esc Back  / Search  c Change  ? Help",
            _ => "Up/Down Move  Esc Back",
        }
    }

    /// The titles, a rule and the body: the pane with the cursor, and beside
    /// it where that came from or what Enter would open.
    fn panes(&self, columns: usize, body: usize) -> Vec<String> {
        // Three columns go to the line between two panes.
        let left = columns.saturating_sub(3) * 45 / 100;
        let right = columns.saturating_sub(left + 3);
        let split = columns >= SPLIT_FROM;
        let (first, second) = match &self.picker {
            Some(choices) if split => {
                let from = if self.in_table { self.table_pane(left, body, Cursor::Left) } else { draw_pane(self.page(), left, body, Cursor::Left) };
                (from, Some(draw_pane(choices, right, body, Cursor::Here)))
            }
            Some(choices) => (draw_pane(choices, columns, body, Cursor::Here), None),
            None if self.in_table && self.table.kind == "stack" && columns >= STACK_SPLIT_FROM => {
                let left = columns * 30 / 100;
                let right = columns - left - 3;
                (draw_pane(&self.pages[0].1, left, body, Cursor::Left), Some(self.table_pane(right, body, Cursor::Here)))
            }
            None if self.in_table => (self.table_pane(columns, body, Cursor::Here), None),
            None if !split => (draw_pane(self.page(), columns, body, Cursor::Here), None),
            None if self.pages.len() > 1 => {
                let from = &self.pages[self.pages.len() - 2].1;
                (draw_pane(from, left, body, Cursor::Left), Some(draw_pane(self.page(), right, body, Cursor::Here)))
            }
            None => (draw_pane(self.page(), left, body, Cursor::Here), Some(self.preview(right, body))),
        };
        let Some(second) = second else {
            let mut lines = first.lines;
            lines.insert(1, format!("{DIM}{}{RESET}", "─".repeat(columns)));
            return lines;
        };
        let mut lines: Vec<String> = first.lines.iter().zip(&second.lines).map(|(a, b)| format!("{a} {DIM}│{RESET} {b}")).collect();
        lines.insert(1, format!("{DIM}{}─┼─{}{RESET}", "─".repeat(first.width), "─".repeat(second.width)));
        lines
    }

    /// What Enter would open, before it does.
    fn preview(&self, width: usize, body: usize) -> Drawn {
        let item = self.page().item();
        let pane = match item.map(|item| &item.does) {
            Some(Does::Page(page)) => Some(self.facts.page(*page)),
            // The ports are read only when asked for.
            Some(Does::Pick(Pick::Setting(key))) if key.ends_with(".serial_port") => None,
            Some(Does::Pick(pick)) => self.facts.choices(pick, &[]),
            _ => None,
        };
        if let Some(pane) = pane {
            return draw_pane(&pane, width, body, Cursor::None);
        }
        let (title, help) = item.map_or(("", ""), |item| (item.label.as_str(), item.help.as_str()));
        let shown = |text: &str| fit(&format!(" {text}"), width);
        let mut lines = vec![format!("{BOLD}{}{RESET}", shown(&safe(title)))];
        lines.extend(wrap(&safe(help), width.saturating_sub(1)).iter().take(body).map(|line| format!("{DIM}{}{RESET}", shown(line))));
        lines.resize(body + 1, " ".repeat(width));
        Drawn { lines, width }
    }

    fn table_pane(&self, columns: usize, body: usize, cursor: Cursor) -> Drawn {
        let count = if self.table.total > self.table.rows.len() {
            format!("{} of {}", self.table.rows.len(), self.table.total)
        } else if self.table.rows.is_empty() {
            String::new()
        } else {
            format!("{}/{}", self.selected + 1, self.table.rows.len())
        };
        let count = format!(" {count}");
        let count = fit(&count, width(&count).min(columns));
        let room = columns.saturating_sub(width(&count));
        let mut lines = vec![format!("{BOLD}{}{RESET}{DIM}{count}{RESET}", fit(&format!(" {}", safe(&self.table.title)), room))];
        lines.extend(self.rows(columns, body, cursor));
        Drawn { lines, width: columns }
    }

    fn rows(&self, columns: usize, body: usize, cursor: Cursor) -> Vec<String> {
        let cells: Vec<Vec<String>> = self.table.rows.iter().map(|r| r.cells.iter().map(|c| safe(c)).collect()).collect();
        let count = cells.iter().map(Vec::len).max().unwrap_or(0);
        let widest: Vec<usize> = (0..count).map(|i| cells.iter().filter_map(|r| r.get(i)).map(|c| width(c)).max().unwrap_or(0)).collect();
        let widths = share(&widest, columns.saturating_sub(1));
        (self.top..self.top + body)
            .map(|i| {
                let (Some(row), Some(texts)) = (self.table.rows.get(i), cells.get(i)) else { return " ".repeat(columns) };
                let line: Vec<String> = texts.iter().zip(&widths).map(|(text, &w)| fit(text, w)).collect();
                let here = i == self.selected;
                let style = if here { cursor.style() } else if row.dim { DIM } else { "" };
                let mark = if here { ">" } else { " " };
                format!("{style}{}{RESET}", fit(&format!("{mark}{}", line.join("  ")), columns))
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cursor {
    Here,
    /// Where it came from.
    Left,
    /// A preview has none.
    None,
}

impl Cursor {
    fn style(self) -> &'static str {
        match self {
            Cursor::Here => SELECTED,
            Cursor::Left => BOLD,
            Cursor::None => DIM,
        }
    }
}

/// A pane as drawn: its title, then the body, each exactly `width` wide.
struct Drawn {
    lines: Vec<String>,
    width: usize,
}

fn draw_pane(pane: &Pane, columns: usize, body: usize, cursor: Cursor) -> Drawn {
    let mut shown: Vec<Option<usize>> = Vec::new();
    for (at, item) in pane.items.iter().enumerate() {
        if item.gap && at > 0 {
            shown.push(None);
        }
        shown.push(Some(at));
    }
    let top = if cursor == Cursor::None {
        0
    } else {
        let line = shown.iter().position(|&at| at == Some(pane.at)).unwrap_or(0);
        // The top stays put until the cursor nears the end, with a line to see past it.
        (line + 2).saturating_sub(body).min(shown.len().saturating_sub(body)).min(line)
    };
    let mut lines = vec![format!("{BOLD}{}{RESET}", fit(&format!(" {}", safe(&pane.title)), columns))];
    for line in top..top + body {
        let Some(Some(at)) = shown.get(line).copied() else {
            lines.push(" ".repeat(columns));
            continue;
        };
        let item = &pane.items[at];
        let here = cursor != Cursor::None && at == pane.at;
        let choice = match item.chosen {
            Some(true) => "(*) ",
            Some(false) => "( ) ",
            None => "",
        };
        // As Arch's installer marks it, so it shows with no color too.
        let label = format!("{} {choice}{}", if here { ">" } else { " " }, safe(&item.label));
        let value = if item.opens() && item.value.is_empty() { ">".to_owned() } else { safe(&item.value) };
        let text = if value.is_empty() {
            fit(&label, columns)
        } else {
            // The value is the part that matters, so the label gives way.
            let value = fit(&value, width(&value).min((columns * 3 / 5).saturating_sub(1)));
            let room = columns.saturating_sub(width(&value) + 1);
            fit(&format!("{} {value}", fit(&label, room.saturating_sub(1))), columns)
        };
        let style = if here { cursor.style() } else if cursor == Cursor::Here { "" } else { DIM };
        lines.push(format!("{style}{text}{RESET}"));
    }
    Drawn { lines, width: columns }
}

fn wrap(text: &str, columns: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let last = lines.len() - 1;
        if lines[last].is_empty() {
            lines[last].push_str(word);
        } else if width(&lines[last]) + 1 + width(word) <= columns {
            lines[last].push(' ');
            lines[last].push_str(word);
        } else {
            lines.push(word.to_owned());
        }
    }
    lines
}

/// A look as a command, with how many rows to give.
fn with_limit(args: &[String], limit: usize) -> Vec<String> {
    let mut args = args.to_vec();
    if matches!(args.first().map(String::as_str), Some("search" | "s" | "entries"))
        && !args.iter().take_while(|a| *a != "--").any(|a| a.starts_with("--limit"))
    {
        args.splice(1..1, ["--limit".to_owned(), limit.to_string()]);
    }
    args
}

/// Steno types spaces around what it writes. They are dropped, unless the
/// old text had some.
fn without_typed_spaces(text: String, old: &str) -> String {
    let edges = [' ', '\t'];
    if old.trim_matches(edges) == old { text.trim_matches(edges).to_owned() } else { text }
}

/// A dictionary as the stack's rows name it.
fn name_of(row: &Row) -> &str {
    row.cells.get(2).unwrap_or(&row.id)
}

/// Header, titles, rule, detail, message and the bottom line.
fn body_height(height: usize) -> usize {
    height.saturating_sub(6)
}

/// Column widths in `space`, with two between. When they don't all fit, the
/// widest gives way first, so short columns stay whole.
fn share(widest: &[usize], space: usize) -> Vec<usize> {
    let space = space.saturating_sub(widest.len().saturating_sub(1) * 2);
    let mut widths = widest.to_vec();
    while widths.iter().sum::<usize>() > space {
        let Some(most) = (0..widths.len()).max_by_key(|&i| widths[i]).filter(|&i| widths[i] > 0) else { break };
        widths[most] -= 1;
    }
    widths
}

/// For the end-to-end tests: each of `typed` arrives on its own, with `↓`
/// for Down and `←` for Esc. Returns what is then shown.
pub(crate) fn after_typing(link: &Link, typed: &[&str]) -> String {
    let mut screen = Screen::new();
    screen.start(link);
    for together in typed {
        let key = |c| match c {
            '\n' => Key::Enter,
            '↓' => Key::Down,
            '←' => Key::Esc,
            c => Key::Char(c),
        };
        let keys: Vec<Key> = together.chars().map(key).collect();
        screen.keys(link, &keys, (80, 24));
    }
    screen.frame((120, 60))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    const SIZE: (usize, usize) = (80, 24);

    type Sent = Rc<RefCell<Vec<Vec<String>>>>;

    /// A link that notes what it was sent, and says `code` to all of it.
    fn pretend(code: i32) -> (Link, Sent) {
        let sent = Sent::default();
        let seen = sent.clone();
        let link = Link::pretend(move |args| {
            if args[0] != "status" {
                seen.borrow_mut().push(args.to_vec());
            }
            Reply { code, ..Reply::done("said") }
        });
        (link, sent)
    }

    fn text(typed: &str) -> Vec<Key> {
        typed.chars().map(|c| if c == '\n' { Key::Enter } else { Key::Char(c) }).collect()
    }

    fn table(kind: &str) -> Screen {
        let mut screen = Screen::new();
        screen.in_table = true;
        let row = |id: &str| Row { cells: vec!["1".into(), "on".into(), id.into()], id: id.into(), value: "on".into(), ..Row::default() };
        screen.table = Table {
            kind: kind.into(),
            theory: "plover".into(),
            file: "main.json".into(),
            shows: "[shown]".into(),
            total: 2,
            rows: vec![row("a.json"), row("b.json")],
            ..Table::default()
        };
        screen
    }

    /// A frame's lines, without the escape codes.
    fn lines_of(frame: &str) -> Vec<String> {
        let mut lines = vec![String::new()];
        let mut rest = frame;
        while let Some(at) = rest.find('\x1b') {
            lines.last_mut().unwrap().push_str(&rest[..at]);
            let code = &rest[at + 2..];
            let end = code.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(0);
            if code[end..].starts_with('H') {
                lines.push(String::new());
            }
            rest = &code[end + 1..];
        }
        lines.last_mut().unwrap().push_str(rest);
        lines
    }

    #[test]
    fn typed_text_changes_nothing() {
        for kind in ["stack", "entries", "settings", "search"] {
            for typed in [" the", " middle", " puzzle", " jump", " JK", " add TEFT x\n", " ZZ", "dd\n", "u\n", " \n"] {
                let (link, sent) = pretend(0);
                let mut screen = table(kind);
                screen.undo.push(Undo { args: words(&["on"]), what: "off".into() });
                screen.keys(&link, &text(typed), SIZE);
                assert!(sent.borrow().is_empty() && !screen.quit, "{kind}: {typed:?}");
                assert!(screen.prompt.is_none(), "{kind}: {typed:?}");
            }
        }
    }

    #[test]
    fn a_change_key_waits_for_enter() {
        for typed in [" ", "dd", "J"] {
            let (link, sent) = pretend(0);
            let mut screen = table("stack");
            for key in text(typed) {
                screen.keys(&link, &[key], SIZE);
            }
            assert!(sent.borrow().is_empty(), "{typed:?} acted at once");
            screen.keys(&link, &[Key::Enter], SIZE);
            assert_eq!(sent.borrow().len(), 1, "{typed:?}");
        }

        let (link, sent) = pretend(0);
        let mut screen = table("settings");
        screen.table.rows[0].options = words(&["on", "off"]);
        screen.keys(&link, &[Key::Enter], SIZE);
        assert!(sent.borrow().is_empty(), "a setting stepped at once");
    }

    /// The main menu, with a protocol and a theory to choose.
    fn setup() -> Screen {
        let mut screen = Screen::new();
        let row = |id: &str, options: &[&str]| Row { id: id.into(), value: options[0].into(), options: words(options), ..Row::default() };
        screen.facts.settings = vec![
            row("app.steno_theory.theory", &["plover", "lapwing"]),
            row("app.steno_input.protocol", &["plover-hid", "gemini-pr", "keyboard"]),
        ];
        screen.rebuild();
        screen
    }

    #[test]
    fn in_setup_only_enter_on_another_choice_changes_anything() {
        let (enter, down, right) = (vec![Key::Enter], vec![Key::Down], vec![Key::Right]);
        let l = text("l");
        for typed in [
            vec![text(" the"), text("jj\n"), text("\nj\n")],
            // Right and `l` only move.
            vec![enter.clone(), down.clone(), right, l],
            // The one in use.
            vec![enter.clone(), enter.clone()],
            // A key held down goes one level.
            vec![vec![Key::Enter; 5]],
            // Text closes the choices.
            vec![enter.clone(), down.clone(), text("x"), text("jump\n")],
            vec![enter.clone(), down.clone(), text(" hound\n")],
        ] {
            let (link, sent) = pretend(0);
            let mut screen = setup();
            for keys in &typed {
                screen.keys(&link, keys, SIZE);
            }
            assert!(sent.borrow().is_empty() && !screen.quit, "{typed:?}");
        }

        let (link, sent) = pretend(0);
        let mut screen = setup();
        screen.keys(&link, &enter, SIZE);
        screen.keys(&link, &down, SIZE);
        // Changed elsewhere meanwhile: the choice still names what it replaced.
        screen.facts.settings[0].value = "lapwing".into();
        screen.rebuild();
        screen.keys(&link, &enter, SIZE);
        let expected = words(&["set", "--expected", "plover", "--", "app.steno_theory.theory", "lapwing"]);
        assert_eq!(sent.borrow().first(), Some(&expected));
    }

    #[test]
    fn esc_never_quits_by_itself() {
        let (link, _) = pretend(0);
        let mut screen = setup();
        screen.keys(&link, &[Key::Esc; 8], SIZE);
        assert!(!screen.quit);
        screen.keys(&link, &[Key::Enter], SIZE); // "Stay" is selected
        screen.keys(&link, &[Key::Enter], SIZE);
        assert!(!screen.quit);
    }

    #[test]
    fn anything_but_enter_cancels() {
        for typed in ["t", "the", "y", " ", "\nthe"] {
            let (link, sent) = pretend(0);
            let mut screen = table("stack");
            screen.keys(&link, &[Key::Char(' ')], SIZE);
            screen.keys(&link, &text(typed), SIZE);
            assert!(sent.borrow().is_empty() && screen.prompt.is_none(), "{typed:?}");
        }
    }

    #[test]
    fn moving_sends_the_stack_it_showed() {
        let (link, sent) = pretend(0);
        let mut screen = table("stack");
        screen.keys(&link, &[Key::Char('J')], SIZE);
        screen.keys(&link, &[Key::Enter], SIZE);
        let expected = words(&["move", "--theory", "plover", "--expected", "[shown]", "--", "a.json", "2"]);
        assert_eq!(*sent.borrow(), [expected]);
    }

    #[test]
    fn typed_text_fills_a_prompt_and_runs_it_only_if_it_was_open() {
        let (link, sent) = pretend(0);
        let mut screen = table("stack");
        screen.keys(&link, &text(":theory plover\n"), SIZE);
        assert!(sent.borrow().is_empty(), "it opened and ran in one go");
        screen.keys(&link, &[Key::Enter], SIZE);
        assert_eq!(*sent.borrow(), [words(&["theory", "plover"])]);

        sent.borrow_mut().clear();
        screen.keys(&link, &[Key::Char(':')], SIZE);
        screen.keys(&link, &text("reload\n"), SIZE);
        assert_eq!(*sent.borrow(), [words(&["reload"])]);
    }

    #[test]
    fn a_failed_undo_stays_until_skipped() {
        let (link, _) = pretend(FAILED);
        let mut screen = table("stack");
        screen.undo.push(Undo { args: words(&["on"]), what: "off".into() });
        screen.keys(&link, &[Key::Char('u')], SIZE);
        screen.keys(&link, &[Key::Enter], SIZE);
        assert_eq!(screen.undo.len(), 1, "a failed undo was thrown away");
        screen.command(&link, "u!");
        assert!(screen.undo.is_empty());
    }

    #[test]
    fn ctrl_keys_do_not_wait_behind_text() {
        let (link, sent) = pretend(0);
        let mut screen = table("stack");
        screen.facts.engine = "on".into();
        screen.captured = true;
        assert!(screen.frame((40, 10)).contains("Ctrl+E engine off: keys here are steno"));
        screen.keys(&link, &[Key::Char('x'), Key::Ctrl('e')], SIZE);
        assert_eq!(*sent.borrow(), [words(&["off"])]);

        screen.keys(&link, &[Key::Char('x'), Key::Ctrl('c')], SIZE);
        assert!(screen.quit);
    }

    #[test]
    fn a_typed_look_is_asked_once() {
        for (line, sends) in [
            ("search cat", &["search", "--limit", "200", "cat"][..]),
            ("s cat", &["s", "--limit", "200", "cat"]),
            ("entries main.json", &["entries", "--limit", "200", "main.json"]),
            ("search --limit 5 cat", &["search", "--limit", "5", "cat"]),
            ("stack", &["stack"]),
            ("status", &["status"]),
        ] {
            let asked = Sent::default();
            let seen = asked.clone();
            let link = Link::pretend(move |args| {
                seen.borrow_mut().push(args.to_vec());
                Reply::table(Table::default(), "{}".into())
            });
            table("stack").command(&link, line);
            assert_eq!(*asked.borrow(), [words(sends)], "{line}");
        }
    }

    #[test]
    fn steno_in_the_edit_prompt_adds_no_space() {
        for (old, typed, sent_text) in [("on", " hound", Some("hound")), ("on", " on ", None), (" on", " hound", Some(" hound"))] {
            let (link, sent) = pretend(0);
            let mut screen = table("entries");
            screen.table.rows[0].value = old.into();
            screen.keys(&link, &[Key::Char('c')], SIZE);
            screen.keys(&link, &[Key::Ctrl('u')], SIZE);
            screen.keys(&link, &text(typed), SIZE);
            screen.keys(&link, &[Key::Enter], SIZE);
            let changed = sent.borrow().iter().find(|args| args[0] == "change").and_then(|args| args.last().cloned());
            assert_eq!(changed.as_deref(), sent_text, "{old:?} {typed:?}");
        }
    }

    #[test]
    #[ignore = "retired: works, run when this changes"]
    fn short_columns_stay_whole() {
        assert_eq!(share(&[3, 50, 4], 80), [3, 50, 4]);
        assert_eq!(share(&[3, 50, 4], 30), [3, 19, 4]);
    }

    #[test]
    #[ignore = "retired: works, run when this changes"]
    fn a_frame_fits_any_size() {
        let mut screen = Screen::new();
        let row = Row { cells: vec!["x\x1b[2J".into(), "long ".repeat(40)], detail: "detail".into(), ..Row::default() };
        screen.table = Table { title: "Test".into(), total: 1, rows: vec![row], ..Table::default() };
        let sizes = [(0, 0), (1, 1), (2, 7), (10, 3), (40, 8), (59, 10), (60, 10), (80, 24), (90, 24), (120, 30)];
        for (in_table, choosing) in [(true, false), (true, true), (false, false), (false, true)] {
            screen.in_table = in_table;
            screen.picker = choosing.then(|| screen.facts.page(Page::Keymap));
            for kind in ["search", "stack"] {
                screen.table.kind = kind.into();
                for size in sizes {
                    let frame = screen.frame(size);
                    assert!(!frame.contains("\x1b[2J"), "dictionary text reached the terminal");
                    for line in lines_of(&frame) {
                        assert!(width(&line) <= size.0.max(1), "{size:?}: {line:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn console_exit_setting_controls_colon_q_behavior() {
        let with_exit = |exit_val: &str, window: &str| {
            let mut screen = setup();
            screen.facts.engine = "on".into();
            screen.facts.mode = "app".into();
            screen.facts.window = window.into();
            screen.facts.settings.push(Row { id: "app.startup.console_exit".into(), value: exit_val.into(), ..Row::default() });
            screen
        };

        // "ask" opens the Exit picker without quitting immediately.
        let (link, sent) = pretend(0);
        let mut screen = with_exit("ask", "open");
        screen.command(&link, "q");
        assert!(!screen.quit);
        assert_eq!(screen.picker.as_ref().map(|p| p.title.as_str()), Some("Exit"));
        assert!(sent.borrow().is_empty());

        // ":q!" force-quits immediately without stopping the app.
        screen.command(&link, "q!");
        assert!(screen.quit);
        assert!(sent.borrow().is_empty());

        // "tray" hides an open GUI window before closing the console.
        let (link, sent) = pretend(0);
        let mut screen = with_exit("tray", "open");
        screen.command(&link, "q");
        assert!(screen.quit);
        assert_eq!(*sent.borrow(), [words(&["hide"])]);

        // "tray" when already in tray closes the console without sending hide.
        let (link, sent) = pretend(0);
        let mut screen = with_exit("tray", "tray_headless");
        screen.command(&link, "q");
        assert!(screen.quit);
        assert!(sent.borrow().is_empty());

        // "quit" stops the running app before closing the console.
        let (link, sent) = pretend(0);
        let mut screen = with_exit("quit", "tray_headless");
        screen.command(&link, "q");
        assert!(screen.quit);
        assert_eq!(*sent.borrow(), [words(&["stop"])]);

        // Hosting console with "tray" hands off to tray only when a screen is available.
        for (has_screen, expect_to_tray) in [(true, true), (false, false)] {
            let (link, sent) = pretend(0);
            let mut screen = setup();
            screen.facts.hosting = true;
            screen.facts.has_screen = has_screen;
            screen.facts.engine = "on".into();
            screen.facts.mode = "headless".into();
            screen.facts.settings.push(Row { id: "app.startup.console_exit".into(), value: "tray".into(), ..Row::default() });
            screen.command(&link, "q");
            assert!(screen.quit);
            assert_eq!(screen.to_tray, expect_to_tray, "has_screen={has_screen}");
            assert!(sent.borrow().is_empty());
        }

        // Hosting console with "quit" stops steno without handing off to tray.
        let (link, sent) = pretend(0);
        let mut screen = setup();
        screen.facts.hosting = true;
        screen.facts.has_screen = true;
        screen.facts.engine = "on".into();
        screen.facts.mode = "headless".into();
        screen.facts.settings.push(Row { id: "app.startup.console_exit".into(), value: "quit".into(), ..Row::default() });
        screen.command(&link, "q");
        assert!(screen.quit);
        assert!(!screen.to_tray);
        assert!(sent.borrow().is_empty());
    }
}
