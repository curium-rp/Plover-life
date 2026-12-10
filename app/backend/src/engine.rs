//! The engine: one theory's dictionaries, the translator and the formatter,
//! plus Plover's output switch (suspend / resume).
//!
//! Feed it strokes; it returns what to send to the OS. While output is off
//! it still translates (on a separate history, as Plover does) so that
//! `{PLOVER:RESUME}` and `{PLOVER:TOGGLE}` keep working.

use std::sync::Arc;

use crate::dictionary::DictionaryStack;
use crate::formatting::{Output, SpacePlacement};
use crate::orthography::Orthography;
use crate::stroke::Stroke;
use crate::theory::Theory;
use crate::translation::{State, Translator};

/// Plover's output settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineConfig {
    pub space_placement: SpacePlacement,
    pub start_attached: bool,
    pub start_capitalized: bool,
    /// How many strokes stay undoable.
    pub undo_levels: usize,
}

impl Default for EngineConfig {
    fn default() -> Self {
        EngineConfig { space_placement: SpacePlacement::Before, start_attached: false, start_capitalized: false, undo_levels: 100 }
    }
}

/// What a stroke asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Send to the OS: text, backspaces or a key combo. Commands that the
    /// engine does not handle itself (`LOOKUP`, `ADD_TRANSLATION`, `FOCUS`,
    /// `CONFIGURE`, `QUIT`, `SUGGESTIONS`, `SET_CONFIG`...) come as
    /// [`Output::Command`] for the app.
    Output(Output),
    /// Output was turned on or off by a command.
    OutputChanged(bool),
}

pub struct Engine {
    theory: Theory,
    translator: Translator,
    running: bool,
    /// The history kept while output is off.
    saved_state: State,
    /// Formatter's `last_output_spaces_after` saved alongside `saved_state`.
    saved_spaces_after: bool,
    /// Reusable scratch buffer for `Translator::translate_as_into`.
    scratch: Vec<Output>,
}

impl Engine {
    pub fn new(theory: Theory, dictionaries: DictionaryStack, orthography: Arc<Orthography>, config: EngineConfig) -> Engine {
        let translator = Translator::new(dictionaries, orthography, theory.notation());
        let mut engine = Engine {
            theory,
            translator,
            running: true,
            saved_state: State::default(),
            saved_spaces_after: false,
            scratch: Vec::new(),
        };
        engine.set_config(config);
        engine
    }

    pub fn theory(&self) -> Theory {
        self.theory
    }

    pub fn set_config(&mut self, config: EngineConfig) {
        let f = &mut self.translator.formatter;
        f.space_placement = config.space_placement;
        f.start_attached = config.start_attached;
        f.start_capitalized = config.start_capitalized;
        self.translator.set_min_undo_length(config.undo_levels.max(1));
    }

    /// Switches theory and dictionaries. The history is cleared.
    pub fn set_theory(&mut self, theory: Theory, dictionaries: DictionaryStack) {
        self.theory = theory;
        self.translator.dictionary = dictionaries;
        self.translator.notation = theory.notation();
        self.translator.clear_state();
        self.saved_state = State::default();
        self.saved_spaces_after = false;
    }

    pub fn dictionaries(&self) -> &DictionaryStack {
        &self.translator.dictionary
    }

    pub fn dictionaries_mut(&mut self) -> &mut DictionaryStack {
        &mut self.translator.dictionary
    }

    /// The newest translation in the history (what the last stroke wrote,
    /// or the stroke it joined).
    pub fn last_translation(&self) -> Option<&crate::translation::Translation> {
        self.translator.state().translations().last()
    }

    /// The strokes the last one took back if it was an undo, else `None`.
    pub fn undid(&self) -> Option<&[u64]> {
        self.translator.undid()
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Turns output on or off. Returns false if it already was.
    pub fn set_running(&mut self, on: bool) -> bool {
        if on == self.running {
            return false;
        }
        self.running = on;
        // Plover keeps the running history aside while output is off.
        let current = std::mem::take(&mut self.saved_state);
        let previous = self.translator.state().clone();
        self.translator.set_state(current);
        self.saved_state = previous;
        let current_sa = self.saved_spaces_after;
        self.saved_spaces_after = self.translator.formatter.last_output_spaces_after();
        self.translator.formatter.set_last_output_spaces_after(current_sa);
        if !on {
            self.translator.clear_state();
            self.translator.dictionary.reset();
        }
        true
    }

    /// Forgets the history, so the next stroke starts fresh (no undo, no
    /// joining with what was written before).
    pub fn clear_history(&mut self) {
        self.translator.clear_state();
        self.saved_state = State::default();
        self.translator.dictionary.reset();
    }

    /// Translates one stroke.
    pub fn stroke(&mut self, stroke: Stroke) -> Vec<Event> {
        self.stroke_as(0, stroke)
    }

    /// The same, for a stroke the caller numbers ([`undid`](Self::undid)).
    pub fn stroke_as(&mut self, id: u64, stroke: Stroke) -> Vec<Event> {
        let mut buf = std::mem::take(&mut self.scratch);
        self.translator.translate_as_into(id, stroke, &mut buf);
        let mut events = Vec::with_capacity(buf.len());
        let mut suspended_with_unsent = false;
        let mut turned_off = false;
        for output in buf.drain(..) {
            match output {
                Output::Command(command) => {
                    let was_running = self.running;
                    self.command(command, &mut events);
                    if was_running && !self.running {
                        turned_off = true;
                    }
                }
                other if self.running => events.push(Event::Output(other)),
                _ => {
                    if turned_off {
                        suspended_with_unsent = true;
                    }
                }
            }
        }
        self.scratch = buf;
        // If a stroke like "{PLOVER:SUSPEND}hello" turned output off and its
        // trailing text was suppressed, drop the unsent actions after the
        // command from saved_state so a later undo will not delete untyped text.
        if suspended_with_unsent
            && let Some(last) = self.saved_state.translations_mut().last_mut()
            && let Some(pos) = last.formatting.iter().position(|a| {
                a.data()
                    .command
                    .as_deref()
                    .and_then(|c| c.split(':').next())
                    .is_some_and(|n| n.eq_ignore_ascii_case("suspend") || n.eq_ignore_ascii_case("toggle"))
            })
        {
            last.formatting.truncate(pos + 1);
        }
        events
    }

    fn command(&mut self, command: String, events: &mut Vec<Event>) {
        let name = command.split(':').next().unwrap_or("").to_lowercase();
        let changed = match name.as_str() {
            "resume" => Some(true),
            "toggle" => Some(!self.running),
            "suspend" if self.running => Some(false),
            _ => None,
        };
        if let Some(on) = changed {
            if self.set_running(on) {
                events.push(Event::OutputChanged(on));
            }
            return;
        }
        // Other commands need output on, except quitting.
        if self.running || name == "quit" {
            events.push(Event::Output(Output::Command(command)));
        }
    }
}
