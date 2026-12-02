//! Keystroke output with CGEvent, as Plover does it: a character's own key
//! where the layout has one, else a Unicode event.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::cf::{Owned, Pool};
use super::keys::{self, Post};
use super::{ffi, layout, permission};

pub use super::keys::Event;

/// Marks what is sent here ("PLOVER"), so the tap never reads it as steno.
pub(super) const TAG: i64 = 0x504C_4F56_4552;

/// Plover's pause after a key goes down.
const PAUSE: Duration = Duration::from_micros(500);
/// How long a yes about the permission holds. A no is asked again each time.
const PERMITTED_FOR: Duration = Duration::from_secs(1);

/// When typing was last allowed. Held while sending, so two sends don't mix.
static SENDING: Mutex<Option<Instant>> = Mutex::new(None);

/// Reads the keyboard layout. Call it on the main thread, at the start.
pub fn prepare() {
    layout::prepare();
}

/// A lowercase key name → keycode.
pub fn key_code(name: &str) -> Option<u16> {
    keys::key_code(name, &layout::current())
}

/// Posts the events in one go, under one lock.
pub fn send(events: &[Event]) -> Result<(), String> {
    let mut permitted = SENDING.lock().unwrap_or_else(|e| e.into_inner());
    if !permitted.is_some_and(|at| at.elapsed() < PERMITTED_FOR) {
        *permitted = None;
        if !permission::can_post() {
            permission::ask();
            return Err(format!("macOS doesn't let Plover-life type. {}", permission::HOW));
        }
        *permitted = Some(Instant::now());
    }
    let posts = keys::plan(events, &layout::current());
    if posts.is_empty() {
        return Ok(());
    }
    let _pool = Pool::new();
    // SAFETY: each Create gives a +1 reference, which `Owned` releases.
    unsafe {
        let source = Owned::new(ffi::CGEventSourceCreate(ffi::kCGEventSourceStateHIDSystemState))
            .ok_or("macOS gave no event source to type with.")?;
        // Else the keyboard can be deaf for 0.25 s after each stroke.
        ffi::CGEventSourceSetLocalEventsSuppressionInterval(source.get(), 0.0);
        // All made before any is posted, so a failure leaves no key held.
        let made: Option<Vec<_>> = posts.iter().map(|&post| make(&source, post)).collect();
        for (event, post) in made.ok_or("macOS made no key event.")?.iter().zip(&posts) {
            ffi::CGEventPost(ffi::kCGSessionEventTap, event.get());
            if post.needs_pause() {
                std::thread::sleep(PAUSE);
            }
        }
    }
    Ok(())
}

/// # Safety
/// `source` is an event source.
unsafe fn make(source: &Owned<std::ffi::c_void>, post: Post) -> Option<Owned<std::ffi::c_void>> {
    let (code, down) = match post {
        Post::Key { code, down, .. } => (code, down),
        Post::Text { down, .. } => (0, down),
    };
    // SAFETY: the source is the caller's and the event is ours. The string's
    // units are live for the call, which copies them.
    unsafe {
        let event = Owned::new(ffi::CGEventCreateKeyboardEvent(source.get(), code, down))?;
        ffi::CGEventSetIntegerValueField(event.get(), ffi::kCGEventSourceUserData, TAG);
        let flags = match post {
            Post::Key { flags, .. } => flags,
            Post::Text { c, .. } => {
                let mut units = [0u16; 2];
                let text = c.encode_utf16(&mut units);
                ffi::CGEventKeyboardSetUnicodeString(event.get(), text.len() as ffi::UniCharCount, text.as_ptr());
                Some(0)
            }
        };
        if let Some(flags) = flags {
            let own = ffi::CGEventGetFlags(event.get()) & !keys::NOT_THE_USERS;
            ffi::CGEventSetFlags(event.get(), own | flags);
        }
        Some(event)
    }
}
