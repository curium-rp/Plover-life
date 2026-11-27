//! OS access for the machines. Each platform has the same small safe API;
//! nothing outside `api` sees an OS type.

/// A Plover HID device found by a scan.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct HidDeviceInfo {
    /// OS device path; also the device's id while it is plugged in.
    pub path: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub product: String,
    pub manufacturer: String,
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::{desktop, files, hid, hook, local, output, random, serial, terminal};

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod unix;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use self::unix::random;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use self::linux as host;
#[cfg(target_os = "linux")]
pub use self::linux::{desktop, files, hid, hook, local, output, serial, terminal};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use self::macos as host;
#[cfg(target_os = "macos")]
pub use self::macos::{desktop, files, hid, hook, local, output, serial, terminal};

// macOS's rules that call nothing, so their tests run on every system.
#[cfg(all(test, not(target_os = "macos")))]
#[allow(dead_code)]
#[path = "macos/keys.rs"]
mod macos_keys;

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod other;
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub use self::other::{desktop, files, hid, hook, local, output, random, serial, terminal};
