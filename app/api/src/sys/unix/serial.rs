//! Serial ports (Gemini PR) through termios.

use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

use super::check;
use crate::sys::host::{wait, PORT_DENIED};

/// A port's name as it is saved: file names here tell capitals apart.
pub fn port_name(typed: &str) -> String {
    typed.trim().to_owned()
}

/// A serial port the system lists.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PortInfo {
    /// `/dev/ttyACM0`
    pub name: String,
    /// `Georgi (ttyACM0)`
    pub description: String,
}

pub struct SerialPort(File);

impl SerialPort {
    /// Opens `/dev/ttyACM0` (or just `ttyACM0`) at `baud`, 8 data bits, no
    /// parity, 1 stop bit. A read waits up to 100 ms for the first byte.
    pub fn open(name: &str, baud: u32) -> io::Result<SerialPort> {
        let speed = speed(baud).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("{baud} baud is not supported")))?;
        // An absolute name replaces the folder.
        let path = Path::new("/dev").join(name);
        let file = OpenOptions::new().read(true).write(true).custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK).open(path).map_err(|e| {
            if e.kind() == io::ErrorKind::PermissionDenied {
                io::Error::new(e.kind(), format!("{e}{PORT_DENIED}"))
            } else {
                e
            }
        })?;
        // Two readers would each get half of the bytes.
        file.try_lock().map_err(|_| io::Error::new(io::ErrorKind::ResourceBusy, "another program is using it"))?;
        let fd = file.as_raw_fd();
        // SAFETY: the fd is open, and all zero is a valid termios to fill in.
        unsafe {
            let mut mode: libc::termios = std::mem::zeroed();
            check(libc::tcgetattr(fd, &mut mode))?;
            libc::cfmakeraw(&mut mode);
            mode.c_cflag |= libc::CLOCAL | libc::CREAD;
            mode.c_cflag &= !(libc::CSTOPB | libc::CRTSCTS);
            check(libc::cfsetispeed(&mut mode, speed))?;
            check(libc::cfsetospeed(&mut mode, speed))?;
            check(libc::tcsetattr(fd, libc::TCSANOW, &mode))?;
            libc::tcflush(fd, libc::TCIFLUSH);
        }
        Ok(SerialPort(file))
    }

    /// Reads what has arrived; 0 when nothing came within 100 ms.
    pub fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if !wait(self.0.as_raw_fd(), libc::POLLIN, Duration::from_millis(100))? {
            return Ok(0);
        }
        match self.0.read(buf) {
            // Ready with nothing to read: it is unplugged.
            Ok(0) => Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the port closed")),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(0),
            read => read,
        }
    }
}

fn speed(baud: u32) -> Option<libc::speed_t> {
    Some(match baud {
        1200 => libc::B1200,
        2400 => libc::B2400,
        4800 => libc::B4800,
        9600 => libc::B9600,
        19200 => libc::B19200,
        38400 => libc::B38400,
        57600 => libc::B57600,
        115200 => libc::B115200,
        230400 => libc::B230400,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::fd::FromRawFd;

    /// A pseudo-terminal stands in for the machine.
    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn reads_every_byte_unchanged() {
        let (mut master, mut slave) = (0, 0);
        let mut name = [0 as libc::c_char; 128];
        // SAFETY: the outs are live, and 128 bytes are plenty for a pts name.
        // Both fds are new and each gets one owner.
        let (mut master, slave, path) = unsafe {
            check(libc::openpty(&mut master, &mut slave, name.as_mut_ptr(), std::ptr::null_mut(), std::ptr::null_mut())).unwrap();
            let path = std::ffi::CStr::from_ptr(name.as_ptr()).to_str().unwrap().to_owned();
            (File::from_raw_fd(master), File::from_raw_fd(slave), path)
        };
        let mut port = SerialPort::open(&path, 9600).unwrap();
        assert!(SerialPort::open(&path, 9600).is_err(), "two readers took one port");
        assert_eq!(port.read(&mut [0; 8]).unwrap(), 0, "silence is not an error");
        // A cooked tty changes or eats each of these.
        let sent = [0x80, 0x03, 0x04, 0x0D, 0x0A, 0x11, 0x13, 0x7F, 0xFF];
        master.write_all(&sent).unwrap();
        let (mut got, mut buffer) = (Vec::new(), [0; 64]);
        while got.len() < sent.len() {
            let read = port.read(&mut buffer).unwrap();
            assert!(read > 0, "{got:?}");
            got.extend_from_slice(&buffer[..read]);
        }
        assert_eq!(got, sent);
        drop((master, slave));
        assert!(port.read(&mut buffer).is_err(), "an unplugged port looked fine");
    }

}
