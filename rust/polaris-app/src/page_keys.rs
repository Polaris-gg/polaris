//! Keys and pointers between the window and a page: a key press in the words pages know it by, and
//! the few keys that stay the app's while a page has the focus (`preview.*` in the Electron app's
//! `keybindings.ts`).

use iced::keyboard::key::{Named, Physical};
use iced::keyboard::{Key, Modifiers};
use iced::mouse;
use polaris_core::browser::{self, Held};

/// The app's own keys while a page has the focus. Every other one is the page's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Own {
    /// Hides the page.
    Flip,
    Reload,
    Address,
    Larger,
    Smaller,
    Plain,
}

/// Each with its key, held with the command key, whether Shift belongs to it, and what it does.
pub const OWN: [(Own, &str, bool, &str); 6] = [
    (Own::Flip, "J", true, "Show or hide the browser"),
    (Own::Reload, "R", false, "Load the page again"),
    (Own::Address, "L", false, "Go to the address"),
    (Own::Larger, "+", false, "Zoom in"),
    (Own::Smaller, "-", false, "Zoom out"),
    (Own::Plain, "0", false, "Zoom back to 100%"),
];

/// The app's own key that this is.
pub fn own(key: &Key, held: Modifiers) -> Option<Own> {
    match key {
        Key::Named(Named::F5) if held.is_empty() => Some(Own::Reload),
        Key::Character(c) if held.command() && !held.alt() => match c.as_str() {
            // Where these are depends on the keyboard, so Shift does not count for them.
            "+" | "=" => Some(Own::Larger),
            "-" => Some(Own::Smaller),
            c => OWN.iter().find(|(_, key, shift, _)| c.eq_ignore_ascii_case(key) && held.shift() == *shift).map(|(own, ..)| *own),
        },
        _ => None,
    }
}

/// Its keys, as they are written on them.
pub fn caps(own: Own) -> Vec<String> {
    let (_, key, shift, _) = OWN.iter().find(|(o, ..)| *o == own).expect("all are in the list");
    [crate::keys::COMMAND].into_iter().chain(shift.then_some("Shift")).chain([*key]).map(str::to_owned).collect()
}

pub fn held(keys: Modifiers) -> Held {
    Held { alt: keys.alt(), ctrl: keys.control(), meta: keys.logo(), shift: keys.shift() }
}

/// A key press as a page hears of it. `key`: with Shift and the like applied. `text`: what it types.
pub fn told(key: &Key, physical: Physical, keys: Modifiers, text: Option<&str>, again: bool) -> browser::Key {
    let code = code(physical);
    let mut held = held(keys);
    // Ctrl with Alt is a key of its own on many keyboards (AltGr), with which signs are typed.
    let typed = text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control)).filter(|_| !held.meta && (!held.ctrl || held.alt));
    if typed.is_some() && held.ctrl {
        (held.ctrl, held.alt) = (false, false);
    }
    let name = match key {
        Key::Named(Named::Space) => " ".to_owned(),
        Key::Named(Named::Super) => "Meta".to_owned(),
        Key::Named(named) => format!("{named:?}"),
        Key::Character(c) => c.to_string(),
        Key::Unidentified => "Unidentified".to_owned(),
    };
    let text = if *key == Key::Named(Named::Enter) { Some("\r".to_owned()) } else { typed.map(str::to_owned) };
    browser::Key { down: true, again, number: number(key, &code), key: name, keypad: code.starts_with("Numpad"), code, text, held }
}

/// Where the key is, by its place on an American keyboard.
pub fn code(physical: Physical) -> String {
    match physical {
        Physical::Code(code) => {
            let name = format!("{code:?}");
            name.strip_prefix("Super").map_or(name.clone(), |side| format!("Meta{side}"))
        }
        Physical::Unidentified(_) => String::new(),
    }
}

/// The number of a key, which is that of Windows everywhere.
fn number(key: &Key, code: &str) -> u32 {
    if let Key::Character(c) = key
        && let Some(c) = c.chars().next().filter(|c| c.is_ascii_alphanumeric())
    {
        return c.to_ascii_uppercase().into();
    }
    if let Key::Named(named) = key {
        return match named {
            Named::Backspace => 8,
            Named::Tab => 9,
            Named::Clear => 12,
            Named::Enter => 13,
            Named::Shift => 16,
            Named::Control => 17,
            Named::Alt => 18,
            Named::Pause => 19,
            Named::CapsLock => 20,
            Named::Escape => 27,
            Named::Space => 32,
            Named::PageUp => 33,
            Named::PageDown => 34,
            Named::End => 35,
            Named::Home => 36,
            Named::ArrowLeft => 37,
            Named::ArrowUp => 38,
            Named::ArrowRight => 39,
            Named::ArrowDown => 40,
            Named::PrintScreen => 44,
            Named::Insert => 45,
            Named::Delete => 46,
            Named::Super => 91,
            Named::ContextMenu => 93,
            Named::NumLock => 144,
            Named::ScrollLock => 145,
            named => match format!("{named:?}").strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
                Some(n) if n <= 24 => 111 + n,
                _ => 0,
            },
        };
    }
    // Signs, and letters of other scripts, are told by where they are.
    let place = |prefix: &str| code.strip_prefix(prefix).and_then(|c| c.chars().next()).filter(|_| code.len() == prefix.len() + 1);
    if let Some(c) = place("Key").or(place("Digit")) {
        return c.into();
    }
    match code {
        "Semicolon" => 186,
        "Equal" => 187,
        "Comma" => 188,
        "Minus" => 189,
        "Period" => 190,
        "Slash" => 191,
        "Backquote" => 192,
        "BracketLeft" => 219,
        "Backslash" => 220,
        "BracketRight" => 221,
        "Quote" => 222,
        "IntlBackslash" => 226,
        "NumpadMultiply" => 106,
        "NumpadAdd" => 107,
        "NumpadSubtract" => 109,
        "NumpadDecimal" => 110,
        "NumpadDivide" => 111,
        _ => 0,
    }
}

/// How the pointer looks where the page says so, by the names of CSS.
pub fn pointer(name: &str) -> mouse::Interaction {
    use mouse::Interaction::*;
    match name {
        "pointer" => Pointer,
        "text" | "vertical-text" => Text,
        "none" => Hidden,
        "help" => Help,
        "wait" => Wait,
        "progress" => Progress,
        "crosshair" => Crosshair,
        "cell" => Cell,
        "context-menu" => ContextMenu,
        "alias" => Alias,
        "copy" => Copy,
        "move" => Move,
        "no-drop" => NoDrop,
        "not-allowed" => NotAllowed,
        "grab" => Grab,
        "grabbing" => Grabbing,
        "all-scroll" => AllScroll,
        "col-resize" => ResizingColumn,
        "row-resize" => ResizingRow,
        "e-resize" | "w-resize" | "ew-resize" => ResizingHorizontally,
        "n-resize" | "s-resize" | "ns-resize" => ResizingVertically,
        "ne-resize" | "sw-resize" | "nesw-resize" => ResizingDiagonallyUp,
        "nw-resize" | "se-resize" | "nwse-resize" => ResizingDiagonallyDown,
        "zoom-in" => ZoomIn,
        "zoom-out" => ZoomOut,
        _ => Idle,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::keyboard::key::Code;

    const CTRL: Modifiers = Modifiers::CTRL;

    fn press(key: &str, code: Code, keys: Modifiers, text: &str) -> browser::Key {
        told(&Key::Character(key.into()), Physical::Code(code), keys, Some(text), false)
    }

    #[test]
    fn a_letter_is_typed() {
        let k = press("A", Code::KeyA, Modifiers::SHIFT, "A");
        assert_eq!((k.key.as_str(), k.code.as_str(), k.number, k.text.as_deref()), ("A", "KeyA", 65, Some("A")));
        assert!(k.held.shift && k.down);
        // By what it types, wherever the key is; one of another script by its place.
        assert_eq!(press("a", Code::KeyQ, Modifiers::empty(), "a").number, 65);
        assert_eq!(press("\u{444}", Code::KeyA, Modifiers::empty(), "\u{444}").number, 65);
        assert_eq!(press("%", Code::Digit5, Modifiers::SHIFT, "%").number, 53);
        assert_eq!(press(";", Code::Semicolon, Modifiers::empty(), ";").number, 186);
    }

    #[test]
    fn a_key_held_with_the_command_key_types_nothing() {
        assert_eq!(press("a", Code::KeyA, CTRL, "\u{1}").text, None);
        assert_eq!(press("a", Code::KeyA, CTRL, "a").text, None);
        assert_eq!(press("a", Code::KeyA, Modifiers::LOGO, "a").text, None);
        // But AltGr does, and the page is not told of the two keys it stands for.
        let at = press("@", Code::KeyQ, CTRL | Modifiers::ALT, "@");
        assert_eq!((at.text.as_deref(), at.held), (Some("@"), Held::default()));
        let shortcut = press("q", Code::KeyQ, CTRL | Modifiers::ALT, "\u{11}");
        assert!(shortcut.text.is_none() && shortcut.held.ctrl && shortcut.held.alt);
    }

    #[test]
    fn keys_without_a_letter_have_their_names() {
        let named = |key: Named, code: Code, text: Option<&str>| told(&Key::Named(key), Physical::Code(code), Modifiers::empty(), text, true);
        let short = |k: browser::Key| (k.key, k.code, k.number, k.text);
        assert_eq!(short(named(Named::Enter, Code::NumpadEnter, Some("\r"))), ("Enter".into(), "NumpadEnter".into(), 13, Some("\r".into())));
        assert_eq!(short(named(Named::Space, Code::Space, Some(" "))), (" ".into(), "Space".into(), 32, Some(" ".into())));
        assert_eq!(short(named(Named::Backspace, Code::Backspace, Some("\u{8}"))), ("Backspace".into(), "Backspace".into(), 8, None));
        assert_eq!(short(named(Named::Super, Code::SuperRight, None)), ("Meta".into(), "MetaRight".into(), 91, None));
        assert_eq!(short(named(Named::F12, Code::F12, None)), ("F12".into(), "F12".into(), 123, None));
        assert_eq!(short(named(Named::ArrowLeft, Code::ArrowLeft, None)).2, 37);
        assert!(named(Named::Enter, Code::NumpadEnter, None).keypad && named(Named::Tab, Code::Tab, None).again);
    }

    #[test]
    fn a_few_keys_stay_the_apps() {
        let key = |c: &str| Key::Character(c.into());
        let command = Modifiers::COMMAND;
        assert_eq!(own(&key("r"), command), Some(Own::Reload));
        assert_eq!(own(&key("L"), command), Some(Own::Address));
        assert_eq!(own(&key("="), command), Some(Own::Larger));
        assert_eq!(own(&key("+"), command | Modifiers::SHIFT), Some(Own::Larger));
        assert_eq!(own(&key("0"), command), Some(Own::Plain));
        assert_eq!(own(&key("J"), command | Modifiers::SHIFT), Some(Own::Flip));
        assert_eq!(own(&Key::Named(Named::F5), Modifiers::empty()), Some(Own::Reload));
        // All others are the page's.
        for (k, held) in [("r", command | Modifiers::SHIFT), ("r", Modifiers::empty()), ("j", command), ("k", command), ("c", command), ("0", command | Modifiers::ALT)] {
            assert_eq!(own(&key(k), held), None, "{k}");
        }
        assert_eq!((caps(Own::Flip), caps(Own::Larger)), (vec![crate::keys::COMMAND.into(), "Shift".into(), "J".into()], vec![crate::keys::COMMAND.into(), "+".into()]));
    }

    #[test]
    fn pointers_look_as_the_page_says() {
        assert_eq!(pointer("pointer"), mouse::Interaction::Pointer);
        assert_eq!(pointer("se-resize"), mouse::Interaction::ResizingDiagonallyDown);
        assert_eq!(pointer("url(cat.png), auto"), mouse::Interaction::Idle);
    }
}
