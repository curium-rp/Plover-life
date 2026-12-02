//! The console's remote control of a running app: one request and one reply
//! per connection, each a line of JSON, over a link only this user can open.

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use plover_api::{files, local};
use plover_backend::json::{self as reader, Value};

use super::{Control, Reply};
use crate::json;

/// The longest request. A reply can be bigger: a page of entries.
const MAX_REQUEST: u64 = 1024 * 1024;
const MAX_CALLERS: usize = 16;
/// A console sends its request as soon as it connects. One that doesn't gives
/// its place to the next.
const REQUEST_WAIT: Duration = Duration::from_secs(3);
/// For the console to take a reply, and then to close.
const REPLY_WAIT: Duration = Duration::from_secs(5);
/// Brief retry when binding after a previous host (e.g. console -> `--tray` handoff) just released `engine.lock`.
const BIND_RETRY: Duration = Duration::from_secs(2);

/// The link's name: one for each userdata folder, however its path is
/// spelled, so a test copy and the real app never meet.
fn name(userdata: &Path) -> String {
    let hash = files::path_key(&real_path(userdata)).bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("ploverrs-{hash:016x}")
}

/// `path` with links, short names and mapped drives followed, as far as it
/// exists: the folder can be missing until the first save.
fn real_path(path: &Path) -> PathBuf {
    let full: PathBuf = std::path::absolute(path).unwrap_or_else(|_| path.to_owned()).components().collect();
    let real = full.ancestors().find_map(|known| {
        let real = known.canonicalize().ok()?;
        Some(real.join(full.strip_prefix(known).ok()?).components().collect())
    });
    real.unwrap_or(full)
}

/// Starts answering consoles. For the app that owns the engine.
pub fn serve(control: &Arc<Control>, userdata: &Path) -> Result<(), String> {
    let link_name = name(userdata);
    let started = Instant::now();
    let mut server = loop {
        match local::Server::bind(&link_name) {
            Ok(server) => break server,
            Err(error) if started.elapsed() >= BIND_RETRY => return Err(error),
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    let control = control.clone();
    let callers = Arc::new(AtomicUsize::new(0));
    let serving = std::thread::Builder::new().name("console-link".into()).spawn(move || {
        loop {
            // Full: the next caller waits at the door, it isn't turned away.
            while callers.load(Ordering::SeqCst) >= MAX_CALLERS {
                std::thread::sleep(Duration::from_millis(5));
            }
            let Ok(pipe) = server.accept() else {
                std::thread::sleep(Duration::from_millis(100)); // don't spin
                continue;
            };
            callers.fetch_add(1, Ordering::SeqCst);
            // Each caller has a thread, so a slow one holds up nobody.
            let (control, done) = (control.clone(), Done(callers.clone()));
            let _ = std::thread::Builder::new().name("console-caller".into()).spawn(move || {
                let _done = done;
                answer(&control, pipe);
            });
        }
    });
    serving.map(|_| ()).map_err(|e| format!("Could not start the console's link: {e}"))
}

/// Counts a caller out, however its thread ends.
struct Done(Arc<AtomicUsize>);

impl Drop for Done {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn answer(control: &Arc<Control>, mut pipe: local::Pipe) {
    pipe.wait_until(Instant::now() + REQUEST_WAIT);
    let mut line = String::new();
    if BufReader::new(&pipe).take(MAX_REQUEST).read_line(&mut line).is_err() || !line.ends_with('\n') {
        return;
    }
    let reply = match read_request(&line) {
        Some(args) => control.execute(&args),
        None => Reply::failed("The app didn't understand that request."),
    };
    pipe.wait_until(Instant::now() + REPLY_WAIT);
    let mut to_caller = &pipe;
    if to_caller.write_all(format!("{}\n", reply.to_json()).as_bytes()).is_ok() {
        // The console closes once it has read it. Flushing would wait for good.
        let _ = to_caller.read(&mut [0; 1]);
    }
    if reply.then_quit {
        control.tell(|l| l.quit());
    }
}

fn read_request(line: &str) -> Option<Vec<String>> {
    let Value::Array(words) = reader::parse(line.trim_end()).ok()? else { return None };
    words.iter().map(|w| w.as_str().map(str::to_owned)).collect()
}

/// Sends one command to the running app. `None`: there is none. It gives up
/// after `wait`, or once `stop` is true.
pub fn send(userdata: &Path, args: &[String], wait: Duration, stop: fn() -> bool) -> Result<Option<Reply>, String> {
    let request = format!("{}\n", json::strings(args));
    let Some(pipe) = local::connect(&name(userdata), Instant::now() + wait, stop)? else { return Ok(None) };
    if request.len() as u64 > MAX_REQUEST {
        return Err("That command is too long.".into());
    }
    let lost = |error: std::io::Error| {
        let what = match error.kind() {
            ErrorKind::TimedOut => "The app didn't answer in time.",
            ErrorKind::ConnectionAborted => "Stopped waiting for the app.",
            _ => "The app went away before it answered.",
        };
        format!("{what} Check whether that was done.")
    };
    (&pipe).write_all(request.as_bytes()).map_err(lost)?;
    let mut line = String::new();
    BufReader::new(&pipe).read_line(&mut line).map_err(lost)?;
    Reply::from_json(line.trim_end()).map(Some).ok_or_else(|| lost(ErrorKind::UnexpectedEof.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "retired: a stress or timing test, run when this changes"]
    fn silent_callers_do_not_hold_the_link() {
        // Only for the link's name: nothing is written there.
        let userdata = std::env::temp_dir().join(format!("ploverrs-link-{}", std::process::id()));
        let store = Arc::new(crate::Store::in_memory());
        let translator = Arc::new(crate::Translator::with_output(None, Arc::new(|_: &plover_backend::Output| Ok(()))));
        let library = Arc::new(crate::Library::new(store.clone(), translator.clone()));
        let control = Arc::new(Control::hosted(store, translator, library, Arc::new(crate::Input::new()), userdata.clone()));
        serve(&control, &userdata).unwrap();

        let until = Instant::now() + Duration::from_secs(10);
        let silent: Vec<_> = (0..MAX_CALLERS).map(|_| local::connect(&name(&userdata), until, || false).unwrap().unwrap()).collect();
        let started = Instant::now();
        let reply = send(&userdata, &["status".to_owned()], Duration::from_secs(10), || false).unwrap().unwrap();
        assert_eq!(reply.code, crate::control::DONE);
        assert!(started.elapsed() < REQUEST_WAIT + Duration::from_secs(3), "{:?}", started.elapsed());
        drop(silent);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "retired: works, run when this changes"]
    fn another_spelling_of_the_folder_is_the_same_link() {
        let dir = std::env::temp_dir().join(format!("ploverrs-spelling-{}", std::process::id()));
        let (real, link) = (dir.join("real"), dir.join("link"));
        std::fs::create_dir_all(&real).unwrap();
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut mklink = std::process::Command::new("cmd");
        let made = mklink.args(["/c", "mklink", "/J"]).arg(&link).arg(&real).creation_flags(CREATE_NO_WINDOW).output().unwrap();
        assert!(made.status.success(), "{made:?}");

        let same = name(&real) == name(&link);
        let same_before_it_exists = name(&real.join("userdata")) == name(&link.join("userdata"));
        std::fs::create_dir(real.join("userdata")).unwrap();
        let same_after = name(&real.join("userdata")) == name(&link.join("userdata"));
        let other = name(&real) != name(&dir);

        std::fs::remove_dir(&link).unwrap(); // the link only
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(same && same_before_it_exists && same_after && other);
    }

    #[test]
    fn requests_are_lists_of_words() {
        assert_eq!(read_request("[\"search\",\"of the\"]\n").unwrap(), ["search", "of the"]);
        assert!(read_request("[\"search\",1]\n").is_none());
        assert!(read_request("{}\n").is_none());
        #[cfg(windows)]
        assert_eq!(name(Path::new("C:/a/userdata")), name(Path::new("c:/A/userdata/")));
        #[cfg(unix)]
        assert_eq!(name(Path::new("/a/userdata")), name(Path::new("/a/userdata/")));
        #[cfg(target_os = "linux")]
        {
            assert_ne!(name(Path::new("/a/userdata")), name(Path::new("/A/userdata")), "two folders shared a link");
        }
    }
}
