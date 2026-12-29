//! Signs that nobody sees, and that can make a command read as another one: a mark that turns the
//! direction of writing, a blank without width, a backspace. They are written out where the user
//! decides on what an agent wants to do, or looks at what it did.

use std::borrow::Cow;

/// `text` with such signs written out (`\u{202e}`). Line breaks and tabs stay as they are.
pub fn written_out(text: &str) -> Cow<'_, str> {
    if !holds(text) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(pieces(text).into_iter().map(|(piece, _)| piece).collect())
}

/// Whether there are any.
pub fn holds(text: &str) -> bool {
    // Nearly every command is plain ASCII, and that is told quickly.
    !text.bytes().all(|b| matches!(b, b' '..=b'~' | b'\n' | b'\t')) && neighbours(text).any(|(_, before, c, after)| unseen(before, c, after))
}

/// `text` in pieces, in their order: what stands there, or (`true`) such signs written out.
pub fn pieces(text: &str) -> Vec<(Cow<'_, str>, bool)> {
    let mut out: Vec<(Cow<str>, bool)> = vec![];
    let mut from = 0;
    for (at, before, c, after) in neighbours(text) {
        if !unseen(before, c, after) {
            continue;
        }
        if from < at {
            out.push((Cow::Borrowed(&text[from..at]), false));
        }
        from = at + c.len_utf8();
        let written = c.escape_default().to_string();
        match out.last_mut() {
            Some((piece, true)) => piece.to_mut().push_str(&written),
            _ => out.push((Cow::Owned(written), true)),
        }
    }
    if from < text.len() {
        out.push((Cow::Borrowed(&text[from..]), false));
    }
    out
}

/// `text` on one line, with such signs written out, and no more than `max` of it.
pub fn line(text: &str, max: usize) -> String {
    let (mut out, mut signs) = (String::new(), 0);
    for word in written_out(text).split_whitespace() {
        for c in (!out.is_empty()).then_some(' ').into_iter().chain(word.chars()) {
            if signs == max {
                out.push('…');
                return out;
            }
            out.push(c);
            signs += 1;
        }
    }
    out
}

/// Every sign with its place and the ones beside it.
fn neighbours(text: &str) -> impl Iterator<Item = (usize, Option<char>, char, Option<char>)> {
    let mut before = None;
    let mut signs = text.char_indices().peekable();
    std::iter::from_fn(move || {
        let (at, c) = signs.next()?;
        let was = before.replace(c);
        Some((at, was, c, signs.peek().map(|&(_, c)| c)))
    })
}

fn unseen(before: Option<char>, c: char, after: Option<char>) -> bool {
    let foreign = |c: Option<char>| c.is_some_and(|c| !c.is_ascii());
    let variant = |c: char| matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}');
    match c {
        '\n' | '\t' => false,
        // At the end of a line it is Windows' way of writing one.
        '\r' => after != Some('\n'),
        // They join the parts of an emoji, and letters in some scripts.
        '\u{200c}' | '\u{200d}' => !foreign(before) || !foreign(after),
        // One of these picks how the sign ahead of it is drawn: an emoji, a digit in a key.
        c if variant(c) => !before.is_some_and(|b| !variant(b) && (!b.is_ascii() || matches!(b, '0'..='9' | '#' | '*'))),
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' => true,
        '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}' | '\u{fff9}'..='\u{fffb}' => true,
        '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e007f}' => true,
        c => c.is_control(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_nobody_sees_is_written_out() {
        assert_eq!(written_out("echo \u{202e}hsur"), "echo \\u{202e}hsur");
        assert_eq!(written_out("rm\u{200b} -rf \u{feff}x\u{8}y\u{1b}[2J\0"), "rm\\u{200b} -rf \\u{feff}x\\u{8}y\\u{1b}[2J\\u{0}");
        assert_eq!(written_out("ls\rrm x"), "ls\\rrm x", "a line written over");
        assert_eq!(pieces("a\u{2066}\u{202e}b\u{2069}"), [("a".into(), false), ("\\u{2066}\\u{202e}".into(), true), ("b".into(), false), ("\\u{2069}".into(), true)]);
        assert_eq!(pieces(""), []);
    }

    #[test]
    fn a_line_is_no_longer_than_it_may_be() {
        assert_eq!(line("  npm run\n\tbuild  ", 13), "npm run build");
        assert_eq!(line("npm run build", 12), "npm run buil…");
        assert_eq!(line("npm run", 3), "npm…");
        assert_eq!(line("größe 価格", 6), "größe …");
        assert_eq!(line("echo \u{202e}x", 160), "echo \\u{202e}x");
        assert_eq!((line("", 5), line(" \n ", 5)), (String::new(), String::new()));
    }

    #[test]
    fn what_is_seen_or_belongs_there_stays() {
        for text in ["", "npm test && echo \"ok\"", "if x\n\tthen y\r\nfi", "grep -r 'größe' .", "echo 価格", "echo 👩\u{200d}💻 ❤\u{fe0f} 1\u{fe0f}\u{20e3}", "می\u{200c}خواهم", "a\u{a0}b"] {
            assert!(matches!(written_out(text), Cow::Borrowed(_)) && !holds(text), "{text:?}");
        }
        // The same signs where they have nothing to do.
        assert_eq!(written_out("r\u{200d}m x\u{fe0f}"), "r\\u{200d}m x\\u{fe0f}");
        assert_eq!(written_out("❤\u{fe0f}\u{fe01}"), "❤\u{fe0f}\\u{fe01}", "words hidden behind an emoji");
    }
}
