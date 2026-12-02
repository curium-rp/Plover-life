//! Serial ports (Gemini PR) through Win32 comm functions.

use std::io;
use std::mem::size_of;

use windows::core::{w, PCWSTR};
use windows::Win32::Devices::Communication::{
    GetCommState, PurgeComm, SetCommState, SetCommTimeouts, COMMTIMEOUTS, DCB, NOPARITY, ONESTOPBIT, PURGE_RXCLEAR,
};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW, SetupDiGetDeviceRegistryPropertyW,
    SetupDiOpenDevRegKey, DICS_FLAG_GLOBAL, DIGCF_PRESENT, DIREG_DEV, GUID_DEVCLASS_PORTS, SPDRP_FRIENDLYNAME,
    SP_DEVINFO_DATA,
};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_MODE, OPEN_EXISTING,
};
use windows::Win32::System::Registry::{RegCloseKey, RegQueryValueExW, KEY_READ};

use super::{from_wide, to_io, wide};

/// What a port is called here, for hints.
pub const EXAMPLE_PORT: &str = "COM3";

/// A port's name as it is saved.
pub fn port_name(typed: &str) -> String {
    typed.to_uppercase()
}

/// A serial port the system lists.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PortInfo {
    /// `COM3`
    pub name: String,
    /// `USB Serial Device (COM3)`
    pub description: String,
}

pub struct SerialPort {
    handle: HANDLE,
}

// SAFETY: the handle is owned by this value and used from one thread at a time.
unsafe impl Send for SerialPort {}

impl SerialPort {
    /// Opens `COM3` (any `COMn`) at `baud`, 8 data bits, no parity, 1 stop bit.
    /// A read waits up to 100 ms for the first byte.
    pub fn open(name: &str, baud: u32) -> io::Result<SerialPort> {
        let path = wide(&format!(r"\\.\{name}"));
        let handle = unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_MODE(0),
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        }
        .map_err(to_io)?;
        let port = SerialPort { handle }; // closes on any error below
        let mut dcb = DCB { DCBlength: size_of::<DCB>() as u32, ..Default::default() };
        unsafe { GetCommState(handle, &mut dcb) }.map_err(to_io)?;
        dcb.BaudRate = baud;
        dcb.ByteSize = 8;
        dcb.Parity = NOPARITY;
        dcb.StopBits = ONESTOPBIT;
        // fBinary, DTR on, RTS on; no flow control (as pyserial's defaults).
        dcb._bitfield = 1 | 1 << 4 | 1 << 12;
        unsafe { SetCommState(handle, &dcb) }.map_err(to_io)?;
        let timeouts = COMMTIMEOUTS {
            ReadIntervalTimeout: u32::MAX,
            ReadTotalTimeoutMultiplier: u32::MAX,
            ReadTotalTimeoutConstant: 100,
            WriteTotalTimeoutMultiplier: 0,
            WriteTotalTimeoutConstant: 0,
        };
        unsafe { SetCommTimeouts(handle, &timeouts) }.map_err(to_io)?;
        let _ = unsafe { PurgeComm(handle, PURGE_RXCLEAR) };
        Ok(port)
    }

    /// Reads what has arrived; 0 when nothing came within 100 ms.
    pub fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut got = 0u32;
        unsafe { ReadFile(self.handle, Some(buf), Some(&mut got), None) }.map_err(to_io)?;
        Ok(got as usize)
    }
}

impl Drop for SerialPort {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

/// The serial (COM) ports present, by name, with their friendly description.
pub fn list_ports() -> Vec<PortInfo> {
    let mut ports = Vec::new();
    unsafe {
        let Ok(set) = SetupDiGetClassDevsW(Some(&GUID_DEVCLASS_PORTS), PCWSTR::null(), None, DIGCF_PRESENT) else {
            return ports;
        };
        for index in 0.. {
            let mut info = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInfo(set, index, &mut info).is_err() {
                break;
            }
            let mut name_buf = [0u16; 64];
            let Ok(key) = SetupDiOpenDevRegKey(set, &info, DICS_FLAG_GLOBAL.0, 0, DIREG_DEV, KEY_READ.0) else {
                continue;
            };
            let mut len = (name_buf.len() * 2) as u32;
            let status = RegQueryValueExW(key, w!("PortName"), None, None, Some(name_buf.as_mut_ptr().cast()), Some(&mut len));
            let _ = RegCloseKey(key);
            if status.is_err() {
                continue;
            }
            let name = from_wide(&name_buf);
            if !name.starts_with("COM") {
                continue; // printer (LPT) ports share the class
            }
            let mut friendly = [0u8; 512];
            let description = match SetupDiGetDeviceRegistryPropertyW(set, &info, SPDRP_FRIENDLYNAME, None, Some(&mut friendly), None) {
                Ok(()) => {
                    let wide: Vec<u16> = friendly.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                    from_wide(&wide)
                }
                Err(_) => name.clone(),
            };
            ports.push(PortInfo { name, description });
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    ports.sort_by_key(|p| p.name.trim_start_matches("COM").parse::<u32>().unwrap_or(u32::MAX));
    ports
}
