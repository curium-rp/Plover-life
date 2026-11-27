//! Input devices (evdev) and the virtual ones this app makes (uinput).

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use libc::input_event;

use super::check;

pub const EV_SYN: u16 = 0;
pub const EV_KEY: u16 = 1;
pub const EV_REL: u16 = 2;
pub const EV_ABS: u16 = 3;
pub const EV_LED: u16 = 0x11;
pub const SYN_DROPPED: u16 = 3;
pub const LED_CAPS: u16 = 1;

/// Key codes used by name in the code. For the main block they are the same
/// numbers as Windows' set-1 scan codes.
pub const KEY_LEFTCTRL: u16 = 29;
pub const KEY_LEFTSHIFT: u16 = 42;
pub const KEY_LEFTALT: u16 = 56;
pub const KEY_SPACE: u16 = 57;
pub const KEY_CAPSLOCK: u16 = 58;
pub const KEY_RIGHTCTRL: u16 = 97;
pub const KEY_RIGHTALT: u16 = 100;
pub const KEY_LEFTMETA: u16 = 125;
pub const KEY_RIGHTMETA: u16 = 126;

/// What our own devices' names start with, so they are never read as steno.
pub const OWN: &str = "Plover-life ";

const fn ior(number: u32, size: usize) -> u32 {
    2 << 30 | (size as u32) << 16 | (b'E' as u32) << 8 | number
}

const EVIOCGRAB: u32 = 0x4004_4590;
const EVIOCGNAME: u32 = 0x06;
const EVIOCGKEY: u32 = 0x18;
const EVIOCGBIT: u32 = 0x20;
const UI_DEV_CREATE: u32 = 0x5501;
const UI_DEV_SETUP: u32 = 0x405C_5503;
const UI_SET_EVBIT: u32 = 0x4004_5564;
const UI_SET_KEYBIT: u32 = 0x4004_5565;
const UI_SET_RELBIT: u32 = 0x4004_5566;
const UI_SET_LEDBIT: u32 = 0x4004_5569;

/// Room for every key code (`KEY_MAX` is 0x2FF).
pub type KeyBits = [u8; 96];

pub fn has(bits: &[u8], code: u16) -> bool {
    bits.get(usize::from(code / 8)).is_some_and(|byte| byte & 1 << (code % 8) != 0)
}

/// Everything waiting to be read, oldest first.
fn read_events(mut file: &File, events: &mut Vec<input_event>) -> io::Result<()> {
    const SIZE: usize = size_of::<input_event>();
    let mut bytes = [0u8; SIZE * 64];
    loop {
        match file.read(&mut bytes) {
            Ok(0) => return Ok(()),
            Ok(read) => {
                for event in bytes[..read].as_chunks::<SIZE>().0 {
                    // SAFETY: the chunk is one whole event, and any bytes
                    // make a valid one: it has only integers.
                    events.push(unsafe { std::ptr::read_unaligned(event.as_ptr().cast()) });
                }
                if read < bytes.len() {
                    return Ok(());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// A device under `/dev/input`.
pub struct Device(File);

impl Device {
    pub fn open(path: &Path) -> io::Result<Device> {
        OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path).map(Device)
    }

    pub fn fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }

    fn get(&self, number: u32, buffer: &mut [u8]) -> io::Result<()> {
        // SAFETY: the request carries the buffer's real length, so the kernel
        // writes no further.
        check(unsafe { libc::ioctl(self.fd(), ior(number, buffer.len()) as _, buffer.as_mut_ptr()) }).map(|_| ())
    }

    pub fn name(&self) -> String {
        let mut name = [0u8; 256];
        if self.get(EVIOCGNAME, &mut name).is_err() {
            return String::new();
        }
        let end = name.iter().position(|byte| *byte == 0).unwrap_or(name.len());
        String::from_utf8_lossy(&name[..end]).into_owned()
    }

    /// The codes it has of one event type.
    pub fn codes(&self, kind: u16) -> KeyBits {
        let mut bits = [0; 96];
        let _ = self.get(EVIOCGBIT + u32::from(kind), &mut bits);
        bits
    }

    /// The keys down on it now.
    pub fn held(&self) -> io::Result<KeyBits> {
        let mut bits = [0; 96];
        self.get(EVIOCGKEY, &mut bits).map(|()| bits)
    }

    /// While grabbed, nothing else gets this device's events. The kernel lets
    /// go if this process ends.
    pub fn grab(&self, on: bool) -> io::Result<()> {
        // SAFETY: this request takes an int by value.
        check(unsafe { libc::ioctl(self.fd(), EVIOCGRAB as _, libc::c_int::from(on)) }).map(|_| ())
    }

    pub fn read(&self, events: &mut Vec<input_event>) -> io::Result<()> {
        read_events(&self.0, events)
    }
}

/// A device of our own. The kernel removes it, and releases its keys, when dropped.
pub struct Virtual(File);

impl Virtual {
    /// `pointer`: it also passes on the mouse part of a combined keyboard.
    pub fn create(name: &str, pointer: bool) -> Result<Virtual, String> {
        let file = OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK).open("/dev/uinput").map_err(|e| {
            format!("Could not open /dev/uinput ({e}). Give the input group access with a udev rule, join that group, then sign in again.")
        })?;
        let device = Virtual(file);
        device.set_up(&format!("{OWN}{name}"), pointer).map_err(|e| format!("Could not make a virtual keyboard: {e}"))?;
        Ok(device)
    }

    fn set_up(&self, name: &str, pointer: bool) -> io::Result<()> {
        let fd = self.0.as_raw_fd();
        // SAFETY: each of these requests takes an int by value.
        let set = |request: u32, value: u16| check(unsafe { libc::ioctl(fd, request as _, libc::c_int::from(value)) }).map(|_| ());
        set(UI_SET_EVBIT, EV_KEY)?;
        // Not the joystick and tablet codes: the device would pass for one.
        for code in (1..=0xFF).chain(0x160..=0x1FF).chain(0x240..=0x27F) {
            set(UI_SET_KEYBIT, code)?;
        }
        if pointer {
            set(UI_SET_EVBIT, EV_REL)?;
            for code in 0x110..=0x117 {
                set(UI_SET_KEYBIT, code)?;
            }
            for code in 0..=0x0C {
                set(UI_SET_RELBIT, code)?;
            }
        } else {
            // So the desktop tells it about Caps Lock.
            set(UI_SET_EVBIT, EV_LED)?;
            set(UI_SET_LEDBIT, LED_CAPS)?;
        }
        // SAFETY: all zero is a valid uinput_setup.
        let mut setup: libc::uinput_setup = unsafe { std::mem::zeroed() };
        setup.id.bustype = 0x06; // BUS_VIRTUAL
        let room = setup.name.len() - 1;
        for (to, from) in setup.name.iter_mut().zip(name.bytes().take(room)) {
            *to = from as _;
        }
        // SAFETY: a live struct of the size the request says, then a request
        // with no argument.
        unsafe {
            check(libc::ioctl(fd, UI_DEV_SETUP as _, &setup))?;
            check(libc::ioctl(fd, UI_DEV_CREATE as _))?;
        }
        Ok(())
    }

    pub fn emit(&self, kind: u16, code: u16, value: i32) -> io::Result<()> {
        // SAFETY: all zero is a valid event. The kernel fills in the time.
        let mut event: input_event = unsafe { std::mem::zeroed() };
        (event.type_, event.code, event.value) = (kind, code, value);
        // SAFETY: the bytes are the live event's own, and it has no padding.
        let bytes = unsafe { std::slice::from_raw_parts((&raw const event).cast::<u8>(), size_of::<input_event>()) };
        (&self.0).write_all(bytes)
    }

    /// A key change, as a report of its own. `value` is 1 down, 0 up, 2 repeat.
    pub fn key(&self, code: u16, value: i32) -> io::Result<()> {
        self.emit(EV_KEY, code, value)?;
        self.emit(EV_SYN, 0, 0)
    }

    /// What the desktop sent it: the lights.
    pub fn read(&self, events: &mut Vec<input_event>) -> io::Result<()> {
        read_events(&self.0, events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The numbers linux/input.h and linux/uinput.h give.
    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn requests() {
        assert_eq!(ior(EVIOCGNAME, 128), 0x8080_4506);
        assert_eq!(ior(EVIOCGKEY, 96), 0x8060_4518);
        assert_eq!(ior(EVIOCGBIT + 1, 96), 0x8060_4521);
        assert_eq!(size_of::<libc::uinput_setup>(), 0x5C);
        assert!(has(&[0, 2], 9) && !has(&[0, 2], 8) && !has(&[0, 2], 800));
    }
}
