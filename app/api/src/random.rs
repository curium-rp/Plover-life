//! Random bytes from the OS, good for secret keys (the extensions' pairing
//! codes and keys, `ALL_md/websocket.md`).

use crate::sys::random as os;

/// Fills `buffer`. Fails only if the OS generator does.
pub fn fill(buffer: &mut [u8]) -> Result<(), String> {
    os::fill(buffer)
}

/// `N` random bytes.
pub fn bytes<const N: usize>() -> Result<[u8; N], String> {
    let mut buffer = [0u8; N];
    fill(&mut buffer)?;
    Ok(buffer)
}
