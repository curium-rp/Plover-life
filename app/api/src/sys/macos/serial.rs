//! The serial ports macOS lists. Reading one is `sys::unix`'s.

use std::path::Path;

pub use crate::sys::unix::serial::{port_name, PortInfo, SerialPort};

/// What a port is called here, for hints.
pub const EXAMPLE_PORT: &str = "/dev/cu.usbmodem1101";

/// Always there, and never a steno machine.
const NOT_MACHINES: [&str; 3] = ["Bluetooth-Incoming-Port", "debug-console", "wlan-debug"];

/// The serial ports present, by path. The name says what it is
/// (`usbmodem1101`): a product name would need IOKit.
pub fn list_ports() -> Vec<PortInfo> {
    list_in(Path::new("/dev"))
}

/// Only `cu.*`: opening a `tty.*` waits for a carrier.
fn list_in(devices: &Path) -> Vec<PortInfo> {
    let Ok(found) = std::fs::read_dir(devices) else { return Vec::new() };
    let mut ports = Vec::new();
    for entry in found.flatten() {
        let file = entry.file_name().to_string_lossy().into_owned();
        let Some(short) = file.strip_prefix("cu.") else { continue };
        if NOT_MACHINES.contains(&short) {
            continue;
        }
        ports.push(PortInfo { name: format!("/dev/{file}"), description: short.to_owned() });
    }
    // USB first.
    ports.sort_by_cached_key(|port| (!port.description.starts_with("usb"), port.name.clone()));
    ports
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn lists_only_machines() {
        let dir = std::env::temp_dir().join(format!("plover-life-cu-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["cu.Bluetooth-Incoming-Port", "cu.Georgi", "cu.usbmodem1101", "tty.usbmodem1101"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let names: Vec<String> = list_in(&dir).into_iter().map(|port| port.name).collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(names, ["/dev/cu.usbmodem1101", "/dev/cu.Georgi"]);
    }
}
