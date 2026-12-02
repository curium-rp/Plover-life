//! The sockets (`websocket.md` §3–§8): one thread accepts; each connection
//! has a reader (upgrade, hello, requests) and a writer (events, replies,
//! pings), so the stroke path never touches a socket.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use plover_backend::extensions::App;

use super::messages::{self, Hello, Request};
use super::socket::frame::{self, Fault, Frame};
use super::socket::handshake::{self, Refusal};
use super::{Extensions, Out};

const HELLO_WITHIN: Duration = Duration::from_secs(5);
/// A client that sends nothing, not even a pong, for this long is gone.
const IDLE: Duration = Duration::from_secs(75);
const PING_EVERY: Duration = Duration::from_secs(30);
const WRITE_WITHIN: Duration = Duration::from_secs(10);
const MAX_MESSAGE: usize = 16 * 1024;
/// Events waiting for a client. Full means it stopped reading.
const QUEUE: usize = 256;

pub(super) fn accept(ext: &Arc<Extensions>, listener: &TcpListener, stop: &AtomicBool) {
    for stream in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let Ok(stream) = stream else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        if !ext.open_connection() {
            continue; // too many: dropping it closes it
        }
        let worker = ext.clone();
        let spawned = std::thread::Builder::new().name("ext-read".into()).spawn(move || {
            serve(&worker, stream);
            worker.close_connection();
        });
        if spawned.is_err() {
            ext.close_connection();
        }
    }
}

fn serve(ext: &Arc<Extensions>, mut stream: TcpStream) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(HELLO_WITHIN));
    let _ = stream.set_write_timeout(Some(WRITE_WITHIN));
    let Some(port) = ext.port() else { return };
    let request = match handshake::read_request(&mut stream) {
        Ok(Some(text)) => handshake::parse(&text),
        Ok(None) => Err(Refusal { status: 400, reason: "The request is too long." }),
        Err(_) => return,
    };
    let request = request.and_then(|r| {
        if !handshake::is_local_host(&r.host, port) {
            Err(Refusal { status: 403, reason: "Only this computer's own address is served." })
        } else if !ext.origin_allowed(r.origin.as_deref()) {
            Err(Refusal { status: 403, reason: "This page's origin isn't paired with Plover-life." })
        } else {
            Ok(r)
        }
    });
    let request = match request {
        Ok(request) => request,
        Err(refusal) => {
            let _ = stream.write_all(handshake::refusal(&refusal).as_bytes());
            return linger(&mut stream);
        }
    };
    if stream.write_all(handshake::switching(&request).as_bytes()).is_err() {
        return;
    }
    let origin = request.origin.unwrap_or_default();
    let app = match sign_in(ext, &mut stream, &origin) {
        Ok(app) => app,
        Err((code, reason)) => {
            let _ = stream.write_all(&frame::close(code, &reason, None));
            return linger(&mut stream);
        }
    };

    let conn = ext.next_conn();
    let (out, events) = mpsc::sync_channel::<Out>(QUEUE);
    let (Ok(for_writer), Ok(for_registry)) = (stream.try_clone(), stream.try_clone()) else { return };
    if std::thread::Builder::new().name("ext-write".into()).spawn(move || write(for_writer, &events, PING_EVERY)).is_err() {
        return;
    }
    if let Err((code, reason)) = ext.join(conn, &app, for_registry, out.clone()) {
        let _ = out.try_send(Out::Close(code, reason.into()));
        return;
    }
    let _ = stream.set_read_timeout(Some(IDLE));
    loop {
        let reply = match frame::read(&mut stream, MAX_MESSAGE, true) {
            Ok(Frame::Text(text)) => Out::Text(answer(ext, conn, &text).into()),
            Ok(Frame::Ping(payload)) => Out::Pong(payload),
            Ok(Frame::Pong) => continue,
            Ok(Frame::Close(code)) => {
                // Echoed, unless it may not be sent (1005, 1006, 1015...).
                let code = code.filter(|c| matches!(c, 1000..=1003 | 1007..=1011 | 3000..=4999)).unwrap_or(1000);
                let _ = out.try_send(Out::Close(code, String::new()));
                break;
            }
            Err(Fault::Close(code)) => {
                let _ = out.try_send(Out::Close(code, "Only single text messages up to 16 KiB.".into()));
                break;
            }
            Err(Fault::Io(_)) => break,
        };
        if out.try_send(reply).is_err() {
            break;
        }
    }
    ext.leave(conn);
}

/// Reads `hello`: the app it signs in as, or the close code and why.
fn sign_in(ext: &Extensions, stream: &mut TcpStream, origin: &str) -> Result<App, (u16, String)> {
    let text = match frame::read(stream, MAX_MESSAGE, true) {
        Ok(Frame::Text(text)) => text,
        Err(Fault::Close(code)) => return fail(code, "Only single text messages up to 16 KiB."),
        _ => return fail(4000, "Say hello first, within 5 seconds."),
    };
    let (name, hello) = messages::hello(&text).or_else(|(code, reason)| fail(code, reason))?;
    let app = match hello {
        Hello::Key(key) => ext.app_with_key(&key).ok_or((4001, "Unknown key. Pair with Plover-life again.".to_owned()))?,
        Hello::Code(code) => {
            let for_app = ext.take_code(&code).or_else(|()| fail(4002, "Wrong or expired pairing code."))?;
            if !ext.ask(&name, origin, for_app.clone()) {
                return fail(4006, "The user didn't allow this app.");
            }
            let (app, key) = ext.new_key(&name, origin, for_app.as_deref()).or_else(|e| fail(1011, &e))?;
            // Sent before it is saved: a key nobody received is never kept.
            stream.write_all(&frame::encode(frame::TEXT, messages::paired(&app.id, &key).as_bytes(), None)).or_else(|_| fail(1011, ""))?;
            ext.store.save_app(&app).or_else(|e| fail(1011, &e))?;
            ext.changed();
            app
        }
    };
    if !app.enabled {
        return fail(4003, "Paused by the user.");
    }
    if app.origin != origin {
        return fail(4005, "This key was paired from another origin.");
    }
    Ok(app)
}

fn fail<T>(code: u16, reason: &str) -> Result<T, (u16, String)> {
    Err((code, reason.to_owned()))
}

fn answer(ext: &Extensions, conn: u64, text: &str) -> String {
    let (req, request) = messages::request(text);
    let req = req.as_deref();
    match request {
        Request::Subscribe { strokes, output, status } => match ext.subscribe(conn, strokes, output, status) {
            Some(streams) => messages::reply(req, |o| o.raw("subscribed", &messages::streams(streams))),
            None => messages::failed(req, "Not signed in."),
        },
        Request::GetStatus => ext.status_for(req),
        Request::Mute(on) => match ext.mute_from(conn, on) {
            Ok(muted) => messages::reply(req, |o| o.bool("muted", muted)),
            Err(e) => messages::failed(req, &e),
        },
        Request::Lookup { text, limit } => match ext.lookup(&text, limit) {
            Ok(results) => messages::reply(req, |o| o.raw("results", &results)),
            Err(e) => messages::failed(req, &e),
        },
        Request::Ping => messages::pong(req),
        Request::Bad(e) => messages::failed(req, &e),
    }
}

/// Pings on a clock, busy or not: a client that only listens answers pings,
/// and its pongs are what keep the reader's idle timeout from ending it.
fn write(mut stream: TcpStream, events: &Receiver<Out>, ping_every: Duration) {
    let mut next_ping = Instant::now() + ping_every;
    loop {
        let (bytes, last) = match events.recv_timeout(next_ping.saturating_duration_since(Instant::now())) {
            Ok(Out::Text(text)) => (frame::encode(frame::TEXT, text.as_bytes(), None), false),
            Ok(Out::Pong(payload)) => (frame::encode(frame::PONG, &payload, None), false),
            Ok(Out::Close(code, reason)) => (frame::close(code, &reason, None), true),
            Err(RecvTimeoutError::Timeout) => {
                next_ping = Instant::now() + ping_every;
                (frame::encode(frame::PING, b"", None), false)
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if stream.write_all(&bytes).is_err() {
            break;
        }
        if last {
            // The reader waits for the client's close, then ends.
            let _ = stream.shutdown(Shutdown::Write);
            return;
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}

/// Ends our side, then reads what is left, so the last words aren't lost to
/// a reset.
fn linger(stream: &mut TcpStream) {
    let _ = stream.shutdown(Shutdown::Write);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut buffer = [0u8; 512];
    while matches!(stream.read(&mut buffer), Ok(n) if n > 0) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::sync_channel;

    #[test]
    fn pings_while_busy() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let (server, _) = listener.accept().unwrap();
        let (out, events) = sync_channel::<Out>(QUEUE);
        let writer = std::thread::spawn(move || write(server, &events, Duration::from_millis(100)));
        // An event every 10 ms never leaves the writer idle for a whole ping.
        let feeder = std::thread::spawn(move || {
            while out.try_send(Out::Text("{}".into())).is_ok() {
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        let started = Instant::now();
        loop {
            match frame::read(&mut client, 1024, false).unwrap() {
                Frame::Text(_) => assert!(started.elapsed() < Duration::from_secs(2), "no ping while events flowed"),
                Frame::Ping(_) => break,
                other => panic!("{other:?}"),
            }
        }
        drop(client);
        writer.join().unwrap();
        feeder.join().unwrap();
    }
}
