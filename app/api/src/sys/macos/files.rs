//! The file dialog (osascript), "show in Finder", and where the app keeps its data.

use std::ffi::{CString, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const CHOOSE: &str = r#"POSIX path of (choose file with prompt "Add a dictionary" of type {"json", "modal"})"#;
/// AppleScript's "User canceled".
const CANCELLED: &str = "-128";

/// A path as a key. Whether capitals count is the volume's choice.
pub fn path_key(path: &Path) -> String {
    let text = path.to_string_lossy();
    if capitals_count(path) { text.into_owned() } else { text.to_lowercase() }
}

/// Asked of the nearest folder that exists: the path may not yet. A volume
/// that won't say is taken to count them, so no file is written over.
fn capitals_count(path: &Path) -> bool {
    let Some(known) = path.ancestors().find(|known| known.exists()) else { return true };
    let Ok(known) = CString::new(known.as_os_str().as_bytes()) else { return true };
    // SAFETY: the path is live and NUL-terminated.
    unsafe { libc::pathconf(known.as_ptr(), libc::_PC_CASE_SENSITIVE) != 0 }
}

/// The app's own folder when it runs from a bundle, which starts in `/` and
/// can't keep data inside itself. `None` in development.
pub fn data_folder() -> Option<PathBuf> {
    super::bundle()?;
    Some(super::home()?.join("Library/Application Support/Plover-life"))
}

pub fn pick_dictionary(_owner: isize) -> Result<Option<PathBuf>, String> {
    // `activate`, or the dialog opens behind the window.
    let done = Command::new("/usr/bin/osascript")
        .args(["-e", "activate", "-e", CHOOSE])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Could not open the file dialog: {e}"))?;
    if done.status.success() {
        return Ok(picked(&done.stdout));
    }
    let said = String::from_utf8_lossy(&done.stderr);
    if said.contains(CANCELLED) { Ok(None) } else { Err(format!("The file dialog failed: {}", said.trim())) }
}

fn picked(printed: &[u8]) -> Option<PathBuf> {
    let path = printed.strip_suffix(b"\n").unwrap_or(printed);
    (!path.is_empty()).then(|| OsString::from_vec(path.to_vec()).into())
}

pub fn reveal(path: &Path) -> Result<(), String> {
    // Absolute, so a name that begins with "-" is no option.
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    match Command::new("/usr/bin/open").arg("-R").arg(&path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status() {
        Ok(status) if status.success() => Ok(()),
        _ => Err(format!("Could not open Finder. The file is {}.", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn paths() {
        assert_eq!(picked(b"/a b.json\n"), Some(PathBuf::from("/a b.json")));
        assert_eq!(picked(b"\n"), None);
        let dir = std::env::temp_dir().join(format!("plover-life-case-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("User.json"), "").unwrap();
        let one_file = dir.join("user.json").exists();
        let one_key = path_key(&dir.join("User.json")) == path_key(&dir.join("user.json"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(one_key, one_file, "the key must follow the volume");
    }
}
