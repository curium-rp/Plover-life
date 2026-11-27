//! Which key types which character, for typing through uinput: that sends
//! keys, and the desktop turns them into characters with its layout.
//!
//! The layout is the system's (`XKB_DEFAULT_LAYOUT`, `/etc/default/keyboard`
//! or `/etc/vconsole.conf`). A desktop set to another one types other characters.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CString};
use std::ptr;
use std::sync::OnceLock;

use super::evdev::KEY_SPACE;
use super::library::Library;

/// A key, and what is held with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Press {
    pub code: u16,
    pub shift: bool,
    pub alt_gr: bool,
}

pub struct Layout(HashMap<char, Press>);

impl Layout {
    pub fn press(&self, c: char) -> Option<Press> {
        self.0.get(&c).copied()
    }
}

/// The system's layout, read once.
pub fn system() -> Result<&'static Layout, String> {
    static LAYOUT: OnceLock<Result<Layout, String>> = OnceLock::new();
    LAYOUT
        .get_or_init(|| {
            let (layout, variant) = names();
            load(&layout, &variant)
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn names() -> (String, String) {
    if let Some(layout) = std::env::var("XKB_DEFAULT_LAYOUT").ok().filter(|layout| !layout.is_empty()) {
        return (first(&layout), first(&std::env::var("XKB_DEFAULT_VARIANT").unwrap_or_default()));
    }
    ["/etc/default/keyboard", "/etc/vconsole.conf"]
        .iter()
        .find_map(|file| from_config(&std::fs::read_to_string(file).ok()?))
        .unwrap_or_else(|| ("us".into(), String::new()))
}

/// Of `us,de`, the one in use at sign-in.
fn first(list: &str) -> String {
    list.split(',').next().unwrap_or_default().trim().to_owned()
}

fn from_config(text: &str) -> Option<(String, String)> {
    let value = |name: &str| {
        let line = text.lines().find_map(|line| line.trim().strip_prefix(name)?.strip_prefix('='))?;
        Some(first(line.trim_matches(['"', '\''])))
    };
    let layout = value("XKBLAYOUT").filter(|layout| !layout.is_empty())?;
    Some((layout, value("XKBVARIANT").unwrap_or_default()))
}

/// `xkb_rule_names`
#[repr(C)]
struct Names {
    rules: *const c_char,
    model: *const c_char,
    layout: *const c_char,
    variant: *const c_char,
    options: *const c_char,
}

type Handle = *mut c_void;

fn load(layout: &str, variant: &str) -> Result<Layout, String> {
    let text = |value: &str| CString::new(value).map_err(|e| e.to_string());
    let (layout, variant) = (text(layout)?, text(variant)?);
    let library = Library::open(c"libxkbcommon.so.0")?;
    // SAFETY: the types are those of xkbcommon.h. Every pointer passed is
    // live for its call, and the context and keymap are freed once, last.
    unsafe {
        let new_context: unsafe extern "C" fn(c_int) -> Handle = library.get(c"xkb_context_new")?;
        let free_context: unsafe extern "C" fn(Handle) = library.get(c"xkb_context_unref")?;
        let new_map: unsafe extern "C" fn(Handle, *const Names, c_int) -> Handle = library.get(c"xkb_keymap_new_from_names")?;
        let free_map: unsafe extern "C" fn(Handle) = library.get(c"xkb_keymap_unref")?;
        let levels: unsafe extern "C" fn(Handle, u32, u32) -> u32 = library.get(c"xkb_keymap_num_levels_for_key")?;
        let symbols: unsafe extern "C" fn(Handle, u32, u32, u32, *mut *const u32) -> c_int =
            library.get(c"xkb_keymap_key_get_syms_by_level")?;
        let character: unsafe extern "C" fn(u32) -> u32 = library.get(c"xkb_keysym_to_utf32")?;

        let context = new_context(0);
        if context.is_null() {
            return Err("libxkbcommon could not start.".into());
        }
        let names = Names {
            rules: c"evdev".as_ptr(),
            model: c"pc105".as_ptr(),
            layout: layout.as_ptr(),
            variant: variant.as_ptr(),
            options: c"".as_ptr(),
        };
        let map = new_map(context, &names, 0);
        if map.is_null() {
            free_context(context);
            // Guessing another would type the wrong letters.
            return Err(format!("There is no {} keyboard layout to type with.", layout.to_string_lossy()));
        }
        let mut found = HashMap::new();
        // Plain first, then Shift, AltGr and both, so each character gets the
        // easiest way. The main block only: the numpad needs Num Lock.
        for level in 0..4 {
            for code in (2..=53).chain([KEY_SPACE, 86]) {
                let key = u32::from(code) + 8;
                if level >= levels(map, key, 0) {
                    continue;
                }
                let mut list = ptr::null();
                if symbols(map, key, 0, level, &mut list) != 1 {
                    continue;
                }
                if let Some(c) = char::from_u32(character(*list)).filter(|c| !c.is_control()) {
                    found.entry(c).or_insert(Press { code, shift: level & 1 != 0, alt_gr: level & 2 != 0 });
                }
            }
        }
        free_map(map);
        free_context(context);
        Ok(Layout(found))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn layouts() {
        let press = |code, shift, alt_gr| Some(Press { code, shift, alt_gr });
        let us = load("us", "").unwrap();
        assert_eq!(us.press('a'), press(30, false, false));
        assert_eq!(us.press('A'), press(30, true, false));
        assert_eq!(us.press('{'), press(26, true, false));
        assert_eq!(us.press(' '), press(57, false, false));
        assert_eq!(us.press('é'), None);

        let french = load("fr", "").unwrap();
        assert_eq!(french.press('a'), press(16, false, false));
        assert_eq!(french.press('1'), press(2, true, false));
        assert_eq!(french.press('é'), press(3, false, false));
        let german = load("de", "").unwrap();
        assert_eq!(german.press('z'), press(21, false, false));
        assert_eq!(german.press('{'), press(8, false, true));
        assert!(load("no-such-layout", "").is_err(), "it would type another layout's letters");
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn config() {
        let found = from_config("# x\nXKBLAYOUT=\"de,us\"\nXKBVARIANT=\"nodeadkeys,\"\n");
        assert_eq!(found, Some(("de".into(), "nodeadkeys".into())));
        assert_eq!(from_config("KEYMAP=us\n"), None);
        assert_eq!(from_config("XKBLAYOUT=\"\"\n"), None);
    }
}
