# Plover-life

A personal project: a smaller, native Rust alternative to [Plover](https://github.com/opensteno/plover). Built simply because I wanted something native, fast, and lightweight.

Plover-life is intentionally simpler than Plover — it focuses on the core steno experience with a minimal set of input protocols (Keyboard, Gemini PR serial, and Plover HID), and more can be added later in Rust if needed.

## How It Differs from Plover

- **Minimal dependencies:** Native Rust (`std`, bundled `rusqlite`, direct OS hooks) and a Tauri v2 desktop UI in vanilla HTML/CSS/JS — no Python runtime and no npm.
- **No plugin system:** Instead of plugins, Plover-life exposes a **WebSocket** feed for receiving raw strokes and raw output from external tools (see [docs/websocket.md](docs/websocket.md)).
- **Two search modes:** **Normal** (exact search) and **Advanced** (everything search / reverse lookup across outlines).
- **Easier editing & history:** Includes a **Git-style history** view and a dedicated **editor view** to make inspecting and editing dictionary entries straightforward.
- **GUI & Headless:** Runs as a desktop app or as a headless terminal console (`plover-life console` / `plover-life run`), with stock **Plover** and **Lapwing** theories bundled.

## Headless & Console Mode

Plover-life can run either as a desktop window, quietly in the system tray (including an optional **Headless** mode that frees the WebView when hidden to the tray — configurable under **Settings → Startup → App & Tray** or in `plover-life console` → **App & tray**), or purely in a terminal (`plover-life console`).

- **Windows:** The installer includes an optional **"Add Plover-life to your user PATH"** checkbox so `plover-life console` works from any terminal right away.
- **Linux & macOS:** Adding `plover-life` to `PATH` for terminal/headless use is a manual step (the `.deb` package installs `/usr/bin/plover-life`, while the `.AppImage` and macOS `.app` bundle can be run by path or manually symlinked into `PATH`).

## Platform Status

This is an early personal project and may still have bugs.

- **Windows:** Primary development and testing target.
- **Linux:** Tested on WSL (Ubuntu); native desktop feedback is welcome.
- **macOS:** Not tested on a real Mac yet — in theory it should work, and testing or bug reports are very welcome. Note that macOS may require granting **Accessibility** permission (for keyboard capture and typing output), and possibly **Input Monitoring** (for Plover HID) or **Login Items** approval if enabling launch at OS startup. When running `plover-life console` from a terminal, macOS applies those permissions to the terminal app.

## Download

Prebuilt packages are available on the [Releases](https://github.com/curium-rp/Plover-life/releases) page.

## Development & Contributing

For building from source, running tests, architecture rules, and submitting pull requests, see [CONTRIBUTING.md](CONTRIBUTING.md).

## License

GNU General Public License v3.0 ([GPL-3.0](LICENSE)).
