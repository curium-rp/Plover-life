//! The setup menu: which settings it lists, what they are called, and what
//! each choice does. Drawing and keys are `screen`.
//!
//! A pane of choices is made when it opens and is not rebuilt, so a choice
//! changes only what was on screen then (`--expected`).
//!
//! The menu lists only settings that do something. All settings has the rest.

use plover_frontend::control::{Row, Table};

const PROTOCOL: &str = "app.steno_input.protocol";
const PORT: &str = "app.steno_input.serial_port";
const BAUD: &str = "app.steno_input.baud";
const ARPEGGIATE: &str = "app.steno_input.arpeggiate";
const THEORY: &str = "app.steno_theory.theory";
const UNDO_LEVELS: &str = "app.steno_engine.undo_levels";
const HOLD_LAYER: &str = "app.steno_input.hold_layer";
const HOLD_REPEAT_DELAY: &str = "app.steno_input.hold_repeat_delay";
const LAUNCH_AT_LOGIN: &str = "app.startup.launch_at_login";
const STARTUP_BEHAVIOR: &str = "app.startup.startup_behavior";
const APP_MODE: &str = "app.startup.app_mode";
const CLOSE_ACTION: &str = "app.startup.close_action";
const TRAY_CLICK: &str = "app.startup.tray_click";
const CONSOLE_EXIT: &str = "app.startup.console_exit";

const APP_SETTINGS: [&str; 6] = [
    LAUNCH_AT_LOGIN,
    STARTUP_BEHAVIOR,
    APP_MODE,
    CLOSE_ACTION,
    TRAY_CLICK,
    CONSOLE_EXIT,
];

const ENGINE: [&str; 5] = [
    "app.steno_engine.space_placement",
    UNDO_LEVELS,
    "app.steno_engine.start_attached",
    "app.steno_engine.start_capitalized",
    "app.startup.engine_on_launch",
];
/// Offered besides the one in use, so a number needs no typing.
const UNDO_PRESETS: [&str; 6] = ["10", "50", "100", "250", "500", "1000"];
const REPEAT_DELAY_PRESETS: [&str; 6] = ["150", "225", "300", "400", "600", "1000"];

const NEEDS_APP: &str = "Steno isn't running. Start plover-life, or close and open plover-life console.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Main,
    App,
    Engine,
    Keymap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leave {
    /// Close only this console (if hosting, stops steno).
    Close,
    /// Hide open GUI window to tray, or hand off hosting console to `plover-life --tray`.
    ToTray,
    /// Stop the running app / steno completely and close this console.
    StopApp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Setting(String),
    Engine,
    Connection,
    Window,
    Profile,
    Exit,
}

/// What Enter does on an item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Does {
    Page(Page),
    Pick(Pick),
    Open(Vec<String>),
    Search,
    Help,
    /// `said` is what the change is called afterwards, and when it is undone.
    Run { args: Vec<String>, said: String },
    /// Runs several commands in sequence (e.g. applying a startup/tray profile).
    RunMany { commands: Vec<Vec<String>>, said: String },
    /// Asks once more first.
    Confirm { args: Vec<String>, what: String },
    Type { key: String, old: String },
    /// Fills the `:` line.
    Command(String),
    /// Closes the choices.
    Keep,
    /// Says why it can't.
    Cannot,
    Leave(Leave),
}

#[derive(Clone, Debug)]
pub struct Item {
    pub id: String,
    pub label: String,
    pub value: String,
    pub help: String,
    pub does: Does,
    /// A choice, and whether it is the one in use.
    pub chosen: Option<bool>,
    /// An empty line before it.
    pub gap: bool,
}

impl Item {
    fn new(id: &str, label: impl Into<String>, help: impl Into<String>, does: Does) -> Item {
        Item { id: id.to_owned(), label: label.into(), value: String::new(), help: help.into(), does, chosen: None, gap: false }
    }

    fn value(mut self, value: impl Into<String>) -> Item {
        self.value = value.into();
        self
    }

    fn gap(mut self) -> Item {
        self.gap = true;
        self
    }

    fn chosen(mut self, chosen: bool) -> Item {
        self.chosen = Some(chosen);
        self
    }

    pub fn opens(&self) -> bool {
        matches!(self.does, Does::Page(_) | Does::Open(_) | Does::Search | Does::Help)
    }
}

#[derive(Clone, Debug)]
pub struct Pane {
    pub title: String,
    pub items: Vec<Item>,
    pub at: usize,
}

impl Pane {
    /// On the choice in use.
    fn choices(title: impl Into<String>, items: Vec<Item>) -> Pane {
        let at = items.iter().position(|item| item.chosen == Some(true)).unwrap_or(0);
        Pane { title: title.into(), items, at }
    }

    pub fn item(&self) -> Option<&Item> {
        self.items.get(self.at)
    }

    pub fn select(&mut self, id: &str) {
        if let Some(at) = self.items.iter().position(|item| item.id == id) {
            self.at = at;
        }
    }
}

/// What the menu shows, as last read from the center.
#[derive(Default)]
pub struct Facts {
    pub settings: Vec<Row>,
    /// `on`, `off`, or `no app`.
    pub engine: String,
    /// Such as `keyboard connected`.
    pub machine: String,
    pub machine_error: String,
    /// `app`, `headless`, or `standalone`.
    pub mode: String,
    /// `open`, `tray`, `tray_headless`, or `none`.
    pub window: String,
    /// Steno runs in this console, and stops with it unless handed off to tray.
    pub hosting: bool,
    /// Whether this desktop has a GUI screen to launch into the tray.
    pub has_screen: bool,
}

impl Facts {
    pub fn setting(&self, key: &str) -> Option<&Row> {
        self.settings.iter().find(|row| row.id == key)
    }

    pub fn value(&self, key: &str) -> &str {
        self.setting(key).map_or("", |row| row.value.as_str())
    }

    pub fn running(&self) -> bool {
        matches!(self.engine.as_str(), "on" | "off")
    }

    pub fn has_gui_app(&self) -> bool {
        self.mode == "app"
    }

    pub fn console_exit(&self) -> &str {
        match self.value(CONSOLE_EXIT) {
            "tray" => "tray",
            "quit" => "quit",
            _ => "ask",
        }
    }

    fn window_label(&self) -> &'static str {
        match self.window.as_str() {
            "open" => "Window open",
            "tray" => "In tray",
            "tray_headless" => "Tray (headless)",
            _ => "Running",
        }
    }

    fn profile_name(&self) -> &'static str {
        match (
            self.value(STARTUP_BEHAVIOR),
            self.value(APP_MODE),
            self.value(CLOSE_ACTION),
            self.value(CONSOLE_EXIT),
        ) {
            ("open_gui", "gui", "ask", "ask") => "Desktop GUI",
            ("tray_headless", "headless", "tray", "tray") => "Tray headless",
            ("open_gui", "gui", "quit", "quit") => "Quit on close",
            _ => "Custom",
        }
    }

    fn app_summary(&self) -> String {
        if self.has_gui_app() {
            self.window_label().to_owned()
        } else {
            self.profile_name().to_owned()
        }
    }

    fn theory(&self) -> &str {
        self.value(THEORY)
    }

    fn keys(&self, key: &str) -> String {
        format!("app.keys_{}.{key}", self.theory())
    }

    fn setting_item(&self, key: &str) -> Item {
        let item = Item::new(key, name(key), about(key), Does::Pick(Pick::Setting(key.to_owned())));
        item.value(self.setting(key).map_or("?".to_owned(), |row| value_name(key, &row.value)))
    }

    pub fn page(&self, page: Page) -> Pane {
        let (title, items) = match page {
            Page::Main => ("Setup".to_owned(), self.main()),
            Page::App => ("App & tray".to_owned(), self.app_page()),
            Page::Engine => ("Engine options".to_owned(), self.engine()),
            Page::Keymap => (format!("{} keymap", value_name(THEORY, self.theory())), self.keymap()),
        };
        Pane { title, items, at: 0 }
    }

    fn app_page(&self) -> Vec<Item> {
        let mut items = Vec::new();
        if self.has_gui_app() {
            items.push(
                Item::new("window", "Window", "Show or hide the Plover-life window, or quit the app.", Does::Pick(Pick::Window))
                    .value(self.window_label()),
            );
        }
        items.push(
            Item::new("profile", "Profile", "Apply a startup, tray, and console exit preset in one step.", Does::Pick(Pick::Profile))
                .value(self.profile_name()),
        );
        for (i, key) in APP_SETTINGS.iter().enumerate() {
            let mut item = self.setting_item(key);
            if i == 0 || *key == CONSOLE_EXIT {
                item = item.gap();
            }
            items.push(item);
        }
        items
    }

    fn engine(&self) -> Vec<Item> {
        let mut items: Vec<Item> = ENGINE.map(|key| self.setting_item(key)).to_vec();
        let mut hold = self.setting_item(HOLD_LAYER).gap();
        if self.value(PROTOCOL) == "gemini-pr" {
            hold.help = "Gemini PR does not support MO (Hold layer): it sends keys only on release.".to_owned();
        }
        items.push(hold);
        if self.value(HOLD_LAYER) == "on" {
            items.push(self.setting_item(HOLD_REPEAT_DELAY));
        }
        items
    }

    fn main(&self) -> Vec<Item> {
        let mut items = vec![self.setting_item(THEORY), self.setting_item(PROTOCOL)];
        match self.value(PROTOCOL) {
            "gemini-pr" => items.extend([self.setting_item(PORT), self.setting_item(BAUD)]),
            "keyboard" => items.push(self.setting_item(ARPEGGIATE)),
            _ => {}
        }
        let needs_app = |pick| if self.running() { Does::Pick(pick) } else { Does::Cannot };
        let help = |text: &str| if self.running() { text.to_owned() } else { NEEDS_APP.to_owned() };
        let engine = if self.running() { value_name("", &self.engine) } else { "Not running".to_owned() };
        items.push(Item::new("engine", "Engine", help("Whether strokes type now. Ctrl+E also switches it."), needs_app(Pick::Engine)).value(engine).gap());
        let connection = match self.machine.rsplit_once(' ') {
            Some((_, state)) if self.running() => capital(state),
            _ => "Not running".to_owned(),
        };
        let about = if self.machine_error.is_empty() { "The steno machine's connection." } else { self.machine_error.as_str() };
        items.push(Item::new("connection", "Connection", help(about), needs_app(Pick::Connection)).value(connection));

        items.extend([
            Item::new("app-tray", "App & tray", "Startup mode, tray behavior, quick profiles, and console exit.", Does::Page(Page::App))
                .value(self.app_summary())
                .gap(),
            Item::new("engine-options", "Engine options", "Spaces, undo, hold layer, and how typing starts.", Does::Page(Page::Engine)),
            Item::new("keymap", "Keymap", "Number row and stars. The app changes each key.", Does::Page(Page::Keymap)),
            Item::new("dictionaries", "Dictionaries", "On or off, order, and entries.", Does::Open(vec!["stack".into()])),
            Item::new("search", "Search", "Find the outlines for a word. / does it from anywhere.", Does::Search).gap(),
            Item::new("settings", "All settings", "Every setting by its full name.", Does::Open(vec!["settings".into()])),
            Item::new("help", "Help", "Keys and commands.", Does::Help),
            Item::new(
                "exit",
                "Exit",
                if self.hosting {
                    "Choose whether to move to the tray or stop steno."
                } else if self.has_gui_app() {
                    "Keep Plover-life in the tray, leave the window open, or quit it."
                } else if self.running() {
                    "Close this console, or stop the other console that is typing."
                } else {
                    "Changes are already saved."
                },
                Does::Pick(Pick::Exit),
            )
            .value(if self.hosting || self.running() { value_name(CONSOLE_EXIT, self.console_exit()) } else { String::new() })
            .gap(),
        ]);
        items
    }

    /// Each key's steno key is the app's: a list of 27 is no way to set it.
    fn keymap(&self) -> Vec<Item> {
        ["has_number_bar", "hide_left_star", "hide_right_star"].map(|key| self.setting_item(&self.keys(key))).to_vec()
    }

    /// The choices for `pick`. `ports` matters only for the serial port.
    pub fn choices(&self, pick: &Pick, ports: &[Row]) -> Option<Pane> {
        match pick {
            Pick::Setting(key) if key == PORT => Some(self.port_choices(ports)),
            Pick::Setting(key) => setting_choices(self.setting(key)?),
            Pick::Engine => {
                let choice = |to: &str, help: &str| {
                    let now = self.engine == to;
                    let args = vec![to.to_owned(), "--expected".to_owned(), self.engine.clone()];
                    let does = if now { Does::Keep } else { Does::Run { args, said: format!("Engine: {}", value_name("", to)) } };
                    Item::new(to, value_name("", to), help, does).chosen(now)
                };
                Some(Pane::choices("Engine", vec![choice("on", "Strokes type."), choice("off", "Strokes don't type. A toggle stroke still works.")]))
            }
            Pick::Connection => Some(Pane::choices(
                "Connection",
                vec![
                    Item::new("back", "Back", "Leave it as it is.", Does::Keep),
                    Item::new(
                        "reconnect",
                        "Reconnect",
                        "Stop the machine and start it again.",
                        Does::Run { args: vec!["reconnect".into()], said: "Reconnecting".into() },
                    ),
                ],
            )),
            Pick::Window => {
                let mut items = vec![Item::new("back", "Back", "Leave the window as it is.", Does::Keep)];
                if self.window != "open" {
                    items.push(Item::new(
                        "show",
                        "Show window",
                        "Open or bring forward the Plover-life window.",
                        Does::Run { args: vec!["show".into()], said: "Window: showing".into() },
                    ));
                }
                if self.window == "open" {
                    let label = if self.value(APP_MODE) == "headless" { "Close WebView to tray" } else { "Hide to tray" };
                    items.push(Item::new(
                        "hide",
                        label,
                        "Keep Plover-life running in the tray.",
                        Does::Run { args: vec!["hide".into()], said: "Window: in tray".into() },
                    ));
                }
                items.push(
                    Item::new(
                        "stop",
                        "Quit Plover-life",
                        "Stop the running app completely.",
                        Does::Confirm { args: vec!["stop".into()], what: "quit Plover-life".into() },
                    )
                    .gap(),
                );
                Some(Pane::choices("Window", items))
            }
            Pick::Profile => {
                let active = self.profile_name();
                let preset = |id: &str, label: &str, help: &str, vals: [(&str, &str); 4]| {
                    let now = active == id;
                    let commands: Vec<Vec<String>> = vals
                        .into_iter()
                        .map(|(k, v)| ["set", "--", k, v].map(str::to_owned).to_vec())
                        .collect();
                    let does = if now { Does::Keep } else { Does::RunMany { commands, said: format!("Profile: {label}") } };
                    Item::new(id, label, help, does).chosen(now)
                };
                Some(Pane::choices(
                    "Profile",
                    vec![
                        preset(
                            "Desktop GUI",
                            "Desktop GUI",
                            "Open GUI on launch, keep WebView alive in tray, ask on close and console exit.",
                            [(STARTUP_BEHAVIOR, "open_gui"), (APP_MODE, "gui"), (CLOSE_ACTION, "ask"), (CONSOLE_EXIT, "ask")],
                        ),
                        preset(
                            "Tray headless",
                            "Tray headless (low RAM)",
                            "Start in tray with no WebView, free WebView on close, hand off console to tray.",
                            [(STARTUP_BEHAVIOR, "tray_headless"), (APP_MODE, "headless"), (CLOSE_ACTION, "tray"), (CONSOLE_EXIT, "tray")],
                        ),
                        preset(
                            "Quit on close",
                            "Quit on close",
                            "No background tray: closing the window or console quits Plover-life.",
                            [(STARTUP_BEHAVIOR, "open_gui"), (APP_MODE, "gui"), (CLOSE_ACTION, "quit"), (CONSOLE_EXIT, "quit")],
                        ),
                    ],
                ))
            }
            Pick::Exit => {
                let mut items = vec![Item::new("stay", "Stay", "Back to the menu.", Does::Keep)];
                if self.hosting {
                    if self.has_screen {
                        items.push(Item::new(
                            "tray",
                            "Move to tray",
                            "Hands steno off to Plover-life in the tray and closes this console.",
                            Does::Leave(Leave::ToTray),
                        ));
                    }
                    items.push(Item::new(
                        "quit",
                        "Quit steno",
                        "Closes the console. Steno stops with it.",
                        Does::Leave(Leave::StopApp),
                    ));
                } else if self.has_gui_app() {
                    let tray_help = if self.window == "open" {
                        "Hides the window to the tray and closes this console."
                    } else {
                        "Closes this console. Plover-life stays in the tray."
                    };
                    items.push(Item::new("tray", "Keep in tray", tray_help, Does::Leave(Leave::ToTray)));
                    if self.window == "open" {
                        items.push(Item::new(
                            "close",
                            "Leave window open",
                            "Closes this console. The window stays open.",
                            Does::Leave(Leave::Close),
                        ));
                    }
                    items.push(Item::new(
                        "stop",
                        "Quit Plover-life",
                        "Stops Plover-life completely and closes this console.",
                        Does::Leave(Leave::StopApp),
                    ));
                } else if self.running() {
                    items.push(Item::new(
                        "close",
                        "Close console",
                        "Closes this console. The other console keeps typing.",
                        Does::Leave(Leave::Close),
                    ));
                    items.push(Item::new(
                        "stop",
                        "Stop steno",
                        "Stops the typing console and closes this one.",
                        Does::Leave(Leave::StopApp),
                    ));
                } else {
                    items.push(Item::new("quit", "Exit setup", "Changes are already saved.", Does::Leave(Leave::Close)));
                }
                Some(Pane::choices("Exit", items))
            }
        }
    }

    fn port_choices(&self, ports: &[Row]) -> Pane {
        let old = self.value(PORT);
        let mut items = Vec::new();
        if !old.is_empty() && !ports.iter().any(|port| port.value.eq_ignore_ascii_case(old)) {
            items.push(Item::new(old, old, "It is not plugged in now.", Does::Keep).value("not found").chosen(true));
        }
        for port in ports {
            let about = port.detail.as_str();
            let now = port.value.eq_ignore_ascii_case(old);
            let does = if now { Does::Keep } else { change(PORT, old, &port.value, &port.value) };
            items.push(Item::new(&port.value, &port.value, about, does).chosen(now));
        }
        let search = if ports.is_empty() { "No ports found. Search again" } else { "Search again" };
        items.push(Item::new("rescan", search, "After plugging the machine in.", Does::Pick(Pick::Setting(PORT.to_owned()))).gap());
        items.push(Item::new("type", "Type a port…", format!("Such as {}.", plover_frontend::EXAMPLE_PORT), Does::Type { key: PORT.to_owned(), old: old.to_owned() }));
        Pane::choices(name(PORT), items)
    }
}

/// The choices for a setting, if it has some to offer.
pub fn setting_choices(row: &Row) -> Option<Pane> {
    let key = row.id.as_str();
    let mut values: Vec<&str> = row.options.iter().map(String::as_str).collect();
    let number: Option<(&[&str], &str)> = match key {
        UNDO_LEVELS => Some((&UNDO_PRESETS, "From 1 to 1000.")),
        HOLD_REPEAT_DELAY => Some((&REPEAT_DELAY_PRESETS, "From 0 to 2000 ms.")),
        _ => None,
    };
    if let Some((presets, _)) = number {
        values.extend(presets.iter().copied());
        if !values.contains(&row.value.as_str()) {
            values.push(&row.value);
            values.sort_by_key(|value| value.parse::<i64>().unwrap_or(0));
        }
    } else if key == PROTOCOL {
        values.sort_by_key(|value| *value == "gemini-pr"); // the two with no port first
    }
    if values.is_empty() {
        return None;
    }
    let mut items: Vec<Item> = values
        .into_iter()
        .map(|value| {
            let (now, label) = (value == row.value, value_name(key, value));
            let does = if now { Does::Keep } else { change(key, &row.value, value, &label) };
            Item::new(value, label, about_choice(key, value), does).chosen(now)
        })
        .collect();
    if let Some((_, range)) = number {
        let does = Does::Type { key: key.to_owned(), old: row.value.clone() };
        items.push(Item::new("type", "Type a number…", range, does).gap());
    }
    Some(Pane::choices(name(key), items))
}

/// What can be done with the dictionary in row `at` of the stack shown.
pub fn dictionary_choices(table: &Table, at: usize) -> Option<Pane> {
    let row = table.rows.get(at)?;
    let file = row.id.as_str();
    let called = row.cells.get(2).map_or(file, String::as_str);
    let for_theory = |command: &str, rest: &[&str]| -> Vec<String> {
        [command, "--theory", table.theory.as_str()].iter().chain(rest).map(|&word| word.to_owned()).collect()
    };
    let mut items = Vec::new();
    if row.options.iter().any(|option| option == "edit") {
        let quoted = if file.contains(char::is_whitespace) { format!("\"{file}\"") } else { file.to_owned() };
        items.extend([
            Item::new("entries", "Show entries", "See, change and delete them.", Does::Open(vec!["entries".into(), "--".into(), file.to_owned()])),
            Item::new(
                "add",
                "Add an entry…",
                "Then type an outline and its text.",
                Does::Command(format!("add --theory {} --in {quoted} ", table.theory)),
            ),
        ]);
    } else {
        items.push(Item::new("back", "Back", "This one can't be edited here.", Does::Keep));
    }
    let (command, verb) = if row.value == "on" { ("disable", "Turn off") } else { ("enable", "Turn on") };
    let does = Does::Run { args: for_theory(command, &["--", file]), said: format!("{verb}: {called}") };
    items.push(Item::new("switch", verb, "An off dictionary stays in the list.", does).gap());
    let last = table.rows.len();
    for (label, place, can) in [("Move up", at, at > 0), ("Move down", at + 2, at + 1 < last)] {
        if can {
            let args = for_theory("move", &["--expected", &table.shows, "--", file, &place.to_string()]);
            items.push(Item::new(label, label, "A higher one wins.", Does::Run { args, said: format!("{label}: {called}") }));
        }
    }
    let does = Does::Confirm { args: for_theory("remove", &["--", file]), what: format!("take {called} off the stack") };
    items.push(Item::new("remove", "Remove…", "Takes it off the stack. The file stays.", does).gap());
    Some(Pane::choices(called, items))
}

fn set(key: &str, old: &str, new: &str) -> Vec<String> {
    let new = if new.is_empty() { "\"\"" } else { new };
    ["set", "--expected", old, "--", key, new].map(str::to_owned).to_vec()
}

fn change(key: &str, old: &str, new: &str, label: &str) -> Does {
    Does::Run { args: set(key, old, new), said: format!("{}: {label}", name(key)) }
}

/// Where to go after a change: Gemini PR is no use without a port.
pub fn next_step(facts: &Facts, args: &[String]) -> Option<(&'static str, &'static str)> {
    let chose_gemini = args.last().is_some_and(|value| value == "gemini-pr");
    (chose_gemini && facts.value(PORT).is_empty()).then_some((PORT, "Next: press Enter to choose its serial port."))
}

/// A setting as the menu calls it.
pub fn name(key: &str) -> &str {
    let short = key.rsplit('.').next().unwrap_or(key);
    match short {
        "theory" => "Theory",
        "protocol" => "Protocol",
        "serial_port" => "Serial port",
        "baud" => "Baud rate",
        "arpeggiate" => "Arpeggiate",
        "hold_layer" => "MO (Hold layer)",
        "hold_repeat_delay" => "Repeat delay",
        "space_placement" => "Space placement",
        "undo_levels" => "Undo levels",
        "start_attached" => "Start attached",
        "start_capitalized" => "Start capitalized",
        "launch_at_login" => "Launch at OS startup",
        "engine_on_launch" => "Engine on at start",
        "startup_behavior" => "On startup",
        "app_mode" => "App mode",
        "close_action" => "Close button",
        "tray_click" => "Tray icon click",
        "console_exit" => "Console exit",
        "has_number_bar" => "Use number row",
        "hide_left_star" => "Hide left star",
        "hide_right_star" => "Hide right star",
        "theme" => "Theme",
        "accent" => "Accent color",
        "scale" => "Size",
        "compact" => "Compact",
        _ => short,
    }
}

fn about(key: &str) -> &'static str {
    match key.rsplit('.').next().unwrap_or(key) {
        "theory" => "The steno system, with its own dictionaries and keymap.",
        "protocol" => "How your steno machine talks to Plover-life.",
        "serial_port" => "Where the Gemini PR machine is plugged in.",
        "baud" => "9600 for most machines.",
        "arpeggiate" => "Press keys one at a time, then Space sends the stroke.",
        "hold_layer" => "Hold a command starter to move and edit.",
        "hold_repeat_delay" => "How long to hold a key before it starts repeating (0 to 2000 ms).",
        "space_placement" => "Where the space goes between words.",
        "undo_levels" => "How many strokes * can take back.",
        "start_attached" => "No space before the first word.",
        "start_capitalized" => "A capital for the first word.",
        "launch_at_login" => "Start Plover-life automatically when you sign in.",
        "engine_on_launch" => "Whether strokes type as soon as it starts.",
        "startup_behavior" => "Open the window, or start quietly in the tray.",
        "app_mode" => "Headless closes the WebView when hidden to tray and reopens it on demand.",
        "close_action" => "What happens when you close the main window.",
        "tray_click" => "How clicking the tray icon opens Plover-life.",
        "console_exit" => "What happens when leaving plover-life console (:q or ZZ).",
        "has_number_bar" => "The number row sends #.",
        "hide_left_star" | "hide_right_star" => "Only on the app's board. The keys still send *.",
        "theme" => "Dark, light, or what Windows uses.",
        "accent" => "The app's highlight color.",
        "scale" => "How large the app draws.",
        "compact" => "Tighter spacing in the app.",
        _ => "",
    }
}

fn about_choice(key: &str, value: &str) -> &'static str {
    match value {
        "plover-hid" => "Most hobby steno boards. No port to choose.",
        "keyboard" => "A normal keyboard. Its letters become steno while the engine is on.",
        "gemini-pr" => "Serial machines, and QMK boards set to Gemini PR.",
        _ => about(key),
    }
}

fn value_name(key: &str, value: &str) -> String {
    match value {
        "plover-hid" => "Plover HID".to_owned(),
        "gemini-pr" => "Gemini PR".to_owned(),
        "before" => "Before word".to_owned(),
        "after" => "After word".to_owned(),
        "open_gui" => "Open GUI".to_owned(),
        "tray_gui" => "Tray with GUI".to_owned(),
        "tray_headless" => "Tray headless".to_owned(),
        "gui" => "GUI".to_owned(),
        "headless" => "Headless".to_owned(),
        "tray" if key == CONSOLE_EXIT => "Go to tray".to_owned(),
        "ask" => "Ask".to_owned(),
        "tray" => "Hide to tray".to_owned(),
        "quit" => "Quit".to_owned(),
        "double" => "Double-click".to_owned(),
        "single" => "Single-click".to_owned(),
        "system" => "Same as Windows".to_owned(),
        "" => "Not set".to_owned(),
        _ if key == "app.theme.scale" => format!("{value}%"),
        _ if key == HOLD_REPEAT_DELAY => format!("{value} ms"),
        // Only what comes from a list: typed text is shown as typed.
        _ if key == PORT => value.to_owned(),
        _ => capital(value),
    }
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}
