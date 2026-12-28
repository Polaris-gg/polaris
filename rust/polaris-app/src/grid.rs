//! Code as rows of equally wide cells, for views of whole files: how wide a line is, where it
//! breaks into rows, and what is drawn of it.
//!
//! How tall a file with thousands of lines is has to be known before any of it is drawn. So lines
//! are measured by counting their cells, not by shaping them.

use std::borrow::Cow;
use unicode_width::UnicodeWidthChar;

/// A tab goes on to the next multiple of this many cells (`tab-size`).
const TAB: usize = 2;

/// Stands for a sign that would not be seen, or that would move the others: a carriage return in
/// the middle of a line, a mark that turns the direction of writing.
const UNSEEN: char = '\u{fffd}';

fn unseen(c: char) -> bool {
    c != '\t' && c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// How many cells `c` takes in the column `at`.
fn cells(c: char, at: usize) -> usize {
    match c {
        '\t' => TAB - at % TAB,
        c if unseen(c) => 1,
        c => c.width().unwrap_or(0),
    }
}

/// How many bytes are drawn for `c` in the column `at`.
fn bytes(c: char, at: usize) -> usize {
    match c {
        '\t' => cells(c, at),
        c if unseen(c) => UNSEEN.len_utf8(),
        c => c.len_utf8(),
    }
}

/// The column after `part` when it begins in the column `at`.
pub fn after(part: &str, at: usize) -> usize {
    part.chars().fold(at, |at, c| at + cells(c, at))
}

/// How wide a line is that nothing breaks.
pub fn width(line: &str) -> usize {
    after(line, 0)
}

/// Where a line goes on in the next row when a row has `room` cells: before a word, or inside one
/// that is longer than a row. Blanks at the end of a row may hang out of it.
pub fn breaks(line: &str, room: usize) -> Vec<usize> {
    let mut out = vec![];
    // No byte takes more cells than a tab.
    if line.len() * TAB <= room {
        return out;
    }
    let (mut at, mut start) = (0, 0);
    // The last word began at this byte, in this column.
    let mut word = None;
    let (mut words, mut after_blank) = (false, false);
    for (i, c) in line.char_indices() {
        let blank = matches!(c, ' ' | '\t');
        if after_blank && !blank && words {
            word = Some((i, at));
        }
        while !blank && at + cells(c, at) > room && i > start {
            // The word moves to the next row as a whole. Alone behind its indentation it would
            // leave an empty row, so that one is cut.
            let (from, column) = word.take().unwrap_or((i, at));
            out.push(from);
            (start, at) = (from, at - column);
        }
        at += cells(c, at);
        (words, after_blank) = (words || !blank, blank);
    }
    out
}

/// What is drawn of a row, beginning in the column `at`.
pub fn drawn(row: &str, mut at: usize) -> Cow<'_, str> {
    if !row.chars().any(|c| c == '\t' || unseen(c)) {
        return row.into();
    }
    let mut out = String::with_capacity(row.len() + 8);
    for c in row.chars() {
        match c {
            '\t' => out.extend(std::iter::repeat_n(' ', cells(c, at))),
            c if unseen(c) => out.push(UNSEEN),
            c => out.push(c),
        }
        at += cells(c, at);
    }
    out.into()
}

/// The byte in what is drawn of a row that stands for the byte `byte` of the row.
pub fn into_drawn(row: &str, byte: usize) -> usize {
    let (mut at, mut out) = (0, 0);
    for (_, c) in row.char_indices().take_while(|(i, _)| *i < byte) {
        out += bytes(c, at);
        at += cells(c, at);
    }
    out
}

/// The byte of a row that the byte `byte` in what is drawn of it stands for: of a sign that is
/// drawn as several, the nearer end.
pub fn from_drawn(row: &str, byte: usize) -> usize {
    let (mut at, mut out) = (0, 0);
    for (i, c) in row.char_indices() {
        let long = bytes(c, at);
        if out + long > byte {
            return if (byte - out) * 2 >= long { i + c.len_utf8() } else { i };
        }
        out += long;
        at += cells(c, at);
    }
    row.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(line: &str, room: usize) -> Vec<&str> {
        let ends = breaks(line, room);
        let starts = std::iter::once(0).chain(ends.iter().copied());
        starts.zip(ends.iter().copied().chain([line.len()])).map(|(a, b)| &line[a..b]).collect()
    }

    #[test]
    fn a_line_breaks_before_a_word() {
        assert_eq!(rows("let a = 1;", 10), ["let a = 1;"]);
        assert_eq!(rows("let abc = 12;", 10), ["let abc = ", "12;"]);
        assert_eq!(rows("one two three four", 9), ["one two ", "three ", "four"]);
        assert_eq!(rows("ends here      and goes on", 9), ["ends here      ", "and goes ", "on"], "blanks hang out of the row");
    }

    #[test]
    fn a_word_longer_than_a_row_is_cut() {
        assert_eq!(rows("aaaaabbbbbcc", 5), ["aaaaa", "bbbbb", "cc"]);
        assert_eq!(rows("a bbbbbbbbbb", 5), ["a ", "bbbbb", "bbbbb"]);
        assert_eq!(rows("    https://example.org/", 12), ["    https://", "example.org/"], "no empty row for the indentation");
        assert_eq!(rows("", 5), [""]);
    }

    #[test]
    fn every_row_fits_and_none_is_empty() {
        let line = "\tif (価格 > 100) {\treturn \"a🦀b\u{301}c\"; } // e\u{301}\u{202e}x";
        for room in 2..60 {
            let rows = rows(line, room);
            assert_eq!(rows.concat(), line);
            assert!(rows.iter().all(|r| !r.is_empty() && width(r.trim_end_matches([' ', '\t'])) <= room), "{room}: {rows:?}");
        }
    }

    #[test]
    fn cells_are_counted_as_they_are_drawn() {
        assert_eq!((width("abc"), width("\ta\tb"), width("価格"), width("e\u{301}")), (3, 5, 4, 1));
        assert_eq!(drawn("\ta\tb", 0), "  a b");
        assert_eq!(drawn("x\ry\u{202e}z", 0), "x\u{fffd}y\u{fffd}z", "signs that would not be seen are");
        assert!(matches!(drawn("plain", 0), Cow::Borrowed(_)));
    }

    #[test]
    fn places_in_what_is_drawn_and_in_the_line_meet() {
        let row = "\ta\u{202e}é\tb";
        for (i, _) in row.char_indices().chain([(row.len(), ' ')]) {
            assert_eq!(from_drawn(row, into_drawn(row, i)), i);
        }
        assert_eq!((from_drawn("\tx", 0), from_drawn("\tx", 1), from_drawn("\tx", 2)), (0, 1, 1), "half of a tab goes to its end");
    }
}
