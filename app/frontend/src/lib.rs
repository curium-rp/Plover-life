//! Frontend: UI-independent application logic (state, commands, view models).
//! Standard library only, beyond `backend` and `api`.

pub mod control;
pub mod extensions;
pub mod headless;
#[doc(hidden)]
pub mod hook;
pub mod input;
pub mod json;
pub mod library;
mod moves;
mod session_lock;
pub mod stock;
pub mod store;
pub mod translator;
pub mod typing;

pub use input::{Input, InputListener, InputStatus, LiveKeys, Motions, StrokeEvent};
pub use plover_api::{desktop, files, terminal, MachineConfig, MachineKind, EXAMPLE_PORT};
pub use library::Library;
pub use plover_api::output::prepare as prepare_typing;
pub use plover_backend::dictionary::Edit;
pub use plover_backend::json as reader;
pub use plover_backend::search::QueryMode;
pub use control::{Control, ControlListener, WindowState};
pub use session_lock::DataLock;
pub use store::{userdata_folder, Setting, Store};
pub use plover_backend::{EngineConfig, Keymap, Stroke, Theory};
pub use translator::{engine_config, find_dicts_folder, EngineStatus, Hold, LoadState, Translated, Translator, TranslatorListener};
