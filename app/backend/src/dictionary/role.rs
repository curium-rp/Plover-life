//! What a dictionary in the stack is for. It picks the editor the screens
//! show (keycaps and command lists for shortcuts and commands, the Tables
//! view for a module); it never refuses an edit. There are no edit locks:
//! any entry's stroke and text can change, since every edit is a commit
//! that History can undo, revert or restore (`search-engine.md` §6).

/// What a dictionary in the stack is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Words and briefs only: `user.json`, `main.json`, `lapwing-base.json`, …
    Words,
    /// Shortcuts and commands: `commands.json`, `lapwing-commands.json`,
    /// `lapwing-semi-modal-movement.json`.
    Commands,
    /// A built-in rule module (`emily-modifiers.py`, …).
    Module,
}

/// The shipped command and shortcut dictionaries.
pub const COMMAND_DICTIONARIES: [&str; 3] = ["commands.json", "lapwing-commands.json", "lapwing-semi-modal-movement.json"];

impl Role {
    pub fn of(file: &str) -> Role {
        let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
        if crate::lapwing::BUILTINS.contains(&name) {
            Role::Module
        } else if COMMAND_DICTIONARIES.iter().any(|c| c.eq_ignore_ascii_case(name)) {
            Role::Commands
        } else {
            Role::Words
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Role::Words => "words",
            Role::Commands => "commands",
            Role::Module => "module",
        }
    }
}
