//! What a terminal sends to its programs for the keys and the mouse: xterm's sequences, with what
//! the Electron app does on top of them (`terminal/ghostty/surface.ts`, `keybindings.ts`).

use iced::keyboard::key::{Named, Physical};
use iced::keyboard::{Key, Modifiers};
use polaris_core::terminal::emulator::term::TermMode;

/// A key press as the window tells of it.
#[derive(Clone, Copy, Debug)]
pub struct Press<'a> {
    pub key: &'a Key,
    pub physical: Physical,
    pub held: Modifiers,
    /// What it types.
    pub text: Option<&'a str>,
}

/// Keys differ by system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    Mac,
    Windows,
    Other,
}

pub const HERE: System = if cfg!(target_os = "macos") {
    System::Mac
} else if cfg!(windows) {
    System::Windows
} else {
    System::Other
};

/// What a key does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Does {
    Send(Vec<u8>),
    /// Copies what is selected. `keep`: it stays selected.
    Copy { keep: bool },
    Paste,
    Clear,
    /// Goes this many pages up in the lines that went off the top (down when it is less than 0).
    Page(i32),
    /// To the first of these lines, or back to the last.
    Top,
    Bottom,
    Nothing,
}

/// The app's own keys while a terminal has the focus. It owns every other one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Own {
    /// Hides the terminals.
    Flip,
    Split,
    Stack,
    New,
    Close,
}

/// Each with its key, held with the command key, whether Shift belongs to it, and what it does.
pub const OWN: [(Own, &str, bool, &str); 5] = [
    (Own::Flip, "j", false, "Show or hide the terminals"),
    (Own::New, "n", false, "New terminal"),
    (Own::Split, "d", false, "Split the terminal, side by side"),
    (Own::Stack, "d", true, "Split the terminal, one above the other"),
    (Own::Close, "w", false, "Close the terminal"),
];

/// The app's own key that this is.
pub fn own(key: &Key, held: Modifiers) -> Option<Own> {
    let Key::Character(c) = key else { return None };
    let found = OWN.iter().find(|(_, key, shift, _)| c.eq_ignore_ascii_case(key) && held.shift() == *shift);
    found.filter(|_| held.command() && !held.alt()).map(|(own, ..)| *own)
}

/// Its keys, as they are written on them.
pub fn caps(own: Own) -> Vec<String> {
    let (_, key, shift, _) = OWN.iter().find(|(o, ..)| *o == own).expect("all are in the list");
    let shift = shift.then(|| "Shift".to_owned());
    [crate::keys::COMMAND.to_owned()].into_iter().chain(shift).chain([key.to_uppercase()]).collect()
}

/// "Ctrl+Shift+D".
pub fn hint(own: Own) -> String {
    caps(own).join("+")
}

fn send(bytes: impl Into<Vec<u8>>) -> Does {
    Does::Send(bytes.into())
}

/// What the terminal does for a key. `selected`: something in it is.
pub fn does(press: Press<'_>, mode: TermMode, selected: bool, on: System) -> Does {
    let Press { key, held, .. } = press;
    let (shift, ctrl, alt) = (held.shift(), held.control(), held.alt());
    let mac = on == System::Mac;
    // The key with this letter, also on a keyboard with another alphabet.
    let letter = key.to_latin(press.physical).map(|c| c.to_ascii_lowercase());
    let insert = !mac && matches!(key, Key::Named(Named::Insert));

    if selected {
        if insert && ctrl && !shift {
            return Does::Copy { keep: true };
        }
        if letter == Some('c') && if mac { held.logo() } else { ctrl && !alt } {
            return Does::Copy { keep: shift || mac };
        }
    }
    if insert && shift && !ctrl || letter == Some('v') && if mac { held.logo() } else { ctrl && shift && !alt } {
        return Does::Paste;
    }
    if letter == Some('l') && ctrl && !shift && !alt || mac && letter == Some('k') && held.logo() {
        return Does::Clear;
    }
    if held.logo() {
        return match key {
            Key::Named(Named::Backspace) if mac => send(*b"\x15"),
            Key::Named(Named::ArrowLeft) if mac => send(*b"\x01"),
            Key::Named(Named::ArrowRight) if mac => send(*b"\x05"),
            _ => Does::Nothing,
        };
    }
    match key {
        Key::Named(named) => of_named(*named, press, mode, on),
        Key::Character(typed) => {
            let types = press.text.filter(|text| !text.is_empty() && !text.chars().any(char::is_control));
            // AltGr is Ctrl and Alt on Windows; on a Mac the option key types signs of its own.
            if let Some(text) = types.filter(|_| ctrl && alt || !ctrl && (!alt || mac)) {
                return send(text);
            }
            let mut bytes = if alt { vec![0x1b] } else { vec![] };
            if ctrl {
                let Some(code) = letter.and_then(with_ctrl) else { return Does::Nothing };
                bytes.push(code);
            } else {
                bytes.extend(types.unwrap_or(typed).bytes());
            }
            send(bytes)
        }
        Key::Unidentified => press.text.filter(|text| !text.is_empty()).map_or(Does::Nothing, send),
    }
}

/// What Ctrl makes of a key.
fn with_ctrl(c: char) -> Option<u8> {
    Some(match c {
        'a'..='z' => c as u8 - b'a' + 1,
        ' ' | '@' | '2' => 0,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '-' | '/' | '7' => 0x1f,
        '?' | '8' => 0x7f,
        _ => return None,
    })
}

fn of_named(named: Named, press: Press<'_>, mode: TermMode, on: System) -> Does {
    let held = press.held;
    let (shift, ctrl, alt) = (held.shift(), held.control(), held.alt());
    let whole = mode.contains(TermMode::ALT_SCREEN);
    if shift && !ctrl && !alt && !whole {
        match named {
            Named::PageUp => return Does::Page(1),
            Named::PageDown => return Does::Page(-1),
            Named::Home => return Does::Top,
            Named::End => return Does::Bottom,
            _ => {}
        }
    }
    // Word by word. Windows' shells know the key itself, others what Readline has for it.
    if on != System::Windows && !whole && !shift && (alt || ctrl && on == System::Other) {
        match named {
            Named::ArrowLeft => return send(*b"\x1bb"),
            Named::ArrowRight => return send(*b"\x1bf"),
            _ => {}
        }
    }
    let with = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl);
    let esc = |bytes: &[u8]| send(if alt { [b"\x1b", bytes].concat() } else { bytes.to_vec() });
    // `ESC [ A`, or `ESC O A` where a program wants it, and with more keys held `ESC [ 1 ; 5 A`.
    let sign = |c: char, own: bool| match with {
        1 if own => send(format!("\x1bO{c}")),
        1 => send(format!("\x1b[{c}")),
        with => send(format!("\x1b[1;{with}{c}")),
    };
    let number = |n: u8| if with == 1 { send(format!("\x1b[{n}~")) } else { send(format!("\x1b[{n};{with}~")) };
    let own = mode.contains(TermMode::APP_CURSOR);
    match named {
        Named::Enter => esc(b"\r"),
        Named::Escape => esc(b"\x1b"),
        Named::Backspace => esc(if ctrl { b"\x08" } else { b"\x7f" }),
        Named::Tab if shift => send(*b"\x1b[Z"),
        Named::Tab => esc(b"\t"),
        Named::Space => esc(if ctrl { b"\0" } else { b" " }),
        Named::ArrowUp => sign('A', own),
        Named::ArrowDown => sign('B', own),
        Named::ArrowRight => sign('C', own),
        Named::ArrowLeft => sign('D', own),
        Named::Home => sign('H', own),
        Named::End => sign('F', own),
        Named::Insert => number(2),
        Named::Delete => number(3),
        Named::PageUp => number(5),
        Named::PageDown => number(6),
        Named::F1 => sign('P', true),
        Named::F2 => sign('Q', true),
        Named::F3 => sign('R', true),
        Named::F4 => sign('S', true),
        Named::F5 => number(15),
        Named::F6 => number(17),
        Named::F7 => number(18),
        Named::F8 => number(19),
        Named::F9 => number(20),
        Named::F10 => number(21),
        Named::F11 => number(23),
        Named::F12 => number(24),
        _ => press.text.filter(|text| !text.is_empty()).map_or(Does::Nothing, send),
    }
}

/// What the mouse did, for a program that asked to hear of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mouse {
    /// 0 the left button, 1 the middle one, 2 the right one.
    Down(u8),
    Up(u8),
    /// It moved, with this button held.
    Move(Option<u8>),
    /// The wheel turned: 0 up, 1 down, 2 to the left, 3 to the right.
    Wheel(u8),
}

/// The report of it, at a cell counted from 0. `None`: this program does not want to know.
pub fn report(mouse: Mouse, (column, row): (usize, usize), held: Modifiers, mode: TermMode) -> Option<Vec<u8>> {
    if !mode.intersects(TermMode::MOUSE_MODE) {
        return None;
    }
    let (code, up) = match mouse {
        Mouse::Down(button) => (button, false),
        Mouse::Up(button) => (button, true),
        Mouse::Move(Some(button)) if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) => (32 + button, false),
        Mouse::Move(None) if mode.contains(TermMode::MOUSE_MOTION) => (35, false),
        Mouse::Move(_) => return None,
        Mouse::Wheel(way) => (64 + way, false),
    };
    let keys = 4 * u8::from(held.shift()) + 8 * u8::from(held.alt()) + 16 * u8::from(held.control());
    if mode.contains(TermMode::SGR_MOUSE) {
        return Some(format!("\x1b[<{};{};{}{}", code + keys, column + 1, row + 1, if up { 'm' } else { 'M' }).into_bytes());
    }
    // The old way tells no button that was let go, and no place further than this.
    let code = if up { 3 } else { code };
    let place = |n: usize| u8::try_from(n + 33).ok();
    Some(vec![0x1b, b'[', b'M', 32 + code + keys, place(column)?, place(row)?])
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::keyboard::key::Code;

    const PLAIN: TermMode = TermMode::SHOW_CURSOR;

    fn key(c: &str) -> Key {
        Key::Character(c.into())
    }

    fn press<'a>(key: &'a Key, held: Modifiers, text: Option<&'a str>) -> Press<'a> {
        Press { key, physical: Physical::Unidentified(iced::keyboard::key::NativeCode::Unidentified), held, text }
    }

    fn sent(does: Does) -> String {
        let Does::Send(bytes) = does else { panic!("{does:?}") };
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn letters_are_typed() {
        for on in [System::Mac, System::Windows, System::Other] {
            assert_eq!(sent(does(press(&key("a"), Modifiers::empty(), Some("a")), PLAIN, false, on)), "a");
            assert_eq!(sent(does(press(&key("ß"), Modifiers::SHIFT, Some("ß")), PLAIN, true, on)), "ß");
            assert_eq!(sent(does(press(&key("c"), Modifiers::CTRL, Some("\x03")), PLAIN, false, on)), "\x03");
        }
        // AltGr is Ctrl and Alt on Windows.
        assert_eq!(sent(does(press(&key("q"), Modifiers::CTRL | Modifiers::ALT, Some("@")), PLAIN, false, System::Windows)), "@");
        // Alt sets an escape before the letter, but on a Mac it types signs.
        assert_eq!(sent(does(press(&key("b"), Modifiers::ALT, Some("b")), PLAIN, false, System::Other)), "\x1bb");
        assert_eq!(sent(does(press(&key("b"), Modifiers::ALT, Some("∫")), PLAIN, false, System::Mac)), "∫");
        assert_eq!(sent(does(press(&key("b"), Modifiers::CTRL | Modifiers::ALT, Some("\x02")), PLAIN, false, System::Other)), "\x1b\x02");
    }

    #[test]
    fn ctrl_works_on_a_keyboard_with_another_alphabet() {
        let cyrillic = key("с");
        let press = Press { physical: Physical::Code(Code::KeyC), ..press(&cyrillic, Modifiers::CTRL, None) };
        assert_eq!(sent(does(press, PLAIN, false, System::Other)), "\x03");
    }

    #[test]
    fn ctrl_c_copies_what_is_selected_and_else_interrupts() {
        let c = key("c");
        assert_eq!(does(press(&c, Modifiers::CTRL, None), PLAIN, true, System::Windows), Does::Copy { keep: false });
        assert_eq!(does(press(&c, Modifiers::CTRL | Modifiers::SHIFT, None), PLAIN, true, System::Other), Does::Copy { keep: true });
        assert_eq!(does(press(&c, Modifiers::LOGO, None), PLAIN, true, System::Mac), Does::Copy { keep: true });
        assert_eq!(sent(does(press(&c, Modifiers::CTRL, None), PLAIN, true, System::Mac)), "\x03", "a Mac has another key to copy");
        assert_eq!(does(press(&c, Modifiers::LOGO, None), PLAIN, false, System::Mac), Does::Nothing);
    }

    #[test]
    fn the_clipboard_is_pasted_with_shift() {
        let v = key("v");
        assert_eq!(does(press(&v, Modifiers::CTRL | Modifiers::SHIFT, None), PLAIN, false, System::Windows), Does::Paste);
        assert_eq!(does(press(&v, Modifiers::LOGO, None), PLAIN, false, System::Mac), Does::Paste);
        assert_eq!(does(press(&Key::Named(Named::Insert), Modifiers::SHIFT, None), PLAIN, false, System::Other), Does::Paste);
        // PowerShell and many programs have a paste of their own on this one.
        assert_eq!(sent(does(press(&v, Modifiers::CTRL, None), PLAIN, false, System::Windows)), "\x16");
    }

    #[test]
    fn arrows_know_what_is_held_and_what_the_program_wants() {
        let up = Key::Named(Named::ArrowUp);
        assert_eq!(sent(does(press(&up, Modifiers::empty(), None), PLAIN, false, System::Other)), "\x1b[A");
        assert_eq!(sent(does(press(&up, Modifiers::empty(), None), PLAIN | TermMode::APP_CURSOR, false, System::Other)), "\x1bOA");
        assert_eq!(sent(does(press(&up, Modifiers::SHIFT, None), PLAIN | TermMode::APP_CURSOR, false, System::Other)), "\x1b[1;2A");
        let left = Key::Named(Named::ArrowLeft);
        for (held, on, whole, wanted) in [
            (Modifiers::CTRL, System::Windows, false, "\x1b[1;5D"),
            (Modifiers::CTRL, System::Other, false, "\x1bb"),
            (Modifiers::CTRL, System::Other, true, "\x1b[1;5D"),
            (Modifiers::ALT, System::Mac, false, "\x1bb"),
            (Modifiers::LOGO, System::Mac, false, "\x01"),
        ] {
            let mode = if whole { PLAIN | TermMode::ALT_SCREEN } else { PLAIN };
            assert_eq!(sent(does(press(&left, held, None), mode, false, on)), wanted, "{held:?} on {on:?}");
        }
    }

    #[test]
    fn the_other_keys_have_their_sequences() {
        for (named, held, wanted) in [
            (Named::Enter, Modifiers::empty(), "\r"),
            (Named::Enter, Modifiers::ALT, "\x1b\r"),
            (Named::Backspace, Modifiers::empty(), "\x7f"),
            (Named::Backspace, Modifiers::CTRL, "\x08"),
            (Named::Tab, Modifiers::SHIFT, "\x1b[Z"),
            (Named::Space, Modifiers::CTRL, "\0"),
            (Named::Delete, Modifiers::empty(), "\x1b[3~"),
            (Named::PageUp, Modifiers::CTRL, "\x1b[5;5~"),
            (Named::Home, Modifiers::empty(), "\x1b[H"),
            (Named::F1, Modifiers::empty(), "\x1bOP"),
            (Named::F4, Modifiers::SHIFT, "\x1b[1;2S"),
            (Named::F12, Modifiers::empty(), "\x1b[24~"),
        ] {
            assert_eq!(sent(does(press(&Key::Named(named), held, None), PLAIN, false, System::Windows)), wanted, "{named:?}");
        }
        assert_eq!(does(press(&Key::Named(Named::Shift), Modifiers::SHIFT, None), PLAIN, false, System::Windows), Does::Nothing);
    }

    #[test]
    fn shift_goes_through_the_lines_above() {
        let up = Key::Named(Named::PageUp);
        assert_eq!(does(press(&up, Modifiers::SHIFT, None), PLAIN, false, System::Windows), Does::Page(1));
        assert_eq!(does(press(&Key::Named(Named::End), Modifiers::SHIFT, None), PLAIN, false, System::Windows), Does::Bottom);
        assert_eq!(sent(does(press(&up, Modifiers::SHIFT, None), PLAIN | TermMode::ALT_SCREEN, false, System::Windows)), "\x1b[5;2~", "a program over the whole screen has none");
    }

    #[test]
    fn the_app_keeps_few_keys() {
        assert_eq!(own(&key("j"), Modifiers::COMMAND), Some(Own::Flip));
        assert_eq!((own(&key("D"), Modifiers::COMMAND | Modifiers::SHIFT), own(&key("d"), Modifiers::COMMAND)), (Some(Own::Stack), Some(Own::Split)));
        assert_eq!((own(&key("k"), Modifiers::COMMAND), own(&key("j"), Modifiers::empty()), own(&key("n"), Modifiers::COMMAND | Modifiers::ALT)), (None, None, None));
        assert_eq!(hint(Own::Stack), format!("{}+Shift+D", crate::keys::COMMAND));
    }

    #[test]
    fn the_mouse_is_told_to_programs_that_ask() {
        let none = Modifiers::empty();
        assert_eq!(report(Mouse::Down(0), (0, 0), none, PLAIN), None);
        let click = PLAIN | TermMode::MOUSE_REPORT_CLICK;
        assert_eq!(report(Mouse::Down(0), (4, 2), none, click).unwrap(), b"\x1b[M %#");
        assert_eq!(report(Mouse::Up(0), (4, 2), none, click).unwrap(), b"\x1b[M#%#");
        assert_eq!(report(Mouse::Down(0), (400, 2), none, click), None, "too far for the old way");
        assert_eq!(report(Mouse::Move(Some(0)), (4, 2), none, click), None);
        let new = click | TermMode::SGR_MOUSE | TermMode::MOUSE_DRAG;
        assert_eq!(report(Mouse::Down(2), (400, 2), Modifiers::ALT, new).unwrap(), b"\x1b[<10;401;3M");
        assert_eq!(report(Mouse::Up(2), (4, 2), none, new).unwrap(), b"\x1b[<2;5;3m");
        assert_eq!(report(Mouse::Move(Some(0)), (4, 2), none, new).unwrap(), b"\x1b[<32;5;3M");
        assert_eq!(report(Mouse::Move(None), (4, 2), none, new), None);
        assert_eq!(report(Mouse::Wheel(1), (4, 2), none, new).unwrap(), b"\x1b[<65;5;3M");
    }
}
