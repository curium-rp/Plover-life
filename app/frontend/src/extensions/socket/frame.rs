//! WebSocket frames (RFC 6455 §5). The server takes single, masked text
//! frames and control frames, and sends single unmasked ones. The tests use
//! the same code with a mask, as a client.

use std::io::{self, Read};

pub const TEXT: u8 = 0x1;
pub const CLOSE: u8 = 0x8;
pub const PING: u8 = 0x9;
pub const PONG: u8 = 0xA;

#[derive(Debug, PartialEq, Eq)]
pub enum Frame {
    Text(String),
    Ping(Vec<u8>),
    Pong,
    /// The close code, if one was given.
    Close(Option<u16>),
}

#[derive(Debug)]
pub enum Fault {
    Io(io::Error),
    /// The other end broke a rule: close with this code.
    Close(u16),
}

impl From<io::Error> for Fault {
    fn from(e: io::Error) -> Fault {
        Fault::Io(e)
    }
}

/// Reads one frame. `masked`: what the other end must do (clients mask).
/// A text message over `max` bytes is refused before it is read.
pub fn read(stream: &mut impl Read, max: usize, masked: bool) -> Result<Frame, Fault> {
    let mut head = [0u8; 2];
    stream.read_exact(&mut head)?;
    let (fin, opcode) = (head[0] & 0x80 != 0, head[0] & 0x0F);
    if head[0] & 0x70 != 0 || (head[1] & 0x80 != 0) != masked {
        return Err(Fault::Close(1002));
    }
    let len = match head[1] & 0x7F {
        126 => {
            let mut n = [0u8; 2];
            stream.read_exact(&mut n)?;
            u64::from(u16::from_be_bytes(n))
        }
        127 => {
            let mut n = [0u8; 8];
            stream.read_exact(&mut n)?;
            u64::from_be_bytes(n)
        }
        n => u64::from(n),
    };
    let control = opcode >= 0x8;
    if control && (!fin || len > 125) || !matches!(opcode, 0x0..=0x2 | CLOSE | PING | PONG) {
        return Err(Fault::Close(1002));
    }
    if len > max as u64 {
        return Err(Fault::Close(1009));
    }
    let mut mask = [0u8; 4];
    if masked {
        stream.read_exact(&mut mask)?;
    }
    let mut payload = vec![0u8; len as usize];
    stream.read_exact(&mut payload)?;
    if masked {
        payload.iter_mut().enumerate().for_each(|(i, b)| *b ^= mask[i % 4]);
    }
    match opcode {
        // Pieces of a message, and binary: only whole text messages are taken.
        0x0 | 0x2 => Err(Fault::Close(1003)),
        TEXT if !fin => Err(Fault::Close(1003)),
        TEXT => String::from_utf8(payload).map(Frame::Text).map_err(|_| Fault::Close(1007)),
        CLOSE => Ok(Frame::Close((payload.len() >= 2).then(|| u16::from_be_bytes([payload[0], payload[1]])))),
        PING => Ok(Frame::Ping(payload)),
        _ => Ok(Frame::Pong),
    }
}

/// One whole frame, ready to write.
pub fn encode(opcode: u8, payload: &[u8], mask: Option<[u8; 4]>) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push(0x80 | opcode);
    let bit = if mask.is_some() { 0x80 } else { 0 };
    match payload.len() {
        n if n < 126 => out.push(bit | n as u8),
        n if n <= 0xFFFF => {
            out.push(bit | 126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(bit | 127);
            out.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    match mask {
        Some(mask) => {
            out.extend_from_slice(&mask);
            out.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        }
        None => out.extend_from_slice(payload),
    }
    out
}

/// A close frame with its code and a short reason.
pub fn close(code: u16, reason: &str, mask: Option<[u8; 4]>) -> Vec<u8> {
    let mut payload = code.to_be_bytes().to_vec();
    // Control frames hold at most 125 bytes.
    let reason = reason.char_indices().take_while(|(i, c)| i + c.len_utf8() <= 123).map(|(_, c)| c).collect::<String>();
    payload.extend_from_slice(reason.as_bytes());
    encode(CLOSE, &payload, mask)
}
