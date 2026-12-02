//! The tests' hook into the control center: the app's own machine input,
//! engine, center and link, with what would bother the user left out.
//!
//! It opens no window or WebView and no machine, types nowhere (what would be
//! typed is kept), and works in a temporary folder. For tests only: the app
//! never calls it (`ALL_md/Testing.md`).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use plover_backend::keymap::qwerty_position;
use plover_backend::{Output, PosSet, Theory};

use crate::control::remote;
use crate::headless::{build, Notice, Report};
use crate::translator::{LoadState, OutputSink, Translated, TranslatorListener};
use crate::{Control, ControlListener, Input, Store};

const READY_WAIT: Duration = Duration::from_secs(10);

pub struct Hook {
    dir: PathBuf,
    app: Option<Arc<Control>>,
    typed: Arc<Mutex<String>>,
    notices: Arc<Mutex<Vec<Notice>>>,
    screens: Arc<Screens>,
    tape: Arc<Tape>,
    /// Keys held since the last [`let_go`](Self::let_go).
    chord: Mutex<PosSet>,
}

impl Hook {
    /// A folder of its own with these dictionaries, and no app running.
    pub fn new(name: &str, files: &[(&str, &str)]) -> Hook {
        let dir = std::env::temp_dir().join(format!("plover-life-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for theory in ["plover", "lapwing"] {
            std::fs::create_dir_all(dir.join("dicts").join(theory)).unwrap();
        }
        for (file, text) in files {
            std::fs::write(dir.join("dicts").join(file), text).unwrap();
        }
        std::fs::create_dir_all(dir.join("userdata")).unwrap();
        Hook { dir, app: None, typed: Arc::default(), notices: Arc::default(), screens: Arc::default(), tape: Arc::default(), chord: Mutex::default() }
    }

    /// As the GUI starts it, on Plover. [`screens`](Self::screens) has what
    /// the JS would be told.
    pub fn start_app(&mut self) {
        self.start(true);
    }

    /// As `plover-life console` starts it, on Plover.
    pub fn start_run(&mut self) {
        self.start(false);
    }

    fn start(&mut self, window: bool) {
        let userdata = self.dir.join("userdata");
        // In memory: the link's thread never ends, and an open database would
        // keep the folder from being removed.
        let store = Arc::new(Store::in_memory());
        store.save(r#"{"app.steno_theory": {"theory": "plover"}}"#).unwrap();
        let typed = self.typed.clone();
        let output: OutputSink = Arc::new(move |output: &Output| {
            let mut typed = typed.lock().unwrap();
            match output {
                Output::Text(text) => typed.push_str(text),
                other => typed.push_str(&format!("<{other:?}>")),
            }
            Ok(())
        });
        let notices = self.notices.clone();
        let report: Report = Arc::new(move |notice| notices.lock().unwrap().push(notice));
        let input = Arc::new(Input::without_machines());
        let app = build(Some(self.dir.join("dicts")), userdata.clone(), store, input, output, &report, window, false);
        app.add_listener(self.screens.clone());
        app.translator().add_listener(self.tape.clone());
        remote::serve(&app, &userdata).unwrap();
        app.start();
        self.app = Some(app);
        self.wait_for(Theory::Plover);
    }

    /// What the console makes for itself, looking only at this folder.
    pub fn standalone(&self) -> Control {
        Control::standalone_at(Some(self.dir.join("dicts")), self.dir.join("userdata"))
    }

    /// Waits until `theory` has loaded.
    pub fn wait_for(&self, theory: Theory) {
        let started = Instant::now();
        loop {
            let status = self.app().translator().status();
            if status.theory == Some(theory) && status.state == LoadState::Ready {
                return;
            }
            assert!(started.elapsed() < READY_WAIT, "{theory} didn't load: {status:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A chord by its keyboard keys, as a machine would send it.
    pub fn press(&self, codes: &[&str]) {
        let keys: PosSet = codes.iter().filter_map(|code| qwerty_position(code)).collect();
        self.input().press(keys);
    }

    /// Keys held now, by their keyboard keys, as Plover HID or the keyboard
    /// stream them (Hold-to-Move). [`let_go`](Self::let_go) ends the chord.
    pub fn hold(&self, codes: &[&str]) {
        let keys: PosSet = codes.iter().filter_map(|code| qwerty_position(code)).collect();
        let mut chord = self.chord.lock().unwrap();
        *chord = chord.union(keys);
        self.input().held(keys);
    }

    /// Every key up: the machine sends the chord.
    pub fn let_go(&self) {
        let chord = std::mem::take(&mut *self.chord.lock().unwrap());
        self.input().held(PosSet::EMPTY);
        self.input().press(chord);
    }

    /// What would have been typed since the last call.
    pub fn take_typed(&self) -> String {
        std::mem::take(&mut *self.typed.lock().unwrap())
    }

    /// The last stroke, as the paper tape is told of it.
    pub fn on_tape(&self) -> Translated {
        self.tape.0.lock().unwrap().clone().expect("press a stroke first")
    }

    /// Whether `run` would have printed a line with `text`.
    pub fn told(&self, text: &str) -> bool {
        self.notices.lock().unwrap().iter().any(|n| matches!(n, Notice::Line(l) | Notice::Problem(l) if l.contains(text)))
    }

    pub fn asked_to_quit(&self) -> bool {
        self.notices.lock().unwrap().contains(&Notice::Quit)
    }

    /// What the JS screens would have been told.
    pub fn screens(&self) -> Vec<String> {
        self.screens.0.lock().unwrap().clone()
    }

    /// The keys a keyboard machine would capture.
    pub fn captured_keys(&self) -> PosSet {
        self.input().keymap().active()
    }

    pub fn has_machine(&self) -> bool {
        self.input().has_machine()
    }

    /// Whether a machine was even asked to start, which [`has_machine`](Self::has_machine)
    /// can't tell: here none ever opens.
    pub fn has_asked_for_machine(&self) -> bool {
        self.input().status().machine.is_some()
    }

    pub fn shut_down(&self) {
        self.app().shut_down();
    }

    pub fn set_window_state(&self, state: crate::WindowState) {
        self.app().set_window_state(state);
    }

    fn app(&self) -> &Arc<Control> {
        self.app.as_ref().expect("start the hook first")
    }

    fn input(&self) -> &Arc<Input> {
        self.app().input().expect("the hook's app has an input")
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        if let Some(app) = &self.app {
            app.shut_down();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Stands where the paper tape is.
#[derive(Default)]
struct Tape(Mutex<Option<Translated>>);

impl TranslatorListener for Tape {
    fn translated(&self, translated: &Translated) {
        *self.0.lock().unwrap() = Some(translated.clone());
    }
}

/// Stands where the JS screens are.
#[derive(Default)]
struct Screens(Mutex<Vec<String>>);

impl Screens {
    fn hear(&self, event: String) {
        self.0.lock().unwrap().push(event);
    }
}

impl ControlListener for Screens {
    fn settings(&self, patch: &str) {
        self.hear(format!("settings {patch}"));
    }

    fn dictionaries(&self, theory: Theory) {
        self.hear(format!("dictionaries {}", theory.id()));
    }

    fn window(&self, show: bool) {
        self.hear(if show { "show" } else { "hide" }.to_owned());
    }

    fn quit(&self) {
        self.hear("quit".to_owned());
    }

    fn pair_asked(&self, app: &str, origin: &str) {
        self.hear(format!("pair asked {app} {origin}"));
    }
}
