//! The translator: an [`InputListener`] that runs each stroke through the
//! active theory's [`Engine`] and types the result into the focused app.
//!
//! Flow: input stroke → [`Engine::stroke`] → text, backspaces and key combos
//! go to `api::output`; Plover commands (`LOOKUP`, `FOCUS`...) go to the
//! listeners; `{PLOVER:TOGGLE}` and friends turn the engine (and the
//! keyboard's key capture) on or off.
//!
//! Dictionaries load on a background thread. Strokes that arrive while a
//! theory is loading are dropped, since they belong to the new theory. A
//! change to the current stack (order, on/off, an edit) is swapped in
//! instead: no stroke is dropped and the history stays.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, Weak};
use std::time::Instant;

use plover_backend::dictionary::Outline;
use plover_backend::orthography::Orthography;
use plover_backend::formatting::SpacePlacement;
use plover_backend::{lapwing, overlay, search, Dictionary, DictionaryStack, JsonDictionary, Engine, EngineConfig, Event, Output, StackItem, Stroke, Theory};

use crate::input::{Input, InputListener, Motions, StrokeEvent};
use crate::json::{self, Object};
use crate::store::Store;

/// Where the engine is with its dictionaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadState {
    /// No theory asked for yet.
    Idle,
    Loading,
    Ready,
    Failed,
}

impl LoadState {
    pub fn id(self) -> &'static str {
        match self {
            LoadState::Idle => "idle",
            LoadState::Loading => "loading",
            LoadState::Ready => "ready",
            LoadState::Failed => "failed",
        }
    }
}

/// The engine's state, for the status bar and Home.
#[derive(Clone, Debug)]
pub struct EngineStatus {
    pub theory: Option<Theory>,
    pub state: LoadState,
    /// Output on (strokes are typed) or off.
    pub running: bool,
    /// Entries in the JSON dictionaries (rule dictionaries have no count).
    pub entries: usize,
    /// The dictionaries loaded, highest priority first.
    pub dictionaries: Vec<String>,
    /// Files that were skipped or partly read.
    pub problems: Vec<String>,
    pub error: String,
    /// The `dicts/` folder in use, or empty if none was found.
    pub folder: String,
    pub load_ms: u64,
    /// Goes up whenever the loaded dictionaries change.
    pub revision: u64,
}

impl EngineStatus {
    pub fn to_json(&self) -> String {
        Object::new()
            .str("theory", self.theory.map(Theory::id).unwrap_or(""))
            .str("state", self.state.id())
            .bool("running", self.running)
            .num("entries", self.entries)
            .raw("dictionaries", &json::strings(&self.dictionaries))
            .raw("problems", &json::strings(&self.problems))
            .str("error", &self.error)
            .str("folder", &self.folder)
            .num("loadMs", self.load_ms)
            .num("revision", self.revision)
            .build()
    }
}

/// What one stroke did.
#[derive(Clone, Debug)]
pub struct Translated {
    /// The input's stroke id.
    pub id: u64,
    pub outline: String,
    /// The keys in steno-order columns, for the paper tape ([`plover_backend::Stroke::to_tape`]).
    pub tape: String,
    /// The dictionary entry the stroke wrote or joined, if any.
    pub english: Option<String>,
    /// An undo that was typed: the ids of the strokes it took back. `None`
    /// for any other stroke, with output off, or if sending failed.
    pub undid: Option<Vec<u64>>,
    /// Sent to the OS, in order (commands not included).
    pub output: Vec<Output>,
    /// Set when the OS did not take the keys.
    pub error: String,
    /// Output was on for this stroke. Off: it was translated (so a resume
    /// stroke works) but nothing was typed.
    pub running: bool,
    /// Practice mute was on: `output` is what would have been typed, and the
    /// OS got none of it ([`Translator::set_muted`]).
    pub muted: bool,
}

impl Translated {
    pub fn to_json(&self) -> String {
        let output: Vec<String> = self
            .output
            .iter()
            .map(|o| match o {
                Output::Backspaces(n) => Object::new().str("type", "backspace").num("count", n).build(),
                Output::Text(t) => Object::new().str("type", "text").str("text", t).build(),
                Output::Combo(c) => Object::new().str("type", "combo").str("combo", c).build(),
                Output::Command(c) => Object::new().str("type", "command").str("command", c).build(),
            })
            .collect();
        let english = self.english.as_deref().map(json::string).unwrap_or_else(|| "null".into());
        let undid = self.undid.as_ref().map_or_else(
            || "null".into(),
            |ids| format!("[{}]", ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",")),
        );
        Object::new()
            .num("id", self.id)
            .str("outline", &self.outline)
            .str("tape", &self.tape)
            .raw("english", &english)
            .raw("undid", &undid)
            .raw("output", &format!("[{}]", output.join(",")))
            .str("error", &self.error)
            .bool("running", self.running)
            .bool("muted", self.muted)
            .build()
    }
}

/// Hears what the translator does. Called on machine or loader threads.
pub trait TranslatorListener: Send + Sync {
    fn status(&self, _status: &EngineStatus) {}
    fn translated(&self, _translated: &Translated) {}
    /// A Plover command for the app: `LOOKUP`, `FOCUS`, `CONFIGURE`,
    /// `ADD_TRANSLATION`, `QUIT`... (as written after `PLOVER:`).
    fn command(&self, _command: &str) {}
}

/// Where engine output goes. The default types it with `api::output`.
pub type OutputSink = Arc<dyn Fn(&Output) -> Result<(), String> + Send + Sync>;

/// What the manager shows about the loaded stack.
pub(crate) struct LoadedStack {
    counts: HashMap<String, usize>,
    notes: HashMap<String, String>,
}

impl LoadedStack {
    pub(crate) fn count(&self, source: &str) -> Option<usize> {
        self.counts.get(source).copied()
    }

    pub(crate) fn note(&self, source: &str) -> String {
        self.notes.get(source).cloned().unwrap_or_default()
    }
}

struct Shared {
    engine: Mutex<Option<Engine>>,
    /// Where the saved stacks are. Without one, each theory's default is used.
    store: Mutex<Option<Arc<Store>>>,
    /// Held while dictionary files are written or loaded, so a load never
    /// installs a file older than the last edit. Taken before `engine`,
    /// never while holding it; strokes don't take it.
    files: Mutex<()>,
    /// What went wrong loading each dictionary of the current stack.
    notes: Mutex<HashMap<String, String>>,
    /// The outlines each loaded dictionary has edited or added (overlay
    /// commits), by theory and file: Search marks them (`search-engine.md` §7.5).
    marks: Mutex<HashMap<(Theory, String), HashMap<String, &'static str>>>,
    status: Mutex<EngineStatus>,
    /// Held while a status changes and is told, so the screens hear changes
    /// in the order they happened.
    telling: Mutex<()>,
    config: Mutex<EngineConfig>,
    running: AtomicBool,
    /// Practice mute: strokes are translated as usual and nothing is sent to
    /// the OS. A practice app asks for it (`websocket.md` §9).
    muted: AtomicBool,
    /// The window is recording a stroke: strokes aren't translated.
    recording: AtomicBool,
    listeners: RwLock<Vec<Arc<dyn TranslatorListener>>>,
    orthography: Mutex<Option<Arc<Orthography>>>,
    folder: Option<PathBuf>,
    /// Bumped on every load, so an older load that finishes late is dropped.
    generation: AtomicU64,
    input: Mutex<Weak<Input>>,
    output: OutputSink,
    /// Advanced Search's index and the revision it is up to date with
    /// (`search-engine.md` §8.6). Built on first use and after a load; an
    /// edit patches it.
    advanced: Mutex<Option<(u64, Arc<search::Index>)>>,
    /// Held while the index is built, so searches at once build it once.
    /// Strokes don't wait: the engine is held only to copy the entries.
    building: Mutex<()>,
    /// Bumped by each Advanced Search: an older one still running stops.
    searching: AtomicU64,
}

pub struct Translator {
    shared: Arc<Shared>,
}

impl Translator {
    /// A translator reading dictionaries from `folder` (normally `dicts/`,
    /// see [`find_dicts_folder`]) and typing with `api::output`.
    pub fn new(folder: Option<PathBuf>) -> Translator {
        Translator::with_output(folder, Arc::new(plover_api::output::send))
    }

    pub fn with_output(folder: Option<PathBuf>, output: OutputSink) -> Translator {
        let status = EngineStatus {
            theory: None,
            state: LoadState::Idle,
            running: true,
            entries: 0,
            dictionaries: Vec::new(),
            problems: Vec::new(),
            error: String::new(),
            folder: folder.as_deref().map(|p| p.display().to_string()).unwrap_or_default(),
            load_ms: 0,
            revision: 0,
        };
        Translator {
            shared: Arc::new(Shared {
                engine: Mutex::new(None),
                store: Mutex::new(None),
                files: Mutex::new(()),
                notes: Mutex::new(HashMap::new()),
                marks: Mutex::new(HashMap::new()),
                status: Mutex::new(status),
                telling: Mutex::new(()),
                config: Mutex::new(EngineConfig::default()),
                running: AtomicBool::new(true),
                muted: AtomicBool::new(false),
                recording: AtomicBool::new(false),
                listeners: RwLock::new(Vec::new()),
                orthography: Mutex::new(None),
                folder,
                generation: AtomicU64::new(0),
                advanced: Mutex::new(None),
                building: Mutex::new(()),
                searching: AtomicU64::new(0),
                input: Mutex::new(Weak::new()),
                output,
            }),
        }
    }

    /// Listens to `input`'s strokes, and keeps its key capture in step with
    /// output on/off.
    pub fn attach(self: &Arc<Self>, input: &Arc<Input>) {
        *self.shared.input.lock().unwrap() = Arc::downgrade(input);
        input.add_listener(self.clone());
        input.set_motions(self.clone());
    }

    pub fn add_listener(&self, listener: Arc<dyn TranslatorListener>) {
        self.shared.listeners.write().unwrap().push(listener);
    }

    pub fn status(&self) -> EngineStatus {
        self.shared.status.lock().unwrap().clone()
    }

    /// Reads each theory's stack from `store` from now on.
    pub fn use_store(&self, store: Arc<Store>) {
        *self.shared.store.lock().unwrap() = Some(store);
    }

    pub(crate) fn folder(&self) -> Option<PathBuf> {
        self.shared.folder.clone()
    }

    pub(crate) fn lock_files(&self) -> MutexGuard<'_, ()> {
        self.shared.files.lock().unwrap()
    }

    /// Entry counts and problems, if `theory` is the one loaded.
    pub(crate) fn loaded(&self, theory: Theory) -> LoadedStack {
        let mut counts = HashMap::new();
        if let Some(engine) = self.shared.engine.lock().unwrap().as_ref().filter(|e| e.theory() == theory) {
            for e in engine.dictionaries().entries() {
                if let Some(d) = e.dictionary.as_json() {
                    counts.insert(e.source.clone(), d.len());
                }
            }
        }
        let current = self.status().theory == Some(theory);
        let notes = if current { self.shared.notes.lock().unwrap().clone() } else { HashMap::new() };
        LoadedStack { counts, notes }
    }

    /// The file whose entry answers for `outline`, among the loaded ones.
    pub(crate) fn holder(&self, theory: Theory, outline: &[Stroke]) -> Option<String> {
        let guard = self.shared.engine.lock().unwrap();
        let engine = guard.as_ref().filter(|e| e.theory() == theory)?;
        let found = engine.dictionaries().entries().iter().find(|e| e.dictionary.peek(outline).is_some());
        found.map(|e| e.source.clone())
    }

    /// For each outline in `file`, the higher dictionary that answers first,
    /// or "". Modal dictionaries depend on the mode, so they don't count.
    pub(crate) fn shadows(&self, theory: Theory, file: &str, outlines: &[Option<&[Stroke]>]) -> Vec<String> {
        let none = || vec![String::new(); outlines.len()];
        let guard = self.shared.engine.lock().unwrap();
        let Some(engine) = guard.as_ref().filter(|e| e.theory() == theory) else { return none() };
        let entries = engine.dictionaries().entries();
        let Some(at) = entries.iter().position(|e| e.source == file) else { return none() };
        outlines
            .iter()
            .map(|outline| {
                let Some(outline) = outline else { return String::new() };
                let higher = entries[..at].iter().find(|e| e.dictionary.peek(outline).is_some());
                higher.map(|e| e.dictionary.name().to_owned()).unwrap_or_default()
            })
            .collect()
    }

    /// Makes the running engine match the saved stack, reading only what it
    /// doesn't have (and `changed`). The caller holds [`lock_files`](Self::lock_files).
    /// `edited`: the only outlines an edit of `changed` touched, so Advanced
    /// Search's index is patched instead of built again.
    pub(crate) fn sync_stack(&self, theory: Theory, changed: Option<&str>, edited: Option<&[Outline]>) {
        let status = self.status();
        if status.theory != Some(theory) {
            return; // read from disk when that theory is chosen
        }
        if status.state == LoadState::Failed {
            self.set_theory(theory); // the change may be the fix
            return;
        }
        let shared = &self.shared;
        let Some(root) = shared.folder.as_ref() else { return };
        let folder = root.join(theory.id());
        let items = shared.stack(theory);
        let have: Vec<String> = match shared.engine.lock().unwrap().as_ref().filter(|e| e.theory() == theory) {
            Some(engine) => engine.dictionaries().entries().iter().map(|e| e.source.clone()).collect(),
            // Loading: the loader waits for the files lock, so it sees this change.
            None => return,
        };

        // The slow part, done while the old stack still answers strokes.
        let mut fresh: HashMap<String, Option<Box<dyn Dictionary>>> = HashMap::new();
        for item in items.iter().filter(|i| i.enabled) {
            if changed == Some(item.file.as_str()) || !have.contains(&item.file) {
                fresh.insert(item.file.clone(), shared.load_one(theory, &folder, &item.file));
            }
        }

        let mut replaced = Vec::new();
        let (names, entries, same_stack) = {
            let mut guard = shared.engine.lock().unwrap();
            let Some(engine) = guard.as_mut().filter(|e| e.theory() == theory) else { return };
            let stack = engine.dictionaries_mut();
            let mut old = std::mem::take(stack.entries_mut());
            for item in items.iter().filter(|i| i.enabled) {
                match fresh.remove(&item.file) {
                    Some(Some(dictionary)) => stack.push_from(item.file.clone(), dictionary),
                    Some(None) => {} // could not be loaded
                    None => {
                        if let Some(i) = old.iter().position(|e| e.source == item.file) {
                            let kept = old.remove(i);
                            stack.entries_mut().push(kept);
                        }
                    }
                }
            }
            replaced.append(&mut old);
            let same_stack = stack.entries().iter().map(|e| &e.source).eq(have.iter());
            let (names, entries) = summary(stack);
            (names, entries, same_stack)
        };
        // Freeing 150,000 entries takes milliseconds; strokes don't wait for it.
        drop(replaced);
        let problems = shared.problems(&items);
        let status = shared.set_status(|s| {
            s.dictionaries = names;
            s.entries = entries;
            s.problems = problems;
            s.revision += 1;
        });
        if let Some(outlines) = edited.filter(|_| same_stack) {
            shared.patch_index(status.revision, outlines);
        }
    }

    /// Loads `theory`'s dictionaries on a background thread. Its keymap is
    /// set on the input separately.
    pub fn set_theory(&self, theory: Theory) {
        let generation = self.begin_load(theory);
        let shared = self.shared.clone();
        let spawned = std::thread::Builder::new().name("dictionary-loader".into()).spawn(move || load(&shared, theory, generation));
        if let Err(e) = spawned {
            self.shared.finish_failed(generation, format!("Could not start loading: {e}"));
        }
    }

    /// Like [`set_theory`](Self::set_theory), but waits for the load.
    pub fn set_theory_blocking(&self, theory: Theory) {
        let generation = self.begin_load(theory);
        load(&self.shared, theory, generation);
    }

    /// Loads the current theory's dictionaries again (after they change on disk).
    pub fn reload(&self) -> Result<(), String> {
        let theory = self.status().theory.ok_or("No theory is loaded yet.")?;
        self.set_theory(theory);
        Ok(())
    }

    fn begin_load(&self, theory: Theory) -> u64 {
        let generation = self.shared.generation.fetch_add(1, Ordering::SeqCst) + 1;
        // Strokes for the old theory would be wrong now, and its search buffers
        // hold Arc<String> refs to the old dictionaries: drop them first.
        *self.shared.engine.lock().unwrap() = None;
        *self.shared.advanced.lock().unwrap() = None;
        lapwing::release_search_cache();
        self.shared.set_status(|s| {
            s.theory = Some(theory);
            s.state = LoadState::Loading;
            s.error.clear();
        });
        generation
    }

    /// Releases cached search buffers (`search::Index` and rule-module
    /// `Written` tables) when leaving the Search view so they are never pinned
    /// in RAM while typing.
    pub fn release_search(&self) {
        *self.shared.advanced.lock().unwrap() = None;
        if let Some(engine) = self.shared.engine.lock().unwrap().as_mut() {
            for entry in engine.dictionaries_mut().entries_mut() {
                if let Some(rule) = entry.dictionary.as_rule_mut() {
                    rule.clear_search_cache();
                }
            }
        }
        lapwing::release_search_cache();
    }

    /// Output on or off. Off: strokes are still read (so a resume stroke
    /// works) and the keyboard machine lets keys type.
    pub fn set_enabled(&self, on: bool) -> EngineStatus {
        {
            // Stored under the engine lock, so a load finishing now picks it up.
            let mut engine = self.shared.engine.lock().unwrap();
            self.shared.running.store(on, Ordering::SeqCst);
            if let Some(engine) = engine.as_mut() {
                engine.set_running(on);
            }
        }
        self.shared.follow_running()
    }

    pub fn set_config(&self, config: EngineConfig) {
        let mut engine = self.shared.engine.lock().unwrap();
        *self.shared.config.lock().unwrap() = config;
        if let Some(engine) = engine.as_mut() {
            engine.set_config(config);
        }
    }

    /// Forgets the history: the next stroke cannot undo or join earlier ones.
    pub fn clear_history(&self) {
        if let Some(engine) = self.shared.engine.lock().unwrap().as_mut() {
            engine.clear_history();
        }
    }

    /// Practice mute on or off. Either way the history is forgotten: muted
    /// strokes must not attach to or undo real text, and after unmuting an
    /// undo must not take back text that was never typed.
    pub fn set_muted(&self, on: bool) {
        let was = self.shared.muted.swap(on, Ordering::SeqCst);
        if was != on {
            self.clear_history();
        }
    }

    /// Translates one stroke and sends its output.
    pub fn translate(&self, event: &StrokeEvent) {
        self.shared.translate(event);
    }

    /// Looks `query` up in the loaded dictionaries (see
    /// [`plover_backend::search`]). Returns the results as JSON:
    /// `{ query, total, fromOutline: { outline, translation } | null, found: [{ translation, text, kind, match, outlines: [{ outline, strokes, dictionary, status }] }] }`.
    /// `status` is `changed` or `added` for an outline the user edited, else "".
    pub fn search(&self, query: &str, limit: usize) -> Result<String, String> {
        self.search_with_mode(query, limit, search::QueryMode::Auto)
    }

    /// Same as [`Translator::search`], with an explicit [`search::QueryMode`].
    pub fn search_with_mode(&self, query: &str, limit: usize, mode: search::QueryMode) -> Result<String, String> {
        self.search_with_options(query, limit, mode, false)
    }

    /// Same as [`Translator::search_with_mode`], with optional exact case-sensitive matching (`Aa`).
    pub fn search_with_options(&self, query: &str, limit: usize, mode: search::QueryMode, exact_case: bool) -> Result<String, String> {
        self.shared.prepare_rules()?;
        // Strokes wait for this lock, so it is held only for the search.
        // Each dictionary's stack file: a full path for one outside the
        // dictionaries folder, which edits, resets and marks go by.
        let (results, theory, files) = {
            let engine = self.shared.engine.lock().unwrap();
            let files: HashMap<String, String> =
                engine.as_ref().map(|e| e.dictionaries().entries().iter().map(|d| (d.dictionary.name().to_owned(), d.source.clone())).collect()).unwrap_or_default();
            (
                engine.as_ref().map(|e| search::search_with_options(e.dictionaries(), e.theory().notation(), query, limit, mode, exact_case)),
                engine.as_ref().map(|e| e.theory()),
                files,
            )
        };
        let marks = self.shared.marks.lock().unwrap();
        let Some(results) = results else {
            return Err(self.shared.not_loaded());
        };
        let found: Vec<String> = results
            .found
            .iter()
            .map(|f| {
                let outlines: Vec<String> = f
                    .outlines
                    .iter()
                    .map(|o| {
                        let file = files.get(&o.dictionary).unwrap_or(&o.dictionary);
                        let mark = theory.and_then(|t| marks.get(&(t, file.clone()))).and_then(|m| m.get(&o.outline)).copied().unwrap_or("");
                        Object::new().str("outline", &o.outline).num("strokes", o.strokes).str("dictionary", &o.dictionary).str("file", file).str("status", mark).build()
                    })
                    .collect();
                Object::new()
                    .str("translation", &f.translation)
                    .str("text", &f.text)
                    .str("kind", f.kind.id())
                    .str("match", f.matched.id())
                    .raw("outlines", &format!("[{}]", outlines.join(",")))
                    .build()
            })
            .collect();
        let from_outline = results
            .from_outline
            .map(|(outline, translation)| Object::new().str("outline", &outline).str("translation", &translation).build())
            .unwrap_or_else(|| "null".into());
        Ok(Object::new()
            .str("query", query)
            .num("total", results.total)
            .raw("fromOutline", &from_outline)
            .raw("found", &format!("[{}]", found.join(",")))
            .build())
    }

    /// Every way the loaded dictionaries write `text` (`search-engine.md` §8),
    /// as JSON (see [`search::Advanced::to_json`]). `preference` is `short`
    /// or `long`. A newer call stops this one: it then returns
    /// `Err("retired")`, which is no error to show.
    pub fn advanced_search(&self, text: &str, preference: &str) -> Result<String, String> {
        self.advanced_search_with_mode(text, preference, search::QueryMode::Auto)
    }

    /// Same as [`Translator::advanced_search`], with an explicit [`search::QueryMode`].
    pub fn advanced_search_with_mode(&self, text: &str, preference: &str, mode: search::QueryMode) -> Result<String, String> {
        let generation = self.shared.searching.fetch_add(1, Ordering::SeqCst) + 1;
        let searching = &self.shared.searching;
        let cancel = || searching.load(Ordering::SeqCst) != generation;
        let index = self.advanced_index(&cancel)?;
        match search::advanced_with_mode(&index, text, search::Preference::from_id(preference), mode, &cancel) {
            Ok(result) => Ok(result.to_json()),
            Err(search::Retired) => Err("retired".into()),
        }
    }

    /// Which index Advanced Search has, if it is up to date: for tests.
    #[cfg(test)]
    pub(crate) fn advanced_built(&self) -> Option<usize> {
        self.shared.fresh_index().map(|index| Arc::as_ptr(&index) as usize)
    }

    /// The index for the loaded stack, built if a load changed it since.
    /// Built off the engine lock: strokes go on meanwhile.
    fn advanced_index(&self, cancel: &dyn Fn() -> bool) -> Result<Arc<search::Index>, String> {
        let shared = &self.shared;
        if let Some(index) = shared.fresh_index() {
            return Ok(index);
        }
        let _building = shared.building.lock().unwrap();
        // Another search may have built it while this one waited.
        if let Some(index) = shared.fresh_index() {
            return Ok(index);
        }
        if cancel() {
            return Err("retired".into());
        }
        // Freed before the new one is built.
        *shared.advanced.lock().unwrap() = None;
        // Rule modules work out what they write first (off the engine lock),
        // so the engine is held only to snapshot Arc pointers and spans.
        shared.prepare_rules()?;
        let (snapshot, theory, revision) = {
            let engine = shared.engine.lock().unwrap();
            let Some(engine) = engine.as_ref() else { return Err(shared.not_loaded()) };
            // Read with the engine held: a load swaps the engine before it
            // counts the revision, so this is never newer than the stack.
            (search::Snapshot::take(engine.dictionaries()), engine.theory(), self.status().revision)
        };
        let index = search::Index::from_snapshot(snapshot, theory.notation(), theory == Theory::Lapwing, shared.orthography());
        let index = Arc::new(index);
        *shared.advanced.lock().unwrap() = Some((revision, index.clone()));
        Ok(index)
    }

    /// `(stack file, outline)` of each entry that writes `translation`
    /// exactly, top dictionary first: the outlines [`Translator::word`] lists,
    /// for Change everywhere. Refused when `theory` is not the one loaded.
    pub(crate) fn word_files(&self, theory: Theory, translation: &str) -> Result<Vec<(String, String)>, String> {
        self.shared.prepare_rules()?;
        let guard = self.shared.engine.lock().unwrap();
        let Some(engine) = guard.as_ref() else {
            return Err(self.shared.not_loaded());
        };
        if engine.theory() != theory {
            return Err(format!("{} is not the theory in use.", theory.id()));
        }
        let notation = engine.theory().notation();
        let entries = engine.dictionaries().entries();
        Ok(search::word(engine.dictionaries(), translation).into_iter().map(|w| (entries[w.place].source.clone(), notation.write_outline(w.outline))).collect())
    }

    /// The word editor: every outline in the enabled dictionaries that
    /// writes exactly `translation`, the shadowed ones too
    /// ([`search::word`]), as JSON:
    /// `{ translation, text, kind, outlines: [{ outline, strokes, dictionary, file, status, shadowedBy, shadowText }] }`,
    /// by dictionary in stack order, then fewest strokes. `file` is the
    /// stack file edits go by; `status` is `changed` or `added` for an
    /// outline the user edited; `shadowedBy` the higher dictionary that has
    /// the same outline (it writes `shadowText` there), else "".
    pub fn word(&self, translation: &str) -> Result<String, String> {
        self.shared.prepare_rules()?;
        let (theory, outlines) = {
            let guard = self.shared.engine.lock().unwrap();
            let Some(engine) = guard.as_ref() else {
                return Err(self.shared.not_loaded());
            };
            let notation = engine.theory().notation();
            let entries = engine.dictionaries().entries();
            let outlines: Vec<(String, usize, String, String, String, String)> = search::word(engine.dictionaries(), translation)
                .into_iter()
                .map(|w| {
                    let entry = &entries[w.place];
                    let (by, text) = w.shadowed_by.map(|(n, t)| (entries[n].dictionary.name().to_owned(), t)).unwrap_or_default();
                    (notation.write_outline(w.outline), w.outline.len(), entry.dictionary.name().to_owned(), entry.source.clone(), by, text)
                })
                .collect();
            (engine.theory(), outlines)
        };
        let marks = self.shared.marks.lock().unwrap();
        let outlines: Vec<String> = outlines
            .iter()
            .map(|(outline, strokes, dictionary, file, by, text)| {
                let mark = marks.get(&(theory, file.clone())).and_then(|m| m.get(outline)).copied().unwrap_or("");
                Object::new()
                    .str("outline", outline)
                    .num("strokes", *strokes)
                    .str("dictionary", dictionary)
                    .str("file", file)
                    .str("status", mark)
                    .str("shadowedBy", by)
                    .str("shadowText", text)
                    .build()
            })
            .collect();
        let (kind, text) = search::describe(translation);
        Ok(Object::new()
            .str("translation", translation)
            .str("text", &text)
            .str("kind", kind.id())
            .raw("outlines", &format!("[{}]", outlines.join(",")))
            .build())
    }

    /// The shadow report, reached from the Dictionaries screen: every entry
    /// a higher dictionary hides with the same outline ([`search::shadows`]).
    /// Stacking is how a user overrides an entry, so it only lists them. As JSON:
    /// `{ theory, hidden, repeats, skipped: [name], pairs: [{ by, byFile, dictionary, file, hidden, repeats, more, rows: [{ outline, text, kind, label, byText, byKind, byLabel, repeat }] }] }` (`kind`, `label`: Search's `describe`),
    /// one pair per dictionary that hides entries of one lower one, the
    /// winner's place first. A repeat writes what the winner writes, so it
    /// changes nothing. Rows are cut at `limit` per pair, the ones that differ
    /// first; `more` is how many are left out. `skipped`: enabled modal
    /// dictionaries, which have no table. Holds up strokes while it reads
    /// (hash lookups only: what rule modules write is worked out first).
    pub fn shadow_report(&self, limit: usize) -> Result<String, String> {
        self.shared.prepare_rules()?;
        let guard = self.shared.engine.lock().unwrap();
        let Some(engine) = guard.as_ref() else { return Err(self.shared.not_loaded()) };
        let notation = engine.theory().notation();
        let entries = engine.dictionaries().entries();
        let skipped: Vec<&str> = entries.iter().filter(|e| e.enabled && e.dictionary.entries().is_none()).map(|e| e.dictionary.name()).collect();
        let mut pairs: std::collections::BTreeMap<(usize, usize), Vec<search::Shadow<'_>>> = Default::default();
        for shadow in search::shadows(engine.dictionaries()) {
            pairs.entry((shadow.by, shadow.place)).or_default().push(shadow);
        }
        // Phrasing modules write " and he" (the space is steno's own), so the
        // spaces around the text don't count.
        let repeat = |s: &search::Shadow<'_>| s.by_text.trim() == s.text.trim();
        let (mut hidden, mut repeats) = (0, 0);
        let pairs: Vec<String> = pairs
            .into_iter()
            .map(|((by, place), mut list)| {
                // Stable: the ones that differ first, each part still by outline.
                list.sort_by_key(|s| repeat(s));
                let same = list.iter().filter(|s| repeat(s)).count();
                hidden += list.len() - same;
                repeats += same;
                let rows: Vec<String> = list
                    .iter()
                    .take(limit)
                    .map(|s| {
                        // As Search shows them: `{#}` is the shortcut "No key";
                        // a number, `{^ ^}{&10}`, is "10".
                        let shown = |text: &str| match search::glued_letters(text) {
                            Some(letters) => ("fingerspelling", letters),
                            None => {
                                let (kind, label) = search::describe(text);
                                (kind.id(), label.into_owned())
                            }
                        };
                        let (kind, label) = shown(s.text);
                        let (by_kind, by_label) = shown(&s.by_text);
                        Object::new()
                            .str("outline", &notation.write_outline(s.outline))
                            .str("text", s.text)
                            .str("kind", kind)
                            .str("label", &label)
                            .str("byText", &s.by_text)
                            .str("byKind", by_kind)
                            .str("byLabel", &by_label)
                            .bool("repeat", repeat(s))
                            .build()
                    })
                    .collect();
                Object::new()
                    .str("by", entries[by].dictionary.name())
                    .str("byFile", &entries[by].source)
                    .str("dictionary", entries[place].dictionary.name())
                    .str("file", &entries[place].source)
                    .num("hidden", list.len() - same)
                    .num("repeats", same)
                    .num("more", list.len().saturating_sub(limit))
                    .raw("rows", &format!("[{}]", rows.join(",")))
                    .build()
            })
            .collect();
        Ok(Object::new()
            .str("theory", engine.theory().id())
            .num("hidden", hidden)
            .num("repeats", repeats)
            .raw("skipped", &json::strings(skipped))
            .raw("pairs", &format!("[{}]", pairs.join(",")))
            .build())
    }

    /// Every dictionary on the stack that has `outline` (steno as typed),
    /// top first, Lapwing's rule dictionaries included (Search looks only in
    /// `.json`): `[{ outline, translation, dictionary, file }]` (`file`: the
    /// stack item's, `dictionary` its name), empty when nothing has it. The first one is what a stroke writes; a deleted mark ends the
    /// list, as it hides the ones below. The Dictionaries screen's tip says
    /// which of them a new entry would hide, or which hides it.
    pub fn writes(&self, outline: &str) -> String {
        let guard = self.shared.engine.lock().unwrap();
        let Some(engine) = guard.as_ref() else { return "[]".into() };
        let notation = engine.theory().notation();
        let Some(strokes) = notation.parse(outline).filter(|o| !o.is_empty() && o.iter().all(|s| !s.is_empty())) else { return "[]".into() };
        let mut found = Vec::new();
        for entry in engine.dictionaries().entries().iter().filter(|e| e.enabled) {
            // Modal dictionaries depend on the strokes before: left out.
            let Some(text) = entry.dictionary.peek(&strokes) else { continue };
            if text.eq_ignore_ascii_case(plover_backend::dictionary::DELETED) {
                break;
            }
            found.push(
                Object::new()
                    .str("outline", &notation.write_outline(&strokes))
                    .str("translation", &text)
                    .str("dictionary", entry.dictionary.name())
                    .str("file", &entry.source)
                    .build(),
            );
        }
        format!("[{}]", found.join(","))
    }

    /// While the window records (`search-engine.md` §7.2). `Strokes`: the
    /// machine is on and its strokes reach the window, but nothing is typed.
    /// `Keys`: the machine is off, so a keyboard machine lets keys through
    /// to the window. `Normal` puts back what the on/off setting says.
    pub fn hold(&self, hold: Hold) {
        self.shared.recording.store(hold == Hold::Strokes, Ordering::SeqCst);
        match hold {
            Hold::Strokes => self.shared.sync_input(true),
            Hold::Keys => self.shared.sync_input(false),
            Hold::Normal => {
                self.shared.follow_running();
            }
        }
    }
}

impl InputListener for Translator {
    fn stroke(&self, stroke: &StrokeEvent) {
        // Recording a stroke: the window has it, and nothing is typed.
        if !self.shared.recording.load(Ordering::SeqCst) {
            self.translate(stroke);
        }
    }
}

/// Hold-to-Move asks what one stroke writes (`search-engine.md` §9): the
/// highest dictionary that has it, without touching a modal dictionary's
/// state. Nothing moves while the window records strokes.
impl Motions for Translator {
    fn motion(&self, stroke: Stroke) -> plover_backend::motion::Motion {
        use plover_backend::motion::{motion, Motion};
        // Steno output off: the keys type as a keyboard does.
        if self.shared.recording.load(Ordering::SeqCst) || !self.shared.running.load(Ordering::SeqCst) {
            return Motion::None;
        }
        let engine = self.shared.engine.lock().unwrap();
        let Some(engine) = engine.as_ref() else { return Motion::None };
        let found = engine.dictionaries().entries().iter().filter(|e| e.enabled).find_map(|e| e.dictionary.peek_live(&[stroke]));
        match found {
            Some(text) if !text.eq_ignore_ascii_case(plover_backend::dictionary::DELETED) => motion(&text),
            // No dictionary overrides `*`: Plover's built-in undo stroke repeats.
            _ if stroke == plover_backend::translation::undo_stroke() => Motion::Repeat,
            _ => Motion::None,
        }
    }
}

/// See [`Translator::hold`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    Normal,
    Strokes,
    Keys,
}

impl Shared {
    fn not_loaded(&self) -> String {
        match self.status.lock().unwrap().state {
            LoadState::Loading => "Dictionaries are still loading.".to_owned(),
            _ => "No dictionaries are loaded.".to_owned(),
        }
    }

    /// Materializes enabled rule modules' search buffers on demand, off the
    /// engine lock so typing never stalls on the first search.
    fn prepare_rules(&self) -> Result<(), String> {
        let rules: Vec<String> = match self.engine.lock().unwrap().as_ref() {
            Some(engine) => engine
                .dictionaries()
                .entries()
                .iter()
                .filter(|e| e.enabled && e.dictionary.as_rule().is_some_and(|r| !r.has_table_edits()))
                .map(|e| e.source.clone())
                .collect(),
            None => return Err(self.not_loaded()),
        };
        rules.iter().for_each(|r| lapwing::prepare_search(r));
        Ok(())
    }

    /// Advanced Search's index, if it is up to date with the stack.
    fn fresh_index(&self) -> Option<Arc<search::Index>> {
        let cached = self.advanced.lock().unwrap();
        let revision = self.status.lock().unwrap().revision;
        cached.as_ref().filter(|(built, _)| *built == revision).map(|(_, index)| index.clone())
    }

    /// Brings Advanced Search's index from `revision - 1` to `revision`
    /// after an edit that changed only `outlines`. Anything else leaves it
    /// stale, to be built again by the next search.
    fn patch_index(&self, revision: u64, outlines: &[Outline]) {
        let mut cached = self.advanced.lock().unwrap();
        let Some((built, index)) = cached.as_mut().filter(|(built, _)| *built + 1 == revision) else { return };
        let claims: Vec<_> = {
            let engine = self.engine.lock().unwrap();
            let Some(engine) = engine.as_ref() else { return };
            outlines.iter().map(|o| search::Index::claim(engine.dictionaries(), o)).collect()
        };
        // Copied only if a search is reading it right now.
        let index = Arc::make_mut(index);
        for (outline, claim) in outlines.iter().zip(claims) {
            index.patch(outline, claim);
        }
        *built = revision;
    }

    fn listeners(&self) -> Vec<Arc<dyn TranslatorListener>> {
        self.listeners.read().unwrap().clone()
    }

    fn set_status(&self, change: impl FnOnce(&mut EngineStatus)) -> EngineStatus {
        let _in_order = self.telling.lock().unwrap();
        self.tell_status(change)
    }

    /// Key capture and the status follow output on/off as it is now, not as a
    /// caller left it: two switches at once end in agreement.
    fn follow_running(&self) -> EngineStatus {
        let _in_order = self.telling.lock().unwrap();
        let on = self.running.load(Ordering::SeqCst);
        self.sync_input(on);
        self.tell_status(|s| s.running = on)
    }

    /// The caller holds `telling`.
    fn tell_status(&self, change: impl FnOnce(&mut EngineStatus)) -> EngineStatus {
        let status = {
            let mut status = self.status.lock().unwrap();
            change(&mut status);
            status.clone()
        };
        for listener in self.listeners() {
            listener.status(&status);
        }
        status
    }

    fn sync_input(&self, on: bool) {
        let input = self.input.lock().unwrap().upgrade();
        if let Some(input) = input {
            if input.status().enabled != on {
                input.set_enabled(on);
            }
        }
    }

    fn stack(&self, theory: Theory) -> Vec<StackItem> {
        let store = self.store.lock().unwrap().clone();
        store.map(|s| s.stack(theory)).unwrap_or_else(|| theory.default_stack())
    }

    /// Loads one dictionary, with its edits on top (`backend::overlay`), and
    /// remembers what was wrong with it.
    fn load_one(&self, theory: Theory, folder: &Path, file: &str) -> Option<Box<dyn Dictionary>> {
        let (mut dictionary, problem) = theory.load_one(folder, file);
        // On a Mac, the files' word-editing and movement keys in the Mac
        // form, under the user's own edits (`search-engine.md` §7.1).
        if plover_backend::mac_keys::ON_MAC {
            if let Some(json) = dictionary.as_mut().and_then(|d| d.as_json_mut()) {
                plover_backend::mac_keys::to_mac(json);
            } else if let Some(modal) = dictionary.as_mut().and_then(|d| d.as_modal_mut()) {
                plover_backend::mac_keys::to_mac_modal(modal);
            }
        }
        let store = self.store.lock().unwrap().clone();
        let changes = store.map(|s| overlay::changes(&s.overlay().all(&crate::library::dict_id(theory, file)))).unwrap_or_default();
        let mut marks = HashMap::new();
        if !changes.is_empty() {
            // user.json is made by its first edit; with the overlay, that is a commit.
            if dictionary.is_none() && problem.is_none() && file == "user.json" {
                dictionary = Some(Box::new(JsonDictionary::empty(file)));
            }
            if let Some(dictionary) = dictionary.as_mut() {
                let notation = theory.notation();
                // What the file says, before the edits go on it.
                let edited: Vec<(Outline, Option<String>)> = changes.iter().filter_map(|c| Some((notation.parse(&c.key)?, c.value.clone()))).collect();
                let bases: Vec<Option<String>> = edited.iter().map(|(o, _)| dictionary.peek(o).map(|t| t.into_owned())).collect();
                overlay::apply(dictionary.as_mut(), &changes, notation);
                for ((outline, value), base) in edited.iter().zip(bases) {
                    // A rule module's base is what its (edited) tables write.
                    let base = dictionary.as_rule().map_or(base, |rule| rule.base(outline));
                    let Some(value) = value else { continue };
                    let mark = match base {
                        None => "added",
                        Some(base) if base == *value => continue,
                        Some(_) => "changed",
                    };
                    marks.insert(notation.write_outline(outline), mark);
                }
            }
        }
        self.marks.lock().unwrap().insert((theory, file.to_owned()), marks);
        let mut notes = self.notes.lock().unwrap();
        match problem {
            Some(p) => notes.insert(file.to_owned(), p.to_string()),
            None => notes.remove(file),
        };
        dictionary
    }

    /// The problems of the dictionaries that are on, in stack order.
    fn problems(&self, items: &[StackItem]) -> Vec<String> {
        let notes = self.notes.lock().unwrap();
        items.iter().filter(|i| i.enabled).filter_map(|i| notes.get(&i.file).cloned()).collect()
    }

    fn finish_failed(&self, generation: u64, error: String) {
        if self.generation.load(Ordering::SeqCst) == generation {
            self.set_status(|s| {
                s.state = LoadState::Failed;
                s.error = error;
            });
        }
    }

    fn orthography(&self) -> Arc<Orthography> {
        let mut cached = self.orthography.lock().unwrap();
        if let Some(o) = cached.as_ref() {
            return o.clone();
        }
        let mut orthography = Orthography::english();
        if let Some(folder) = &self.folder {
            // Without the word list, suffixes use Plover's rules only.
            let _ = orthography.load_word_list(&folder.join("american_english_words.txt"));
        }
        let orthography = Arc::new(orthography);
        *cached = Some(orthography.clone());
        orthography
    }

    fn translate(&self, event: &StrokeEvent) {
        let mut guard = self.engine.lock().unwrap();
        let Some(engine) = guard.as_mut() else { return };
        let was_running = engine.is_running();
        let muted = self.muted.load(Ordering::SeqCst);
        let events = engine.stroke_as(event.id, event.stroke);
        let undid = engine.undid().filter(|_| was_running).map(<[u64]>::to_vec);
        let english = engine
            .last_translation()
            .filter(|t| {
                undid.is_none()
                    && if event.id != 0 { t.made_by() == event.id } else { t.strokes.last() == Some(&event.stroke) }
            })
            .and_then(|t| t.english.clone());

        let mut translated = Translated { id: event.id, outline: event.stroke.to_outline(), tape: event.stroke.to_tape(), english, undid, output: Vec::new(), error: String::new(), running: was_running, muted };
        let mut commands = Vec::new();
        let mut changed = false;
        for e in events {
            match e {
                Event::Output(Output::Command(command)) => commands.push(command),
                // After a failed send the cursor is not where the engine
                // thinks: backspaces could delete the wrong text, so stop.
                Event::Output(_) if !translated.error.is_empty() => {}
                Event::Output(output) => {
                    // Sent while the engine is locked, so strokes stay in order.
                    match if muted { Ok(()) } else { (self.output)(&output) } {
                        Ok(()) => translated.output.push(output),
                        Err(error) => translated.error = error,
                    }
                }
                Event::OutputChanged(on) => {
                    self.running.store(on, Ordering::SeqCst);
                    changed = true;
                }
            }
        }
        if !translated.error.is_empty() {
            // Forget history so the next stroke or undo cannot backspace untyped text.
            engine.clear_history();
            translated.undid = None;
        }
        drop(guard);

        for listener in self.listeners() {
            listener.translated(&translated);
        }
        if changed {
            self.follow_running();
        }
        for command in &commands {
            for listener in self.listeners() {
                listener.command(command);
            }
        }
    }
}

/// Loads a theory; on the loader thread, or the caller's.
fn load(shared: &Shared, theory: Theory, generation: u64) {
    let Some(root) = shared.folder.clone() else {
        shared.finish_failed(generation, "No dictionaries folder found. Put the dictionaries in a dicts folder next to the app, or set PLOVERRS_DICTS.".into());
        return;
    };
    let started = Instant::now();
    let folder = root.join(theory.id());
    let orthography = shared.orthography();
    let _files = shared.files.lock().unwrap();
    if shared.generation.load(Ordering::SeqCst) != generation {
        return; // another theory was asked for meanwhile
    }
    let items = shared.stack(theory);
    shared.notes.lock().unwrap().clear();
    let mut stack = DictionaryStack::new();
    for item in items.iter().filter(|i| i.enabled) {
        if let Some(dictionary) = shared.load_one(theory, &folder, &item.file) {
            stack.push_from(item.file.clone(), dictionary);
        }
    }
    if shared.generation.load(Ordering::SeqCst) != generation {
        return;
    }
    let problems = shared.problems(&items);
    // An empty stack on purpose is fine; one where nothing loaded is not.
    if stack.entries().is_empty() && !problems.is_empty() {
        let error = format!("No {theory} dictionaries could be loaded from {}.", folder.display());
        shared.set_status(|s| {
            s.state = LoadState::Failed;
            s.error = error;
            s.problems = problems;
            s.dictionaries.clear();
            s.entries = 0;
        });
        return;
    }
    let (names, entries) = summary(&stack);
    let mut engine = Engine::new(theory, stack, orthography, EngineConfig::default());
    {
        // On/off and settings are read under the engine lock, the same lock
        // set_enabled and set_config change them under, so neither is lost.
        let mut slot = shared.engine.lock().unwrap();
        if shared.generation.load(Ordering::SeqCst) != generation {
            return;
        }
        engine.set_config(*shared.config.lock().unwrap());
        engine.set_running(shared.running.load(Ordering::SeqCst));
        *slot = Some(engine);
    }
    let load_ms = started.elapsed().as_millis() as u64;
    shared.set_status(|s| {
        s.state = LoadState::Ready;
        s.error.clear();
        s.problems = problems;
        s.dictionaries = names;
        s.entries = entries;
        s.load_ms = load_ms;
        s.revision += 1;
    });
}

/// The stack's names, and the entries in its JSON dictionaries.
fn summary(stack: &DictionaryStack) -> (Vec<String>, usize) {
    let names = stack.entries().iter().map(|e| e.dictionary.name().to_owned()).collect();
    (names, stack.entries().iter().filter_map(|e| e.dictionary.as_json()).map(|d| d.len()).sum())
}

/// Settings › Engine as an [`EngineConfig`].
pub fn engine_config(space_after: bool, start_attached: bool, start_capitalized: bool, undo_levels: usize) -> EngineConfig {
    EngineConfig {
        space_placement: if space_after { SpacePlacement::After } else { SpacePlacement::Before },
        start_attached,
        start_capitalized,
        undo_levels: undo_levels.max(1),
    }
}

/// The `dicts/` folder: `PLOVERRS_DICTS` if set, else in the app's own data
/// folder where there is one (`api::files::data_folder`), else the first `dicts`
/// folder (holding `plover/` or `lapwing/`) found going up from the app and
/// from the working folder, else `userdata/dicts`, where the stock packs
/// unpack (`git-history.md` §7.3): `PLOVERRS_USERDATA`'s, or one found going
/// up, or beside the `packs` folder.
pub fn find_dicts_folder() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("PLOVERRS_DICTS") {
        return Some(dir.into());
    }
    // Not searched then, or the app and its console would find two.
    if let Some(data) = plover_api::files::data_folder() {
        return Some(data.join("dicts"));
    }
    let starts = [std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)), std::env::current_dir().ok()];
    for start in starts.iter().flatten() {
        for dir in start.ancestors() {
            let candidate = dir.join("dicts");
            if candidate.join("plover").is_dir() || candidate.join("lapwing").is_dir() {
                return Some(candidate);
            }
        }
    }
    if let Some(dir) = std::env::var_os("PLOVERRS_USERDATA") {
        return Some(PathBuf::from(dir).join("dicts"));
    }
    for start in starts.into_iter().flatten() {
        for dir in start.ancestors() {
            if dir.join("userdata").join("dicts").is_dir() {
                return Some(dir.join("userdata").join("dicts"));
            }
        }
    }
    let packs = crate::stock::packs_folder()?;
    Some(packs.parent()?.join("userdata").join("dicts"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "retired: a stress or timing test, run when this changes"]
    fn switches_at_once_end_in_agreement() {
        let input = Arc::new(Input::new());
        let translator = Arc::new(Translator::with_output(None, Arc::new(|_: &Output| Ok(()))));
        translator.attach(&input);
        let switching: Vec<_> = (0..8)
            .map(|n| {
                let translator = translator.clone();
                std::thread::spawn(move || (0..500).for_each(|i| drop(translator.set_enabled((n + i) % 2 == 0))))
            })
            .collect();
        for thread in switching {
            thread.join().unwrap();
        }
        let running = translator.shared.running.load(Ordering::SeqCst);
        assert_eq!((translator.status().running, input.status().enabled), (running, running));
    }
}
