//! What a program with no window of its own needs from the desktop.

use std::path::Path;
use std::time::Duration;

use crate::sys::desktop as os;

/// How to end a copy that doesn't answer, after "end plover-life".
pub use os::END_IT;

/// Whether there is a screen to open a window on.
pub fn has_screen() -> bool {
    os::has_screen()
}

/// A message box. Blocks until it is closed.
pub fn notice(text: &str) {
    os::notice(text);
}

/// The main thread's sleep in a program with no window. On macOS what the
/// system sends that thread arrives meanwhile.
pub fn wait(time: Duration) {
    os::wait(time);
}

/// Lets the program that is already running bring its window to the front.
/// Windows allows that only to the program the user just started.
pub fn let_others_take_focus() {
    os::let_others_take_focus();
}

/// Enables or disables starting Plover-life automatically when the user signs in.
pub fn set_autostart(enabled: bool) -> Result<(), String> {
    os::set_autostart(enabled)
}

/// Whether Plover-life is currently registered to start at OS login.
pub fn autostart_enabled() -> bool {
    os::autostart_enabled()
}

/// Formats the Windows `HKCU\...\Run` command value for `exe`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn format_windows_run(exe: &Path) -> String {
    let raw = exe.to_string_lossy();
    let clean = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    format!(r#""{clean}""#)
}

/// Formats the macOS LaunchAgent plist (`~/Library/LaunchAgents/org.plover-life.plist`).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn format_macos_plist(exe: &Path) -> String {
    let escaped = xml_escape(&exe.to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>org.plover-life</string>
  <key>ProgramArguments</key>
  <array>
    <string>{escaped}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>ProcessType</key>
  <string>Interactive</string>
</dict>
</plist>
"#
    )
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Formats the XDG autostart `.desktop` entry (`$XDG_CONFIG_HOME/autostart/plover-life.desktop`).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn format_linux_desktop(exe: &Path) -> String {
    let exec = xdg_escape_exec(&exe.to_string_lossy());
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Version=1.0\n\
         Name=Plover-life\n\
         Comment=Lightweight native steno engine\n\
         Exec={exec}\n\
         Icon=plover-life\n\
         Terminal=false\n\
         Categories=Utility;Accessibility;\n\
         X-GNOME-Autostart-enabled=true\n"
    )
}

/// Escapes an executable path for a `.desktop` `Exec=` field per the XDG Desktop Entry spec.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn xdg_escape_exec(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 2);
    out.push('"');
    for ch in path.chars() {
        match ch {
            '\\' | '"' | '`' | '$' => {
                out.push('\\');
                out.push(ch);
            }
            '%' => out.push_str("%%"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_run_quotes_and_strips_verbatim_prefix() {
        assert_eq!(
            format_windows_run(Path::new(r"C:\Program Files\Plover-life\plover-life.exe")),
            r#""C:\Program Files\Plover-life\plover-life.exe""#
        );
        assert_eq!(
            format_windows_run(Path::new(r"\\?\C:\Users\A B\plover-life.exe")),
            r#""C:\Users\A B\plover-life.exe""#
        );
    }

    #[test]
    fn macos_plist_escapes_xml_and_sets_run_at_load_only() {
        let plist = format_macos_plist(Path::new("/Applications/Plover & <Life>'s \"App\"/Contents/MacOS/plover-life"));
        assert!(plist.contains("<string>org.plover-life</string>"));
        assert!(plist.contains("<string>/Applications/Plover &amp; &lt;Life&gt;&apos;s &quot;App&quot;/Contents/MacOS/plover-life</string>"));
        assert!(plist.contains("<key>RunAtLoad</key>\n  <true/>"));
        assert!(plist.contains("<key>ProcessType</key>\n  <string>Interactive</string>"));
        assert!(!plist.contains("KeepAlive"));
    }

    #[test]
    fn linux_desktop_escapes_exec_specials() {
        let desktop = format_linux_desktop(Path::new(r#"/home/u/My Apps/$100% "plover"\bin`x`"#));
        assert!(desktop.contains("[Desktop Entry]\n"));
        assert!(desktop.contains(r#"Exec="/home/u/My Apps/\$100%% \"plover\"\\bin\`x\`""#));
        assert!(desktop.contains("X-GNOME-Autostart-enabled=true\n"));
        assert!(desktop.contains("Terminal=false\n"));
    }
}
