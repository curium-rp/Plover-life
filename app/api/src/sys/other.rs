//! Platforms without machine support yet (see Architecture.md
//! §11). Same API as the Windows module; everything reports "not supported".

pub mod desktop {
    pub const END_IT: &str = "with the system's task manager";

    pub fn has_screen() -> bool {
        true
    }

    pub fn notice(text: &str) {
        eprintln!("{text}");
    }

    pub fn let_others_take_focus() {}

    pub fn wait(time: std::time::Duration) {
        std::thread::sleep(time);
    }

    pub fn set_autostart(enabled: bool) -> Result<(), String> {
        if enabled {
            Err("Launch at OS startup is not supported on this system yet.".into())
        } else {
            Ok(())
        }
    }

    pub fn autostart_enabled() -> bool {
        false
    }
}

pub mod files {
    use std::path::{Path, PathBuf};

    pub fn path_key(path: &Path) -> String {
        path.to_string_lossy().to_lowercase()
    }

    pub fn data_folder() -> Option<PathBuf> {
        None
    }

    pub fn pick_dictionary(_owner: isize) -> Result<Option<PathBuf>, String> {
        Err("The file dialog is not supported on this system yet.".into())
    }

    pub fn reveal(_path: &Path) -> Result<(), String> {
        Err("Opening the file manager is not supported on this system yet.".into())
    }
}

pub mod serial {
    use std::io;

    pub const EXAMPLE_PORT: &str = "/dev/cu.usbmodem1";

    pub fn port_name(typed: &str) -> String {
        typed.trim().to_owned()
    }

    #[derive(Clone, PartialEq, Eq, Debug)]
    pub struct PortInfo {
        pub name: String,
        pub description: String,
    }

    pub struct SerialPort;

    impl SerialPort {
        pub fn open(_name: &str, _baud: u32) -> io::Result<SerialPort> {
            Err(io::Error::new(io::ErrorKind::Unsupported, "serial ports are not supported on this system yet"))
        }
        pub fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
            Err(io::ErrorKind::Unsupported.into())
        }
    }

    pub fn list_ports() -> Vec<PortInfo> {
        Vec::new()
    }
}

pub mod hid {
    use std::io;

    pub use crate::sys::HidDeviceInfo;

    pub fn available() -> Result<(), String> {
        Err("Plover HID is not supported on this system yet.".into())
    }

    pub fn scan() -> Vec<HidDeviceInfo> {
        Vec::new()
    }

    pub struct HidDevice;

    impl HidDevice {
        pub fn open(_path: &str) -> io::Result<HidDevice> {
            Err(io::ErrorKind::Unsupported.into())
        }
        pub fn read(&mut self, _out: &mut [u8], _timeout_ms: u32) -> io::Result<usize> {
            Err(io::ErrorKind::Unsupported.into())
        }
    }
}

pub mod hook {
    use crate::keyboard::KeyboardState;
    use crate::machine::{MachineEvent, Sink};

    pub struct Hook;

    impl Hook {
        pub fn start(_state: KeyboardState, _sink: Sink) -> Result<Hook, String> {
            Err("The keyboard machine is not supported on this system yet.".into())
        }
        pub fn stop(self) {}
    }

    pub fn with_state(_f: impl FnOnce(&mut KeyboardState, &mut Vec<MachineEvent>)) {}
}

pub mod random {
    pub fn fill(_buffer: &mut [u8]) -> Result<(), String> {
        Err("Random keys are not supported on this system yet.".into())
    }
}

pub mod local {
    use std::io;
    use std::time::Instant;

    pub struct Server;
    pub struct Pipe;

    impl Pipe {
        pub fn wait_until(&mut self, _until: Instant) {}
        pub fn read(&self, _buffer: &mut [u8]) -> io::Result<usize> {
            Err(io::ErrorKind::Unsupported.into())
        }
        pub fn write(&self, _bytes: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::Unsupported.into())
        }
    }

    impl Server {
        pub fn bind(_name: &str) -> Result<Server, String> {
            Err("Remote control is not supported on this system yet.".into())
        }
        pub fn accept(&mut self) -> Result<Pipe, String> {
            Err("Not supported on this system yet.".into())
        }
    }

    pub fn connect(_name: &str, _until: Instant, _stop: fn() -> bool) -> Result<Option<Pipe>, String> {
        Ok(None)
    }
}

pub mod terminal {
    use crate::terminal::Key;

    pub struct Terminal;

    impl Terminal {
        pub fn open() -> Result<Terminal, String> {
            Err("The console screen is not supported on this system yet. Give a command instead.".into())
        }
        pub fn size(&self) -> (usize, usize) {
            (80, 24)
        }
        pub fn read(&mut self, _wait: std::time::Duration) -> Result<Vec<Key>, String> {
            Err("Not supported on this system yet.".into())
        }
        pub fn write(&mut self, _text: &str) -> Result<(), String> {
            Err("Not supported on this system yet.".into())
        }
    }

    pub fn ensure_console() -> bool {
        false
    }

    pub struct Running;

    impl Running {
        pub fn open() -> Result<Running, String> {
            Err("Steno with no window is not supported on this system yet.".into())
        }
        pub fn stop_asked(&self) -> bool {
            false
        }
        pub fn discard_typed(&self) {}
    }

    pub fn interrupted() -> bool {
        false
    }

    pub fn detach() -> bool {
        false
    }

    pub fn spawn_detached(_args: &[&str]) -> bool {
        false
    }
}

pub mod output {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Event {
        Key(u16, bool),
        Char(u16, bool),
    }

    pub fn prepare() {}

    pub fn key_code(_name: &str) -> Option<u16> {
        None
    }

    pub fn send(_events: &[Event]) -> Result<(), String> {
        Err("Typing output is not supported on this system yet.".into())
    }
}
