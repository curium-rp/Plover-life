//! The low-level keyboard hook (`WH_KEYBOARD_LL`). It runs on its own thread
//! with a message loop; Windows calls [`hook_proc`] on that thread for every
//! key, system wide. The hook must answer fast, so events go out through a
//! channel to a dispatcher thread that calls the sink.

use std::sync::mpsc;
use std::sync::Mutex;
use std::thread::JoinHandle;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION,
    KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_QUIT,
    WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::keyboard::{code_for_scancode, dispatch, EventTx, KeyAction, KeyboardState};
use crate::machine::{MachineEvent, Sink};

struct Active {
    state: KeyboardState,
    tx: EventTx,
}

/// The hook procedure has no user data, so its state is global. One keyboard
/// machine runs at a time.
static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);

pub struct Hook {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
    dispatcher: Option<JoinHandle<()>>,
}

impl Hook {
    pub fn start(state: KeyboardState, sink: Sink) -> Result<Hook, String> {
        let rx = {
            let mut active = ACTIVE.lock().map_err(|_| "keyboard hook state is poisoned".to_string())?;
            if active.is_some() {
                return Err("The keyboard is already in use as a steno machine.".into());
            }
            let (tx, rx) = mpsc::channel();
            *active = Some(Active { state, tx });
            rx
        };
        let dispatcher = std::thread::Builder::new()
            .name("keyboard-events".into())
            .spawn(move || dispatch(rx, sink))
            .map_err(|e| e.to_string());
        let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
        let thread = std::thread::Builder::new().name("keyboard-hook".into()).spawn(move || run(ready_tx));

        let fail = |error: String, thread: Option<JoinHandle<()>>, dispatcher: Option<JoinHandle<()>>| {
            *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = None; // ends the dispatcher
            if let Some(t) = thread { let _ = t.join(); }
            if let Some(d) = dispatcher { let _ = d.join(); }
            Err(error)
        };
        let dispatcher = match dispatcher {
            Ok(d) => d,
            Err(e) => return fail(e, None, None),
        };
        let thread = match thread {
            Ok(t) => t,
            Err(e) => return fail(e.to_string(), None, Some(dispatcher)),
        };
        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(Hook { thread_id, thread: Some(thread), dispatcher: Some(dispatcher) }),
            Ok(Err(e)) => fail(format!("Could not hook the keyboard: {e}"), Some(thread), Some(dispatcher)),
            Err(_) => fail("The keyboard hook thread stopped.".into(), Some(thread), Some(dispatcher)),
        }
    }

    pub fn stop(mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if let Some(d) = self.dispatcher.take() {
            let _ = d.join();
        }
    }
}

/// Runs `f` on the live keyboard state and sends the events it made.
pub fn with_state(f: impl FnOnce(&mut KeyboardState, &mut Vec<MachineEvent>)) {
    if let Ok(mut active) = ACTIVE.lock() {
        if let Some(active) = active.as_mut() {
            let mut events = Vec::new();
            f(&mut active.state, &mut events);
            for event in events {
                let _ = active.tx.send(event);
            }
        }
    }
}

fn run(ready: mpsc::Sender<Result<u32, String>>) {
    unsafe {
        let thread_id = GetCurrentThreadId();
        let module = GetModuleHandleW(PCWSTR::null()).ok().map(|m| HINSTANCE(m.0));
        let hook = match SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), module, 0) {
            Ok(hook) => hook,
            Err(e) => {
                let _ = ready.send(Err(e.message()));
                return;
            }
        };
        let _ = ready.send(Ok(thread_id));
        let mut msg = MSG::default();
        // 0 is WM_QUIT, -1 an error: either ends the loop.
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {}
        let _ = UnhookWindowsHookEx(hook);
    }
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, lparam points at a KBDLLHOOKSTRUCT.
        let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let message = wparam.0 as u32;
        let is_down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
        let is_up = message == WM_KEYUP || message == WM_SYSKEYUP;
        // Keys we send ourselves (and other injected input) are never read.
        if (is_down || is_up) && kb.flags.0 & LLKHF_INJECTED.0 == 0 {
            let key = code_for_scancode(kb.scanCode, kb.flags.0 & LLKHF_EXTENDED.0 != 0);
            let mut action = KeyAction::Pass;
            with_state(|state, events| {
                if is_down {
                    state.sync_modifiers(|vk| unsafe { GetAsyncKeyState(vk as i32) < 0 });
                }
                action = state.key(kb.vkCode, key, is_down, events);
            });
            if action == KeyAction::Swallow {
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}
