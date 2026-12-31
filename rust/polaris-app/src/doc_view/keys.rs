//! What the keys mean in a document: those of the Electron app's editor (Tiptap). In a plain text
//! some of them do nothing, and two more do something.

use iced::keyboard::key::{Code, Named, Physical};
use iced::keyboard::{Key, Modifiers};
use polaris_core::docs::{Act, Kind, Mark, Reach};

/// What the keys are pressed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Paper {
    /// A document, with looks and lists.
    Document,
    /// The text of a file, as it stands there.
    Plain,
    /// One that can only be read.
    Fixed,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Does {
    Act(Act),
    Copy,
    Cut,
    Paste { plain: bool },
    /// The caret goes a line up or down.
    Line { down: bool, mark: bool },
    /// To the beginning or the end of its line.
    Edge { end: bool, mark: bool },
    /// So far as a page goes.
    Page { down: bool, mark: bool },
    /// To the beginning or the end of the document.
    Whole { end: bool, mark: bool },
    /// What stands before the caret in its line goes.
    Clear,
    /// The file is written.
    Save,
    /// The keys are the app's again.
    Leave,
}

/// What a key does there. `None`: nothing, so that it may be a shortcut of the app.
pub(super) fn does(paper: Paper, key: &Key, physical: Physical, held: Modifiers, text: Option<&str>) -> Option<Does> {
    on(cfg!(target_os = "macos"), key, physical, held, text).filter(|does| fits(paper, does))
}

fn fits(paper: Paper, does: &Does) -> bool {
    match does {
        // (Escape goes to the page around a document.)
        Does::Leave => paper != Paper::Document,
        Does::Save => paper == Paper::Plain,
        Does::Act(Act::Dress(_) | Act::Make(_) | Act::Quote) => paper == Paper::Document,
        Does::Copy | Does::Act(Act::All) => true,
        // Where nothing can be written there is no caret, but more or less can be selected.
        Does::Act(Act::Step { mark, .. }) | Does::Line { mark, .. } | Does::Edge { mark, .. } | Does::Page { mark, .. } | Does::Whole { mark, .. } => *mark || paper != Paper::Fixed,
        _ => paper != Paper::Fixed,
    }
}

fn on(mac: bool, key: &Key, physical: Physical, held: Modifiers, text: Option<&str>) -> Option<Does> {
    let mark = held.shift();
    let (command, alt) = (if mac { held.logo() } else { held.control() }, held.alt());
    // Alone, or with Shift.
    let plain = !(held.control() || held.logo() || alt);
    // With the key that goes by words.
    let jump = if mac { alt && !held.control() && !held.logo() } else { held.control() && !alt && !held.logo() };
    let command_only = command && !alt && !(mac && held.control()) && !(!mac && held.logo());
    let reach = if jump { Reach::Word } else { Reach::Letter };
    if let Key::Named(named) = key {
        match named {
            Named::ArrowLeft | Named::ArrowRight => {
                let back = *named == Named::ArrowLeft;
                if mac && command_only {
                    return Some(Does::Edge { end: !back, mark });
                }
                return (plain || jump).then_some(Does::Act(Act::Step { back, reach, mark }));
            }
            Named::ArrowUp | Named::ArrowDown => {
                let down = *named == Named::ArrowDown;
                if mac && command_only {
                    return Some(Does::Whole { end: down, mark });
                }
                return plain.then_some(Does::Line { down, mark });
            }
            Named::Home | Named::End => {
                let end = *named == Named::End;
                return if command_only { Some(Does::Whole { end, mark }) } else { plain.then_some(Does::Edge { end, mark }) };
            }
            Named::PageUp | Named::PageDown => return plain.then_some(Does::Page { down: *named == Named::PageDown, mark }),
            Named::Enter => {
                let line = (plain && mark) || (command_only && !mark);
                return if line { Some(Does::Act(Act::Break)) } else { plain.then_some(Does::Act(Act::Enter)) };
            }
            Named::Tab => return plain.then_some(Does::Act(if mark { Act::Higher } else { Act::Deeper })),
            Named::Backspace if mac && command_only => return Some(Does::Clear),
            Named::Backspace | Named::Delete => {
                return (plain || jump).then_some(Does::Act(Act::Erase { back: *named == Named::Backspace, reach }));
            }
            Named::Escape => return (plain && !mark).then_some(Does::Leave),
            Named::Space => {}
            _ => return None,
        }
    }
    let letter = key.to_latin(physical);
    if command_only && let Some(does) = shortcut(letter, physical, mark) {
        return Some(does);
    }
    // A sign that is typed with AltGr, which arrives as Ctrl and Alt.
    let typed = text.filter(|text| !text.is_empty() && !text.chars().any(char::is_control));
    let own = |text: &str| letter.is_some_and(|c| text.chars().flat_map(char::to_lowercase).eq(c.to_lowercase()));
    if held.control() && alt && !held.logo() && !mac && let Some(text) = typed.filter(|text| !own(text)) {
        return Some(Does::Act(Act::Type(text.into())));
    }
    if command && alt && !mark {
        let kind = match (digit(letter, physical), letter) {
            (Some(0), _) => Kind::Text,
            (Some(level @ 1..=3), _) => Kind::Heading(level),
            (None, Some('c')) => Kind::Code(String::new()),
            _ => return None,
        };
        return Some(Does::Act(Act::Make(kind)));
    }
    // On a Mac the option key makes signs of its own.
    let types = !held.control() && !held.logo() && (mac || !alt);
    typed.filter(|_| types).map(|text| Does::Act(Act::Type(text.into())))
}

/// What Ctrl (⌘) and a letter do, also with Shift.
fn shortcut(letter: Option<char>, physical: Physical, shift: bool) -> Option<Does> {
    let act = match (letter.map(|c| c.to_ascii_lowercase()), shift) {
        _ if shift && digit(letter, physical) == Some(7) => Act::Make(Kind::Number(1)),
        _ if shift && digit(letter, physical) == Some(8) => Act::Make(Kind::Bullet),
        _ if shift && digit(letter, physical) == Some(9) => Act::Make(Kind::Todo(false)),
        (Some('b'), false) => Act::Dress(Mark::Bold),
        (Some('i'), false) => Act::Dress(Mark::Italic),
        (Some('e'), false) => Act::Dress(Mark::Code),
        (Some('s'), true) => Act::Dress(Mark::Strike),
        (Some('s'), false) => return Some(Does::Save),
        (Some('b'), true) => Act::Quote,
        (Some('a'), false) => Act::All,
        (Some('z'), false) => Act::Undo,
        (Some('z'), true) | (Some('y'), false) => Act::Redo,
        (Some('c'), false) => return Some(Does::Copy),
        (Some('x'), false) => return Some(Does::Cut),
        (Some('v'), plain) => return Some(Does::Paste { plain }),
        _ => return None,
    };
    Some(Does::Act(act))
}

/// The digit on a key of the row above the letters, whatever else is on it.
fn digit(letter: Option<char>, physical: Physical) -> Option<u8> {
    use Code::*;
    match physical {
        Physical::Code(code) => [Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9].iter().position(|digit| *digit == code).map(|n| n as u8),
        Physical::Unidentified(_) => letter?.to_digit(10).map(|n| n as u8),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL: Modifiers = Modifiers::CTRL;
    const SHIFT: Modifiers = Modifiers::SHIFT;
    const ALT: Modifiers = Modifiers::ALT;
    const LOGO: Modifiers = Modifiers::LOGO;

    fn named(mac: bool, key: Named, held: Modifiers) -> Option<Does> {
        on(mac, &Key::Named(key), Physical::Code(Code::Escape), held, None)
    }

    fn typed(mac: bool, key: &str, code: Code, held: Modifiers, text: Option<&str>) -> Option<Does> {
        on(mac, &Key::Character(key.into()), Physical::Code(code), held, text)
    }

    #[test]
    fn the_caret_goes_by_letters_words_and_lines() {
        let step = |back, reach, mark| Some(Does::Act(Act::Step { back, reach, mark }));
        assert_eq!(named(false, Named::ArrowLeft, Modifiers::empty()), step(true, Reach::Letter, false));
        assert_eq!(named(false, Named::ArrowRight, CTRL | SHIFT), step(false, Reach::Word, true));
        assert_eq!(named(true, Named::ArrowRight, ALT), step(false, Reach::Word, false));
        assert_eq!(named(true, Named::ArrowLeft, LOGO | SHIFT), Some(Does::Edge { end: false, mark: true }));
        assert_eq!(named(true, Named::ArrowDown, LOGO), Some(Does::Whole { end: true, mark: false }));
        assert_eq!(named(false, Named::ArrowUp, SHIFT), Some(Does::Line { down: false, mark: true }));
        assert_eq!(named(false, Named::Home, CTRL), Some(Does::Whole { end: false, mark: false }));
        assert_eq!(named(false, Named::End, SHIFT), Some(Does::Edge { end: true, mark: true }));
        // Those are the app's: the model picker's rail, back and forward.
        assert_eq!([named(false, Named::ArrowUp, CTRL | SHIFT), named(false, Named::ArrowLeft, ALT), named(false, Named::Tab, CTRL)], [None, None, None]);
    }

    #[test]
    fn enter_tab_and_the_erasing_keys() {
        let act = |act| Some(Does::Act(act));
        assert_eq!(named(false, Named::Enter, Modifiers::empty()), act(Act::Enter));
        assert_eq!([named(false, Named::Enter, SHIFT), named(false, Named::Enter, CTRL), named(true, Named::Enter, LOGO)], [act(Act::Break), act(Act::Break), act(Act::Break)]);
        assert_eq!(named(false, Named::Enter, CTRL | SHIFT), None);
        assert_eq!([named(false, Named::Tab, Modifiers::empty()), named(false, Named::Tab, SHIFT)], [act(Act::Deeper), act(Act::Higher)]);
        assert_eq!(named(false, Named::Backspace, CTRL), act(Act::Erase { back: true, reach: Reach::Word }));
        assert_eq!(named(false, Named::Delete, Modifiers::empty()), act(Act::Erase { back: false, reach: Reach::Letter }));
        assert_eq!(named(true, Named::Backspace, LOGO), Some(Does::Clear));
        assert_eq!([named(false, Named::Escape, Modifiers::empty()), named(false, Named::Escape, SHIFT), named(false, Named::F5, Modifiers::empty())], [Some(Does::Leave), None, None]);
    }

    #[test]
    fn letters_with_the_command_key() {
        let act = |act| Some(Does::Act(act));
        for (mac, command) in [(false, CTRL), (true, LOGO)] {
            let on = |key: &str, code: Code, held: Modifiers| typed(mac, key, code, command | held, None);
            let none = Modifiers::empty();
            assert_eq!([on("b", Code::KeyB, none), on("i", Code::KeyI, none), on("e", Code::KeyE, none)], [act(Act::Dress(Mark::Bold)), act(Act::Dress(Mark::Italic)), act(Act::Dress(Mark::Code))]);
            assert_eq!([on("s", Code::KeyS, SHIFT), on("b", Code::KeyB, SHIFT)], [act(Act::Dress(Mark::Strike)), act(Act::Quote)]);
            assert_eq!([on("z", Code::KeyZ, none), on("z", Code::KeyZ, SHIFT), on("y", Code::KeyY, none)], [act(Act::Undo), act(Act::Redo), act(Act::Redo)]);
            assert_eq!([on("c", Code::KeyC, none), on("x", Code::KeyX, none)], [Some(Does::Copy), Some(Does::Cut)]);
            assert_eq!([on("v", Code::KeyV, none), on("v", Code::KeyV, SHIFT)], [Some(Does::Paste { plain: false }), Some(Does::Paste { plain: true })]);
            // The digits go by their place: on a French keyboard they need Shift.
            assert_eq!([on("&", Code::Digit1, ALT), on("0", Code::Digit0, ALT)], [act(Act::Make(Kind::Heading(1))), act(Act::Make(Kind::Text))]);
            assert_eq!([on("7", Code::Digit7, SHIFT), on("8", Code::Digit8, SHIFT), on("ç", Code::Digit9, SHIFT)], [act(Act::Make(Kind::Number(1))), act(Act::Make(Kind::Bullet)), act(Act::Make(Kind::Todo(false)))]);
            assert_eq!(on("c", Code::KeyC, ALT), act(Act::Make(Kind::Code(String::new()))));
            // A Cyrillic keyboard has the same shortcuts.
            assert_eq!(on("и", Code::KeyB, none), act(Act::Dress(Mark::Bold)));
            assert_eq!(on("s", Code::KeyS, none), Some(Does::Save));
            // Those are the app's: the palette, copying the reference, the first thread.
            assert_eq!([on("k", Code::KeyK, none), on("c", Code::KeyC, SHIFT), on("1", Code::Digit1, none)], [None, None, None]);
        }
    }

    #[test]
    fn plain_texts_and_those_that_are_only_read() {
        use Paper::{Document, Fixed, Plain};
        let papers = |does: Does| [Document, Plain, Fixed].map(|paper| fits(paper, &does));
        let act = |act| papers(Does::Act(act));
        // Looks and lists are a document's.
        assert_eq!([act(Act::Dress(Mark::Bold)), act(Act::Make(Kind::Bullet)), act(Act::Quote)], [[true, false, false]; 3]);
        // A document saves itself, and Escape goes to the page around it.
        assert_eq!([papers(Does::Save), papers(Does::Leave)], [[false, true, false], [false, true, true]]);
        // Whatever changes a text needs one that can be written.
        let words = || "a".to_owned();
        assert_eq!([act(Act::Type(words())), act(Act::Enter), act(Act::Deeper), act(Act::Undo), act(Act::Erase { back: true, reach: Reach::Word })], [[true, true, false]; 5]);
        assert_eq!([papers(Does::Cut), papers(Does::Paste { plain: false }), papers(Does::Clear)], [[true, true, false]; 3]);
        // Every text can be selected and copied.
        assert_eq!([act(Act::All), papers(Does::Copy), act(Act::Step { back: false, reach: Reach::Letter, mark: true }), papers(Does::Line { down: true, mark: true })], [[true; 3]; 4]);
        assert_eq!([act(Act::Step { back: false, reach: Reach::Letter, mark: false }), papers(Does::Page { down: true, mark: false })], [[true, true, false]; 2]);
    }

    #[test]
    fn what_is_typed_with_the_keys_beside_the_space_bar() {
        let types = |text: &str| Some(Does::Act(Act::Type(text.into())));
        assert_eq!(typed(false, "a", Code::KeyA, SHIFT, Some("A")), types("A"));
        assert_eq!(on(false, &Key::Named(Named::Space), Physical::Code(Code::Space), Modifiers::empty(), Some(" ")), types(" "));
        // AltGr: a Polish letter is not a code block, a German bracket no paragraph.
        assert_eq!(typed(false, "c", Code::KeyC, CTRL | ALT, Some("ć")), types("ć"));
        assert_eq!(typed(false, "0", Code::Digit0, CTRL | ALT, Some("}")), types("}"));
        // Windows says what the key would type without the two.
        assert_eq!(typed(false, "c", Code::KeyC, CTRL | ALT, Some("c")), Some(Does::Act(Act::Make(Kind::Code(String::new())))));
        assert_eq!(typed(false, "c", Code::KeyC, CTRL | ALT, Some("\u{3}")), Some(Does::Act(Act::Make(Kind::Code(String::new())))));
        // Alt alone is for menus, except on a Mac, where it makes signs.
        assert_eq!([typed(false, "a", Code::KeyA, ALT, Some("a")), typed(true, "a", Code::KeyA, ALT, Some("å"))], [None, types("å")]);
        assert_eq!([typed(false, "m", Code::KeyM, CTRL, Some("\r")), typed(false, "e", Code::KeyE, LOGO, Some("e"))], [None, None]);
    }
}
