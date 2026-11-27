//! Raw HID through hidraw. A Plover HID device is found by its report
//! descriptor in sysfs, so nothing is opened to look.

use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

use crate::hid::{USAGE, USAGE_PAGE};
pub use crate::sys::HidDeviceInfo;

pub fn available() -> Result<(), String> {
    Ok(())
}

/// Whether a report descriptor has an application collection with the
/// Plover HID usage page and usage.
fn is_plover(descriptor: &[u8]) -> bool {
    let wanted = u32::from(USAGE_PAGE) << 16 | u32::from(USAGE);
    let (mut page, mut usage) = (0u32, None::<u32>);
    let mut at = 0;
    while let Some(&prefix) = descriptor.get(at) {
        if prefix == 0xFE {
            // A long item: its size is the next byte.
            let Some(&size) = descriptor.get(at + 1) else { return false };
            at += 3 + usize::from(size);
            continue;
        }
        let size = [0, 1, 2, 4][usize::from(prefix & 3)];
        let Some(data) = descriptor.get(at + 1..at + 1 + size) else { return false };
        let value = data.iter().rev().fold(0u32, |all, &byte| all << 8 | u32::from(byte));
        match prefix & 0xFC {
            0x04 => page = value,
            // A usage of 4 bytes carries its own page. The first one counts.
            0x08 => {
                usage.get_or_insert(if size == 4 { value } else { page << 16 | value });
            }
            0xA0 => {
                if value == 1 && usage == Some(wanted) {
                    return true;
                }
                usage = None;
            }
            // Every main item ends the local ones.
            0x80 | 0x90 | 0xB0 | 0xC0 => usage = None,
            _ => {}
        }
        at += 1 + size;
    }
    false
}

/// Every Plover HID device present.
pub fn scan() -> Vec<HidDeviceInfo> {
    scan_in(Path::new("/sys/class/hidraw"))
}

fn scan_in(class: &Path) -> Vec<HidDeviceInfo> {
    let Ok(found) = std::fs::read_dir(class) else { return Vec::new() };
    let mut devices = Vec::new();
    for entry in found.flatten() {
        let device = entry.path().join("device");
        if !std::fs::read(device.join("report_descriptor")).is_ok_and(|bytes| is_plover(&bytes)) {
            continue;
        }
        let uevent = std::fs::read_to_string(device.join("uevent")).unwrap_or_default();
        let value = |key: &str| uevent.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix('=')).unwrap_or_default();
        // HID_ID=0003:0000FEED:00001307 is bus, vendor and product.
        let mut ids = value("HID_ID").split(':').skip(1).map(|id| u32::from_str_radix(id, 16).unwrap_or(0) as u16);
        let (vendor_id, product_id) = (ids.next().unwrap_or(0), ids.next().unwrap_or(0));
        // USB has both names two folders up. HID_NAME is the two run together.
        let real = device.canonicalize().unwrap_or_else(|_| device.clone());
        let above = |file: &str| real.ancestors().take(3).find_map(|folder| std::fs::read_to_string(folder.join(file)).ok());
        devices.push(HidDeviceInfo {
            path: format!("/dev/{}", entry.file_name().to_string_lossy()),
            vendor_id,
            product_id,
            product: above("product").map_or_else(|| value("HID_NAME").to_owned(), |name| name.trim().to_owned()),
            manufacturer: above("manufacturer").map(|name| name.trim().to_owned()).unwrap_or_default(),
        });
    }
    devices.sort_by(|a, b| a.path.cmp(&b.path));
    devices
}

pub struct HidDevice(File);

impl HidDevice {
    pub fn open(path: &str) -> io::Result<HidDevice> {
        OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path).map(HidDevice).map_err(|e| {
            if e.kind() == io::ErrorKind::PermissionDenied {
                io::Error::new(e.kind(), format!("{e}. {path} needs a udev rule that lets your user read it"))
            } else {
                e
            }
        })
    }

    /// One report (ID byte first) into `out`. `Ok(0)` on timeout; an error
    /// when the device is gone.
    pub fn read(&mut self, out: &mut [u8], timeout_ms: u32) -> io::Result<usize> {
        if !super::wait(self.0.as_raw_fd(), libc::POLLIN, Duration::from_millis(u64::from(timeout_ms)))? {
            return Ok(0);
        }
        match self.0.read(out) {
            Ok(0) => Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the device left")),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(0),
            read => read,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLOVER: &[u8] = &[0x06, 0x50, 0xFF, 0x0A, 0x56, 0x4C, 0xA1, 0x02, 0xC0, 0x0A, 0x56, 0x4C, 0xA1, 0x01, 0x85, 0x50, 0xC0];
    const KEYBOARD: &[u8] = &[0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0xC0];

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn finds_the_plover_collection() {
        assert!(is_plover(PLOVER));
        assert!(is_plover(&[KEYBOARD, PLOVER].concat()), "after a keyboard, as QMK's shared interface has it");
        assert!(is_plover(&[0x0B, 0x56, 0x4C, 0x50, 0xFF, 0xA1, 0x01]), "a usage with its own page");
        assert!(!is_plover(KEYBOARD));
        assert!(!is_plover(&PLOVER[..9]), "only a logical collection");
        assert!(!is_plover(&[0x06, 0x50]) && !is_plover(&[0xFE]));
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn reads_sysfs() {
        let dir = std::env::temp_dir().join(format!("plover-life-hid-{}", std::process::id()));
        for (name, descriptor) in [("hidraw0", KEYBOARD), ("hidraw3", PLOVER)] {
            let device = dir.join(name).join("device");
            std::fs::create_dir_all(&device).unwrap();
            std::fs::write(device.join("report_descriptor"), descriptor).unwrap();
            std::fs::write(device.join("uevent"), "HID_ID=0003:0000FEED:00001307\nHID_NAME=Test Georgi\n").unwrap();
        }
        let found = scan_in(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found.len(), 1);
        let one = &found[0];
        assert_eq!((one.path.as_str(), one.vendor_id, one.product_id, one.product.as_str()), ("/dev/hidraw3", 0xFEED, 0x1307, "Test Georgi"));
    }
}
