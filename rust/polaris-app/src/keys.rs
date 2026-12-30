//! Keyboard shortcuts: the Electron app's defaults (`packages/contracts/src/keybindings.ts`) for
//! the commands this app has. One table, so the key and the hint beside its button agree.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// What a shortcut does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Sidebar,
    Back,
    Forward,
    /// The next thread that waits for the user.
    ReviewNext,
    Palette,
    /// Finds a file of the project by its name.
    GoToFile,
    /// Finds text in the project's files.
    FindText,
    Terminal,
    Browser,
    RightPanel,
    CloseRightPanel,
    Diff,
    Usage,
    /// The other of two threads side by side.
    OtherSide,
    /// Asks for the project when there are several.
    NewThread,
    /// In the project in use, without asking.
    NewThreadHere,
    NewComputerThread,
    ModelPicker,
    Effort,
    Access,
    OpenIn,
    Settle,
    /// Puts the prompt aside, or brings one back.
    Stash,
    /// Sends the first queued message now, as a steer of the running turn.
    SteerQueued,
    /// Takes the last queued message into the composer to be rewritten.
    EditQueued,
    /// The nth model of the list (0 is the first).
    Model(usize),
}

/// A key held with the command key (Ctrl; Cmd on a Mac) unless `bare`, and with Shift or Alt
/// where given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub action: Action,
    pub key: &'static str,
    pub shift: bool,
    pub alt: bool,
    /// Without the command key: the composer hears it, not the whole window.
    pub bare: bool,
    /// What it does, for the list in Settings.
    pub what: &'static str,
}

const fn on(key: &'static str, action: Action, what: &'static str) -> Shortcut {
    Shortcut { action, key, shift: false, alt: false, bare: false, what }
}

const fn shift(key: &'static str, action: Action, what: &'static str) -> Shortcut {
    Shortcut { action, key, shift: true, alt: false, bare: false, what }
}

const fn alt(key: &'static str, action: Action, what: &'static str) -> Shortcut {
    Shortcut { action, key, shift: false, alt: true, bare: false, what }
}

/// Every shortcut, in the order Settings lists them.
pub const SHORTCUTS: &[Shortcut] = &[
    on("k", Action::Palette, "Open the command palette"),
    on("p", Action::GoToFile, "Go to a file of the project"),
    shift("f", Action::FindText, "Search the text of the project's files"),
    on("b", Action::Sidebar, "Show or hide the sidebar"),
    on("[", Action::Back, "Go back"),
    on("]", Action::Forward, "Go forward"),
    shift("r", Action::ReviewNext, "Open the next thread that needs you"),
    shift("b", Action::OtherSide, "Go to the other of two threads side by side"),
    on("n", Action::NewThread, "New thread"),
    shift("o", Action::NewThread, "New thread"),
    shift("n", Action::NewThreadHere, "New thread in this project"),
    alt("n", Action::NewComputerThread, "New thread without a project, on your computer"),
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
    on("j", Action::Terminal, "Show or hide the terminals"),
    shift("j", Action::Browser, "Show or hide the browser"),
    alt("b", Action::RightPanel, "Show or hide the right panel"),
    on("w", Action::CloseRightPanel, "Close the right panel"),
    on("d", Action::Diff, "Show or hide the changes"),
    on("o", Action::OpenIn, "Open the project in your editor"),
    on("s", Action::Stash, "Stash the prompt, or bring a stashed one back"),
    shift("Enter", Action::SteerQueued, "Send the first queued message now, as a steer"),
    Shortcut { bare: true, ..alt("Up", Action::EditQueued, "Edit the last queued message") },
    shift("s", Action::Settle, "Settle the thread, or bring it back"),
    on("u", Action::Usage, "Open Usage"),
];

static SHIFT: AtomicBool = AtomicBool::new(false);
static COMMANDED: AtomicBool = AtomicBool::new(false);

/// Notes which modifiers are down. A click does not tell, and to hear of each through a message
/// would draw the window anew at every capital letter.
pub fn hold(held: iced::keyboard::Modifiers) {
    SHIFT.store(held.shift(), Ordering::Relaxed);
    COMMANDED.store(held.command(), Ordering::Relaxed);
}

/// Whether Shift is held.
pub fn shift_held() -> bool {
    SHIFT.load(Ordering::Relaxed)
}

/// Whether the command key is.
pub fn command_held() -> bool {
    COMMANDED.load(Ordering::Relaxed)
}

/// The name of the command key on this system.
pub const COMMAND: &str = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };

/// Keys every text field keeps for itself, with the command key held: (key, with Shift, what
/// it does). On a Mac the system's own window keys too.
const EDITING: &[(&str, bool, &str)] = &[
    ("a", false, "Select all"),
    ("c", false, "Copy"),
    ("x", false, "Cut"),
    ("v", false, "Paste"),
    ("v", true, "Paste"),
    ("z", false, "Undo"),
    ("z", true, "Redo"),
    ("y", false, "Redo"),
    #[cfg(target_os = "macos")]
    ("q", false, "Quit Polaris"),
    #[cfg(target_os = "macos")]
    ("h", false, "Hide Polaris"),
    #[cfg(target_os = "macos")]
    ("m", false, "Minimize the window"),
];

/// The keys of a shortcut, when a key press is one: a character key with the command key or Alt
/// held. AltGr is Ctrl+Alt on Windows: a key that types a character there is not a shortcut.
pub fn combo(key: &iced::keyboard::Key, modifiers: iced::keyboard::Modifiers, text: Option<&str>) -> Option<polaris_core::keywords::Combo> {
    let iced::keyboard::Key::Character(c) = key else { return None };
    if !(modifiers.command() || modifiers.alt()) {
        return None;
    }
    if modifiers.command() && modifiers.alt() && text.is_some_and(|typed| typed.chars().any(|c| !c.is_control())) {
        return None;
    }
    Some(polaris_core::keywords::Combo::of(c, modifiers.command(), modifiers.alt(), modifiers.shift()))
}

/// What a combination of keys does in the app already: a shortcut of the table above, or a
/// key of every text field. `None`: nothing, it is free.
pub fn taken(combo: &polaris_core::keywords::Combo) -> Option<&'static str> {
    if !combo.command {
        return None;
    }
    if let Some(s) = SHORTCUTS.iter().find(|s| !s.bare && s.key.eq_ignore_ascii_case(&combo.key) && s.shift == combo.shift && s.alt == combo.alt) {
        return Some(s.what);
    }
    EDITING.iter().find(|(key, shift, _)| !combo.alt && *key == combo.key && *shift == combo.shift).map(|e| e.2)
}

/// Why the keyword at `at` cannot have these keys as its shortcut: they are no shortcut at all,
/// they are a key of the app, or another keyword has them. `None`: it can.
pub fn clash(combo: &polaris_core::keywords::Combo, keywords: &[polaris_core::keywords::Keyword], at: usize) -> Option<String> {
    if let Some(fault) = combo.fault(COMMAND) {
        return Some(fault);
    }
    let keys = combo.label(COMMAND);
    if let Some(what) = taken(combo) {
        return Some(format!("{keys} is taken: “{what}”."));
    }
    polaris_core::keywords::holder(keywords, combo, Some(at)).map(|k| format!("{keys} already puts in “{}”.", crate::chat::clip_chars(&k.text, 40)))
}

impl Shortcut {
    /// "Ctrl+Shift+M".
    pub fn combo(&self) -> String {
        let mut keys = Vec::new();
        if !self.bare {
            keys.push(COMMAND.to_owned());
        }
        if self.alt {
            keys.push("Alt".to_owned());
        }
        if self.shift {
            keys.push("Shift".to_owned());
        }
        // A letter is a capital on its key; "Enter" and "Up" are names.
        keys.push(if self.key.chars().count() == 1 { self.key.to_uppercase() } else { self.key.to_owned() });
        keys.join("+")
    }

    /// Its keys one by one, for the caps of the list in Settings: ["Ctrl", "Shift", "M"].
    pub fn caps(&self) -> Vec<String> {
        self.combo().split('+').map(str::to_owned).collect()
    }
}

/// The action of a key pressed with the command key held, if it is a shortcut.
pub fn action_for(key: &str, shift: bool, alt: bool) -> Option<Action> {
    SHORTCUTS.iter().find(|s| !s.bare && s.key.eq_ignore_ascii_case(key) && s.shift == shift && s.alt == alt).map(|s| s.action)
}

/// The shortcuts that hold everywhere: also while a terminal or a web page has the keys.
pub const EVERYWHERE: [Action; 2] = [Action::ReviewNext, Action::OtherSide];

/// The action of such a shortcut.
pub fn everywhere(key: &iced::keyboard::Key, held: iced::keyboard::Modifiers) -> Option<Action> {
    let iced::keyboard::Key::Character(c) = key else { return None };
    action_for(c, held.shift(), held.alt()).filter(|action| held.command() && EVERYWHERE.contains(action))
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
                assert!(!(a.key.eq_ignore_ascii_case(b.key) && a.shift == b.shift && a.alt == b.alt && a.bare == b.bare), "{} is bound twice", a.combo());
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
    fn some_hold_while_a_terminal_or_a_page_has_the_keys() {
        use iced::keyboard::{Key, Modifiers, key::Named};
        let k = |c: &str| Key::Character(c.into());
        assert_eq!(everywhere(&k("R"), Modifiers::COMMAND | Modifiers::SHIFT), Some(Action::ReviewNext));
        // Searching the history of a shell, and loading a page again.
        assert_eq!(everywhere(&k("r"), Modifiers::COMMAND), None);
        assert_eq!(everywhere(&k("R"), Modifiers::SHIFT), None, "that types it");
        assert_eq!(everywhere(&k("R"), Modifiers::COMMAND | Modifiers::SHIFT | Modifiers::ALT), None);
        assert_eq!(everywhere(&k("k"), Modifiers::COMMAND), None, "the others are theirs");
        assert_eq!(everywhere(&Key::Named(Named::Enter), Modifiers::COMMAND | Modifiers::SHIFT), None);
        // They have no use of their own for it.
        for action in EVERYWHERE {
            let s = SHORTCUTS.iter().find(|s| s.action == action).unwrap();
            assert!(crate::term_keys::OWN.iter().all(|(_, key, shift, _)| !(key.eq_ignore_ascii_case(s.key) && *shift == s.shift)));
            assert!(crate::page_keys::OWN.iter().all(|(_, key, shift, _)| !(key.eq_ignore_ascii_case(s.key) && *shift == s.shift)));
        }
    }

    #[test]
    fn a_key_press_is_a_shortcut_with_the_command_key_or_alt() {
        use iced::keyboard::{Key, Modifiers, key::Named};
        use polaris_core::keywords::Combo;
        let k = |c: &str| Key::Character(c.into());
        assert_eq!(combo(&k("k"), Modifiers::COMMAND, None), Some(Combo::of("k", true, false, false)));
        // Alt with a key types that key's character on Windows and Linux: a shortcut all the same.
        assert_eq!(combo(&k("1"), Modifiers::ALT, Some("1")), Some(Combo::of("1", false, true, false)));
        assert_eq!(combo(&k("K"), Modifiers::ALT | Modifiers::SHIFT, Some("K")), Some(Combo::of("k", false, true, true)));
        assert_eq!(combo(&k("b"), Modifiers::COMMAND | Modifiers::ALT, None), Some(Combo::of("b", true, true, false)));
        // AltGr with a key that types a character (@ on a German keyboard) is typing.
        assert_eq!(combo(&k("q"), Modifiers::COMMAND | Modifiers::ALT, Some("@")), None);
        // A control character is no typing.
        assert_eq!(combo(&k("b"), Modifiers::COMMAND | Modifiers::ALT, Some("\u{2}")), Some(Combo::of("b", true, true, false)));
        // No modifier, Shift alone, or no character key: no shortcut.
        assert_eq!(combo(&k("k"), Modifiers::empty(), Some("k")), None);
        assert_eq!(combo(&k("k"), Modifiers::SHIFT, Some("K")), None);
        assert_eq!(combo(&Key::Named(Named::Enter), Modifiers::COMMAND, None), None);
    }

    #[test]
    fn a_keyword_cannot_take_a_key_of_the_app() {
        use polaris_core::keywords::{Combo, Keyword};
        let list = [Keyword { text: "polaris-core".into(), shortcut: Some(Combo::of("1", false, true, false)) }, Keyword { text: "second".into(), shortcut: None }];
        // Free: Alt with a digit, the command key with Alt and a letter nobody has.
        assert_eq!(clash(&Combo::of("2", false, true, false), &list, 1), None);
        assert_eq!(clash(&Combo::of("k", true, true, false), &list, 1), None);
        // The app's own shortcuts, with the words Settings lists them under.
        assert_eq!(clash(&Combo::of("b", true, false, false), &list, 1), Some(format!("{COMMAND}+B is taken: “Show or hide the sidebar”.")));
        assert_eq!(clash(&Combo::of("M", true, false, true), &list, 1), Some(format!("{COMMAND}+Shift+M is taken: “Choose the model”.")));
        assert_eq!(clash(&Combo::of("1", true, false, false), &list, 1), Some(format!("{COMMAND}+1 is taken: “Switch to the first model of the list”.")));
        assert_eq!(clash(&Combo::of("b", true, true, false), &list, 1), Some(format!("{COMMAND}+Alt+B is taken: “Show or hide the right panel”.")));
        // What every text field does with the command key.
        for (key, shift, what) in [("c", false, "Copy"), ("v", false, "Paste"), ("z", true, "Redo"), ("a", false, "Select all")] {
            assert_eq!(taken(&Combo::of(key, true, false, shift)), Some(what));
        }
        assert_eq!(taken(&Combo::of("c", true, true, false)), None, "with Alt as well it is another key");
        assert_eq!(taken(&Combo::of("c", false, true, false)), None, "and so it is without the command key");
        // Another keyword's shortcut; its own is no clash.
        assert_eq!(clash(&Combo::of("1", false, true, false), &list, 1).as_deref(), Some("Alt+1 already puts in “polaris-core”."));
        assert_eq!(clash(&Combo::of("1", false, true, false), &list, 0), None);
        // No modifier that types nothing: no shortcut.
        assert!(clash(&Combo::of("k", false, false, true), &list, 1).unwrap().starts_with("A shortcut needs"));
    }

    #[test]
    fn hints_name_the_first_key_of_an_action() {
        let command = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
        assert_eq!(hint(Action::NewThread), Some(format!("{command}+N").as_str()));
        assert_eq!(hint(Action::NewThreadHere), Some(format!("{command}+Shift+N").as_str()));
        assert_eq!(hint(Action::NewComputerThread), Some(format!("{command}+Alt+N").as_str()));
        assert_eq!(hint(Action::RightPanel), Some(format!("{command}+Alt+B").as_str()));
        assert_eq!(hint(Action::ModelPicker), Some(format!("{command}+Shift+M").as_str()));
        assert_eq!(hint(Action::SteerQueued), Some(format!("{command}+Shift+Enter").as_str()));
        assert_eq!(hint(Action::EditQueued), Some("Alt+Up"), "no command key with this one");
        assert_eq!(action_for("Up", false, true), None, "with it, it is another key");
        assert_eq!(hint(Action::Model(0)), Some(format!("{command}+1").as_str()));
    }
}
