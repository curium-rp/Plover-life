//! The HTTP upgrade that opens a WebSocket (RFC 6455 §4.2): read the
//! request, check it, and answer 101 or refuse.

use std::io::{self, Read};

use super::hash;

/// The longest request read.
pub const MAX_REQUEST: usize = 8 * 1024;

const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// What the server needs from an upgrade request.
#[derive(Debug)]
pub struct Request {
    pub host: String,
    /// `None` for a native client: browsers always send one.
    pub origin: Option<String>,
    pub key: String,
}

/// Why a request was refused, as an HTTP status.
#[derive(Debug, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub reason: &'static str,
}

const fn refuse(status: u16, reason: &'static str) -> Refusal {
    Refusal { status, reason }
}

/// Reads up to and including the blank line. `None` if it is too long or
/// not text. Clients send nothing more before the answer.
pub fn read_request(stream: &mut impl Read) -> io::Result<Option<String>> {
    let mut data = Vec::with_capacity(512);
    let mut buffer = [0u8; 512];
    loop {
        let n = stream.read(&mut buffer)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let from = data.len().saturating_sub(3);
        data.extend_from_slice(&buffer[..n]);
        if let Some(end) = data[from..].windows(4).position(|w| w == b"\r\n\r\n") {
            data.truncate(from + end + 4);
            return Ok(String::from_utf8(data).ok().filter(|text| text.len() <= MAX_REQUEST));
        }
        if data.len() > MAX_REQUEST {
            return Ok(None);
        }
    }
}

/// Checks the request line and the upgrade headers. Host and Origin are the
/// server's to judge.
pub fn parse(text: &str) -> Result<Request, Refusal> {
    let mut lines = text.split("\r\n");
    let first = lines.next().unwrap_or_default();
    if !first.starts_with("GET ") || !first.ends_with(" HTTP/1.1") {
        return Err(refuse(400, "Only GET with HTTP/1.1 opens a WebSocket."));
    }
    let (mut host, mut origin, mut key, mut upgrade, mut connection, mut version) = (None, None, None, String::new(), String::new(), String::new());
    for line in lines.take_while(|l| !l.is_empty()) {
        let Some((name, value)) = line.split_once(':') else { return Err(refuse(400, "Bad header.")) };
        let value = value.trim().to_owned();
        match name.trim().to_ascii_lowercase().as_str() {
            "host" => host = Some(value),
            "origin" => origin = Some(value),
            "sec-websocket-key" => key = Some(value),
            "upgrade" => upgrade = value.to_ascii_lowercase(),
            "connection" => connection = value.to_ascii_lowercase(),
            "sec-websocket-version" => version = value,
            _ => {}
        }
    }
    if upgrade != "websocket" || !connection.split(',').any(|c| c.trim() == "upgrade") {
        return Err(refuse(400, "This port only opens WebSockets."));
    }
    if version != "13" {
        return Err(refuse(426, "WebSocket version 13 only."));
    }
    let key = key.filter(|k| k.len() == 24 && k.ends_with("==")).ok_or(refuse(400, "Bad Sec-WebSocket-Key."))?;
    let host = host.ok_or(refuse(400, "No Host."))?;
    Ok(Request { host, origin, key })
}

/// The request came to this computer's own name: not a web page's name that
/// was pointed at 127.0.0.1 (DNS rebinding).
pub fn is_local_host(host: &str, port: u16) -> bool {
    [format!("127.0.0.1:{port}"), format!("localhost:{port}")].iter().any(|h| h.eq_ignore_ascii_case(host))
}

/// `Sec-WebSocket-Accept` for a request's key.
pub fn accept_key(key: &str) -> String {
    hash::base64(&hash::sha1(format!("{key}{GUID}").as_bytes()))
}

/// The 101 answer.
pub fn switching(request: &Request) -> String {
    format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        accept_key(&request.key)
    )
}

/// The answer that refuses, then the connection closes.
pub fn refusal(refusal: &Refusal) -> String {
    let status = match refusal.status {
        403 => "Forbidden",
        426 => "Upgrade Required",
        503 => "Service Unavailable",
        _ => "Bad Request",
    };
    let version = if refusal.status == 426 { "Sec-WebSocket-Version: 13\r\n" } else { "" };
    format!(
        "HTTP/1.1 {} {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\n{version}Connection: close\r\n\r\n{}",
        refusal.status,
        refusal.reason.len(),
        refusal.reason
    )
}
