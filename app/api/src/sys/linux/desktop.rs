//! The message box, login autostart, and display checks through whatever the desktop has.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::env_is_set;

/// How to end a copy that doesn't answer.
pub const END_IT: &str = "with: pkill plover-life";

fn desktop_path() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").filter(|v| !v.is_empty()).map(|h| PathBuf::from(h).join(".config")))?;
    Some(config.join("autostart/plover-life.desktop"))
}

fn autostart_exe() -> Result<PathBuf, String> {
    if let Some(appimage) = std::env::var_os("APPIMAGE").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(appimage));
    }
    let exe = std::env::current_exe().map_err(|e| format!("Could not find Plover-life executable: {e}"))?;
    let launcher = Path::new("/usr/bin/plover-life");
    if exe == Path::new("/usr/lib/plover-life/plover-life") && launcher.exists() {
        return Ok(launcher.to_path_buf());
    }
    Ok(exe)
}

pub fn set_autostart(enabled: bool) -> Result<(), String> {
    let path = desktop_path().ok_or_else(|| "Could not locate autostart folder ($XDG_CONFIG_HOME or $HOME).".to_owned())?;
    if enabled {
        let exe = autostart_exe()?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
        }
        let desktop = crate::desktop::format_linux_desktop(&exe);
        std::fs::write(&path, desktop).map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    } else if let Err(e) = std::fs::remove_file(&path)
        && e.kind() != ErrorKind::NotFound
    {
        return Err(format!("Could not remove {}: {e}", path.display()));
    }
    Ok(())
}

pub fn autostart_enabled() -> bool {
    desktop_path().is_some_and(|p| p.exists())
}

/// As GTK looks for one: the variables, or Wayland's default socket.
pub fn has_screen() -> bool {
    ["DISPLAY", "WAYLAND_DISPLAY", "BROADWAY_DISPLAY"].into_iter().any(env_is_set)
        || std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|dir| Path::new(&dir).join("wayland-0").exists())
}

pub fn notice(text: &str) {
    if env_is_set("DISPLAY") || env_is_set("WAYLAND_DISPLAY") {
        let tools: [(&str, &[&str]); 3] = [
            ("zenity", &["--info", "--no-markup", "--title=Plover-life", "--text"]),
            ("kdialog", &["--title", "Plover-life", "--msgbox"]),
            ("notify-send", &["--app-name=Plover-life", "Plover-life"]),
        ];
        for (tool, args) in tools {
            if Command::new(tool).args(args).arg(text).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok() {
                return;
            }
        }
    }
    eprintln!("{text}");
}

/// Nothing here holds another program's window back.
pub fn let_others_take_focus() {}

pub fn wait(time: std::time::Duration) {
    std::thread::sleep(time);
}
