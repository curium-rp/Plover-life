//! The native "Open" dialog and "show in Explorer".

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Controls::Dialogs::{
    CommDlgExtendedError, GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
    OPENFILENAMEW,
};

use super::{from_wide, wide};

/// Room for a long path.
const PATH_CAPACITY: usize = 32 * 1024;

/// A path as a key: capitals don't count here.
pub fn path_key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// Where the app keeps `dicts/` and `userdata/` for an installed copy
/// (`%LOCALAPPDATA%\Plover-life`). Dev builds and portable folders keep using
/// local `userdata/` beside the app.
pub fn data_folder() -> Option<PathBuf> {
    let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    if !is_installed_dir(&exe_dir) {
        return None;
    }
    std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()).map(|v| PathBuf::from(v).join("Plover-life"))
}

/// The installer's copy: `packs/` and NSIS's `uninstall.exe` beside the app.
/// A dev build has `packs/` too (tauri-build copies it into `target/`), but
/// never `uninstall.exe`, so it keeps the repo's `userdata/`.
fn is_installed_dir(dir: &Path) -> bool {
    dir.join("packs").is_dir()
        && dir.join("uninstall.exe").is_file()
        && !dir.join("portable").exists()
        && !dir.join("portable.txt").exists()
}

pub fn pick_dictionary(owner: isize) -> Result<Option<PathBuf>, String> {
    let filter = wide("Steno dictionaries (*.json, *.modal)\0*.json;*.modal\0");
    let title = wide("Add a dictionary");
    let mut buffer = vec![0u16; PATH_CAPACITY];
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: HWND(owner as *mut _),
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrTitle: PCWSTR(title.as_ptr()),
        lpstrFile: PWSTR(buffer.as_mut_ptr()),
        nMaxFile: buffer.len() as u32,
        // NOCHANGEDIR: the dicts folder is also searched from the working folder.
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_HIDEREADONLY,
        ..Default::default()
    };
    // SAFETY: the size is the struct's own, and every pointer is to a live,
    // NUL-terminated buffer (nMaxFile is the real length) that outlives the call.
    let picked = unsafe { GetOpenFileNameW(&mut dialog) }.as_bool();
    if picked {
        return Ok(Some(PathBuf::from(from_wide(&buffer))));
    }
    // SAFETY: takes nothing and reads this thread's last dialog error.
    match unsafe { CommDlgExtendedError() }.0 {
        0 => Ok(None), // cancelled
        code => Err(format!("The file dialog failed (error {code:#x}).")),
    }
}

pub fn reveal(path: &Path) -> Result<(), String> {
    let path = path.display().to_string().replace('/', "\\");
    if path.contains('"') {
        return Err("Not a Windows path.".into());
    }
    std::process::Command::new("explorer.exe")
        // Explorer wants this exact quoting, which `arg` would change.
        .raw_arg(format!("/select,\"{path}\""))
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not open Explorer: {e}"))
}
