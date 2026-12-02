//! Accessibility, which typing and the keyboard machine need.
//!
//! The documented checks don't follow a change while the program runs:
//! `AXIsProcessTrusted` can stay true after the permission is taken away,
//! and the preflight can stay false after it is given. Whether a key tap can
//! be made does follow it (MacOS.md §5).

use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};

use super::cf::{Owned, Pool};
use super::ffi;

/// How to allow it, after what went wrong.
pub(super) const HOW: &str = "Allow Plover-life in System Settings, Privacy & Security, Accessibility \
(macOS 27 calls it Device Control and Data Access). Started from a terminal, it is the terminal app that needs allowing. \
Then press Reconnect or start again.";

static ASKED: AtomicBool = AtomicBool::new(false);

extern "C" fn pass(_proxy: ffi::CGEventTapProxy, _kind: u32, event: ffi::CGEventRef, _info: *mut c_void) -> ffi::CGEventRef {
    event
}

/// Whether a key tap can be made now. It is made at the tail and ended at once.
pub(super) fn can_tap() -> bool {
    let _pool = Pool::new();
    // SAFETY: the callback uses no info. The port is ours: it is invalidated,
    // then released once by `Owned`.
    unsafe {
        let port = ffi::CGEventTapCreate(
            ffi::kCGSessionEventTap,
            ffi::kCGTailAppendEventTap,
            ffi::kCGEventTapOptionDefault,
            1 << ffi::kCGEventKeyDown,
            pass,
            null_mut(),
        );
        let Some(port) = Owned::new(port) else { return false };
        ffi::CFMachPortInvalidate(port.get());
        true
    }
}

/// Whether typing would arrive. `CGEventPost` itself never says.
pub(super) fn can_post() -> bool {
    let _pool = Pool::new();
    // SAFETY: it takes nothing.
    let allowed = unsafe { ffi::CGPreflightPostEventAccess() };
    allowed || can_tap()
}

/// Shows macOS's own prompt, once for each run of the program.
pub(super) fn ask() {
    if ASKED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _pool = Pool::new();
    // SAFETY: one key and one value, both constants. The callbacks are
    // CoreFoundation's own, and the dictionary is released by `Owned`.
    unsafe {
        let (key, value) = (ffi::kAXTrustedCheckOptionPrompt, ffi::kCFBooleanTrue);
        let options = Owned::new(ffi::CFDictionaryCreate(
            std::ptr::null(),
            &key,
            &value,
            1,
            (&raw const ffi::kCFTypeDictionaryKeyCallBacks).cast(),
            (&raw const ffi::kCFTypeDictionaryValueCallBacks).cast(),
        ));
        if let Some(options) = options {
            ffi::AXIsProcessTrustedWithOptions(options.get());
        }
    }
}
