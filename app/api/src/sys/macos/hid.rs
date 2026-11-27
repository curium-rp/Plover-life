//! Plover HID through IOKit, as hidapi does it (MacOS.md §6.3). A device is
//! opened on the scanner's thread and read on its own, so it is scheduled on
//! that thread's run loop at its first read.

use std::collections::VecDeque;
use std::ffi::{c_char, c_void, CStr};
use std::io;
use std::ptr::null;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::cf::{self, Owned, Pool};
use super::ffi;
use crate::hid::{USAGE, USAGE_PAGE};
pub use crate::sys::HidDeviceInfo;

/// `kIOReturnNotPermitted`, which the header builds with a macro.
const NOT_PERMITTED: ffi::IOReturn = 0xE000_02E2_u32 as i32;
/// The path's form, as hidapi writes it. The number is the registry entry's.
const PREFIX: &str = "DevSrvsID:";
/// Reports kept for a reader that is late. The oldest go first: each holds
/// every key's state.
const KEEP: usize = 30;

static ASKED: AtomicBool = AtomicBool::new(false);

pub fn available() -> Result<(), String> {
    Ok(())
}

/// Every Plover HID device present. macOS matches the usage against each of
/// the device's usage pairs, so a keyboard whose first collection is not
/// Plover's is found too.
pub fn scan() -> Vec<HidDeviceInfo> {
    let _pool = Pool::new();
    // SAFETY: what Create and Copy give is released by `Owned`. The set's
    // values belong to the set, which outlives their use.
    unsafe {
        let Some(manager) = Owned::new(ffi::IOHIDManagerCreate(null(), ffi::kIOHIDOptionsTypeNone)) else { return Vec::new() };
        let Some(matching) = plover_matching() else { return Vec::new() };
        ffi::IOHIDManagerSetDeviceMatching(manager.get(), matching.get());
        let Some(set) = Owned::new(ffi::IOHIDManagerCopyDevices(manager.get())) else { return Vec::new() };
        let mut devices = vec![null(); usize::try_from(ffi::CFSetGetCount(set.get())).unwrap_or(0)];
        ffi::CFSetGetValues(set.get(), devices.as_mut_ptr());
        let mut found: Vec<HidDeviceInfo> = devices.into_iter().filter_map(|device| about(device.cast_mut())).collect();
        found.sort_by(|a, b| a.path.cmp(&b.path));
        found
    }
}

/// `{DeviceUsagePage: 0xFF50, DeviceUsage: 0x4C56}`.
unsafe fn plover_matching() -> Option<Owned<c_void>> {
    let (page, usage) = (i32::from(USAGE_PAGE), i32::from(USAGE));
    // SAFETY: the numbers copy the live ints. The dictionary retains its keys
    // and values with CoreFoundation's own callbacks, so ours are released.
    unsafe {
        let keys = [cf::string("DeviceUsagePage")?, cf::string("DeviceUsage")?];
        let values = [
            Owned::new(ffi::CFNumberCreate(null(), ffi::kCFNumberSInt32Type, (&raw const page).cast()))?,
            Owned::new(ffi::CFNumberCreate(null(), ffi::kCFNumberSInt32Type, (&raw const usage).cast()))?,
        ];
        let keys = keys.each_ref().map(|key| key.get().cast_const());
        let values = values.each_ref().map(|value| value.get().cast_const());
        Owned::new(ffi::CFDictionaryCreate(
            null(),
            keys.as_ptr(),
            values.as_ptr(),
            2,
            (&raw const ffi::kCFTypeDictionaryKeyCallBacks).cast(),
            (&raw const ffi::kCFTypeDictionaryValueCallBacks).cast(),
        ))
    }
}

/// # Safety
/// `device` is a live IOHIDDevice.
unsafe fn about(device: ffi::IOHIDDeviceRef) -> Option<HidDeviceInfo> {
    let mut id = 0u64;
    // SAFETY: the service belongs to the device (a Get), and `id` is live.
    unsafe {
        let service = ffi::IOHIDDeviceGetService(device);
        if service == 0 || ffi::IORegistryEntryGetRegistryEntryID(service, &mut id) != 0 {
            return None;
        }
        Some(HidDeviceInfo {
            path: format!("{PREFIX}{id}"),
            vendor_id: number(device, "VendorID").unwrap_or(0) as u16,
            product_id: number(device, "ProductID").unwrap_or(0) as u16,
            product: text(device, "Product"),
            manufacturer: text(device, "Manufacturer"),
        })
    }
}

/// # Safety
/// `device` is a live IOHIDDevice. The value is the device's: not released.
unsafe fn property(device: ffi::IOHIDDeviceRef, key: &str, kind: ffi::CFTypeID) -> Option<ffi::CFTypeRef> {
    let key = cf::string(key)?;
    // SAFETY: the key is live for the call.
    let value = unsafe { ffi::IOHIDDeviceGetProperty(device, key.get()) };
    // SAFETY: not NULL, so a CoreFoundation value.
    (!value.is_null() && unsafe { ffi::CFGetTypeID(value) } == kind).then_some(value)
}

/// # Safety
/// `device` is a live IOHIDDevice.
unsafe fn number(device: ffi::IOHIDDeviceRef, key: &str) -> Option<i32> {
    // SAFETY: the value is a CFNumber, and `out` an int to fill in.
    unsafe {
        let value = property(device, key, ffi::CFNumberGetTypeID())?;
        let mut out = 0i32;
        (ffi::CFNumberGetValue(value, ffi::kCFNumberSInt32Type, (&raw mut out).cast()) != 0).then_some(out)
    }
}

/// # Safety
/// `device` is a live IOHIDDevice.
unsafe fn text(device: ffi::IOHIDDeviceRef, key: &str) -> String {
    let mut room = [0 as c_char; 256];
    // SAFETY: the value is a CFString, and the room is given with its size.
    // A string that doesn't fit fails, and gives none.
    unsafe {
        let Some(value) = property(device, key, ffi::CFStringGetTypeID()) else { return String::new() };
        if ffi::CFStringGetCString(value, room.as_mut_ptr(), room.len() as ffi::CFIndex, ffi::kCFStringEncodingUTF8) == 0 {
            return String::new();
        }
        CStr::from_ptr(room.as_ptr()).to_string_lossy().trim().to_owned()
    }
}

/// What the callbacks write to. It doesn't move while they may run.
struct Inbox {
    buffer: Vec<u8>,
    reports: VecDeque<Vec<u8>>,
    gone: bool,
}

pub struct HidDevice {
    device: Owned<c_void>,
    /// From `Box::into_raw`, freed in `Drop`.
    inbox: *mut Inbox,
    /// The reader's loop, once scheduled.
    run_loop: Option<ffi::CFRunLoopRef>,
}

// SAFETY: it is moved to its reader before it is scheduled, and used by one
// thread at a time. CoreFoundation objects may be released on any thread.
unsafe impl Send for HidDevice {}

impl HidDevice {
    pub fn open(path: &str) -> io::Result<HidDevice> {
        let id: u64 = path
            .strip_prefix(PREFIX)
            .and_then(|id| id.parse().ok())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("{path} is no macOS device path")))?;
        let _pool = Pool::new();
        // SAFETY: the matching dictionary is consumed by the call, and the
        // service is released once the device holds it. The device is ours.
        let device = unsafe {
            let service = ffi::IOServiceGetMatchingService(0, ffi::IORegistryEntryIDMatching(id));
            if service == 0 {
                return Err(io::Error::new(io::ErrorKind::NotFound, "the device left"));
            }
            let device = ffi::IOHIDDeviceCreate(null(), service);
            ffi::IOObjectRelease(service);
            Owned::new(device).ok_or_else(|| io::Error::other("macOS gave no handle for it"))?
        };
        // SAFETY: the device is live. 0 opens it shared.
        match unsafe { ffi::IOHIDDeviceOpen(device.get(), ffi::kIOHIDOptionsTypeNone) } {
            0 => {}
            NOT_PERMITTED => {
                if !ASKED.swap(true, Ordering::SeqCst) {
                    // SAFETY: it takes no pointers. It shows macOS's prompt.
                    unsafe { ffi::IOHIDRequestAccess(ffi::kIOHIDRequestTypeListenEvent) };
                }
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "macOS doesn't let Plover-life read it. Allow Plover-life in System Settings, Privacy & Security, \
                     Input Monitoring, then press Reconnect",
                ));
            }
            code => return Err(io::Error::other(format!("macOS refused to open it (0x{:08X})", code as u32))),
        }
        // SAFETY: the device is live.
        let size = unsafe { number(device.get(), "MaxInputReportSize") }.filter(|&size| size > 0).map_or(64, |size| size as usize);
        let inbox = Box::into_raw(Box::new(Inbox { buffer: vec![0; size], reports: VecDeque::new(), gone: false }));
        let opened = HidDevice { device, inbox, run_loop: None }; // from here Drop closes it
        // SAFETY: the buffer and the inbox live until `Drop` takes both
        // callbacks away, and the buffer is given with its real size.
        unsafe {
            ffi::IOHIDDeviceRegisterInputReportCallback(
                opened.device.get(),
                (*inbox).buffer.as_mut_ptr(),
                size as ffi::CFIndex,
                Some(on_report),
                inbox.cast(),
            );
            ffi::IOHIDDeviceRegisterRemovalCallback(opened.device.get(), Some(on_removal), inbox.cast());
        }
        Ok(opened)
    }

    /// One report (ID byte first) into `out`. `Ok(0)` on timeout; an error
    /// when the device is gone.
    pub fn read(&mut self, out: &mut [u8], timeout_ms: u32) -> io::Result<usize> {
        let until = Instant::now() + Duration::from_millis(u64::from(timeout_ms));
        let _pool = Pool::new();
        let gone = || io::Error::new(io::ErrorKind::NotConnected, "the device left");
        // SAFETY: the callbacks run only inside `CFRunLoopRunInMode` on this
        // thread, and no reference to the inbox is held across it.
        unsafe {
            if self.run_loop.is_none() {
                let run_loop = ffi::CFRunLoopGetCurrent();
                ffi::IOHIDDeviceScheduleWithRunLoop(self.device.get(), run_loop, ffi::kCFRunLoopDefaultMode);
                self.run_loop = Some(run_loop);
            }
            loop {
                {
                    let inbox = &mut *self.inbox;
                    if let Some(report) = inbox.reports.pop_front() {
                        let length = report.len().min(out.len());
                        out[..length].copy_from_slice(&report[..length]);
                        return Ok(length);
                    }
                    if inbox.gone {
                        return Err(gone());
                    }
                }
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Ok(0);
                }
                // With nothing to wait for, the device's sources are gone.
                if ffi::CFRunLoopRunInMode(ffi::kCFRunLoopDefaultMode, left.as_secs_f64(), 1) == ffi::kCFRunLoopRunFinished {
                    return Err(gone());
                }
            }
        }
    }
}

impl Drop for HidDevice {
    fn drop(&mut self) {
        let _pool = Pool::new();
        // SAFETY: the callbacks are taken away (the same context finds them)
        // and the device unscheduled before the inbox is freed. Closing after
        // a removal is right from macOS 10.15 on, as hidapi found.
        unsafe {
            let device = self.device.get();
            let buffer = &mut (*self.inbox).buffer;
            ffi::IOHIDDeviceRegisterInputReportCallback(device, buffer.as_mut_ptr(), buffer.len() as ffi::CFIndex, None, self.inbox.cast());
            ffi::IOHIDDeviceRegisterRemovalCallback(device, None, self.inbox.cast());
            if let Some(run_loop) = self.run_loop {
                ffi::IOHIDDeviceUnscheduleFromRunLoop(device, run_loop, ffi::kCFRunLoopDefaultMode);
            }
            ffi::IOHIDDeviceClose(device, ffi::kIOHIDOptionsTypeNone);
            drop(Box::from_raw(self.inbox));
        }
    }
}

extern "C" fn on_report(
    context: *mut c_void,
    result: ffi::IOReturn,
    _sender: *mut c_void,
    _kind: u32,
    _id: u32,
    report: *mut u8,
    length: ffi::CFIndex,
) {
    let Ok(length) = usize::try_from(length) else { return };
    if result != 0 || report.is_null() || length == 0 {
        return;
    }
    // SAFETY: the context is the device's inbox, live while registered, and
    // nothing else holds it while the run loop calls this. The report is
    // live for the call with that length.
    unsafe {
        let inbox = &mut *context.cast::<Inbox>();
        if inbox.reports.len() == KEEP {
            inbox.reports.pop_front();
        }
        inbox.reports.push_back(std::slice::from_raw_parts(report, length).to_vec());
    }
}

extern "C" fn on_removal(context: *mut c_void, _result: ffi::IOReturn, _sender: *mut c_void) {
    // SAFETY: as in `on_report`.
    unsafe { (*context.cast::<Inbox>()).gone = true };
}
