//! API: OS layer (keyboard output, input capture, serial/HID, platform hooks).
//! Platform-specific code goes behind `cfg(target_os = "...")` modules.
//!
//! Input machines live in [`machine`]: the keyboard (a low-level keyboard
//! hook), Gemini PR (serial) and Plover HID (raw HID). Each one reports the
//! board positions held, and the finished chord, to a [`machine::Sink`]. The
//! keymap that turns positions into steno keys is applied by the caller.
//!
//! [`output`] types the engine's output into the focused app.
//! [`files`] has the native file dialog, [`terminal`] the text terminal, and
//! [`local`] the link between the app and its console. [`desktop`] has the
//! message box. [`random`] has the OS's random bytes, for keys.

pub mod chord;
pub mod desktop;
pub mod files;
pub mod gemini;
pub mod hid;
pub mod keyboard;
pub mod local;
pub mod machine;
pub mod output;
pub mod random;
pub mod terminal;

mod sys;

pub use machine::{start, Connection, Machine, MachineConfig, MachineEvent, MachineKind, MachineState, Sink};
pub use sys::serial::{list_ports, port_name, PortInfo, EXAMPLE_PORT};
