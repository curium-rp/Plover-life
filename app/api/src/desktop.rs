//! What a program with no window of its own needs from the desktop.

use std::time::Duration;

use crate::sys::desktop as os;

/// How to end a copy that doesn't answer, after "end plover-life".
pub use os::END_IT;

/// Whether there is a screen to open a window on.
pub fn has_screen() -> bool {
    os::has_screen()
}

/// A message box. Blocks until it is closed.
pub fn notice(text: &str) {
    os::notice(text);
}

/// The main thread's sleep in a program with no window. On macOS what the
/// system sends that thread arrives meanwhile.
pub fn wait(time: Duration) {
    os::wait(time);
}

/// Lets the program that is already running bring its window to the front.
/// Windows allows that only to the program the user just started.
pub fn let_others_take_focus() {
    os::let_others_take_focus();
}
