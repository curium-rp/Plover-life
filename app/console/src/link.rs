//! Where a command goes: to the running app, else to a center of our own.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use plover_frontend::control::{first_word_at, remote, Reply, DONE};
use plover_frontend::{typing, Control};

/// For a command: loading dictionaries can take some seconds.
const WAIT: Duration = Duration::from_secs(30);
/// For the screen's look once a second, which loads nothing.
const LOOK_WAIT: Duration = Duration::from_secs(3);
/// For the app to be gone after `stop`.
const STOP_WAIT: Duration = Duration::from_secs(8);

/// One command, and how long to wait for its answer.
type Ask = Box<dyn Fn(&[String], Duration) -> Reply>;

pub struct Link {
    ask: Ask,
}

impl Link {
    /// A wait for the app ends early once `stop` is true.
    pub fn new(stop: fn() -> bool) -> Link {
        Link::with(Control::standalone(), stop)
    }

    /// `own` is used only while no app is running.
    pub(crate) fn with(own: Control, stop: fn() -> bool) -> Link {
        let own = Arc::new(own);
        let ask = move |args: &[String], wait: Duration| {
            let args = with_full_path(args);
            match remote::send(own.userdata(), &args, wait, stop) {
                // Answered once it is gone, so a start right after works.
                Ok(Some(reply)) if reply.code == DONE && args.first().is_some_and(|name| name == "stop") => {
                    if typing::wait_until_stopped(own.userdata(), STOP_WAIT) {
                        Reply::done("Steno stopped.")
                    } else {
                        Reply::failed("It was told to stop and is still running.")
                    }
                }
                Ok(Some(reply)) => reply,
                Ok(None) => own.execute(&args),
                // Not retried here: the app may have done it.
                Err(error) => Reply::failed(error),
            }
        };
        Link { ask: Box::new(ask) }
    }

    /// To the center this console hosts: no pipe. `stop` sets `quit`.
    pub(crate) fn hosting(control: Arc<Control>, quit: Arc<AtomicBool>) -> Link {
        let ask = move |args: &[String], _: Duration| {
            let reply = control.execute(&with_full_path(args));
            if reply.then_quit {
                quit.store(true, Ordering::SeqCst);
            }
            reply
        };
        Link { ask: Box::new(ask) }
    }

    /// Asked each time, so the app can start or quit while the console is open.
    pub fn run(&self, args: &[String]) -> Reply {
        (self.ask)(args, WAIT)
    }

    /// For `status`, which the screen can't be held up by.
    pub fn look(&self, args: &[String]) -> Reply {
        (self.ask)(args, LOOK_WAIT)
    }

    #[cfg(test)]
    pub fn pretend(answer: impl Fn(&[String]) -> Reply + 'static) -> Link {
        Link { ask: Box::new(move |args, _| answer(args)) }
    }
}

/// `include` names a file from this terminal's folder, which the app doesn't share.
fn with_full_path(args: &[String]) -> Vec<String> {
    let mut args = args.to_vec();
    if args.first().is_some_and(|name| name == "include")
        && let Some(at) = first_word_at(&args)
        && Path::new(&args[at]).exists()
        && let Ok(full) = std::path::absolute(&args[at])
    {
        args[at] = full.to_string_lossy().into_owned();
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn include_sends_the_file_in_full_and_no_option() {
        // Both exist here: tests run in the crate's folder.
        let args = ["include", "--theory", "src", "Cargo.toml"].map(str::to_owned);
        let sent = with_full_path(&args);
        assert_eq!(sent[2], "src");
        assert!(Path::new(&sent[3]).is_absolute(), "{sent:?}");
    }
}
