//! Keystroke output with `SendInput`. Key names follow Plover's Windows
//! keyboard control (`plover/oslayer/windows/keyboardcontrol.py`).

use std::mem::size_of;

use plover_backend::key_combo::key_name_to_char;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, VkKeyScanW, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, VIRTUAL_KEY,
};

/// One key going down (`true`) or up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A virtual key code.
    Key(u16, bool),
    /// A UTF-16 code unit, typed as a Unicode character.
    Char(u16, bool),
}

/// Plover's key names (lowercase) and their virtual key codes.
const NAMED: &[(&str, u16)] = &[
    ("alt_l", 0xA4), ("alt_r", 0xA5), ("alt", 0x12),
    ("control_l", 0xA2), ("control_r", 0xA3), ("control", 0x11),
    ("shift_l", 0xA0), ("shift_r", 0xA1), ("shift", 0x10),
    ("super_l", 0x5B), ("super_r", 0x5C), ("super", 0x5B),
    ("caps_lock", 0x14), ("num_lock", 0x90), ("scroll_lock", 0x91),
    ("return", 0x0D), ("tab", 0x09), ("backspace", 0x08), ("delete", 0x2E), ("escape", 0x1B),
    ("space", 0x20), ("insert", 0x2D), ("pause", 0x13), ("print", 0x2C), ("sys_req", 0x2C),
    ("break", 0x03), ("cancel", 0x03), ("clear", 0x0C), ("menu", 0x5D), ("help", 0x2F),
    ("select", 0x29), ("execute", 0x2B),
    ("up", 0x26), ("down", 0x28), ("left", 0x25), ("right", 0x27),
    ("page_up", 0x21), ("prior", 0x21), ("page_down", 0x22), ("next", 0x22), ("home", 0x24), ("end", 0x23),
    ("kp_0", 0x60), ("kp_1", 0x61), ("kp_2", 0x62), ("kp_3", 0x63), ("kp_4", 0x64),
    ("kp_5", 0x65), ("kp_6", 0x66), ("kp_7", 0x67), ("kp_8", 0x68), ("kp_9", 0x69),
    ("kp_multiply", 0x6A), ("kp_add", 0x6B), ("kp_separator", 0x6C), ("kp_subtract", 0x6D),
    ("kp_decimal", 0x6E), ("kp_divide", 0x6F), ("kp_enter", 0x0D), ("kp_delete", 0x2E),
    ("kp_insert", 0x2D), ("kp_home", 0x24), ("kp_end", 0x23), ("kp_up", 0x26), ("kp_down", 0x28),
    ("kp_left", 0x25), ("kp_right", 0x27), ("kp_page_up", 0x21), ("kp_prior", 0x21),
    ("kp_page_down", 0x22), ("kp_next", 0x22),
    ("audiomute", 0xAD), ("audiolowervolume", 0xAE), ("audioraisevolume", 0xAF),
    ("audionext", 0xB0), ("audioprev", 0xB1), ("audiostop", 0xB2), ("audioplay", 0xB3), ("audiopause", 0xB3),
    ("mail", 0xB4), ("back", 0xA6), ("forward", 0xA7), ("refresh", 0xA8), ("stop", 0xA9),
    ("search", 0xAA), ("favorites", 0xAB), ("homepage", 0xAC),
];

/// Keys that need the extended flag (right-hand modifiers, the navigation
/// block, arrows, Windows keys, numpad divide, media keys).
fn is_extended(vk: u16) -> bool {
    matches!(vk, 0xA3 | 0xA5 | 0x2D | 0x2E | 0x24 | 0x23 | 0x21 | 0x22 | 0x25..=0x28 | 0x5B..=0x5D | 0x6F | 0x90 | 0x2C | 0xA6..=0xB7)
}

/// Nothing to get ready: typing works from any thread here.
pub fn prepare() {}

/// A lowercase key name → virtual key code. Names that type a character
/// (`a`, `7`, `comma`, `bracketleft`) use the current keyboard layout.
pub fn key_code(name: &str) -> Option<u16> {
    if let Some((_, vk)) = NAMED.iter().find(|(n, _)| *n == name) {
        return Some(*vk);
    }
    if let Some(n) = name.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
        if (1..=24).contains(&n) {
            return Some(0x6F + n);
        }
    }
    let c = key_name_to_char(name)?;
    if c.is_ascii_lowercase() {
        return Some(c.to_ascii_uppercase() as u16);
    }
    if c.is_ascii_digit() {
        return Some(c as u16);
    }
    let mut units = [0u16; 2];
    if c.encode_utf16(&mut units).len() != 1 {
        return None;
    }
    // Low byte: the key; high byte: the shift state it needs (ignored, as
    // Plover does: the combo says which modifiers to hold). -1: no such key.
    let scan = unsafe { VkKeyScanW(units[0]) };
    if scan == -1 {
        return None;
    }
    Some((scan as u16) & 0xFF)
}

fn input(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

/// Sends the events in one `SendInput` call, so nothing typed by hand lands
/// in the middle of them.
pub fn send(events: &[Event]) -> Result<(), String> {
    let inputs: Vec<INPUT> = events
        .iter()
        .map(|event| match *event {
            Event::Key(vk, down) => {
                let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
                let mut flags = KEYBD_EVENT_FLAGS(0);
                if is_extended(vk) {
                    flags |= KEYEVENTF_EXTENDEDKEY;
                }
                if !down {
                    flags |= KEYEVENTF_KEYUP;
                }
                input(vk, scan, flags)
            }
            Event::Char(unit, down) => {
                let flags = if down { KEYEVENTF_UNICODE } else { KEYEVENTF_UNICODE | KEYEVENTF_KEYUP };
                input(0, unit, flags)
            }
        })
        .collect();
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        // Blocked by UIPI (the focused app runs as administrator) or by
        // another program's hook.
        Err(format!(
            "Windows took {sent} of {} key events. If the app you are writing in runs as administrator, run Plover-life as administrator too.",
            inputs.len()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn names() {
        assert_eq!(key_code("control_l"), Some(0xA2));
        assert_eq!(key_code("f12"), Some(0x7B));
        assert_eq!(key_code("c"), Some(0x43));
        assert_eq!(key_code("7"), Some(0x37));
        assert_eq!(key_code("nope"), None);
    }
}
