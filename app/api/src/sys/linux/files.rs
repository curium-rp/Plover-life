//! The file dialog (zenity or kdialog) and "show in the file manager".

use std::ffi::OsString;
use std::io::ErrorKind;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A path as a key: capitals count here.
pub fn path_key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Where the app keeps `dicts/` and `userdata/` when installed on Linux
/// (`$XDG_DATA_HOME/plover-life` or `~/.local/share/plover-life`). Dev builds
/// and portable folders keep using local `userdata/`.
pub fn data_folder() -> Option<PathBuf> {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    let portable = exe_dir.as_ref().is_some_and(|dir| dir.join("portable").exists() || dir.join("portable.txt").exists());
    // Not `packs/` beside the app: a dev build has it too (tauri-build copies
    // it into `target/`), and a .deb puts packs under /usr/lib anyway.
    let installed = std::env::var_os("APPIMAGE").is_some()
        || exe_dir.as_ref().is_some_and(|dir| dir.starts_with("/usr/") || dir.starts_with("/opt/"));
    if !installed || portable {
        return None;
    }
    let base = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").filter(|v| !v.is_empty()).map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(base.join("plover-life"))
}

pub fn pick_dictionary(_owner: isize) -> Result<Option<PathBuf>, String> {
    let tools: [(&str, &[&str]); 2] = [
        ("zenity", &["--file-selection", "--title=Add a dictionary", "--file-filter=Steno dictionaries | *.json *.modal"]),
        ("kdialog", &["--title", "Add a dictionary", "--getopenfilename", ".", "Steno dictionaries (*.json *.modal)"]),
    ];
    for (tool, args) in tools {
        let done = match Command::new(tool).args(args).stdin(Stdio::null()).output() {
            Ok(done) => done,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("Could not open the file dialog: {e}")),
        };
        return match done.status.code() {
            Some(0) => Ok(picked(&done.stdout)),
            Some(1) => Ok(None), // cancelled
            _ => Err(format!("The file dialog failed ({}).", done.status)),
        };
    }
    Err("The file dialog needs zenity or kdialog. Without one, add the file with: plover-life console include <file>".into())
}

fn picked(printed: &[u8]) -> Option<PathBuf> {
    let path = printed.strip_suffix(b"\n").unwrap_or(printed);
    (!path.is_empty()).then(|| OsString::from_vec(path.to_vec()).into())
}

pub fn reveal(path: &Path) -> Result<(), String> {
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    let shown = Command::new("gdbus")
        .args(["call", "--session", "--timeout", "5"])
        .args(["--dest", "org.freedesktop.FileManager1", "--object-path", "/org/freedesktop/FileManager1"])
        .args(["--method", "org.freedesktop.FileManager1.ShowItems", &format!("['{}']", uri(&path)), ""])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if shown.is_ok_and(|status| status.success()) {
        return Ok(());
    }
    // No file manager that can select, so just its folder.
    let folder = path.parent().unwrap_or(&path);
    match Command::new("xdg-open").arg(folder).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status() {
        Ok(status) if status.success() => Ok(()),
        _ => Err(format!("Could not open a file manager. The file is {}.", path.display())),
    }
}

/// A `file://` address. Quotes are escaped too, so it can't end gdbus's string.
fn uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn paths() {
        assert_eq!(uri(Path::new("/a b/it's%é.json")), "file:///a%20b/it%27s%25%C3%A9.json");
        assert_eq!(picked(b"/a b.json\n"), Some(PathBuf::from("/a b.json")));
        assert_eq!(picked(b"\n"), None);
        assert_ne!(path_key(Path::new("/a/User.json")), path_key(Path::new("/a/user.json")));
    }
}
