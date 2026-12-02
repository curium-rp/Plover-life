//! Steno with no window, hosted by the console's setup screen
//! (`plover-life console`): the machine, the engine and the control center,
//! as in the app. Other consoles control it the same way.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use plover_api::{Connection, MachineKind};
use plover_backend::Theory;

use crate::control::remote;
use crate::translator::{LoadState, OutputSink};
use crate::typing::{self, Claim, Runner, TypingLock};
use crate::{
    find_dicts_folder, userdata_folder, Control, ControlListener, DataLock, EngineStatus, Input, InputListener, InputStatus, Library, Store,
    StrokeEvent, Translated, Translator, TranslatorListener,
};

/// What there is to tell the user. Never what was typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    Line(String),
    Problem(String),
    /// `stop` or `{PLOVER:QUIT}`: the host calls [`Headless::stop`].
    Quit,
}

/// Called on machine and loader threads: it must not block, or stop the host.
pub type Report = Arc<dyn Fn(Notice) + Send + Sync>;

/// What [`Headless::start`] found.
pub enum Start {
    Started(Headless),
    /// Something else types already: why, to show.
    Taken(String),
}

pub struct Headless {
    control: Arc<Control>,
    _typing: TypingLock,
    _settings: Option<DataLock>,
}

impl Headless {
    /// Starts typing, unless something else types already. Call it on the
    /// main thread.
    pub fn start(report: Report) -> Result<Start, String> {
        plover_api::output::prepare();
        let dicts = find_dicts_folder();
        let userdata = userdata_folder(dicts.as_deref());
        let lock = match typing::claim(&userdata)? {
            Claim::Ours(lock) => lock,
            Claim::Taken(runner) => return Ok(Start::Taken(taken(runner))),
        };
        let settings = DataLock::share(&userdata);
        let (store, input) = (Arc::new(Store::open(&userdata)), Arc::new(Input::new()));
        crate::stock::on_start(&store, dicts.as_deref());
        let control = build(dicts, userdata.clone(), store, input, Arc::new(plover_api::output::send), &report, false, true);
        if let Err(error) = remote::serve(&control, &userdata) {
            report(Notice::Problem(format!("Remote control is off: {error}")));
        }
        for warning in control.warnings() {
            report(Notice::Problem(warning));
        }
        control.start();
        Ok(Start::Started(Headless { control, _typing: lock, _settings: settings }))
    }

    pub fn control(&self) -> Arc<Control> {
        self.control.clone()
    }

    /// Stops typing, then lets another program type.
    pub fn stop(self) {
        self.control.shut_down();
    }
}

fn taken(runner: Runner) -> String {
    let why = match runner {
        Runner::App => "The app does the typing. This console controls it.",
        Runner::Headless => "Another console does the typing. This one controls it.",
        Runner::Unknown => {
            return format!("Another Plover-life types and doesn't answer. To type here, end plover-life {}.", plover_api::desktop::END_IT);
        }
    };
    why.to_owned()
}

/// The app without Tauri. `window` is only for the tests' hook, which stands in for the GUI.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build(
    dicts: Option<PathBuf>,
    userdata: PathBuf,
    store: Arc<Store>,
    input: Arc<Input>,
    output: OutputSink,
    report: &Report,
    window: bool,
    manage_autostart: bool,
) -> Arc<Control> {
    let teller = Arc::new(Teller { report: report.clone(), said: Mutex::new(Said::default()) });
    input.add_listener(teller.clone());
    let translator = Arc::new(Translator::with_output(dicts, output));
    translator.add_listener(teller.clone());
    translator.attach(&input);
    translator.use_store(store.clone());
    let library = Arc::new(Library::new(store.clone(), translator.clone()));
    let mut control = Control::hosted(store, translator, library, input, userdata);
    if !window {
        control = control.without_window();
    }
    if !manage_autostart {
        control = control.without_os_autostart();
    }
    let control = Arc::new(control);
    control.add_listener(teller);
    control
}

/// What was said last, so each thing is said once.
#[derive(Default)]
struct Said {
    dictionaries: Option<(LoadState, Option<Theory>, usize, Vec<String>)>,
    engine: Option<bool>,
    machine: Option<MachineKind>,
    machine_line: String,
    output_error: String,
}

/// Turns the events into notices.
struct Teller {
    report: Report,
    said: Mutex<Said>,
}

impl Teller {
    fn tell_machine(&self, said: &mut Said, line: String, problem: bool) {
        if said.machine_line != line {
            said.machine_line.clone_from(&line);
            (self.report)(if problem { Notice::Problem(line) } else { Notice::Line(line) });
        }
    }
}

impl InputListener for Teller {
    fn status(&self, status: &InputStatus) {
        let Some(machine) = status.machine else { return };
        let mut said = self.said.lock().unwrap();
        let state = &status.state;
        let switched = said.machine.replace(machine) != Some(machine);
        // A missing port is tried again every 2 seconds: that isn't news.
        if state.connection == Connection::Connecting && !switched {
            return;
        }
        let problem = !state.error.is_empty();
        let line = if problem {
            state.error.clone()
        } else {
            let about = if state.devices.is_empty() { state.detail.clone() } else { state.devices.join(", ") };
            let about = if about.is_empty() || about == machine.name() { String::new() } else { format!(": {about}") };
            format!("{} {}{about}", machine.name(), state.connection.id())
        };
        self.tell_machine(&mut said, line, problem);
    }

    fn stroke(&self, _stroke: &StrokeEvent) {}
}

impl TranslatorListener for Teller {
    fn status(&self, status: &EngineStatus) {
        let mut said = self.said.lock().unwrap();
        let now = (status.state, status.theory, status.entries, status.problems.clone());
        if status.state != LoadState::Idle && said.dictionaries.as_ref() != Some(&now) {
            let theory = status.theory.map(|t| t.to_string()).unwrap_or_default();
            let loading = said.dictionaries.as_ref().is_some_and(|b| b.0 == LoadState::Loading && b.1 == status.theory);
            match status.state {
                LoadState::Loading if loading => {}
                LoadState::Loading => (self.report)(Notice::Line(format!("Loading {theory} dictionaries…"))),
                LoadState::Failed => (self.report)(Notice::Problem(status.error.clone())),
                _ => {
                    (self.report)(Notice::Line(format!("{theory}: {} entries ready.", status.entries)));
                    for problem in &status.problems {
                        (self.report)(Notice::Problem(problem.clone()));
                    }
                }
            }
            said.dictionaries = Some(now);
        }
        // Before the first load its "on" is only the starting value.
        if said.engine != Some(status.running) && status.state != LoadState::Idle {
            said.engine = Some(status.running);
            (self.report)(Notice::Line(if status.running { "Engine on." } else { "Engine off. Strokes don't type." }.into()));
        }
    }

    fn translated(&self, translated: &Translated) {
        if translated.error.is_empty() && translated.output.is_empty() {
            return;
        }
        let mut said = self.said.lock().unwrap();
        if said.output_error != translated.error {
            said.output_error.clone_from(&translated.error);
            if !translated.error.is_empty() {
                (self.report)(Notice::Problem(format!("Could not type: {}", translated.error)));
            }
        }
    }

    fn command(&self, command: &str) {
        let name = command.split(':').next().unwrap_or("").to_uppercase();
        match name.as_str() {
            "QUIT" => (self.report)(Notice::Quit),
            "FOCUS" | "CONFIGURE" | "LOOKUP" | "SUGGESTIONS" | "ADD_TRANSLATION" => {
                (self.report)(Notice::Line(format!("{{PLOVER:{name}}} needs the app's window.")));
            }
            _ => {}
        }
    }
}

impl ControlListener for Teller {
    fn problem(&self, message: &str) {
        // The machine's status has said most of these already.
        self.tell_machine(&mut self.said.lock().unwrap(), message.to_owned(), true);
    }

    fn quit(&self) {
        (self.report)(Notice::Quit);
    }

    fn pair_asked(&self, app: &str, origin: &str) {
        let from = if origin.is_empty() { String::new() } else { format!(" (from {origin})") };
        (self.report)(Notice::Line(format!("{app}{from} asks to pair with Plover-life. Allow it: :ext approve, or :ext deny")));
    }
}
