//! One writer at a time between the app and the console. The app is the GUI,
//! or the console that types.
//!
//! The app reads settings once and keeps them, so a change made behind its
//! back would be unseen, and overwritten by its next save. It holds the lock
//! (shared) while it runs, and the console sends changes to it instead
//! (`control::remote`). With no app, the console takes the lock for each change.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;
use std::time::{Duration, Instant};

const FILE: &str = "app.lock";

/// How long a change waits: another console's change takes under a second.
const WAIT: Duration = Duration::from_millis(1500);

/// Held until dropped. Windows and Unix also drop it if the process dies.
pub struct DataLock {
    _file: File,
}

fn open(userdata: &Path) -> std::io::Result<File> {
    std::fs::create_dir_all(userdata)?;
    OpenOptions::new().read(true).write(true).create(true).truncate(false).open(userdata.join(FILE))
}

impl DataLock {
    /// For the GUI, held while it runs. Waits for a console change to finish.
    /// `None` if the folder can't be locked: the GUI still starts.
    pub fn share(userdata: &Path) -> Option<DataLock> {
        let file = open(userdata).ok()?;
        file.lock_shared().ok()?;
        Some(DataLock { _file: file })
    }

    /// For one change from the console.
    pub fn to_change(userdata: &Path) -> Result<DataLock, String> {
        let cant = |e: std::io::Error| format!("Could not lock {}: {e}", userdata.display());
        let file = open(userdata).map_err(cant)?;
        let started = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(DataLock { _file: file }),
                Err(TryLockError::Error(e)) => return Err(cant(e)),
                Err(TryLockError::WouldBlock) if started.elapsed() >= WAIT => {
                    return Err("The app holds the settings but can't be reached for remote control. Wait until it has started, or quit it (from the tray, or Ctrl+C where it runs).".into());
                }
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gui_blocks_changes_until_it_quits() {
        let dir = std::env::temp_dir().join(format!("ploverrs-lock-{}", std::process::id()));
        let gui = DataLock::share(&dir).unwrap();
        assert!(DataLock::to_change(&dir).is_err());
        drop(gui);
        drop(DataLock::to_change(&dir).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
