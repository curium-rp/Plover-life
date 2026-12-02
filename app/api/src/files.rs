//! The native file dialog, showing a file in the file manager, and how this
//! system compares paths.

use std::path::{Path, PathBuf};

use crate::sys::files as os;

/// `path` as text that is the same for the spellings this system takes for
/// one file: Windows ignores capitals, Linux doesn't.
pub fn path_key(path: &Path) -> String {
    os::path_key(path)
}

/// Where the app keeps `dicts/` and `userdata/` when this system has its own
/// place for them (a macOS app bundle). `None`: look beside the app.
pub fn data_folder() -> Option<PathBuf> {
    os::data_folder()
}

/// Asks for a dictionary file. `owner` is the window the dialog belongs to
/// (its native handle). Blocks until it closes; `None` if cancelled.
pub fn pick_dictionary(owner: isize) -> Result<Option<PathBuf>, String> {
    os::pick_dictionary(owner)
}

/// Opens the file manager with `path` selected.
pub fn reveal(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("{} does not exist yet.", path.display()));
    }
    os::reveal(path)
}
