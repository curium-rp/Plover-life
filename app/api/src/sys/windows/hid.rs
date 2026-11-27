//! Raw HID through the Windows HID API, ported from FalcoType's
//! native_api/native/plover_hid_win.c. Finds every collection with the Plover
//! HID usage page and usage, opens it shared, and reads its input reports.

use std::io;
use std::mem::size_of;

use windows::core::PCWSTR;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
    DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetHidGuid, HidD_GetManufacturerString, HidD_GetPreparsedData,
    HidD_GetProductString, HidD_SetNumInputBuffers, HidP_GetCaps, HIDD_ATTRIBUTES, HIDP_CAPS, HIDP_STATUS_SUCCESS,
    PHIDP_PREPARSED_DATA,
};
use windows::Win32::Foundation::{CloseHandle, ERROR_IO_PENDING, GENERIC_READ, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};

use super::{from_wide, to_io, wide};
use crate::hid::{USAGE, USAGE_PAGE};
pub use crate::sys::HidDeviceInfo;

pub fn available() -> Result<(), String> {
    Ok(())
}

/// The input report length when this handle is a Plover HID collection.
fn plover_caps(handle: HANDLE) -> Option<u16> {
    unsafe {
        let mut pre = PHIDP_PREPARSED_DATA::default();
        if !HidD_GetPreparsedData(handle, &mut pre) {
            return None;
        }
        let mut caps = HIDP_CAPS::default();
        let ok = HidP_GetCaps(pre, &mut caps) == HIDP_STATUS_SUCCESS;
        let _ = HidD_FreePreparsedData(pre);
        (ok && caps.UsagePage == USAGE_PAGE && caps.Usage == USAGE).then_some(caps.InputReportByteLength)
    }
}

fn hid_string(handle: HANDLE, get: unsafe fn(HANDLE, *mut core::ffi::c_void, u32) -> bool) -> String {
    let mut buf = [0u16; 256];
    if unsafe { get(handle, buf.as_mut_ptr().cast(), (buf.len() * 2) as u32) } { from_wide(&buf) } else { String::new() }
}

/// Every Plover HID collection present.
pub fn scan() -> Vec<HidDeviceInfo> {
    let mut found = Vec::new();
    unsafe {
        let guid = HidD_GetHidGuid();
        let Ok(set) = SetupDiGetClassDevsW(Some(&guid), PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE) else {
            return found;
        };
        for index in 0.. {
            let mut iface = SP_DEVICE_INTERFACE_DATA { cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInterfaces(set, None, &guid, index, &mut iface).is_err() {
                break;
            }
            let mut size = 0u32;
            let _ = SetupDiGetDeviceInterfaceDetailW(set, &iface, None, 0, Some(&mut size), None);
            if size == 0 {
                continue;
            }
            // u32 storage keeps the detail struct aligned.
            let mut storage = vec![0u32; (size as usize).div_ceil(4) + 1];
            let detail = storage.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
            (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(set, &iface, Some(detail), size, None, None).is_err() {
                continue;
            }
            let path_ptr = std::ptr::addr_of!((*detail).DevicePath).cast::<u16>();
            let max = (size as usize - 4) / 2;
            let path_slice = std::slice::from_raw_parts(path_ptr, max);
            let path = from_wide(path_slice);
            let path_w = wide(&path);
            // Query access only: attributes and caps need no read access.
            let Ok(handle) = CreateFileW(
                PCWSTR(path_w.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            ) else {
                continue;
            };
            if plover_caps(handle).is_some() {
                let mut attr = HIDD_ATTRIBUTES { Size: size_of::<HIDD_ATTRIBUTES>() as u32, ..Default::default() };
                if !HidD_GetAttributes(handle, &mut attr) {
                    attr.VendorID = 0;
                    attr.ProductID = 0;
                }
                found.push(HidDeviceInfo {
                    path,
                    vendor_id: attr.VendorID,
                    product_id: attr.ProductID,
                    product: hid_string(handle, HidD_GetProductString),
                    manufacturer: hid_string(handle, HidD_GetManufacturerString),
                });
            }
            let _ = CloseHandle(handle);
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    found
}

/// An open Plover HID collection. One read stays pending across timeouts, so
/// no report is lost to a cancel.
pub struct HidDevice {
    file: HANDLE,
    event: HANDLE,
    // Boxed: the OS writes to these while a read is pending, so they must not move.
    ov: Box<OVERLAPPED>,
    buf: Box<[u8; 256]>,
    report_len: u32,
    pending: bool,
}

// SAFETY: the handles are owned by this value and used from one thread at a time.
unsafe impl Send for HidDevice {}

impl HidDevice {
    pub fn open(path: &str) -> io::Result<HidDevice> {
        let path_w = wide(path);
        unsafe {
            let file = CreateFileW(
                PCWSTR(path_w.as_ptr()),
                GENERIC_READ.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            )
            .map_err(to_io)?;
            let report_len = match plover_caps(file) {
                Some(len) if len > 0 && len <= 256 => len as u32,
                _ => {
                    let _ = CloseHandle(file);
                    return Err(io::Error::other("not a Plover HID device"));
                }
            };
            let event = match CreateEventW(None, true, false, PCWSTR::null()) {
                Ok(event) => event,
                Err(e) => {
                    let _ = CloseHandle(file);
                    return Err(to_io(e));
                }
            };
            // A deeper queue, so a busy reader never drops a key-up report.
            let _ = HidD_SetNumInputBuffers(file, 64);
            Ok(HidDevice { file, event, ov: Box::default(), buf: Box::new([0; 256]), report_len, pending: false })
        }
    }

    /// One report (ID byte first) into `out`. `Ok(0)` on timeout; an error
    /// when the device is gone.
    pub fn read(&mut self, out: &mut [u8], timeout_ms: u32) -> io::Result<usize> {
        unsafe {
            if !self.pending {
                *self.ov = OVERLAPPED::default();
                self.ov.hEvent = self.event;
                let _ = ResetEvent(self.event);
                let len = self.report_len as usize;
                if let Err(e) = ReadFile(self.file, Some(&mut self.buf[..len]), None, Some(&mut *self.ov)) {
                    if e.code() != ERROR_IO_PENDING.to_hresult() {
                        return Err(to_io(e));
                    }
                }
                self.pending = true;
            }
            let wait = WaitForSingleObject(self.event, timeout_ms);
            if wait == WAIT_TIMEOUT {
                return Ok(0);
            }
            self.pending = false;
            let mut got = 0u32;
            if wait != WAIT_OBJECT_0 {
                return Err(io::Error::last_os_error());
            }
            GetOverlappedResult(self.file, &*self.ov, &mut got, false).map_err(to_io)?;
            let n = (got as usize).min(out.len());
            out[..n].copy_from_slice(&self.buf[..n]);
            Ok(n)
        }
    }
}

impl Drop for HidDevice {
    fn drop(&mut self) {
        unsafe {
            if self.pending {
                let mut got = 0u32;
                let _ = CancelIoEx(self.file, Some(&*self.ov));
                let _ = GetOverlappedResult(self.file, &*self.ov, &mut got, true);
            }
            let _ = CloseHandle(self.event);
            let _ = CloseHandle(self.file);
        }
    }
}
