//! `plover-life console` in a terminal: the setup screen, with steno typing
//! behind it, unless the GUI or another console types already. Then the
//! screen only controls that one.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use plover_frontend::control::{DONE, FAILED};
use plover_frontend::headless::{Headless, Notice, Report, Start};
use plover_frontend::{desktop, terminal};

use crate::link::Link;
use crate::screen::{self, Host};
use crate::text::safe;

const LOOK: Duration = Duration::from_millis(100);
/// For keys already typed to reach the terminal, to be thrown away.
const LAST_KEYS: Duration = Duration::from_millis(60);
/// The screen looks for `quit` at least once a second.
const SCREEN_WAIT: Duration = Duration::from_millis(1500);

pub fn run() -> i32 {
    let (lines, notices) = mpsc::channel();
    let quit = Arc::new(AtomicBool::new(false));
    let to_tray = Arc::new(AtomicBool::new(false));
    let (asked, told) = (quit.clone(), lines.clone());
    // Called on machine and loader threads: it only passes the notice on.
    let report: Report = Arc::new(move |notice| match notice {
        Notice::Quit => asked.store(true, Ordering::SeqCst),
        notice => {
            let _ = told.send(notice);
        }
    });
    // Before steno starts: the terminal closing must stop the machine.
    let started = terminal::Running::open().and_then(|running| match Headless::start(report) {
        Ok(Start::Started(steno)) => Ok(Ok((running, steno))),
        Ok(Start::Taken(why)) => Ok(Err(why)),
        Err(error) => Err(error),
    });
    let (running, steno) = match started {
        Ok(Ok(both)) => both,
        // Only the remote control: it still searches and edits.
        not => {
            let _ = lines.send(match not {
                Ok(Err(why)) => Notice::Line(why),
                Err(error) => Notice::Problem(format!("Steno didn't start: {error}")),
                Ok(Ok(_)) => unreachable!(),
            });
            return show(Link::new(terminal::interrupted), Host { notices, quit, to_tray, hosting: false });
        }
    };

    let control = steno.control();
    let host = Host { notices, quit: quit.clone(), to_tray: to_tray.clone(), hosting: true };
    // Steno keeps the main thread: on macOS it runs the event loop there.
    let shown = std::thread::Builder::new().name("console-screen".into()).spawn(move || {
        let link = Link::hosting(control, host.quit.clone());
        show(link, host)
    });
    let shown = match shown {
        Ok(shown) => shown,
        Err(error) => {
            steno.stop();
            return failed(&format!("Could not start the screen: {error}"));
        }
    };
    while !shown.is_finished() && !running.stop_asked() {
        desktop::wait(LOOK);
    }
    // The screen puts the terminal back first.
    quit.store(true, Ordering::SeqCst);
    let started = Instant::now();
    while !shown.is_finished() && started.elapsed() < SCREEN_WAIT {
        std::thread::sleep(Duration::from_millis(10));
    }
    steno.stop();
    // Steno typed into this terminal must not be left for the shell to run.
    std::thread::sleep(LAST_KEYS);
    running.discard_typed();
    let code = if shown.is_finished() { shown.join().unwrap_or(FAILED) } else { DONE };
    if to_tray.load(Ordering::SeqCst) && desktop::has_screen() && !terminal::spawn_detached(&["--tray"]) {
        eprintln!("Could not start Plover-life in the tray.");
    }
    code
}

fn show(link: Link, host: Host) -> i32 {
    screen::run(link, host).unwrap_or_else(|error| failed(&error))
}

fn failed(error: &str) -> i32 {
    eprintln!("{}", error.lines().map(safe).collect::<Vec<_>>().join("\n"));
    FAILED
}
