//! Markdown as it is written (`markup.*.markdown` in the theme): headings, lists, quotes, links and
//! the marks inside a line. A block of code has the colors of its own language.

use super::{Carry, Kind, Lang, Runs, fence, find, is_word, markup};

/// What an open block of code ends with: this mark, at least so many times. The lines until then
/// are in this language.
pub(super) struct Block {
    mark: u8,
    count: usize,
    lang: Lang,
}

/// Whether a text begins with settings between two lines of `---`, and not with a rule across it.
pub(super) fn front(text: &str) -> Option<Block> {
    let mut lines = text.lines();
    let first = lines.next()? == "---" && lines.next()?.contains(':') && lines.any(|line| line == "---");
    first.then(|| Block { mark: b'-', count: 3, lang: Lang::of("yaml") })
}

pub(super) fn line(line: &str, first: bool, open: &mut Option<Block>, carry: &mut Carry, runs: &mut Runs) {
    let b = line.as_bytes();
    let n = b.len();
    let indent = b.iter().take_while(|c| matches!(c, b' ' | b'\t')).count();
    let count = |mark: u8| b[indent..].iter().take_while(|c| **c == mark).count();
    if let Some(block) = open {
        if first {
            return runs.push((0, n, Kind::Punctuation));
        }
        let marks = count(block.mark);
        if marks >= block.count && line[indent + marks..].trim().is_empty() {
            runs.push((0, n, Kind::Punctuation));
            (*open, *carry) = (None, Carry::default());
        } else {
            block.lang.line(line, carry, runs);
        }
        return;
    }
    let mark = b.get(indent).copied().unwrap_or(b' ');
    let marks = count(mark);
    let after = indent + marks;
    let spaced = |at: usize| b.get(at).is_none_or(|c| matches!(c, b' ' | b'\t'));
    // HTML, and what it left open.
    let tag = mark == b'<' && b.get(indent + 1).is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, b'/' | b'!')) && !line[indent..].split(['>', ' ']).next().is_some_and(|word| word.contains(':'));
    if tag || carry.comment || carry.inside > 0 {
        return markup(line, carry, runs);
    }
    match mark {
        b'`' | b'~' if marks >= 3 && (mark == b'~' || !b[after..].contains(&b'`')) => {
            runs.push((0, after, Kind::Punctuation));
            runs.push((after, n, Kind::Plain));
            (*open, *carry) = (Some(Block { mark, count: marks, lang: Lang::of(fence(&line[after..]).0) }), Carry::default());
        }
        b'#' if marks <= 6 && spaced(after) => inline(b, 0, n, Kind::Tag, runs),
        // A rule across the page.
        b'-' | b'*' | b'_' if b[indent..].iter().filter(|c| **c == mark).count() >= 3 && b[indent..].iter().all(|c| *c == mark || *c == b' ') => runs.push((0, n, Kind::Punctuation)),
        b'>' => inline(b, 0, n, Kind::Comment, runs),
        b'|' => {
            let mut from = 0;
            while let Some(at) = find(b, from, b"|") {
                cell(b, from, at, runs);
                runs.push((at, at + 1, Kind::Punctuation));
                from = at + 1;
            }
            cell(b, from, n, runs);
        }
        b'-' | b'*' | b'+' if marks == 1 && spaced(after) => item(b, after, runs),
        b'0'..=b'9' => {
            let end = indent + b[indent..].iter().take_while(|c| c.is_ascii_digit()).count();
            if matches!(b.get(end), Some(b'.' | b')')) && spaced(end + 1) { item(b, end + 1, runs) } else { inline(b, 0, n, Kind::Plain, runs) }
        }
        _ => inline(b, 0, n, Kind::Plain, runs),
    }
}

/// A line of a list, whose mark ends at `at`.
fn item(b: &[u8], at: usize, runs: &mut Runs) {
    runs.push((0, at, Kind::Tag));
    inline(b, at, b.len(), Kind::Plain, runs);
}

/// A cell of a table, or a piece of the line under its head.
fn cell(b: &[u8], from: usize, to: usize, runs: &mut Runs) {
    let rule = b[from..to].iter().all(|c| matches!(c, b' ' | b'-' | b':')) && b[from..to].contains(&b'-');
    if rule { runs.push((from, to, Kind::Punctuation)) } else { inline(b, from, to, Kind::Plain, runs) }
}

/// What stands in a line, from `i` to `end`: `base` is what it is where nothing marks it.
fn inline(b: &[u8], mut i: usize, end: usize, base: Kind, runs: &mut Runs) {
    let mut from = i;
    while i < end {
        // How far what begins here goes, and its runs.
        let mut inner = Runs::new();
        let to = match b[i] {
            b'\\' if i + 1 < end && b[i + 1].is_ascii_punctuation() => {
                inner.push((i, i + 2, Kind::Escape));
                i + 2
            }
            b'`' => code(b, i, end, &mut inner),
            b'*' | b'_' => strong(b, i, end, base, &mut inner),
            b'[' => link(b, i, end, &mut inner),
            b'<' | b'h' => address(b, i, end, &mut inner),
            _ => i,
        };
        if inner.is_empty() {
            i = to.max(i + 1);
            continue;
        }
        runs.push((from, i, base));
        runs.append(&mut inner);
        (i, from) = (to, to);
    }
    runs.push((from, end, base));
}

/// `code`: ends at as many ticks as it begins with. Without an end the ticks are ticks.
fn code(b: &[u8], i: usize, end: usize, runs: &mut Runs) -> usize {
    let ticks = |at: usize| b[at..end].iter().take_while(|c| **c == b'`').count();
    let count = ticks(i);
    let mut at = i + count;
    while at < end {
        match ticks(at) {
            0 => at += 1,
            n if n == count => {
                runs.push((i, at + n, Kind::String));
                return at + n;
            }
            n => at += n,
        }
    }
    i + count
}

/// `*so*`, `_so_` and `**so**`. A name such as `some_long_name` has no such marks.
fn strong(b: &[u8], i: usize, end: usize, base: Kind, runs: &mut Runs) -> usize {
    let mark = b[i];
    let count = b[i..end].iter().take_while(|c| **c == mark).count();
    let begin = i + count;
    let word = |at: Option<&u8>| at.is_some_and(|c| is_word(*c));
    let opens = count <= 3 && begin < end && !b[begin].is_ascii_whitespace() && !(mark == b'_' && i > 0 && word(b.get(i - 1)));
    let mut at = begin;
    while opens && let Some(close) = find(&b[..end], at, &b[i..begin]) {
        let more = b[close..end].iter().take_while(|c| **c == mark).count();
        let ends = more == count && close > begin && !b[close - 1].is_ascii_whitespace() && !(mark == b'_' && word(b.get(close + count).filter(|_| close + count < end)));
        if ends {
            // In a heading everything has the heading's color.
            let kind = if base == Kind::Tag { base } else if count == 1 { Kind::Keyword } else { Kind::Constant };
            runs.push((i, begin, kind));
            inline(b, begin, close, kind, runs);
            runs.push((close, close + count, kind));
            return close + count;
        }
        at = close + more;
    }
    begin
}

/// `[words](address)`, `[words][name]` and `[name]: address`.
fn link(b: &[u8], i: usize, end: usize, runs: &mut Runs) -> usize {
    let Some(close) = find(&b[..end], i, b"]") else { return i + 1 };
    let (inside, after) = (close + 1, close + 2);
    let mut push = |parts: &[(usize, usize, Kind)]| {
        runs.push((i, i + 1, Kind::Punctuation));
        inline(b, i + 1, close, Kind::Function, runs);
        runs.push((close, inside, Kind::Punctuation));
        runs.extend(parts);
    };
    match b.get(inside).filter(|_| inside < end) {
        Some(b'(') if let Some(last) = find(&b[..end], after, b")") => {
            push(&[(inside, after, Kind::Tag), (after, last, Kind::Keyword), (last, last + 1, Kind::Tag)]);
            last + 1
        }
        Some(b'[') if let Some(last) = find(&b[..end], after, b"]") => {
            push(&[(inside, after, Kind::Punctuation), (after, last, Kind::Keyword), (last, last + 1, Kind::Punctuation)]);
            last + 1
        }
        Some(b':') if b[..i].iter().all(|c| *c == b' ') => {
            push(&[(inside, after, Kind::Punctuation), (after, end, Kind::Keyword)]);
            end
        }
        _ => i + 1,
    }
}

/// `https://…`, alone or in angle brackets.
fn address(b: &[u8], i: usize, end: usize, runs: &mut Runs) -> usize {
    let at = i + usize::from(b[i] == b'<');
    let known = b[at..end].starts_with(b"https://") || b[at..end].starts_with(b"http://");
    if !known || (i > 0 && is_word(b[i - 1])) {
        return i + 1;
    }
    let mut to = at + b[at..end].iter().take_while(|c| !c.is_ascii_whitespace() && !matches!(c, b'<' | b'>' | b'"' | b')' | b'|' | b'`')).count();
    if at > i && to < end && b[to] == b'>' {
        to += 1;
    } else {
        // What ends a sentence is not part of it.
        while matches!(b[to - 1], b'.' | b',' | b';' | b':' | b'!' | b'?' | b'\'' | b'*' | b'_') {
            to -= 1;
        }
    }
    runs.push((i, to, Kind::Keyword));
    to
}

#[cfg(test)]
mod tests {
    use super::super::{Kind, Kind::*, lines};

    fn runs(text: &str) -> Vec<Vec<(&str, Kind)>> {
        lines("md", text).into_iter().map(|line| line.into_iter().map(|(words, kind)| (words.trim(), kind)).collect()).collect()
    }

    fn one(text: &str) -> Vec<(&str, Kind)> {
        runs(text).remove(0)
    }

    #[test]
    fn a_line_is_what_it_begins_with() {
        assert_eq!(one("## The harbor"), [("## The harbor", Tag)]);
        assert_eq!(one("## `queue.ts` and **more**"), [("##", Tag), ("`queue.ts`", String), ("and **more**", Tag)]);
        assert_eq!(one("#hashtag"), [("#hashtag", Plain)]);
        assert_eq!(one("> Edits are kept"), [("> Edits are kept", Comment)]);
        assert_eq!(one("  - one"), [("-", Tag), ("one", Plain)]);
        assert_eq!(one("12. twelve"), [("12.", Tag), ("twelve", Plain)]);
        assert_eq!(one("12.5 meters"), [("12.5 meters", Plain)]);
        assert_eq!(one("* * *"), [("* * *", Punctuation)]);
        assert_eq!(one("|a|`b`|"), [("|", Punctuation), ("a", Plain), ("|", Punctuation), ("`b`", String), ("|", Punctuation)]);
        assert_eq!(one("|--|:-:|"), [("|--|:-:|", Punctuation)]);
    }

    #[test]
    fn marks_in_a_line_go_in_pairs() {
        assert_eq!(one("so *soft* and **hard**"), [("so", Plain), ("*soft*", Keyword), ("and", Plain), ("**hard**", Constant)]);
        assert_eq!(one("a some_long_name, 2 * 3 * 4"), [("a some_long_name, 2 * 3 * 4", Plain)]);
        assert_eq!(one("**all of `it`**"), [("**all of", Constant), ("`it`", String), ("**", Constant)]);
        assert_eq!(one("a `tick and \\* that"), [("a `tick and", Plain), ("\\*", Escape), ("that", Plain)]);
        assert_eq!(one("``a ` b``"), [("``a ` b``", String)]);
    }

    #[test]
    fn links_show_where_they_lead() {
        assert_eq!(one("see [the guide](docs/guide.md)."), [("see", Plain), ("[", Punctuation), ("the guide", Function), ("]", Punctuation), ("(", Tag), ("docs/guide.md", Keyword), (")", Tag), (".", Plain)]);
        assert_eq!(one("- [ ] not yet"), [("-", Tag), ("[ ] not yet", Plain)]);
        assert_eq!(one("at https://harbor.dev/a_b."), [("at", Plain), ("https://harbor.dev/a_b", Keyword), (".", Plain)]);
        assert_eq!(one("<http://localhost:4000>"), [("<http://localhost:4000>", Keyword)]);
        assert_eq!(one("[1]: https://harbor.dev"), [("[", Punctuation), ("1", Function), ("]:", Punctuation), ("https://harbor.dev", Keyword)]);
    }

    #[test]
    fn code_has_the_colors_of_its_language() {
        let got = runs("```ts src/a.ts\nconst a = 1;\n# no heading\n```\n# A heading");
        assert_eq!(got[0], [("```", Punctuation), ("ts src/a.ts", Plain)]);
        assert_eq!(got[1][0], ("const", Type));
        assert_ne!(got[2][0].1, Tag);
        assert_eq!(got[3], [("```", Punctuation)]);
        assert_eq!(got[4], [("# A heading", Tag)]);
        // Fewer ticks, or words after them, do not end it.
        let got = runs("````\n```\n````x\n````\n- b");
        assert_eq!(got[4][0], ("-", Tag));
    }

    #[test]
    fn settings_come_before_the_text() {
        let got = runs("---\nname: harbor\n---\n# Harbor\n---");
        assert_eq!(got[0], [("---", Punctuation)]);
        assert_eq!(got[1][0], ("name", Tag));
        assert_eq!(got[3], [("# Harbor", Tag)]);
        assert_eq!(got[4], [("---", Punctuation)]);
        // A rule at the top begins none.
        assert_eq!(runs("---\nHarbor\n---")[1], [("Harbor", Plain)]);
    }

    #[test]
    fn html_is_html() {
        assert_eq!(one("<b>go</b>")[1], ("b", Tag));
        assert_eq!(runs("<!-- a\n# b -->\n# c")[1], [("# b -->", Comment)]);
        assert_eq!(runs("<!-- a\n# b -->\n# c")[2], [("# c", Tag)]);
    }
}
