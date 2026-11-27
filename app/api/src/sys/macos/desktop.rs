//! The message box, the screen, and the main thread's run loop.

use std::ptr::null;
use std::time::{Duration, Instant};

use super::cf::{self, Owned};
use super::ffi;

/// How to end a copy that doesn't answer.
pub const END_IT: &str = "with Activity Monitor";

/// Over ssh there is none.
pub fn has_screen() -> bool {
    // SAFETY: it takes nothing, and the dictionary is ours to release.
    unsafe { Owned::new(ffi::CGSessionCopyCurrentDictionary()) }.is_some()
}

pub fn notice(text: &str) {
    if let (Some(title), Some(message)) = (cf::string("Plover-life"), cf::string(text)) {
        let mut answer = 0;
        // SAFETY: both strings and `answer` outlive the call. NULL is allowed
        // for the rest.
        let shown = unsafe {
            ffi::CFUserNotificationDisplayAlert(
                0.0, // until it is closed
                ffi::kCFUserNotificationNoteAlertLevel,
                null(),
                null(),
                null(),
                title.get(),
                message.get(),
                null(),
                null(),
                null(),
                &mut answer,
            )
        };
        if shown == 0 {
            return;
        }
    }
    eprintln!("{text}");
}

/// Nothing here holds another program's window back.
pub fn let_others_take_focus() {}

/// The main thread's run loop turns meanwhile: that is how a change of
/// keyboard layout arrives in a program with no window.
pub fn wait(time: Duration) {
    let until = Instant::now() + time;
    // SAFETY: it runs the caller's own loop, in a mode that is a constant.
    let ended = unsafe { ffi::CFRunLoopRunInMode(ffi::kCFRunLoopDefaultMode, time.as_secs_f64(), 0) };
    if ended == ffi::kCFRunLoopRunFinished {
        // With nothing to wait for it returns at once.
        std::thread::sleep(until.saturating_duration_since(Instant::now()));
    }
}
