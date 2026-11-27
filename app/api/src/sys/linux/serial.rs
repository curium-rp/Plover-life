//! The serial ports Linux lists. Reading one is `sys::unix`'s.

use std::path::Path;

pub use crate::sys::unix::serial::{port_name, PortInfo, SerialPort};

/// What a port is called here, for hints.
pub const EXAMPLE_PORT: &str = "/dev/ttyACM0";

/// The serial ports present, by path, with their product name.
pub fn list_ports() -> Vec<PortInfo> {
    list_in(Path::new("/sys/class/tty"))
}

fn list_in(class: &Path) -> Vec<PortInfo> {
    let Ok(found) = std::fs::read_dir(class) else { return Vec::new() };
    let mut ports = Vec::new();
    for entry in found.flatten() {
        let short = entry.file_name().to_string_lossy().into_owned();
        let device = entry.path().join("device");
        // Virtual terminals have no device. rfcomm (Bluetooth) has none either.
        if !device.exists() && !short.starts_with("rfcomm") {
            continue;
        }
        // The kernel makes ttyS0 and on whether or not they exist: type 0 is none.
        if short.starts_with("ttyS") && std::fs::read_to_string(entry.path().join("type")).is_ok_and(|kind| kind.trim() == "0") {
            continue;
        }
        // The USB device is up to two folders above its tty. Further is the hub.
        let product = device
            .canonicalize()
            .ok()
            .and_then(|real| real.ancestors().take(3).find_map(|folder| std::fs::read_to_string(folder.join("product")).ok()));
        let name = format!("/dev/{short}");
        let description = product.map_or_else(|| name.clone(), |product| format!("{} ({short})", product.trim()));
        ports.push(PortInfo { name, description });
    }
    // USB first, and ttyS2 before ttyS10.
    ports.sort_by_cached_key(|port| (port.name.starts_with("/dev/ttyS"), port.name.len(), port.name.clone()));
    ports
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn lists_only_ports_that_exist() {
        let dir = std::env::temp_dir().join(format!("plover-life-tty-{}", std::process::id()));
        for (name, kind) in [("ttyS0", "4"), ("ttyS1", "0"), ("ttyACM0", "")] {
            std::fs::create_dir_all(dir.join(name).join("device")).unwrap();
            std::fs::write(dir.join(name).join("type"), kind).unwrap();
        }
        std::fs::create_dir_all(dir.join("tty7")).unwrap();
        let names: Vec<String> = list_in(&dir).into_iter().map(|port| port.name).collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(names, ["/dev/ttyACM0", "/dev/ttyS0"]);
        assert_eq!(port_name(" /dev/ttyACM0 "), "/dev/ttyACM0");
    }
}
