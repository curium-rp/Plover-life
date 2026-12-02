//! The local WebSocket for our practice apps, such as FalcoType
//! (`ALL_md/websocket.md`). Bound to `127.0.0.1` only. An app pairs once
//! with a one-time code the user reads here, the user allows it by name, and
//! from then on it signs in with the key it got. It hears each raw stroke and
//! what the engine typed, and may ask for practice mute.
//!
//! Only in the running app (the GUI or `run`), started and stopped by the
//! control center from `app.extensions`.

mod messages;
mod server;
pub mod socket;

use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use plover_backend::extensions::App;

use self::socket::hash;
use crate::json::Object;
use crate::{ControlListener, EngineStatus, Input, InputListener, InputStatus, Store, StrokeEvent, Translated, Translator, TranslatorListener};

/// The control center's listeners, shared so the extensions can tell them.
pub(crate) type Listeners = Arc<RwLock<Vec<Arc<dyn ControlListener>>>>;

const CODE_LASTS: Duration = Duration::from_secs(120);
const CODE_TRIES: u8 = 5;
/// How long an app that gave the right code waits for the user.
const ASK_LASTS: Duration = Duration::from_secs(60);
const MAX_CLIENTS: usize = 8;
/// Sockets open at once, signed in or not.
const MAX_CONNECTIONS: usize = 16;
/// Crockford Base32: no I, L, O or U to misread.
const CODE_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// What a client is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Streams {
    pub strokes: bool,
    pub output: bool,
    pub status: bool,
}

/// What the user lets an app have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Allow {
    pub strokes: bool,
    pub output: bool,
    pub mute: bool,
}

impl Allow {
    fn of(app: &App) -> Allow {
        Allow { strokes: app.allow_strokes, output: app.allow_output, mute: app.allow_mute }
    }
}

#[derive(Clone, Copy)]
enum Stream {
    Strokes,
    Output,
    Status,
}

/// For a connection's writer thread.
pub(crate) enum Out {
    Text(Arc<str>),
    Pong(Vec<u8>),
    /// Written last.
    Close(u16, String),
}

struct Client {
    conn: u64,
    app: String,
    name: String,
    out: SyncSender<Out>,
    stream: TcpStream,
    subs: Streams,
    allow: Allow,
    /// Fell behind: its socket is shut and its reader is ending.
    dropped: bool,
}

impl Client {
    fn wants(&self, stream: Stream) -> bool {
        !self.dropped
            && match stream {
                Stream::Strokes => self.subs.strokes && self.allow.strokes,
                Stream::Output => self.subs.output && self.allow.output,
                Stream::Status => self.subs.status,
            }
    }

    fn close(&self, code: u16, reason: &str) {
        if self.out.try_send(Out::Close(code, reason.to_owned())).is_err() {
            let _ = self.stream.shutdown(Shutdown::Both);
        }
    }
}

struct Code {
    /// Eight characters, no dash.
    text: String,
    expires: Instant,
    expires_ms: u64,
    /// Made by a reset: pairing keeps this app's id and permissions.
    for_app: Option<String>,
    tries: u8,
}

struct Asking {
    id: u64,
    name: String,
    origin: String,
    for_app: Option<String>,
    expires_ms: u64,
    answer: Option<bool>,
}

struct Listening {
    /// As the settings asked; `bound` is the real one.
    asked: u16,
    bound: u16,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

#[derive(Default)]
struct State {
    enabled: bool,
    port: u16,
    listening: Option<Listening>,
    error: String,
    code: Option<Code>,
    asking: Option<Asking>,
    clients: Vec<Client>,
    /// The connection that asked for practice mute, its app's name.
    muted_by: Option<(u64, String)>,
    next: u64,
}

pub struct Extensions {
    store: Arc<Store>,
    translator: Arc<Translator>,
    input: Arc<Input>,
    listeners: Listeners,
    state: Mutex<State>,
    answered: Condvar,
    /// Clients signed in: the stroke path reads only this when there are none.
    live: AtomicUsize,
    connections: AtomicUsize,
    /// The last statuses heard, so a listener call never asks the other side.
    engine: Mutex<Option<EngineStatus>>,
    machine: Mutex<Option<InputStatus>>,
}

impl Extensions {
    /// Listens to the input (before the translator) and the translator. The
    /// server starts with [`apply`](Self::apply).
    pub(crate) fn new(store: Arc<Store>, translator: Arc<Translator>, input: Arc<Input>, listeners: Listeners) -> Arc<Extensions> {
        let ext = Arc::new(Extensions {
            store,
            translator,
            input,
            listeners,
            state: Mutex::default(),
            answered: Condvar::new(),
            live: AtomicUsize::new(0),
            connections: AtomicUsize::new(0),
            engine: Mutex::new(None),
            machine: Mutex::new(None),
        });
        ext.input.add_first_listener(ext.clone());
        ext.translator.add_listener(ext.clone());
        ext
    }

    // ---------- the server ----------

    /// Makes `app.extensions` take effect: on or off, and the port.
    pub(crate) fn apply(self: &Arc<Self>, enabled: bool, port: u16) -> Result<(), String> {
        let mut state = self.state.lock().unwrap();
        (state.enabled, state.port) = (enabled, port);
        if enabled && state.listening.as_ref().is_some_and(|l| l.asked == port) {
            return Ok(());
        }
        let old = state.listening.take();
        state.error.clear();
        drop(state);
        if let Some(old) = old {
            self.stop_listening(old);
        }
        let result = if enabled { self.start_listening(port) } else { Ok(()) };
        self.changed();
        result
    }

    /// For shutting down.
    pub(crate) fn stop(self: &Arc<Self>) {
        let port = self.state.lock().unwrap().port;
        let _ = self.apply(false, port);
    }

    fn start_listening(self: &Arc<Self>, port: u16) -> Result<(), String> {
        *self.engine.lock().unwrap() = Some(self.translator.status());
        *self.machine.lock().unwrap() = Some(self.input.status());
        let bound = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).and_then(|l| Ok((l.local_addr()?.port(), l)));
        let (bound, listener) = match bound {
            Ok(found) => found,
            Err(e) => {
                let error = if e.kind() == std::io::ErrorKind::AddrInUse {
                    format!("Port {port} is in use. Pick another port for extensions.")
                } else {
                    format!("Could not open port {port} for extensions: {e}")
                };
                self.state.lock().unwrap().error.clone_from(&error);
                return Err(error);
            }
        };
        let stop = Arc::new(AtomicBool::new(false));
        let (ext, flag) = (self.clone(), stop.clone());
        let thread = std::thread::Builder::new()
            .name("ext-listen".into())
            .spawn(move || server::accept(&ext, &listener, &flag))
            .map_err(|e| format!("Could not start the extensions server: {e}"))?;
        self.state.lock().unwrap().listening = Some(Listening { asked: port, bound, stop, thread });
        Ok(())
    }

    fn stop_listening(&self, listening: Listening) {
        listening.stop.store(true, Ordering::SeqCst);
        // Wakes the accept.
        let _ = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, listening.bound).into(), Duration::from_secs(1));
        let _ = listening.thread.join();
        let mut state = self.state.lock().unwrap();
        for client in state.clients.drain(..) {
            client.close(1001, "Plover-life stopped its extensions server.");
        }
        self.live.store(0, Ordering::SeqCst);
        state.code = None;
        state.asking = None;
        self.answered.notify_all();
        let muted = state.muted_by.take().is_some();
        drop(state);
        if muted {
            self.translator.set_muted(false);
        }
    }

    /// One more socket, unless there are too many.
    fn open_connection(&self) -> bool {
        self.connections.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| (n < MAX_CONNECTIONS).then_some(n + 1)).is_ok()
    }

    fn close_connection(&self) {
        self.connections.fetch_sub(1, Ordering::SeqCst);
    }

    fn next_conn(&self) -> u64 {
        let mut state = self.state.lock().unwrap();
        state.next += 1;
        state.next
    }

    fn port(&self) -> Option<u16> {
        self.state.lock().unwrap().listening.as_ref().map(|l| l.bound)
    }

    // ---------- signing in ----------

    /// A browser page may connect only from an origin that paired, or while
    /// a code waits. Native apps send none.
    fn origin_allowed(&self, origin: Option<&str>) -> bool {
        match origin {
            None => true,
            Some("null") => false,
            Some(origin) => self.code_waiting() || self.store.apps().unwrap_or_default().iter().any(|a| a.origin == origin),
        }
    }

    fn code_waiting(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        drop_expired(&mut state);
        state.code.is_some()
    }

    /// The app with this key.
    fn app_with_key(&self, key: &str) -> Option<App> {
        if key.len() != 64 {
            return None;
        }
        let hash = hash::hex(&hash::sha256(key.as_bytes()));
        self.store.apps().ok()?.into_iter().find(|a| !a.key_hash.is_empty() && hash::same(a.key_hash.as_bytes(), hash.as_bytes()))
    }

    /// Uses up the code if it is right: `Ok` with the app a reset made it for.
    fn take_code(&self, given: &str) -> Result<Option<String>, ()> {
        let given: String = given.chars().filter(|c| !matches!(c, '-' | ' ')).collect::<String>().to_ascii_uppercase();
        let mut state = self.state.lock().unwrap();
        drop_expired(&mut state);
        let Some(code) = state.code.as_mut() else { return Err(()) };
        if hash::same(code.text.as_bytes(), given.as_bytes()) {
            let for_app = state.code.take().and_then(|c| c.for_app);
            drop(state);
            self.changed();
            return Ok(for_app);
        }
        code.tries += 1;
        if code.tries >= CODE_TRIES {
            state.code = None;
            drop(state);
            self.changed();
        }
        Err(())
    }

    /// Asks the user whether `name` may pair, and waits for the answer.
    fn ask(&self, name: &str, origin: &str, for_app: Option<String>) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.listening.is_none() {
            return false; // stopped: no popup for a server that is off
        }
        state.next += 1;
        let id = state.next;
        state.asking = Some(Asking {
            id,
            name: name.to_owned(),
            origin: origin.to_owned(),
            for_app,
            expires_ms: now_ms() + ASK_LASTS.as_millis() as u64,
            answer: None,
        });
        drop(state);
        self.changed();
        self.tell(|l| l.pair_asked(name, origin));
        let until = Instant::now() + ASK_LASTS;
        let mut state = self.state.lock().unwrap();
        let answer = loop {
            match state.asking.as_ref() {
                Some(a) if a.id == id => {
                    if let Some(answer) = a.answer {
                        break answer;
                    }
                }
                _ => return false, // the server stopped
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break false;
            }
            state = self.answered.wait_timeout(state, left).unwrap().0;
        };
        state.asking = None;
        drop(state);
        self.changed();
        answer
    }

    /// A new key for an app the user allowed: the app as it is to be saved.
    fn new_key(&self, name: &str, origin: &str, for_app: Option<&str>) -> Result<(App, String), String> {
        let key = hash::hex(&plover_api::random::bytes::<32>()?);
        let key_hash = hash::hex(&hash::sha256(key.as_bytes()));
        let now = now_s();
        let before = for_app.and_then(|id| self.store.apps().ok()?.into_iter().find(|a| a.id == id));
        let app = match before {
            Some(app) => App { name: name.to_owned(), origin: origin.to_owned(), key_hash, last_seen_at: Some(now), ..app },
            None => App {
                id: hash::hex(&plover_api::random::bytes::<8>()?),
                name: name.to_owned(),
                origin: origin.to_owned(),
                key_hash,
                allow_strokes: true,
                allow_output: true,
                allow_mute: true,
                enabled: true,
                created_at: now,
                last_seen_at: Some(now),
            },
        };
        Ok((app, key))
    }

    /// Signs the connection in, with every stream it may have.
    fn join(&self, conn: u64, app: &App, stream: TcpStream, out: SyncSender<Out>) -> Result<(), (u16, &'static str)> {
        let mut state = self.state.lock().unwrap();
        // Stopped while this one signed in: it would hear strokes with the server off.
        if state.listening.is_none() {
            return Err((1001, "Plover-life stopped its extensions server."));
        }
        if state.clients.len() >= MAX_CLIENTS {
            return Err((4009, "Too many apps are connected."));
        }
        let subs = Streams { strokes: true, output: true, status: true };
        let allow = Allow::of(app);
        let _ = out.try_send(Out::Text(messages::welcome(&app.id, &app.name, allow, effective(subs, allow)).into()));
        let _ = out.try_send(Out::Text(self.status_event(None, &state).into()));
        state.clients.push(Client { conn, app: app.id.clone(), name: app.name.clone(), out, stream, subs, allow, dropped: false });
        self.live.store(state.clients.len(), Ordering::SeqCst);
        drop(state);
        let _ = self.store.save_app(&App { last_seen_at: Some(now_s()), ..app.clone() });
        self.changed();
        Ok(())
    }

    /// The connection ended.
    fn leave(&self, conn: u64) {
        let mut state = self.state.lock().unwrap();
        let before = state.clients.len();
        state.clients.retain(|c| c.conn != conn);
        self.live.store(state.clients.len(), Ordering::SeqCst);
        let unmute = state.muted_by.as_ref().is_some_and(|(c, _)| *c == conn);
        if unmute {
            state.muted_by = None;
        }
        let left = before != state.clients.len();
        drop(state);
        if unmute {
            self.translator.set_muted(false);
            self.publish_status();
        }
        if left {
            self.changed();
        }
    }

    // ---------- requests ----------

    fn subscribe(&self, conn: u64, strokes: Option<bool>, output: Option<bool>, status: Option<bool>) -> Option<Streams> {
        let mut state = self.state.lock().unwrap();
        let client = state.clients.iter_mut().find(|c| c.conn == conn)?;
        let subs = &mut client.subs;
        subs.strokes = strokes.unwrap_or(subs.strokes);
        subs.output = output.unwrap_or(subs.output);
        subs.status = status.unwrap_or(subs.status);
        Some(effective(client.subs, client.allow))
    }

    fn status_for(&self, req: Option<&str>) -> String {
        let state = self.state.lock().unwrap();
        self.status_event(req, &state)
    }

    /// Practice mute, asked by a client.
    fn mute_from(&self, conn: u64, on: bool) -> Result<bool, String> {
        let mut state = self.state.lock().unwrap();
        let client = state.clients.iter().find(|c| c.conn == conn).ok_or("Not signed in.")?;
        if !client.allow.mute {
            return Err("Not allowed: mute. The user can allow it in Plover-life's Extensions.".into());
        }
        let name = client.name.clone();
        match (&state.muted_by, on) {
            (_, true) => state.muted_by = Some((conn, name)),
            (Some((holder, _)), false) if *holder == conn => state.muted_by = None,
            (Some((_, holder)), false) => return Err(format!("{holder} holds the mute.")),
            (None, false) => return Ok(false),
        }
        drop(state);
        self.translator.set_muted(on);
        self.publish_status();
        self.changed();
        Ok(on)
    }

    fn lookup(&self, text: &str, limit: usize) -> Result<String, String> {
        self.translator.search(text, limit)
    }

    // ---------- events ----------

    /// Sends to each client that wants it. Never waits: a client too far
    /// behind is cut off, and its reader cleans up.
    fn publish(&self, stream: Stream, build: impl FnOnce() -> String) {
        if self.live.load(Ordering::Relaxed) == 0 {
            return;
        }
        let mut state = self.state.lock().unwrap();
        if !state.clients.iter().any(|c| c.wants(stream)) {
            return;
        }
        let text: Arc<str> = build().into();
        for client in state.clients.iter_mut().filter(|c| c.wants(stream)) {
            if let Err(TrySendError::Full(_)) = client.out.try_send(Out::Text(text.clone())) {
                client.dropped = true;
                let _ = client.stream.shutdown(Shutdown::Both);
            }
        }
    }

    fn publish_status(&self) {
        if self.live.load(Ordering::Relaxed) == 0 {
            return;
        }
        let text = self.status_for(None);
        self.publish(Stream::Status, || text);
    }

    fn status_event(&self, req: Option<&str>, state: &State) -> String {
        let engine = self.engine.lock().unwrap().clone();
        let machine = self.machine.lock().unwrap().clone();
        messages::status(req, engine.as_ref(), machine.as_ref(), state.muted_by.as_ref().map(|(_, n)| n.as_str()))
    }

    /// The screens and the console hear the new state.
    fn changed(&self) {
        let status = self.status_json();
        self.tell(|l| l.extensions(&status));
    }

    fn tell(&self, event: impl Fn(&dyn ControlListener)) {
        let listeners = self.listeners.read().unwrap().clone();
        for listener in &listeners {
            event(listener.as_ref());
        }
    }

    // ---------- for the control center ----------

    /// `{ enabled, port, listening, error, pending, asking, muted, mutedBy, apps }` (`websocket.md` §11).
    pub fn status_json(&self) -> String {
        let apps = self.store.apps().unwrap_or_default();
        let mut state = self.state.lock().unwrap();
        drop_expired(&mut state);
        let pending = state.code.as_ref().map_or("null".into(), |c| {
            Object::new().str("code", &shown_code(&c.text)).num("expiresAt", c.expires_ms).str("forApp", c.for_app.as_deref().unwrap_or("")).build()
        });
        let asking = state.asking.as_ref().map_or("null".into(), |a| {
            Object::new()
                .str("app", &a.name)
                .str("origin", &a.origin)
                .str("forApp", a.for_app.as_deref().unwrap_or(""))
                .num("expiresAt", a.expires_ms)
                .build()
        });
        let apps: Vec<String> = apps
            .iter()
            .map(|a| {
                Object::new()
                    .str("id", &a.id)
                    .str("name", &a.name)
                    .str("origin", &a.origin)
                    .bool("connected", state.clients.iter().any(|c| c.app == a.id))
                    .raw("allow", &messages::allow_json(Allow::of(a)))
                    .bool("enabled", a.enabled)
                    .bool("hasKey", !a.key_hash.is_empty())
                    .num("createdAt", a.created_at)
                    .raw("lastSeenAt", &a.last_seen_at.map_or("null".into(), |t| t.to_string()))
                    .build()
            })
            .collect();
        Object::new()
            .bool("enabled", state.enabled)
            .num("port", state.listening.as_ref().map_or(state.port, |l| l.bound))
            .bool("listening", state.listening.is_some())
            .str("error", &state.error)
            .raw("pending", &pending)
            .raw("asking", &asking)
            .bool("muted", state.muted_by.is_some())
            .str("mutedBy", state.muted_by.as_ref().map_or("", |(_, n)| n))
            .raw("apps", &format!("[{}]", apps.join(",")))
            .build()
    }

    /// A new one-time code, replacing any other. `for_app`: a reset's.
    pub(crate) fn new_code(&self, for_app: Option<String>) -> Result<(String, u64), String> {
        let mut state = self.state.lock().unwrap();
        if state.listening.is_none() {
            return Err(if state.enabled { state.error.clone() } else { "Extensions are off. Turn them on first: ext on".into() });
        }
        let bytes = plover_api::random::bytes::<8>()?;
        let text: String = bytes.iter().map(|b| CODE_ALPHABET[usize::from(b % 32)] as char).collect();
        let expires_ms = now_ms() + CODE_LASTS.as_millis() as u64;
        state.code = Some(Code { text: text.clone(), expires: Instant::now() + CODE_LASTS, expires_ms, for_app, tries: 0 });
        drop(state);
        self.changed();
        Ok((shown_code(&text), expires_ms))
    }

    pub(crate) fn cancel_code(&self) -> bool {
        let had = self.state.lock().unwrap().code.take().is_some();
        if had {
            self.changed();
        }
        had
    }

    /// The user's answer to an app asking to pair: its name.
    pub(crate) fn answer(&self, allow: bool) -> Result<String, String> {
        let mut state = self.state.lock().unwrap();
        let asking = state.asking.as_mut().filter(|a| a.answer.is_none()).ok_or("No app is asking to pair.")?;
        asking.answer = Some(allow);
        let name = asking.name.clone();
        self.answered.notify_all();
        Ok(name)
    }

    /// By id, or by name if only one app has it.
    pub(crate) fn app_named(&self, name: &str) -> Result<App, String> {
        let apps = self.store.apps()?;
        if let Some(app) = apps.iter().find(|a| a.id == name) {
            return Ok(app.clone());
        }
        let mut found = apps.into_iter().filter(|a| a.name.eq_ignore_ascii_case(name));
        match (found.next(), found.next()) {
            (Some(app), None) => Ok(app),
            (Some(_), Some(_)) => Err(format!("More than one app is called {name}. Use its id (`ext` lists them).")),
            (None, _) => Err(format!("No paired app is called {name}. `ext` lists them.")),
        }
    }

    /// Saves the app's new permissions or pause, and tells its live sockets.
    pub(crate) fn update(&self, app: &App) -> Result<(), String> {
        self.store.save_app(app)?;
        let allow = Allow::of(app);
        let mut state = self.state.lock().unwrap();
        for client in state.clients.iter_mut().filter(|c| c.app == app.id) {
            if client.allow != allow {
                client.allow = allow;
                let _ = client.out.try_send(Out::Text(messages::allow(allow).into()));
            }
        }
        let unmute = !allow.mute && state.muted_by.as_ref().is_some_and(|(conn, _)| state.clients.iter().any(|c| c.conn == *conn && c.app == app.id));
        drop(state);
        if unmute {
            self.release_mute();
        }
        if !app.enabled {
            self.kick(&app.id, 4003, "Paused by the user.");
        }
        self.changed();
        Ok(())
    }

    /// Clears the key, closes the app's sockets, and makes a code for it.
    pub(crate) fn reset(&self, app: &App) -> Result<(String, u64), String> {
        self.store.save_app(&App { key_hash: String::new(), ..app.clone() })?;
        self.kick(&app.id, 4004, "The key was reset. Pair again.");
        self.new_code(Some(app.id.clone()))
    }

    pub(crate) fn forget(&self, app: &App) -> Result<(), String> {
        self.store.forget_app(&app.id)?;
        self.kick(&app.id, 4004, "Forgotten by the user. Pair again.");
        self.changed();
        Ok(())
    }

    /// Practice mute off, whoever holds it. Whether it was on.
    pub(crate) fn release_mute(&self) -> bool {
        let had = self.state.lock().unwrap().muted_by.take().is_some();
        if had {
            self.translator.set_muted(false);
            self.publish_status();
            self.changed();
        }
        had
    }

    /// Closes every socket of the app.
    fn kick(&self, app: &str, code: u16, reason: &str) {
        let mut state = self.state.lock().unwrap();
        let (gone, kept): (Vec<Client>, Vec<Client>) = std::mem::take(&mut state.clients).into_iter().partition(|c| c.app == app);
        state.clients = kept;
        self.live.store(state.clients.len(), Ordering::SeqCst);
        let unmute = state.muted_by.as_ref().is_some_and(|(conn, _)| gone.iter().any(|c| c.conn == *conn));
        drop(state);
        for client in &gone {
            client.close(code, reason);
        }
        if unmute {
            self.release_mute();
        }
    }
}

impl InputListener for Extensions {
    fn status(&self, status: &InputStatus) {
        *self.machine.lock().unwrap() = Some(status.clone());
        self.publish_status();
    }

    fn stroke(&self, stroke: &StrokeEvent) {
        self.publish(Stream::Strokes, || messages::stroke(stroke));
    }
}

impl TranslatorListener for Extensions {
    fn status(&self, status: &EngineStatus) {
        *self.engine.lock().unwrap() = Some(status.clone());
        self.publish_status();
    }

    fn translated(&self, translated: &Translated) {
        self.publish(Stream::Output, || messages::output(translated));
    }
}

/// What a client gets: what it asked for, of what it may have.
fn effective(subs: Streams, allow: Allow) -> Streams {
    Streams { strokes: subs.strokes && allow.strokes, output: subs.output && allow.output, status: subs.status }
}

fn drop_expired(state: &mut State) {
    if state.code.as_ref().is_some_and(|c| Instant::now() >= c.expires) {
        state.code = None;
    }
}

/// `K7QM2XPD` as `K7QM-2XPD`.
fn shown_code(text: &str) -> String {
    format!("{}-{}", &text[..4], &text[4..])
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn now_s() -> i64 {
    (now_ms() / 1000) as i64
}
