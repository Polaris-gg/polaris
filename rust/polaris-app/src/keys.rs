//! Keyboard shortcuts: the Electron app's defaults (`packages/shared/src/keybindings.ts`) for the
//! commands this app has, and what the user changed of them (Settings → Keybindings,
//! `keys_view.rs`). One table, so a key, the hint beside its button and the list agree.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use polaris_core::keywords::{Combo, Keyword, MAC_COMMAND, holder};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError, RwLock, RwLockReadGuard};

/// What a shortcut does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Sidebar,
    Back,
    Forward,
    /// The thread whose row is above that of the one on screen, or below it.
    ThreadAbove,
    ThreadBelow,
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
    /// Where a new thread works, and on which branch.
    Checkout,
    Branch,
    OpenIn,
    Settle,
    Pin,
    /// Puts the prompt aside, or brings one back.
    Stash,
    /// Sends the first queued message now, as a steer of the running turn.
    SteerQueued,
    /// Takes the last queued message into the composer to be rewritten.
    EditQueued,
    /// Copies the number of the pull request in sight.
    CopyPull,
    /// Copies what names the thread elsewhere: its pull request's address, or its agent's session.
    CopyThread,
    /// Light, dark, or as the system has it.
    Appearance,
    /// The list of the themes.
    Themes,
    /// Sends the message and opens a new thread.
    SendAway,
    /// The agent above the one whose models the picker shows, or below it.
    RailUp,
    RailDown,
    /// The nth thread of the sidebar, and while the model picker is open the nth model it lists
    /// (0 is the first).
    Nth(usize),
}

/// A row of the table: what it does, and the keys it comes with. The command key (Ctrl; Cmd on a
/// Mac) is held unless `bare`, Shift and Alt where given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    /// What the saved settings call it: the Electron app's name for it, where that has one.
    pub id: &'static str,
    pub action: Action,
    key: &'static str,
    shift: bool,
    alt: bool,
    /// Without the command key: the composer hears it, not the whole window, and it stays as it is.
    pub bare: bool,
    /// What it does, for the list in Settings.
    pub what: &'static str,
}

impl Shortcut {
    /// The keys it comes with.
    pub fn keys(&self) -> Combo {
        Combo::of(self.key, !self.bare, self.alt, self.shift)
    }
}

const fn on(id: &'static str, key: &'static str, action: Action, what: &'static str) -> Shortcut {
    Shortcut { id, action, key, shift: false, alt: false, bare: false, what }
}

const fn shift(id: &'static str, key: &'static str, action: Action, what: &'static str) -> Shortcut {
    Shortcut { shift: true, ..on(id, key, action, what) }
}

const fn alt(id: &'static str, key: &'static str, action: Action, what: &'static str) -> Shortcut {
    Shortcut { alt: true, ..on(id, key, action, what) }
}

/// Every shortcut, in the order Settings lists them.
pub const SHORTCUTS: &[Shortcut] = &[
    on("commandPalette.toggle", "k", Action::Palette, "Open the command palette"),
    on("filePicker.toggle", "p", Action::GoToFile, "Go to a file of the project"),
    shift("projectSearch.toggle", "f", Action::FindText, "Search the text of the project's files"),
    on("sidebar.toggle", "b", Action::Sidebar, "Show or hide the sidebar"),
    on("navigation.back", "[", Action::Back, "Go back"),
    on("navigation.forward", "]", Action::Forward, "Go forward"),
    shift("thread.previous", "[", Action::ThreadAbove, "Open the thread above in the sidebar"),
    shift("thread.next", "]", Action::ThreadBelow, "Open the thread below in the sidebar"),
    on("thread.jump.1", "1", Action::Nth(0), "Open the first thread, or pick the first model in the picker"),
    on("thread.jump.2", "2", Action::Nth(1), "Open the second thread, or pick the second model in the picker"),
    on("thread.jump.3", "3", Action::Nth(2), "Open the third thread, or pick the third model in the picker"),
    on("thread.jump.4", "4", Action::Nth(3), "Open the fourth thread, or pick the fourth model in the picker"),
    on("thread.jump.5", "5", Action::Nth(4), "Open the fifth thread, or pick the fifth model in the picker"),
    on("thread.jump.6", "6", Action::Nth(5), "Open the sixth thread, or pick the sixth model in the picker"),
    on("thread.jump.7", "7", Action::Nth(6), "Open the seventh thread, or pick the seventh model in the picker"),
    on("thread.jump.8", "8", Action::Nth(7), "Open the eighth thread, or pick the eighth model in the picker"),
    on("thread.jump.9", "9", Action::Nth(8), "Open the ninth thread, or pick the ninth model in the picker"),
    shift("thread.reviewNext", "r", Action::ReviewNext, "Open the next thread that needs you"),
    shift("thread.otherSide", "b", Action::OtherSide, "Go to the other of two threads side by side"),
    on("chat.new", "n", Action::NewThread, "New thread"),
    shift("chat.newToo", "o", Action::NewThread, "New thread"),
    shift("chat.newLocal", "n", Action::NewThreadHere, "New thread in this project"),
    alt("chat.newWithoutProject", "n", Action::NewComputerThread, "New thread without a project, on your computer"),
    shift("composer.workspace", "x", Action::Checkout, "Choose where a new thread works"),
    shift("composer.branch", "g", Action::Branch, "Choose the branch of a new thread"),
    shift("modelPicker.toggle", "m", Action::ModelPicker, "Choose the model"),
    shift("modelPicker.previousProvider", "Up", Action::RailUp, "In the model picker, go to the agent above"),
    shift("modelPicker.nextProvider", "Down", Action::RailDown, "In the model picker, go to the agent below"),
    shift("composer.effort", "e", Action::Effort, "Choose the reasoning level"),
    shift("composer.mode", "a", Action::Access, "Choose what the agent may do"),
    on("terminal.toggle", "j", Action::Terminal, "Show or hide the terminals"),
    shift("preview.toggle", "j", Action::Browser, "Show or hide the browser"),
    alt("rightPanel.toggle", "b", Action::RightPanel, "Show or hide the right panel"),
    on("rightPanel.close", "w", Action::CloseRightPanel, "Close the right panel"),
    on("diff.toggle", "d", Action::Diff, "Show or hide the changes"),
    on("editor.openFavorite", "o", Action::OpenIn, "Open the project in your editor"),
    alt("composer.sendAndNewThread", "Enter", Action::SendAway, "Send the message and open a new thread"),
    on("composer.stash", "s", Action::Stash, "Stash the prompt, or bring a stashed one back"),
    shift("thread.steerQueuedMessage", "Enter", Action::SteerQueued, "Send the first queued message now, as a steer"),
    Shortcut { bare: true, ..alt("thread.editQueuedMessage", "Up", Action::EditQueued, "Edit the last queued message") },
    shift("thread.settle", "s", Action::Settle, "Settle the thread, or bring it back"),
    shift("thread.pin", "p", Action::Pin, "Pin the thread, or take its pin off"),
    shift("pullRequest.copyNumber", "k", Action::CopyPull, "Copy the pull request's number"),
    shift("thread.copyReference", "c", Action::CopyThread, "Copy the pull request's address, or the session's ID"),
    on("usage.open", "u", Action::Usage, "Open Usage"),
    alt("theme.select", "a", Action::Themes, "Change the theme"),
    Shortcut { alt: true, ..shift("appearance.cycle", "a", Action::Appearance, "Switch between light, dark and the system's look") },
];

/// The shortcuts that hold everywhere: also while a terminal or a web page has the keys.
pub const EVERYWHERE: [Action; 6] = [Action::Terminal, Action::Browser, Action::ThreadAbove, Action::ThreadBelow, Action::ReviewNext, Action::OtherSide];

/// What the user changed: a row's keys by its id, `None` where it is to have none.
pub type Changes = BTreeMap<String, Option<Combo>>;

/// The keys in use.
#[derive(Default)]
struct Bound {
    /// Those of each row of [`SHORTCUTS`], in its order.
    keys: Vec<Option<Combo>>,
    /// The first keys of each action, to be shown beside its button.
    hints: HashMap<Action, &'static str>,
}

impl Bound {
    /// `held`: the keys of the user's keywords and project actions. A row leaves those alone, and
    /// what the user gave another one: it may have come to the app after that was done.
    fn of(changes: &Changes, held: &[Combo]) -> Bound {
        let known = changes.iter().filter(|(id, _)| SHORTCUTS.iter().any(|s| s.id == *id));
        let theirs: Vec<&Combo> = known.filter_map(|(_, keys)| keys.as_ref()).chain(held).collect();
        let keys = |s: &Shortcut| match changes.get(s.id).filter(|_| !s.bare) {
            Some(changed) => changed.clone(),
            None => Some(s.keys()).filter(|keys| s.bare || !theirs.contains(&keys)),
        };
        let keys: Vec<Option<Combo>> = SHORTCUTS.iter().map(keys).collect();
        let mut hints = HashMap::new();
        for (s, keys) in SHORTCUTS.iter().zip(&keys) {
            if let Some(keys) = keys {
                hints.entry(s.action).or_insert_with(|| lasting(keys.label(COMMAND)));
            }
        }
        Bound { keys, hints }
    }

    /// The row that has these keys. Not a bare one: those are the composer's.
    fn row(&self, keys: &Combo) -> Option<usize> {
        self.keys.iter().zip(SHORTCUTS).position(|(have, s)| !s.bare && have.as_ref() == Some(keys))
    }
}

/// The words for good: the hints are handed about as such, and there are few of them.
fn lasting(words: String) -> &'static str {
    static KEPT: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(words) = kept.get(words.as_str()) {
        return words;
    }
    let words: &'static str = Box::leak(words.into_boxed_str());
    kept.insert(words);
    words
}

static BOUND: LazyLock<RwLock<Bound>> = LazyLock::new(|| RwLock::new(Bound::of(&Changes::new(), &[])));

fn bound() -> RwLockReadGuard<'static, Bound> {
    BOUND.read().unwrap_or_else(PoisonError::into_inner)
}

/// From here on the shortcuts are as the user has them. `held`: the keys of keywords and actions.
pub fn bind(changes: &Changes, held: &[Combo]) {
    let new = Bound::of(changes, held);
    *BOUND.write().unwrap_or_else(PoisonError::into_inner) = new;
}

/// The keys of a row now, by its place in the table.
pub fn keys_of(row: usize) -> Option<Combo> {
    bound().keys.get(row).cloned().flatten()
}

/// The row that has these keys.
pub fn row_of(keys: &Combo) -> Option<usize> {
    bound().row(keys)
}

/// What these keys do, if they are a shortcut of the window.
pub fn action(keys: &Combo) -> Option<Action> {
    row_of(keys).map(|row| SHORTCUTS[row].action)
}

/// "Ctrl+Shift+M": the (first) shortcut of an action, to show beside its button.
pub fn hint(action: Action) -> Option<&'static str> {
    bound().hints.get(&action).copied()
}

/// The same for a row, by its id.
pub fn hint_of(id: &str) -> Option<String> {
    let row = SHORTCUTS.iter().position(|s| s.id == id)?;
    Some(keys_of(row)?.label(COMMAND))
}

static SHIFT: AtomicBool = AtomicBool::new(false);
static COMMANDED: AtomicBool = AtomicBool::new(false);
static LEADING: AtomicBool = AtomicBool::new(false);

/// Notes which modifiers are down. A click does not tell, and to hear of each through a message
/// would draw the window anew at every capital letter. Says when they come to be those that lead
/// to a thread together with its number, or no longer are.
pub fn hold(held: Modifiers) -> Option<bool> {
    SHIFT.store(held.shift(), Ordering::Relaxed);
    COMMANDED.store(held.command(), Ordering::Relaxed);
    let leads = leads(held);
    (LEADING.swap(leads, Ordering::Relaxed) != leads).then_some(leads)
}

/// These modifiers and no others belong to the keys of a thread's number.
fn leads(held: Modifiers) -> bool {
    let of = |keys: &Combo| (keys.command, keys.alt, keys.shift) == (held.command(), held.alt(), held.shift());
    !held.is_empty() && SHORTCUTS.iter().zip(&bound().keys).any(|(s, keys)| matches!(s.action, Action::Nth(_)) && keys.as_ref().is_some_and(of))
}

/// Whether Shift is held.
pub fn shift_held() -> bool {
    SHIFT.load(Ordering::Relaxed)
}

/// Whether the command key is.
pub fn command_held() -> bool {
    COMMANDED.load(Ordering::Relaxed)
}

const MAC: bool = cfg!(target_os = "macos");

/// The name of the command key on this system.
pub const COMMAND: &str = if MAC { MAC_COMMAND } else { "Ctrl" };

/// "Alt+K", held with the command key, as a hint writes it on this system.
#[cfg(test)]
pub fn said(keys: &str) -> String {
    let (held, key) = keys.rsplit_once('+').unwrap_or(("", keys));
    Combo::of(key, true, held.contains("Alt"), held.contains("Shift")).label(COMMAND)
}

/// The keys without a character that can be part of a shortcut, by their names in a [`Combo`].
const NAMED: [(Named, &str); 26] = [
    (Named::Enter, "enter"),
    (Named::Tab, "tab"),
    (Named::Space, "space"),
    (Named::ArrowUp, "up"),
    (Named::ArrowDown, "down"),
    (Named::ArrowLeft, "left"),
    (Named::ArrowRight, "right"),
    (Named::Home, "home"),
    (Named::End, "end"),
    (Named::PageUp, "pageup"),
    (Named::PageDown, "pagedown"),
    (Named::Insert, "insert"),
    (Named::Delete, "delete"),
    (Named::Backspace, "backspace"),
    (Named::F1, "f1"),
    (Named::F2, "f2"),
    (Named::F3, "f3"),
    (Named::F4, "f4"),
    (Named::F5, "f5"),
    (Named::F6, "f6"),
    (Named::F7, "f7"),
    (Named::F8, "f8"),
    (Named::F9, "f9"),
    (Named::F10, "f10"),
    (Named::F11, "f11"),
    (Named::F12, "f12"),
];

/// The key of this name.
pub fn named(name: &str) -> Option<Named> {
    NAMED.iter().find(|(_, own)| *own == name).map(|(key, _)| *key)
}

/// The keys of a shortcut, when a key press is one: a key with the command key or Alt held, or a
/// function key. AltGr is Ctrl+Alt on Windows: a key that types a character there is none.
pub fn combo(key: &Key, held: Modifiers, text: Option<&str>) -> Option<Combo> {
    let (command, alt) = (held.command(), held.alt());
    let types = || text.is_some_and(|typed| typed.chars().any(|c| !c.is_control()));
    let (name, alone) = match key {
        Key::Character(_) if command && alt && types() => return None,
        Key::Character(c) => (c.as_str(), false),
        Key::Named(named) => {
            let name = NAMED.iter().find(|(key, _)| key == named)?.1;
            (name, polaris_core::keywords::is_function(name))
        }
        Key::Unidentified => return None,
    };
    (command || alt || alone).then(|| Combo::of(name, command, alt, held.shift()))
}

/// The action of a shortcut that holds everywhere.
pub fn everywhere(key: &Key, held: Modifiers, text: Option<&str>) -> Option<Action> {
    action(&combo(key, held, text)?).filter(|action| EVERYWHERE.contains(action))
}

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

/// What text fields and the system do with a combination of keys, whatever the table says.
fn kept(keys: &Combo) -> Option<&'static str> {
    let (command, alt, shift) = (keys.command, keys.alt, keys.shift);
    // The caret goes by words with this one, and on a Mac by lines with the other.
    let goes = command != alt && (command || MAC);
    match keys.key.as_str() {
        "left" | "right" | "up" | "down" | "home" | "end" | "pageup" | "pagedown" if goes => Some("Move the caret"),
        "backspace" | "delete" if goes => Some("Delete a word"),
        "insert" if command && !alt => Some("Copy"),
        "enter" if !(command && (alt || shift)) => Some("Send the message"),
        "f4" if alt && !MAC => Some("Close the window"),
        "space" if alt && !command && !MAC => Some("Open the window's menu"),
        "tab" if alt && !command && !MAC => Some("Switch windows"),
        key => EDITING.iter().find(|(own, with, _)| command && !alt && *own == key && *with == shift).map(|own| own.2),
    }
}

/// Who asks for keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asks {
    /// A row of [`SHORTCUTS`].
    Row(usize),
    /// The keyword at this place of the list.
    Keyword(usize),
    /// An action of a project.
    Script,
}

/// Why a combination of keys cannot be had.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clash {
    pub why: String,
    /// The row that has them, and could give them up.
    pub row: Option<usize>,
}

/// They are no shortcut at all, or somebody has them. `None`: they are free.
pub fn clash(keys: &Combo, asks: Asks, keywords: &[Keyword]) -> Option<Clash> {
    let no = |why: String| Some(Clash { why, row: None });
    if let Some(fault) = keys.fault(COMMAND) {
        return no(fault);
    }
    let words = keys.label(COMMAND);
    let own = if let Asks::Row(row) = asks { Some(row) } else { None };
    // What a row had from the start is not in its way.
    if let Some(what) = kept(keys).filter(|_| own.is_none_or(|row| SHORTCUTS[row].keys() != *keys)) {
        return no(format!("{words} is taken: “{what}”."));
    }
    if let Some(row) = row_of(keys).filter(|row| Some(*row) != own) {
        return Some(Clash { why: format!("{words} is taken: “{}”.", SHORTCUTS[row].what), row: Some(row) });
    }
    // A terminal and a page keep a few for themselves.
    if own.is_some_and(|row| EVERYWHERE.contains(&SHORTCUTS[row].action)) && keys.command && !keys.alt {
        let terminal = crate::term_keys::OWN.iter().map(|(_, key, shift, what)| ("a terminal", *key, *shift, *what));
        let page = crate::page_keys::OWN.iter().map(|(_, key, shift, what)| ("a web page", *key, *shift, *what));
        if let Some((place, .., what)) = terminal.chain(page).find(|(_, key, shift, _)| key.eq_ignore_ascii_case(&keys.key) && *shift == keys.shift) {
            return no(format!("{words} is taken in {place}: “{what}”."));
        }
    }
    let except = if let Asks::Keyword(at) = asks { Some(at) } else { None };
    no(format!("{words} already puts in “{}”.", crate::chat::clip_chars(&holder(keywords, keys, except)?.text, 40)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(key: &str) -> Combo {
        Combo::of(key, true, false, false)
    }

    fn with_shift(key: &str) -> Combo {
        Combo::of(key, true, false, true)
    }

    fn row(id: &str) -> usize {
        SHORTCUTS.iter().position(|s| s.id == id).unwrap()
    }

    #[test]
    fn no_two_rows_share_a_name_or_their_keys() {
        for (i, a) in SHORTCUTS.iter().enumerate() {
            for b in &SHORTCUTS[i + 1..] {
                assert!(a.id != b.id, "{} twice", a.id);
                assert!(a.keys() != b.keys(), "{} is bound twice", a.keys().label(COMMAND));
            }
            // Nor do they take what belongs to a text field. The one-line field of the model
            // picker makes nothing of up and down.
            let picker = matches!(a.action, Action::RailUp | Action::RailDown);
            assert!(a.bare || a.keys().fault(COMMAND).is_none() && (picker || kept(&a.keys()).is_none()), "{}", a.id);
        }
    }

    #[test]
    fn keys_find_their_action() {
        assert_eq!(action(&with("b")), Some(Action::Sidebar));
        assert_eq!(action(&Combo::of("B", true, true, false)), Some(Action::RightPanel));
        assert_eq!(action(&with_shift("m")), Some(Action::ModelPicker));
        assert_eq!(action(&with("3")), Some(Action::Nth(2)));
        assert_eq!(action(&with_shift("enter")), Some(Action::SteerQueued));
        // Shift makes it another key: Ctrl+Shift+[ is not Back.
        assert_eq!((action(&with("[")), action(&with_shift("["))), (Some(Action::Back), Some(Action::ThreadAbove)));
        assert_eq!(action(&with("m")), None);
        assert_eq!(action(&Combo::of("up", false, true, false)), None, "the composer's own");
    }

    #[test]
    fn what_the_user_changed_counts() {
        let changes: Changes = [("sidebar.toggle".to_owned(), Some(with("e"))), ("usage.open".to_owned(), None), ("chat.new".to_owned(), Some(Combo::of("f2", false, false, false))), ("later.on".to_owned(), Some(with("k")))].into();
        let bound = Bound::of(&changes, &[]);
        let does = |keys: Combo| bound.row(&keys).map(|row| SHORTCUTS[row].action);
        assert_eq!((does(with("e")), does(with("b"))), (Some(Action::Sidebar), None));
        assert_eq!((does(with("u")), bound.hints.get(&Action::Usage)), (None, None), "it has none");
        // An action with two rows is shown with the first keys it has.
        assert_eq!((does(Combo::of("f2", false, false, false)), bound.hints[&Action::NewThread]), (Some(Action::NewThread), "F2"));
        assert_eq!(does(with("k")), Some(Action::Palette), "a name this app does not know takes nothing away");
        assert_eq!(bound.hints[&Action::Sidebar], said("E"));
        // The composer's own stays as it is.
        let bound = Bound::of(&[("thread.editQueuedMessage".to_owned(), None)].into(), &[]);
        assert_eq!(bound.hints[&Action::EditQueued], held_with_alt("up"));
    }

    #[test]
    fn a_row_leaves_alone_what_the_user_gave_away() {
        // Keys the user gave another row, a keyword or an action of a project.
        let changes: Changes = [("chat.new".to_owned(), Some(with_shift("p")))].into();
        let bound = Bound::of(&changes, &[with_shift("k")]);
        assert_eq!(bound.row(&with_shift("p")), Some(row("chat.new")));
        assert!(bound.keys[row("thread.pin")].is_none() && bound.keys[row("pullRequest.copyNumber")].is_none());
        assert_eq!(bound.row(&with_shift("k")), None);
    }

    #[test]
    fn some_hold_while_a_terminal_or_a_page_has_the_keys() {
        let k = |c: &str| Key::Character(c.into());
        let both = Modifiers::COMMAND | Modifiers::SHIFT;
        assert_eq!(everywhere(&k("R"), both, None), Some(Action::ReviewNext));
        assert_eq!((everywhere(&k("j"), Modifiers::COMMAND, None), everywhere(&k("J"), both, None)), (Some(Action::Terminal), Some(Action::Browser)));
        // Searching the history of a shell, and loading a page again.
        assert_eq!(everywhere(&k("r"), Modifiers::COMMAND, None), None);
        assert_eq!(everywhere(&k("R"), Modifiers::SHIFT, None), None, "that types it");
        assert_eq!(everywhere(&k("R"), both | Modifiers::ALT, None), None);
        assert_eq!(everywhere(&k("k"), Modifiers::COMMAND, None), None, "the others are theirs");
        assert_eq!(everywhere(&Key::Named(Named::Enter), both, None), None);
        // They have no use of their own for these.
        for (at, s) in SHORTCUTS.iter().enumerate().filter(|(_, s)| EVERYWHERE.contains(&s.action)) {
            assert_eq!(clash(&s.keys(), Asks::Row(at), &[]), None, "{}", s.id);
        }
        let why = clash(&with("d"), Asks::Row(row("terminal.toggle")), &[]).unwrap().why;
        assert_eq!(why, format!("{} is taken: “Show or hide the changes”.", said("D")));
        let why = clash(&with_shift("d"), Asks::Row(row("terminal.toggle")), &[]).unwrap().why;
        assert_eq!(why, format!("{} is taken in a terminal: “Split the terminal, one above the other”.", said("Shift+D")));
        assert_eq!(clash(&with_shift("d"), Asks::Row(row("usage.open")), &[]), None, "the others are not heard there");
    }

    #[test]
    fn some_modifiers_lead_to_a_thread() {
        assert!(leads(Modifiers::COMMAND));
        for held in [Modifiers::empty(), Modifiers::SHIFT, Modifiers::ALT, Modifiers::COMMAND | Modifiers::SHIFT, Modifiers::COMMAND | Modifiers::ALT] {
            assert!(!leads(held), "{held:?}");
        }
    }

    #[test]
    fn a_key_press_is_a_shortcut_with_the_command_key_or_alt() {
        let k = |c: &str| Key::Character(c.into());
        assert_eq!(combo(&k("k"), Modifiers::COMMAND, None), Some(with("k")));
        // Alt with a key types that key's character on Windows and Linux: a shortcut all the same.
        assert_eq!(combo(&k("1"), Modifiers::ALT, Some("1")), Some(Combo::of("1", false, true, false)));
        assert_eq!(combo(&k("K"), Modifiers::ALT | Modifiers::SHIFT, Some("K")), Some(Combo::of("k", false, true, true)));
        assert_eq!(combo(&k("b"), Modifiers::COMMAND | Modifiers::ALT, None), Some(Combo::of("b", true, true, false)));
        // AltGr with a key that types a character (@ on a German keyboard) is typing.
        assert_eq!(combo(&k("q"), Modifiers::COMMAND | Modifiers::ALT, Some("@")), None);
        // A control character is no typing.
        assert_eq!(combo(&k("b"), Modifiers::COMMAND | Modifiers::ALT, Some("\u{2}")), Some(Combo::of("b", true, true, false)));
        // No modifier, or Shift alone: no shortcut, but for the function keys.
        assert_eq!((combo(&k("k"), Modifiers::empty(), Some("k")), combo(&k("k"), Modifiers::SHIFT, Some("K"))), (None, None));
        assert_eq!(combo(&Key::Named(Named::Enter), Modifiers::SHIFT, None), None);
        assert_eq!(combo(&Key::Named(Named::F5), Modifiers::empty(), None), Some(Combo::of("f5", false, false, false)));
        assert_eq!(combo(&Key::Named(Named::PageDown), Modifiers::COMMAND, None), Some(with("pagedown")));
        assert_eq!(combo(&Key::Named(Named::Escape), Modifiers::COMMAND, None), None, "it closes what is open");
        // Each of them is one that the settings can keep and show.
        assert!(NAMED.iter().all(|(_, name)| Combo::of(name, true, true, false).fault(COMMAND).is_none()));
    }

    #[test]
    fn keys_that_do_something_cannot_be_had() {
        let list = [Keyword { text: "polaris-core".into(), shortcut: Some(Combo::of("1", false, true, false)) }, Keyword { text: "second".into(), shortcut: None }];
        let why = |keys: Combo, asks: Asks| clash(&keys, asks, &list).map(|clash| clash.why);
        let second = Asks::Keyword(1);
        // Free: Alt with a digit, the command key with Alt and a letter nobody has.
        assert_eq!((why(Combo::of("2", false, true, false), second), why(Combo::of("k", true, true, false), second)), (None, None));
        // The app's own shortcuts, with the words Settings lists them under, and who has them.
        assert_eq!(clash(&with("b"), second, &list), Some(Clash { why: format!("{} is taken: “Show or hide the sidebar”.", said("B")), row: Some(row("sidebar.toggle")) }));
        assert_eq!(why(with_shift("M"), second), Some(format!("{} is taken: “Choose the model”.", said("Shift+M"))));
        assert_eq!(why(Combo::of("b", true, true, false), second), Some(format!("{} is taken: “Show or hide the right panel”.", said("Alt+B"))));
        assert_eq!(why(with("b"), Asks::Row(row("sidebar.toggle"))), None, "its own");
        // What every text field does with the command key: nobody can give that up.
        for (key, shift, what) in [("c", false, "Copy"), ("v", false, "Paste"), ("z", true, "Redo"), ("a", false, "Select all")] {
            assert_eq!(kept(&Combo::of(key, true, false, shift)), Some(what));
        }
        assert_eq!(kept(&Combo::of("c", true, true, false)), None, "with Alt as well it is another key");
        assert_eq!(kept(&Combo::of("c", false, true, false)), None, "and so it is without the command key");
        assert_eq!(clash(&with("enter"), Asks::Script, &list), Some(Clash { why: format!("{} is taken: “Send the message”.", said("Enter")), row: None }));
        assert!(kept(&with("left")).is_some() && kept(&with("backspace")).is_some() && kept(&Combo::of("left", true, true, false)).is_none());
        assert!(kept(&Combo::of("enter", true, true, false)).is_none() && kept(&with("pagedown")).is_some() && kept(&with("tab")).is_none());
        // Another keyword's shortcut; its own is no clash.
        let first = Combo::of("1", false, true, false);
        assert_eq!(why(first.clone(), second).as_deref(), Some(format!("{} already puts in “polaris-core”.", held_with_alt("1")).as_str()));
        assert_eq!((why(first.clone(), Asks::Keyword(0)), why(first, Asks::Script).is_some()), (None, true));
        // No modifier that types nothing: no shortcut.
        assert!(why(Combo::of("k", false, false, true), second).unwrap().starts_with("A shortcut needs"));
    }

    fn held_with_alt(key: &str) -> String {
        Combo::of(key, false, true, false).label(COMMAND)
    }

    #[test]
    fn hints_name_the_first_key_of_an_action() {
        assert_eq!(hint(Action::NewThread), Some(said("N").as_str()));
        assert_eq!(hint(Action::NewThreadHere), Some(said("Shift+N").as_str()));
        assert_eq!(hint(Action::NewComputerThread), Some(said("Alt+N").as_str()));
        assert_eq!(hint(Action::RightPanel), Some(said("Alt+B").as_str()));
        assert_eq!(hint(Action::SteerQueued), Some(said("Shift+Enter").as_str()));
        assert_eq!(hint(Action::EditQueued), Some(held_with_alt("up").as_str()), "no command key with this one");
        assert_eq!(hint(Action::Nth(0)), Some(said("1").as_str()));
        assert_eq!(hint(Action::Appearance), Some(said("Alt+Shift+A").as_str()));
        assert_eq!(hint_of("chat.newToo"), Some(said("Shift+O")));
        // The same words are kept once.
        assert!(std::ptr::eq(lasting("F9".into()), lasting("F9".into())));
    }
}
