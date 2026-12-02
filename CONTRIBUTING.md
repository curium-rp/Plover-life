# Contributing to Plover-life

Thanks for helping improve Plover-life. Keeping changes focused, verified, and tested by hand helps a lot.

## Before You Start

- **Small, obvious bug fixes** can go straight to a PR.
- **Everything else** (features, headless changes, refactors, UI redesigns): you can open a PR directly, though acceptance is not guaranteed.
- **Upstream dictionaries:** Plover-life packs stock Plover and Lapwing dictionaries as read-only data. Dictionary typos or missing entries belong upstream unless Plover-life's parser or engine is at fault.

## Architecture Rule: No New Dependencies

Plover-life is intentionally minimal: native Rust (`std`, bundled `rusqlite`, direct OS hooks) with a Tauri v2 UI written in vanilla HTML/CSS/JS — no npm or JS build toolchain (Tauri is pulled as a Rust crate via Cargo, not npm).

- **Do not add new Rust crates or npm packages.**
- Prefer `std` and direct OS APIs over third-party dependencies.

## Building & Testing

The **first compile is heavy and slow** (Rust + bundled SQLite + Tauri); incremental builds after that are fast.

Run the same checks CI runs:

```sh
# Rust workspace tests (engine, frontend, console, OS API)
cargo test --manifest-path app/Cargo.toml --workspace --exclude plover-life

# GUI JavaScript tests (requires Node 22+)
node --test app/tests/gui.test.mjs
```

- **Cross-OS testing:** Primary development is on Windows. Testing and fixes on **macOS** and **Linux** (both Desktop GUI and Headless mode) are very welcome.
- If you can't test another OS locally, state what you tested and what you're relying on CI for — don't guess.

## Pull Requests

- Solve **one problem per PR** (closely related changes in the same system can be bundled together, as long as they belong to the same change).
- Use a conventional commit title in plain language, e.g. `fix(gui): prevent panel overlap` or `fix(os-api): release stuck modifier on Linux`.
- Open a **Draft PR** while work is in progress. CI runs once the PR is marked **Ready for review** (and approved for external forks).
- Fill out the PR template honestly — for UI changes, include before/after screenshots, a short clip, or a clear markdown description.
- **AI-assisted PRs are welcome** (mentioning the tool/model is optional), as long as you read, trim, and verify the changes yourself — unreviewed AI dumps will be closed.
