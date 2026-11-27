//! Random bytes from the system's preferred generator (`BCryptGenRandom`).

use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};

pub fn fill(buffer: &mut [u8]) -> Result<(), String> {
    // SAFETY: the buffer is a valid slice; no algorithm handle is needed with
    // the system's preferred generator.
    let status = unsafe { BCryptGenRandom(None, buffer, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if status.is_ok() { Ok(()) } else { Err(format!("The system's random generator failed ({:#x}).", status.0)) }
}
