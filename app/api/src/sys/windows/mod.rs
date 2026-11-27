//! Windows: low-level keyboard hook, keystroke output, serial port, raw
//! HID, the file dialog, the console, a local pipe and random bytes, through the `windows` crate.

pub mod desktop;
pub mod files;
pub mod hid;
pub mod hook;
pub mod local;
pub mod output;
pub mod random;
pub mod serial;
pub mod terminal;

use std::io;

/// NUL-terminated UTF-16 for a Win32 string argument.
pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// UTF-16 up to the first NUL.
pub(crate) fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// A Win32 error as an `io::Error` (keeps the OS error code and message).
pub(crate) fn to_io(error: ::windows::core::Error) -> io::Error {
    let code = error.code().0 as u32;
    if code & 0xFFFF_0000 == 0x8007_0000 {
        io::Error::from_raw_os_error((code & 0xFFFF) as i32)
    } else {
        io::Error::other(error.message())
    }
}
