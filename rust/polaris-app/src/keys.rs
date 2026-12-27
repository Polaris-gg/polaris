//! Keyboard shortcuts: the Electron app's defaults (`packages/contracts/src/keybindings.ts`) for
//! the commands this app has. One table, so the key and the hint beside its button agree.

use std::collections::HashMap;
use std::sync::LazyLock;

/// What a shortcut does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Sidebar,
    Back,
    Forward,
    Palette,
    Terminal,
    RightPanel,
    CloseRightPanel,
    Diff,
    Usage,
    NewThread,
    ModelPicker,
    Effort,
    Access,
    OpenFolder,
    Settle,
    /// The nth model of the list (0 is the first).
    Model(usize),
}

/// A key held with the command key (Ctrl; Cmd on a Mac), and with Shift or Alt where given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub action: Action,
    pub key: &'static str,
    pub shift: bool,
    pub alt: bool,
    /// What it does, for the list in Settings.
    pub what: &'static str,
}

const fn on(key: &'static str, action: Action, what: &'static str) -> Shortcut {
    Shortcut { action, key, shift: false, alt: false, what }
}

const fn shift(key: &'static str, action: Action, what: &'static str) -> Shortcut {
    Shortcut { action, key, shift: true, alt: false, what }
}

const fn alt(key: &'static str, action: Action, what: &'static str) -> Shortcut {
    Shortcut { action, key, shift: false, alt: true, what }
}

/// Every shortcut, in the order Settings lists them.
pub const SHORTCUTS: &[Shortcut] = &[
    on("k", Action::Palette, "Open the command palette"),
    on("b", Action::Sidebar, "Show or hide the sidebar"),
    on("[", Action::Back, "Go back"),
    on("]", Action::Forward, "Go forward"),
    on("n", Action::NewThread, "New thread in this project"),
    shift("o", Action::NewThread, "New thread in this project"),
    shift("m", Action::ModelPicker, "Choose the model"),
    shift("e", Action::Effort, "Choose the reasoning level"),
    shift("a", Action::Access, "Choose what the agent may do"),
    on("1", Action::Model(0), "Switch to the first model of the list"),
    on("2", Action::Model(1), "Switch to the second model"),
    on("3", Action::Model(2), "Switch to the third model"),
    on("4", Action::Model(3), "Switch to the fourth model"),
    on("5", Action::Model(4), "Switch to the fifth model"),
    on("6", Action::Model(5), "Switch to the sixth model"),
    on("7", Action::Model(6), "Switch to the seventh model"),
    on("8", Action::Model(7), "Switch to the eighth model"),
    on("9", Action::Model(8), "Switch to the ninth model"),
    on("j", Action::Terminal, "Open a terminal in the thread's folder"),
    alt("b", Action::RightPanel, "Show or hide the right panel"),
    on("w", Action::CloseRightPanel, "Close the right panel"),
    on("d", Action::Diff, "Show the uncommitted changes"),
    on("o", Action::OpenFolder, "Open the project's folder"),
    shift("s", Action::Settle, "Settle the thread, or bring it back"),
    on("u", Action::Usage, "Open Usage"),
];

/// The name of the command key on this system.
const COMMAND: &str = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };

impl Shortcut {
    /// "Ctrl+Shift+M".
    pub fn combo(&self) -> String {
        let mut out = String::from(COMMAND);
        if self.alt {
            out.push_str("+Alt");
        }
        if self.shift {
            out.push_str("+Shift");
        }
        out.push('+');
        out.push_str(&self.key.to_uppercase());
        out
    }

    /// Its keys one by one, for the caps of the list in Settings: ["Ctrl", "Shift", "M"].
    pub fn caps(&self) -> Vec<String> {
        self.combo().split('+').map(str::to_owned).collect()
    }
}

/// The action of a key pressed with the command key held, if it is a shortcut.
pub fn action_for(key: &str, shift: bool, alt: bool) -> Option<Action> {
    SHORTCUTS.iter().find(|s| s.key.eq_ignore_ascii_case(key) && s.shift == shift && s.alt == alt).map(|s| s.action)
}

static HINTS: LazyLock<HashMap<Action, String>> = LazyLock::new(|| {
    let mut hints = HashMap::new();
    for s in SHORTCUTS {
        hints.entry(s.action).or_insert_with(|| s.combo());
    }
    hints
});

/// "Ctrl+Shift+M": the (first) shortcut of an action, to show beside its button.
pub fn hint(action: Action) -> Option<&'static str> {
    HINTS.get(&action).map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_two_shortcuts_share_a_key() {
        for (i, a) in SHORTCUTS.iter().enumerate() {
            for b in &SHORTCUTS[i + 1..] {
                assert!(!(a.key.eq_ignore_ascii_case(b.key) && a.shift == b.shift && a.alt == b.alt), "{} is bound twice", a.combo());
            }
        }
    }

    #[test]
    fn a_shortcut_lists_its_keys_one_by_one() {
        let command = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
        let s = SHORTCUTS.iter().find(|s| s.action == Action::ModelPicker).unwrap();
        assert_eq!(s.caps(), vec![command, "Shift", "M"]);
    }

    #[test]
    fn keys_find_their_action() {
        assert_eq!(action_for("b", false, false), Some(Action::Sidebar));
        assert_eq!(action_for("B", false, true), Some(Action::RightPanel));
        assert_eq!(action_for("m", true, false), Some(Action::ModelPicker));
        assert_eq!(action_for("3", false, false), Some(Action::Model(2)));
        // Shift makes it another key: Ctrl+Shift+[ is not Back.
        assert_eq!(action_for("[", true, false), None);
        assert_eq!(action_for("m", false, false), None);
    }

    #[test]
    fn hints_name_the_first_key_of_an_action() {
        let command = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
        assert_eq!(hint(Action::NewThread), Some(format!("{command}+N").as_str()));
        assert_eq!(hint(Action::RightPanel), Some(format!("{command}+Alt+B").as_str()));
        assert_eq!(hint(Action::ModelPicker), Some(format!("{command}+Shift+M").as_str()));
        assert_eq!(hint(Action::Model(0)), Some(format!("{command}+1").as_str()));
    }
}
