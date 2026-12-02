//! A copy of the keyboard layout. Text Input Source calls are for the main
//! thread, and strokes come on others, so those only read the copy and never
//! wait for the main thread.

use std::ffi::c_void;
use std::ptr::null;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::cf::Owned;
use super::ffi;
use super::keys::{Layout, Press, Table};

static LAYOUT: Mutex<Option<Arc<Layout>>> = Mutex::new(None);
static WATCHING: AtomicBool = AtomicBool::new(false);

// UCKeyTranslate's modifier state: Carbon's modifiers, shifted right by 8.
const SHIFT: u32 = 0x02;
const OPTION: u32 = 0x08;

/// The copy. Empty before [`prepare`]: text then goes out as Unicode.
pub(super) fn current() -> Arc<Layout> {
    LAYOUT.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default()
}

/// Reads the layout, and again whenever it changes. Main thread only:
/// elsewhere it does nothing.
pub(super) fn prepare() {
    // SAFETY: it takes nothing.
    if unsafe { ffi::pthread_main_np() } == 0 {
        return;
    }
    refresh();
    if WATCHING.swap(true, Ordering::SeqCst) {
        return;
    }
    // SAFETY: on the main thread, whose run loop gets the notification. The
    // callback uses none of its arguments, and the observer is only a name.
    unsafe {
        ffi::CFNotificationCenterAddObserver(
            ffi::CFNotificationCenterGetDistributedCenter(),
            (&raw const WATCHING).cast(),
            changed,
            ffi::kTISNotifySelectedKeyboardInputSourceChanged,
            null(),
            ffi::CFNotificationSuspensionBehaviorDeliverImmediately,
        );
    }
}

extern "C" fn changed(
    _center: ffi::CFNotificationCenterRef,
    _observer: *mut c_void,
    _name: ffi::CFStringRef,
    _object: *const c_void,
    _about: ffi::CFDictionaryRef,
) {
    // SAFETY: it takes nothing.
    if unsafe { ffi::pthread_main_np() } != 0 {
        refresh();
    }
}

fn refresh() {
    // SAFETY: only `prepare` and `changed` call this, on the main thread.
    // Each Copy gives a +1 reference, which `Owned` releases.
    let layout = unsafe {
        let table = |copied: ffi::TISInputSourceRef| Owned::new(copied).and_then(|source| read(&source)).unwrap_or_default();
        Layout {
            // An input method has no layout data.
            text: table(ffi::TISCopyCurrentKeyboardInputSource()),
            combos: table(ffi::TISCopyCurrentKeyboardLayoutInputSource()),
            latin: table(ffi::TISCopyCurrentASCIICapableKeyboardLayoutInputSource()),
        }
    };
    *LAYOUT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(layout));
}

/// # Safety
/// Main thread, and `source` is an input source.
unsafe fn read(source: &Owned<c_void>) -> Option<Table> {
    // SAFETY: the data belongs to `source`, which outlives every use of it here.
    unsafe {
        let data = ffi::TISGetInputSourceProperty(source.get(), ffi::kTISPropertyUnicodeKeyLayoutData);
        if data.is_null() {
            return None;
        }
        let layout = ffi::CFDataGetBytePtr(data.cast_const());
        if layout.is_null() {
            return None;
        }
        let keyboard = u32::from(ffi::LMGetKbdType());
        Some(Table::read(|press| types(layout.cast(), keyboard, press)))
    }
}

/// The one character `press` types. A dead key types none.
fn types(layout: *const c_void, keyboard: u32, press: Press) -> Option<char> {
    let held = if press.shift { SHIFT } else { 0 } | if press.option { OPTION } else { 0 };
    let mut units = [0u16; 8];
    let (mut dead, mut length): (u32, ffi::UniCharCount) = (0, 0);
    // SAFETY: `layout` is live layout data (see `read`), and the outs are live
    // with the room given. "Down" and no options, so a dead key sets `dead`.
    let status = unsafe {
        ffi::UCKeyTranslate(
            layout,
            press.code,
            ffi::kUCKeyActionDown,
            held,
            keyboard,
            0,
            &mut dead,
            units.len() as ffi::UniCharCount,
            &mut length,
            units.as_mut_ptr(),
        )
    };
    if status != 0 || dead != 0 {
        return None;
    }
    let mut typed = char::decode_utf16(units.get(..length as usize)?.iter().copied());
    match (typed.next(), typed.next()) {
        (Some(Ok(c)), None) => Some(c),
        _ => None,
    }
}
