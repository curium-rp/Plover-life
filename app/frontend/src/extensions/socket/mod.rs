//! A small WebSocket, standard library only: the upgrade, frames, and the
//! hashes they need (`ALL_md/websocket.md` §2).

pub mod frame;
pub mod handshake;
pub mod hash;
