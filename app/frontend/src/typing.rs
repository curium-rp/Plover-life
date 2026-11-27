//! One program types at a time: the app, or a `plover-life console`.
//!
//! The one that types holds `userdata/engine.lock`. The next one to start
//! asks it what it is, and then doesn't type.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;
use std::time::{Duration, Instant};

use crate::control::remote;
use crate::reader::{self, Value};

const FILE: &str = "engine.lock";
/// The one that types has the lock a moment before it can answer.
const START_WAIT: Duration = Duration::from_secs(10);
const ASK_WAIT: Duration = Duration::from_secs(2);

/// Held by the one that types. The OS drops it if the process dies.
pub struct TypingLock {
    _file: File,
}

/// Who types already.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Runner {
    App,
    Headless,
    /// It holds the lock and doesn't answer.
    Unknown,
}

pub enum Claim {
    Ours(TypingLock),
    Taken(Runner),
}

/// Takes the right to type, or says who has it.
pub fn claim(userdata: &Path) -> Result<Claim, String> {
    let started = Instant::now();
    loop {
        if let Some(lock) = try_lock(userdata)? {
            return Ok(Claim::Ours(lock));
        }
        if let Some(runner) = ask(userdata) {
            return Ok(Claim::Taken(runner));
        }
        if started.elapsed() >= START_WAIT {
            return Ok(Claim::Taken(Runner::Unknown));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn try_lock(userdata: &Path) -> Result<Option<TypingLock>, String> {
    let failed = |e: std::io::Error| format!("Could not lock {}: {e}", userdata.join(FILE).display());
    std::fs::create_dir_all(userdata).map_err(failed)?;
    let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(userdata.join(FILE)).map_err(failed)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(TypingLock { _file: file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(failed(e)),
    }
}

fn ask(userdata: &Path) -> Option<Runner> {
    let reply = remote::send(userdata, &["status".to_owned()], ASK_WAIT, || false).ok()??;
    let status = reader::parse(&reply.data).ok()?;
    match status.get("mode").and_then(Value::as_str)? {
        "app" => Some(Runner::App),
        "headless" => Some(Runner::Headless),
        _ => None,
    }
}

/// Waits until nothing types. `false` if something still does after `wait`.
/// It creates nothing.
pub fn wait_until_stopped(userdata: &Path, wait: Duration) -> bool {
    let started = Instant::now();
    loop {
        let Ok(file) = File::open(userdata.join(FILE)) else { return true };
        if !matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)) {
            return true;
        }
        if started.elapsed() >= wait {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_types() {
        let dir = std::env::temp_dir().join(format!("ploverrs-typing-{}", std::process::id()));
        let first = try_lock(&dir).unwrap().unwrap();
        assert!(try_lock(&dir).unwrap().is_none());
        assert!(!wait_until_stopped(&dir, Duration::from_millis(60)));
        drop(first);
        assert!(wait_until_stopped(&dir, Duration::from_secs(1)));
        drop(try_lock(&dir).unwrap().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
