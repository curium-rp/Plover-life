//! Random bytes from `/dev/urandom` (Linux and macOS).

use std::fs::File;
use std::io::Read;

pub fn fill(buffer: &mut [u8]) -> Result<(), String> {
    File::open("/dev/urandom").and_then(|mut f| f.read_exact(buffer)).map_err(|e| format!("Could not read /dev/urandom: {e}"))
}
