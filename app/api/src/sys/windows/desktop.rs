//! The message box, handing over the focus, and login autostart.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, MessageBoxW, ASFW_ANY, MB_ICONINFORMATION, MB_SETFOREGROUND};

use super::wide;

/// How to end a copy that doesn't answer.
pub const END_IT: &str = "in Task Manager";

const RUN_SUBKEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_VALUE: PCWSTR = w!("Plover-life");

struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        // SAFETY: `self.0` was opened by RegOpenKeyExW / RegCreateKeyExW.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

pub fn has_screen() -> bool {
    true
}

pub fn notice(text: &str) {
    let (text, title) = (wide(text), wide("Plover-life"));
    // SAFETY: both strings are NUL-terminated and live through the call.
    unsafe {
        MessageBoxW(None, PCWSTR(text.as_ptr()), PCWSTR(title.as_ptr()), MB_ICONINFORMATION | MB_SETFOREGROUND);
    }
}

pub fn let_others_take_focus() {
    // SAFETY: it takes no pointers.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

pub fn wait(time: std::time::Duration) {
    std::thread::sleep(time);
}

pub fn set_autostart(enabled: bool) -> Result<(), String> {
    if enabled {
        let exe = std::env::current_exe().map_err(|e| format!("Could not find Plover-life executable: {e}"))?;
        let command = crate::desktop::format_windows_run(&exe);
        let bytes: Vec<u8> = wide(&command).into_iter().flat_map(u16::to_le_bytes).collect();
        let mut hkey = HKEY::default();
        // SAFETY: RUN_SUBKEY is static NUL-terminated UTF-16; hkey receives the opened handle.
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                RUN_SUBKEY,
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut hkey,
                None,
            )
        };
        status.ok().map_err(|e| format!("Could not open Windows startup registry key: {e}"))?;
        let key = RegKey(hkey);
        // SAFETY: key.0 is valid, RUN_VALUE is NUL-terminated, bytes holds NUL-terminated UTF-16LE.
        let status = unsafe { RegSetValueExW(key.0, RUN_VALUE, None, REG_SZ, Some(&bytes)) };
        status.ok().map_err(|e| format!("Could not save Windows startup entry: {e}"))?;
        Ok(())
    } else {
        let mut hkey = HKEY::default();
        // SAFETY: RUN_SUBKEY is static NUL-terminated UTF-16.
        let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, None, KEY_SET_VALUE, &mut hkey) };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        status.ok().map_err(|e| format!("Could not open Windows startup registry key: {e}"))?;
        let key = RegKey(hkey);
        // SAFETY: key.0 is valid and RUN_VALUE is static NUL-terminated UTF-16.
        let status = unsafe { RegDeleteValueW(key.0, RUN_VALUE) };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        status.ok().map_err(|e| format!("Could not remove Windows startup entry: {e}"))?;
        Ok(())
    }
}

pub fn autostart_enabled() -> bool {
    let mut hkey = HKEY::default();
    // SAFETY: RUN_SUBKEY is static NUL-terminated UTF-16.
    let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, None, KEY_QUERY_VALUE, &mut hkey) };
    if status.is_err() {
        return false;
    }
    let key = RegKey(hkey);
    // SAFETY: key.0 is valid and RUN_VALUE is static NUL-terminated UTF-16.
    unsafe { RegQueryValueExW(key.0, RUN_VALUE, None, None, None, None) }.is_ok()
}
