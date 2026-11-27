//! The message box, and handing over the focus.

use windows::core::PCWSTR;
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, MessageBoxW, ASFW_ANY, MB_ICONINFORMATION, MB_SETFOREGROUND};

use super::wide;

/// How to end a copy that doesn't answer.
pub const END_IT: &str = "in Task Manager";

pub fn has_screen() -> bool {
    true
}

pub fn notice(text: &str) {
    let (text, title) = (wide(text), wide("Plover-life"));
    // SAFETY: both strings are NUL-terminated and live through the call.
    unsafe {
        MessageBoxW(None, PCWSTR(text.as_ptr()), PCWSTR(title.as_ptr()), MB_ICONINFORMATION | MB_SETFOREGROUND);
    }
}

pub fn let_others_take_focus() {
    // SAFETY: it takes no pointers.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

pub fn wait(time: std::time::Duration) {
    std::thread::sleep(time);
}
