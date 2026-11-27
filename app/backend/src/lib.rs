//! Backend: core stenography engine (strokes, dictionaries, translation)
//! and storage. Standard library only, except SQLite for `settings` and `overlay`.

pub mod databases;
pub mod dictionary;
pub mod engine;
pub mod extensions;
pub mod formatting;
pub mod json;
pub mod key_combo;
pub mod keymap;
pub mod labels;
pub mod lapwing;
pub mod mac_keys;
pub mod motion;
pub mod orthography;
pub mod overlay;
pub mod pack;
pub mod pyread;
pub mod regex;
pub mod search;
pub mod settings;
pub mod stroke;
pub mod theory;
pub mod translation;

pub use engine::{Engine, EngineConfig, Event};
pub use formatting::Output;
pub use dictionary::{Dictionary, DictionaryStack, JsonDictionary, ModalDictionary, Notation, Outline};
pub use keymap::{Keymap, Pos, PosSet};
pub use stroke::Stroke;
pub use theory::{StackItem, Theory};
