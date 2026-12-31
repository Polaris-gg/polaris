//! Documents as Markdown. What [`write`] writes [`read`] reads back as it was; anything else is
//! read as people mean it: a single line break stays one, because the documents of a Polaris
//! from before there were blocks are plain text.

use super::{Block, Kind, Look, Mark, Run, bars, numbers};
use std::borrow::{Borrow, Cow};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

// ------------------------------------------------------------------ writing

/// The page as it is saved. An empty paragraph is two more line breaks, which Markdown does not
/// mind; those at the end are left out.
pub fn write<B: Borrow<Block>>(blocks: &[B]) -> String {
    page(blocks, true)
}

/// The page for others: its title is the top heading, and empty paragraphs are left out.
pub fn export<B: Borrow<Block>>(title: &str, blocks: &[B]) -> String {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let heading = if title.is_empty() { String::new() } else { heading(1, &[Run::new(title, Look::default())]) };
    let body = page(blocks, false);
    let parts: Vec<String> = [heading, body].into_iter().filter(|p| !p.is_empty()).collect();
    parts.join("\n\n") + "\n"
}

/// The name of the file that [`export`] goes into: the title without what file systems refuse.
pub fn file_name(title: &str) -> String {
    let words: String = title.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c }).collect();
    let name: String = words.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
    // (Windows takes no full stop at the end, and a name of full stops is a folder.)
    let name = name.trim_matches(|c: char| c == '.' || c.is_whitespace());
    format!("{}.md", if name.is_empty() { "Untitled doc" } else { name })
}

/// An empty paragraph; one of line breaks is one, too.
fn blank(block: &Block) -> bool {
    block.kind == Kind::Text && block.runs.iter().all(|r| r.text.trim_matches('\n').is_empty())
}

fn page<B: Borrow<Block>>(blocks: &[B], empties: bool) -> String {
    let mut blocks: Vec<Cow<Block>> = blocks.iter().map(|b| Cow::Borrowed(b.borrow())).collect();
    let end = blocks.iter().rposition(|b| !blank(b)).map_or(0, |i| i + 1);
    blocks.truncate(end);
    // Empty paragraphs are in a quote only when it goes on behind them.
    let (quotes, mut from) = (bars(&blocks), 0);
    while from < end {
        let to = from + blocks[from..].iter().take_while(|b| blank(b)).count();
        if to > from && !(from > 0 && quotes[from - 1..=to].iter().all(|q| q.is_some() && *q == quotes[from])) {
            for (block, bar) in blocks[from..to].iter_mut().zip(&quotes[from..to]) {
                if let Some(depth) = *bar {
                    *block = Cow::Owned(Block { depth, ..Block::new(Kind::Text, "") });
                }
            }
        }
        from = to + 1;
    }
    let (numbers, bars) = (numbers(&blocks), bars(&blocks));
    let mut out = String::new();
    // How wide the signs of the items are that a block stands under.
    let mut widths: Vec<usize> = Vec::new();
    let mut above: Option<usize> = None;
    for (i, block) in blocks.iter().enumerate() {
        let (sign, width) = match block.kind {
            Kind::Bullet => ("- ".to_owned(), 2),
            Kind::Todo(done) => (format!("- [{}] ", if done { "x" } else { " " }), 2),
            Kind::Number(_) => (format!("{}. ", numbers[i]), numbers[i].to_string().len() + 2),
            _ => (String::new(), 0),
        };
        widths.resize(block.depth, 2);
        let base = bars[i].unwrap_or(0);
        let (outside, inside) = widths.split_at(base.min(widths.len()));
        let pad = |of: &[usize]| " ".repeat(of.iter().sum());
        let lead = if block.quote { format!("{}> {}", pad(outside), pad(inside)) } else { pad(&widths) };
        if blank(block) && !empties {
            continue;
        }
        if let Some(k) = above {
            let line = if bars[i].is_some() && bars[k..i].iter().all(|b| *b == bars[i]) { lead.trim_end() } else { "" };
            out.push('\n');
            if bars[k] != bars[i] || !close(&blocks, k, i) {
                out.push_str(if line.trim_end().ends_with('>') { line } else { "" });
                out.push('\n');
            }
        }
        above = Some(i);
        for (k, line) in body(block).split('\n').enumerate() {
            let sign = if k == 0 { &sign } else { "" };
            if k > 0 {
                out.push('\n');
            }
            let lead = if k == 0 || !block.kind.is_item() { lead.clone() } else { format!("{lead}{}", " ".repeat(width)) };
            let row = format!("{lead}{sign}{line}");
            out.push_str(if line.is_empty() { row.trim_end() } else { &row });
        }
        if block.kind.is_item() {
            widths.push(width);
        }
    }
    out
}

/// Block `i` follows `above` in the same quote without an empty line between them: the items of
/// one list, and code under its item.
fn close(blocks: &[Cow<Block>], above: usize, i: usize) -> bool {
    let (up, block) = (&blocks[above], &blocks[i]);
    if matches!(block.kind, Kind::Code(_)) {
        return up.kind.is_item() && block.depth == up.depth + 1;
    }
    let list = |k: usize| blocks[k].depth < block.depth || (blocks[k].depth == block.depth && blocks[k].kind.is_like(&block.kind));
    block.kind.is_item() && (up.kind.is_item() || matches!(up.kind, Kind::Code(_))) && (0..i).rev().find(|k| blocks[*k].depth <= block.depth).is_some_and(list)
}

fn body(block: &Block) -> String {
    match &block.kind {
        Kind::Divider => "---".into(),
        Kind::Heading(level) => heading(*level, &block.runs),
        Kind::Code(name) => {
            let code = block.text();
            let fence = "`".repeat((longest(&code, '`') + 1).max(3));
            format!("{fence}{}\n{code}\n{fence}", language(name))
        }
        _ => words(&block.runs),
    }
}

/// What may stand behind the signs that open code.
fn language(name: &str) -> String {
    name.chars().filter(|c| *c != '`' && !c.is_control()).collect::<String>().trim().to_owned()
}

fn heading(level: u8, runs: &[Run]) -> String {
    let signs = "#".repeat(level.into());
    let mut line = Block::of(Kind::Text, runs.iter().map(|r| Run::new(r.text.replace('\n', " "), r.look.clone())).collect());
    let text = line.text();
    line.cut(text.trim_end().len(), usize::MAX);
    line.cut(0, text.len() - text.trim_start().len());
    let words = line_words(&line.runs.iter().map(|r| (r.text.as_str(), &r.look)).collect::<Vec<_>>(), links(&line.runs));
    // (A heading may be closed with signs of its own: these are words.)
    let ends = words.trim_end_matches('#');
    let words = if ends.len() < words.len() && (ends.is_empty() || ends.ends_with([' ', '\t'])) { format!("{ends}\\{}", &words[ends.len()..]) } else { words };
    if words.is_empty() { signs } else { format!("{signs} {words}") }
}

/// The longest row of the sign `c`.
fn longest(text: &str, c: char) -> usize {
    text.split(|other| other != c).map(str::len).max().unwrap_or(0)
}

/// Runs as Markdown. No mark reaches over a line break.
fn words(runs: &[Run]) -> String {
    let mut lines: Vec<Vec<(&str, &Look)>> = vec![vec![]];
    for run in runs {
        for (k, part) in run.text.split('\n').enumerate() {
            if k > 0 {
                lines.push(vec![]);
            }
            if let Some(line) = lines.last_mut().filter(|_| !part.is_empty()) {
                line.push((part, &run.look));
            }
        }
    }
    while lines.len() > 1 && lines.last().is_some_and(Vec::is_empty) {
        lines.pop();
    }
    let links = links(runs);
    lines.iter().map(|line| guarded(&line_words(line, links))).collect::<Vec<_>>().join("\\\n")
}

/// Somewhere in the words there is a link, or what looks like the end of one: a bracket before it
/// could be taken for its beginning.
fn links(runs: &[Run]) -> bool {
    runs.iter().any(|r| r.look.link.is_some()) || runs.iter().map(|r| r.text.as_str()).collect::<String>().contains("](")
}

/// A line of a paragraph that would be the beginning of another block, kept from being one.
fn guarded(line: &str) -> String {
    let rest = |n: usize| line[n..].chars().next();
    let ends = |n: usize| rest(n).is_none_or(|c| c == ' ' || c == '\t');
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let signs = line.bytes().take_while(|b| *b == b'#').count();
    let only = |c: char| !line.is_empty() && line.trim_end().chars().all(|l| l == c);
    match line.chars().next() {
        Some(' ') => format!("&#32;{}", &line[1..]),
        Some('\t') => format!("&#9;{}", &line[1..]),
        Some('-' | '+' | '*') if ends(1) => format!("\\{line}"),
        Some('-') if only('-') || divider(line) => format!("\\{line}"),
        Some('=') if only('=') => format!("\\{line}"),
        Some('#') if signs <= 6 && ends(signs) => format!("\\{line}"),
        Some('>' | '|') => format!("\\{line}"),
        Some(_) if (1..=9).contains(&digits) && matches!(rest(digits), Some('.' | ')')) && ends(digits + 1) => format!("{}\\{}", &line[..digits], &line[digits..]),
        _ => line.to_owned(),
    }
}

/// One line of runs. Where marks change within a word, Markdown can take their signs for others:
/// it is read back, and written in another way until it says the same. The words always do; at
/// last only whole words keep their marks.
fn line_words(line: &[(&str, &Look)], links: bool) -> String {
    let letters = |runs: &mut dyn Iterator<Item = (&str, &Look)>| -> Vec<(char, Look)> {
        let look = |c: char, look: &Look| if c.is_whitespace() { Look::default() } else { look.clone() };
        runs.flat_map(|(text, l)| text.chars().map(move |c| (c, look(c, l)))).collect()
    };
    let meant = letters(&mut line.iter().copied());
    for italic in ["*", "_"] {
        let out = with_signs(line, italic, links);
        if letters(&mut inline(&out).iter().map(|r| (r.text.as_str(), &r.look))) == meant {
            return out;
        }
    }
    let mut bare = Block::of(Kind::Text, line.iter().map(|(text, look)| Run::new(*text, (*look).clone())).collect());
    let text = bare.text();
    let mut from = 0;
    for word in text.split_inclusive(char::is_whitespace) {
        let to = from + word.trim_end().len();
        for mark in [Mark::Bold, Mark::Italic, Mark::Strike] {
            if !bare.within(from, to).all(|(_, look)| look.has(mark)) {
                bare.dress(from, to, |look| look.set(mark, false));
            }
        }
        from += word.len();
    }
    let write = |block: &Block| with_signs(&block.runs.iter().map(|r| (r.text.as_str(), &r.look)).collect::<Vec<_>>(), "*", links);
    let out = write(&bare);
    if letters(&mut inline(&out).iter().map(|r| (r.text.as_str(), &r.look))) == letters(&mut bare.runs.iter().map(|r| (r.text.as_str(), &r.look))) {
        return out;
    }
    bare.dress(0, usize::MAX, |look| *look = Look { code: look.code, link: look.link.clone(), ..Look::default() });
    write(&bare)
}

/// A link goes round the marks of its words; the others are closed as late as they can be, and
/// stand close to their words, as Markdown wants it.
fn with_signs(line: &[(&str, &Look)], italic: &'static str, links: bool) -> String {
    let marks = [(Mark::Bold, "**"), (Mark::Italic, italic), (Mark::Strike, "~~")];
    // The pieces of the line: blanks at the end of a run are pieces of their own.
    let mut pieces: Vec<(&str, Look)> = vec![];
    for (text, look) in line {
        let core = if look.code { *text } else { text.trim() };
        let from = text.find(core).unwrap_or(0);
        pieces.extend([&text[..from], core, &text[from + core.len()..]].into_iter().filter(|p| !p.is_empty()).map(|p| (p, (*look).clone())));
    }
    let blank = |(text, look): &(&str, Look)| !look.code && text.trim().is_empty();
    let mut from = 0;
    while from < pieces.len() {
        // Blanks have the marks that the words on both sides of them in the same link have, too.
        let link = pieces[from].1.link.clone();
        let to = from + pieces[from..].iter().take_while(|p| blank(p) && p.1.link == link).count();
        let beside = |k: Option<usize>, mark| k.and_then(|k| pieces.get(k)).is_some_and(|p| !blank(p) && p.1.link == link && p.1.has(mark));
        let kept = marks.map(|(mark, _)| (mark, beside(from.checked_sub(1), mark) && beside(Some(to), mark) && pieces[from..to].iter().all(|p| p.1.has(mark))));
        for (_, look) in &mut pieces[from..to] {
            kept.iter().for_each(|(mark, on)| look.set(*mark, *on));
        }
        from = to + usize::from(to == from);
    }
    let whole: String = pieces.iter().map(|p| p.0).collect();
    let mut out = String::new();
    let (mut next, mut at) = (0, 0);
    while next < pieces.len() {
        let first = next;
        let link = pieces[first].1.link.clone();
        next += pieces[first..].iter().take_while(|p| p.1.link == link).count();
        let group = &pieces[first..next];
        // Blanks alone are no link.
        let link = link.filter(|_| !group.iter().all(blank));
        let text: String = group.iter().map(|p| p.0).collect();
        if let Some(address) = &link {
            if *text == **address && is_address(&text) && group.iter().all(|p| p.1 == Look { link: link.clone(), ..Look::default() }) {
                out.push_str(&format!("<{text}>"));
                at += text.len();
                continue;
            }
            out.push('[');
        }
        let mut open: Vec<(Mark, &str)> = vec![];
        for (k, (text, look)) in group.iter().enumerate() {
            // Those that end here are closed, with the ones that were opened in them.
            while open.iter().any(|(mark, _)| !look.has(*mark)) {
                out.push_str(open.pop().map_or("", |(_, sign)| sign));
            }
            let reach = |mark: Mark| group[k..].iter().take_while(|p| p.1.has(mark)).count();
            // (None opens before blanks.)
            let blanks = blank(&group[k]);
            let mut fresh: Vec<(Mark, &str)> = marks.into_iter().filter(|(mark, _)| !blanks && look.has(*mark) && !open.iter().any(|(m, _)| m == mark)).collect();
            fresh.sort_by_key(|(mark, _)| std::cmp::Reverse(reach(*mark)));
            for (mark, sign) in fresh {
                out.push_str(sign);
                open.push((mark, sign));
            }
            if look.code {
                out.push_str(&code(text));
            } else {
                // Whether signs of ours stand before these letters and behind them.
                let edge = |beside: Option<&(&str, Look)>| beside.map_or(*look != Look::default(), |(_, other)| other != look);
                let edges = (edge((first + k).checked_sub(1).and_then(|k| pieces.get(k))), edge(pieces.get(first + k + 1)));
                escape(&mut out, &whole, at..at + text.len(), edges, look.link.is_some(), links);
            }
            at += text.len();
        }
        for (_, sign) in open.iter().rev() {
            out.push_str(sign);
        }
        if let Some(address) = link {
            out.push_str(&format!("]({})", target(&address)));
        }
    }
    out
}

/// Code within a line, in more backticks than it has itself.
fn code(text: &str) -> String {
    let fence = "`".repeat(longest(text, '`') + 1);
    let pad = if text.contains('`') || (text.starts_with(' ') && text.ends_with(' ') && !text.trim().is_empty()) { " " } else { "" };
    format!("{fence}{pad}{text}{pad}{fence}")
}

/// The address of a link, in brackets of its own where it has blanks or brackets, or what would
/// begin code before it is an address.
fn target(address: &str) -> String {
    let odd = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '(' | ')' | '<' | '>' | '\\' | '`');
    if !address.is_empty() && !address.contains(odd) {
        return address.to_owned();
    }
    let inner: String = address
        .chars()
        .map(|c| match c {
            '<' | '>' | '\\' | '`' => format!("\\{c}"),
            c if c.is_control() => String::new(),
            c => c.to_string(),
        })
        .collect();
    format!("<{inner}>")
}

/// Letters of a line (`part` of `whole`) that say something else in Markdown get a backslash, but
/// only where they would. `edges`: signs of ours stand before them, and behind them.
fn escape(out: &mut String, whole: &str, part: Range<usize>, edges: (bool, bool), linked: bool, links: bool) {
    let blank = |c: Option<char>| c.is_none_or(char::is_whitespace);
    for (k, c) in whole[part.clone()].char_indices() {
        let here = part.start + k;
        // (Behind a sign of ours a word begins, too.)
        let begins = |word: &str| [&whole[..here], &whole[part.start..here]].iter().any(|text| ends_with_word(text, word));
        let (before, rest) = (whole[..here].chars().next_back(), &whole[here..]);
        let after = rest.chars().nth(1);
        let ends = edges.1 && here + c.len_utf8() == part.end;
        let edge = ends || (edges.0 && k == 0);
        let says = match c {
            '\\' => ends || after.is_none_or(|a| a.is_ascii_punctuation()),
            '`' => true,
            '!' => ends,
            // (At the end of a line the backslash of a break may follow.)
            '*' => edge || !(blank(before) && after.is_some_and(char::is_whitespace)),
            '_' => edge || !(before.is_some_and(char::is_alphanumeric) && after.is_some_and(char::is_alphanumeric)),
            '~' => edge || whole.matches('~').count() > 1,
            '[' => linked || links || here == 0 || before == Some('!'),
            ']' => linked,
            '<' => after.is_some_and(|a| a.is_ascii_alphabetic() || matches!(a, '/' | '!' | '?')),
            '&' => entity(rest).is_some(),
            // An address that is no link is not to become one.
            ':' => !linked && rest.starts_with("://") && (begins("http") || begins("https")),
            '.' => !linked && begins("www"),
            _ => false,
        };
        if says {
            out.push('\\');
        }
        out.push(c);
    }
}

fn ends_with_word(text: &str, word: &str) -> bool {
    let Some(from) = text.len().checked_sub(word.len()) else { return false };
    text.get(from..).is_some_and(|end| end.eq_ignore_ascii_case(word)) && !text[..from].ends_with(char::is_alphanumeric)
}

// ------------------------------------------------------------------ reading: blocks

/// Text as a page. Empty when there is nothing in it.
pub fn read(text: &str) -> Vec<Block> {
    let lines: Vec<&str> = text.lines().collect();
    let mut reader = Reader::default();
    for (i, line) in lines.iter().enumerate() {
        reader.line(line, lines.get(i + 1).copied());
    }
    reader.shut();
    if let Some(fence) = reader.fence.take() {
        reader.code(fence);
    }
    reader.blocks
}

/// Code or a table that goes on until its end.
struct Fence {
    /// The sign it is closed with and how often; none for a table, which ends with its last row,
    /// and for code that is one by standing further in.
    sign: Option<(char, usize)>,
    /// So many columns are not part of it.
    column: usize,
    language: String,
    depth: usize,
    quote: bool,
    lines: Vec<String>,
}

#[derive(Default)]
struct Reader {
    blocks: Vec<Block>,
    /// The items that are open: the column of their sign, and that of their words; and how many of
    /// them are outside of the quote.
    items: Vec<(usize, usize)>,
    outside: usize,
    quoted: bool,
    /// The words of the last block, which may go on.
    open: Option<String>,
    fence: Option<Fence>,
    /// Empty lines since the last block, and whether one was outside of a quote.
    blanks: usize,
    bare: bool,
}

/// The columns a line stands in, and the line from there on.
fn inset(line: &str) -> (usize, &str) {
    let mut column = 0;
    for (i, c) in line.char_indices() {
        match c {
            ' ' => column += 1,
            '\t' => column += 4 - column % 4,
            _ => return (column, &line[i..]),
        }
    }
    (column, "")
}

/// The line without its first `columns` blank ones. (Of a tab that reaches further, blanks stay.)
fn without(line: &str, columns: usize) -> String {
    let mut column = 0;
    for (i, c) in line.char_indices() {
        match c {
            _ if column >= columns => return " ".repeat(column - columns) + &line[i..],
            ' ' => column += 1,
            '\t' => column += 4 - column % 4,
            _ => return line[i..].to_owned(),
        }
    }
    " ".repeat(column.saturating_sub(columns))
}

/// The sign of an item at the beginning of a line: its kind, and the rest of the line.
fn item(line: &str) -> Option<(Kind, usize, &str)> {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let (kind, sign) = match line.as_bytes().get(digits)? {
        b'-' | b'*' | b'+' if digits == 0 => (Kind::Bullet, 1),
        b'.' | b')' if (1..=9).contains(&digits) => (Kind::Number(line[..digits].parse().ok()?), digits + 1),
        _ => return None,
    };
    let rest = &line[sign..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let rest = inset(rest).1;
    let ticked = [("[ ]", false), ("[x]", true), ("[X]", true)].into_iter().find_map(|(sign, done)| Some((done, rest.strip_prefix(sign)?)));
    Some(match ticked.filter(|(_, after)| after.is_empty() || after.starts_with(' ')) {
        Some((done, after)) if kind == Kind::Bullet => (Kind::Todo(done), sign, inset(after).1),
        _ => (kind, sign, rest),
    })
}

/// Three or more of the same sign, with nothing but blanks between them.
fn divider(line: &str) -> bool {
    ['-', '*', '_'].iter().any(|sign| line.matches(*sign).count() >= 3 && line.chars().all(|c| c == *sign || matches!(c, ' ' | '\t')))
}

/// The signs that open code: which, and how many.
fn ticks(line: &str) -> Option<(char, usize)> {
    ['`', '~'].into_iter().find_map(|sign| {
        let len = line.chars().take_while(|c| *c == sign).count();
        (len >= 3 && !(sign == '`' && line[len..].contains('`'))).then_some((sign, len))
    })
}

/// The row under a table's head: `|---|:--:|`.
fn under_head(line: &str) -> bool {
    let line = line.trim().trim_start_matches('>').trim();
    line.contains('|') && line.contains("--") && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

impl Reader {
    fn line(&mut self, line: &str, next: Option<&str>) {
        if self.fenced(line) {
            return;
        }
        let (_, rest) = inset(line);
        if rest.is_empty() {
            self.blank();
            self.leave_quote();
            self.bare = true;
            return;
        }
        let mut line = line.to_owned();
        if rest.starts_with('>') {
            let column = inset(&line).0;
            if !self.quoted {
                self.shut();
                self.items.retain(|(sign, _)| column >= sign + 2);
                (self.quoted, self.outside) = (true, self.items.len());
            }
            // Quotes in a quote are one quote.
            let mut rest = rest;
            while let Some(inner) = rest.strip_prefix('>') {
                line = inner.strip_prefix(' ').unwrap_or(inner).to_owned();
                rest = inset(inner).1;
            }
            if rest.is_empty() {
                self.blank();
                return;
            }
        } else {
            self.leave_quote();
        }
        self.block(&line, next);
    }

    /// A line of code, or its end.
    fn fenced(&mut self, line: &str) -> bool {
        let Some(mut fence) = self.fence.take() else { return false };
        let mut line = line.to_owned();
        if fence.quote {
            match inset(&line).1.strip_prefix('>') {
                Some(rest) => line = rest.strip_prefix(' ').unwrap_or(rest).to_owned(),
                // The quote is over, and with it what stood in it.
                None => {
                    self.code(fence);
                    return false;
                }
            }
        }
        let rest = inset(&line).1.trim_end();
        let goes_on = match fence.sign {
            Some((sign, len)) => {
                if rest.len() >= len && rest.chars().all(|c| c == sign) {
                    self.code(fence);
                    return true;
                }
                true
            }
            None if fence.column == 0 => {
                line = rest.to_owned();
                line.contains('|')
            }
            None => rest.is_empty() || inset(&line).0 >= fence.column,
        };
        if !goes_on {
            self.code(fence);
            return false;
        }
        fence.lines.push(without(&line, fence.column));
        self.fence = Some(fence);
        true
    }

    fn code(&mut self, mut fence: Fence) {
        // Empty lines behind code that only stands further in are not part of it.
        let mut after = 0;
        while fence.sign.is_none() && fence.lines.last().is_some_and(|l| l.trim().is_empty()) {
            fence.lines.pop();
            after += 1;
        }
        let mut block = Block::new(Kind::Code(fence.language), &fence.lines.join("\n"));
        (block.depth, block.quote) = (fence.depth, fence.quote);
        self.add(block);
        self.blanks = after;
    }

    fn blank(&mut self) {
        self.shut();
        self.blanks += 1;
    }

    fn leave_quote(&mut self) {
        if self.quoted {
            self.shut();
            self.items.truncate(self.outside);
            self.quoted = false;
        }
    }

    /// The last block is complete.
    fn shut(&mut self) {
        if let (Some(raw), Some(block)) = (self.open.take(), self.blocks.last_mut()) {
            block.runs = inline(&raw);
            block.tidy();
        }
    }

    /// The next block, after the empty paragraphs that the empty lines before it stand for. (They
    /// stand as deep as it does: it is not to fall out of its item.)
    fn add(&mut self, block: Block) {
        self.shut();
        let quote = !std::mem::take(&mut self.bare) && block.quote && self.blocks.last().is_none_or(|b| b.quote);
        for _ in 0..std::mem::take(&mut self.blanks) / 2 {
            self.blocks.push(Block { quote, depth: block.depth, ..Block::new(Kind::Text, "") });
        }
        self.blocks.push(block);
    }

    fn begin(&mut self, kind: Kind, raw: &str) {
        let block = Block { depth: self.items.len(), quote: self.quoted, ..Block::new(kind, "") };
        self.add(block);
        self.open = Some(raw.to_owned());
    }

    fn block(&mut self, line: &str, next: Option<&str>) {
        let from = if self.quoted { self.outside } else { 0 };
        let (column, rest) = inset(line);
        let level = from + self.items[from..].iter().take_while(|(sign, _)| column >= sign + 2).count();
        let (last, depth) = self.blocks.last().map_or((Kind::Text, 0), |b| (b.kind.clone(), b.depth));
        let in_text = self.open.is_some() && last == Kind::Text;

        // Under one line of text: a heading, as `===` and `---` make it.
        let line_of = |sign: char| rest.trim_end().len() >= 3 && rest.trim_end().chars().all(|c| c == sign);
        if in_text && level == depth && (line_of('=') || line_of('-')) && self.open.as_ref().is_some_and(|raw| !raw.contains('\n')) {
            if let Some(block) = self.blocks.last_mut() {
                block.kind = Kind::Heading(if line_of('=') { 1 } else { 2 });
            }
            self.shut();
            return;
        }
        if let Some((sign, len)) = ticks(rest) {
            self.items.truncate(level);
            let language = language(&rest[len..]);
            self.fence = Some(Fence { sign: Some((sign, len)), column, language, depth: level, quote: self.quoted, lines: vec![] });
            self.shut();
            return;
        }
        let signs = rest.bytes().take_while(|b| *b == b'#').count();
        if (1..=6).contains(&signs) && (rest.len() == signs || rest[signs..].starts_with([' ', '\t'])) {
            self.items.truncate(level);
            let words = rest[signs..].trim();
            let ends = words.trim_end_matches('#');
            let words = if ends.is_empty() || ends.ends_with([' ', '\t']) { ends.trim_end() } else { words };
            self.begin(Kind::Heading(signs.min(3) as u8), words);
            self.shut();
            return;
        }
        if divider(rest) {
            self.items.truncate(level);
            self.begin(Kind::Divider, "");
            self.open = None;
            return;
        }
        if let Some((kind, sign, words)) = item(rest) {
            // In the middle of a paragraph "2024. That was" is no list.
            let list = !in_text || matches!(kind, Kind::Number(1) | Kind::Bullet | Kind::Todo(_)) || level != depth;
            let deep = column >= 4 && self.items.len() == from && !in_text;
            if list && !deep {
                self.items.truncate(level);
                self.begin(kind, words);
                let blanks = inset(&rest[sign..]).0;
                self.items.push((column, column + sign + if blanks > 4 { 1 } else { blanks.max(1) }));
                // Code may begin right behind the sign.
                if ticks(words).is_some() {
                    self.open = Some(String::new());
                    self.block(&format!("{}{words}", " ".repeat(column + sign + 1)), next);
                }
                return;
            }
        }
        if self.open.is_some() && matches!(last, Kind::Text | Kind::Bullet | Kind::Number(_) | Kind::Todo(_)) && level == depth + usize::from(last.is_item()) {
            if let Some(raw) = &mut self.open {
                raw.push('\n');
                raw.push_str(rest);
            }
            return;
        }
        self.items.truncate(level);
        let table = rest.contains('|') && next.is_some_and(under_head);
        let further = self.items.last().map_or(0, |(_, words)| *words) + 4;
        let code = column >= further;
        if table || code {
            self.shut();
            let column = if code { further } else { 0 };
            self.fence = Some(Fence { sign: None, column, language: String::new(), depth: level, quote: self.quoted, lines: vec![without(line, if code { column } else { usize::MAX })] });
            return;
        }
        self.begin(Kind::Text, rest);
    }
}

// ------------------------------------------------------------------ reading: words

/// A sign that may open or close a mark.
#[derive(Clone, Copy, Debug)]
struct Sign {
    sign: char,
    /// How many there were, and how many are left.
    len: usize,
    left: usize,
    opens: bool,
    closes: bool,
}

#[derive(Debug)]
struct Bit {
    text: String,
    look: Look,
    sign: Option<Sign>,
}

/// So many brackets in an address may stand open.
const NESTED: usize = 32;
/// Links in links are looked for so deep: a picture is often in one.
const LINKED: usize = 4;

/// The words of a block, with its marks.
pub(super) fn inline(raw: &str) -> Vec<Run> {
    marked(raw, 0)
}

/// The same, also for the words of a link, or of one in a link: an address in them is no other
/// one.
fn marked(raw: &str, links: usize) -> Vec<Run> {
    let mut bits = scan(raw, links);
    pair(&mut bits);
    let mut block = Block::of(Kind::Text, bits.into_iter().map(|b| Run::new(b.text, b.look)).collect());
    // A break at the end is none.
    while block.runs.last().is_some_and(|r| r.text.ends_with('\n')) {
        let len = block.len();
        block.cut(len - 1, len);
    }
    block.runs
}

fn scan(raw: &str, links: usize) -> Vec<Bit> {
    let mut bits: Vec<Bit> = vec![];
    let mut words = String::new();
    let mut ticks = Ticks::default();
    let mut shut: Option<HashMap<usize, usize>> = None;
    let mut i = 0;
    fn put(bits: &mut Vec<Bit>, words: &mut String) {
        if !words.is_empty() {
            bits.push(Bit { text: std::mem::take(words), look: Look::default(), sign: None });
        }
    }
    let blanks = |i: usize| raw[i..].bytes().take_while(|b| *b == b' ' || *b == b'\t').count();
    while let Some(c) = raw[i..].chars().next() {
        let (rest, before) = (&raw[i..], raw[..i].chars().next_back());
        match c {
            '\\' => match rest[1..].chars().next() {
                Some('\n') => {
                    words.push('\n');
                    i += 2;
                    i += blanks(i);
                }
                Some(p) if p.is_ascii_punctuation() => {
                    words.push(p);
                    i += 2;
                }
                _ => {
                    // The last one of the text is a break without a line behind it.
                    words.push('\\');
                    i += 1;
                }
            },
            '\n' => {
                words.truncate(words.trim_end_matches([' ', '\t']).len());
                words.push('\n');
                i += 1;
                i += blanks(i);
            }
            '`' => {
                let (len, end) = ticks.code(rest);
                match end {
                    Some(end) => {
                        put(&mut bits, &mut words);
                        let code = rest[len..len + end].replace('\n', " ");
                        let padded = code.len() > 2 && code.starts_with(' ') && code.ends_with(' ') && !code.trim().is_empty();
                        let text = if padded { code[1..code.len() - 1].to_owned() } else { code };
                        bits.push(Bit { text, look: Look { code: true, ..Look::default() }, sign: None });
                        i += end + 2 * len;
                    }
                    None => {
                        words.push_str(&rest[..len]);
                        i += len;
                    }
                }
            }
            '&' => match entity(rest) {
                Some((c, len)) => {
                    words.push(c);
                    i += len;
                }
                None => {
                    words.push('&');
                    i += 1;
                }
            },
            '<' => match rest[1..].find(['>', '<', ' ', '\n']).map(|end| &rest[1..=end]).filter(|a| rest[a.len() + 1..].starts_with('>') && (is_address(a) || is_mail(a))) {
                Some(address) => {
                    put(&mut bits, &mut words);
                    let to = if is_address(address) { address.to_owned() } else { format!("mailto:{address}") };
                    bits.push(linked(address, &to));
                    i += address.len() + 2;
                }
                None => {
                    words.push('<');
                    i += 1;
                }
            },
            '[' | '!' => {
                let picture = usize::from(c == '!');
                let text = &rest[picture..];
                let end = if links < LINKED && text.starts_with('[') { shut.get_or_insert_with(|| brackets(raw)).get(&(i + picture)) } else { None };
                match end.and_then(|end| link(text, end - i - picture)) {
                    Some((inner, address, len)) => {
                        put(&mut bits, &mut words);
                        let to: Arc<str> = address.into();
                        let runs = if inner.trim().is_empty() { vec![Run::new(to.to_string(), Look::default())] } else { marked(inner, links + 1) };
                        bits.extend(runs.into_iter().map(|run| Bit { text: run.text, look: Look { link: Some(to.clone()).filter(|to| !to.is_empty()), ..run.look }, sign: None }));
                        i += picture + len;
                    }
                    None => {
                        words.push(c);
                        i += 1;
                    }
                }
            }
            '*' | '_' | '~' => {
                let len = rest.chars().take_while(|s| *s == c).count();
                let after = rest[len..].chars().next();
                let (mut opens, mut closes) = (after.is_some_and(|a| !a.is_whitespace()), before.is_some_and(|b| !b.is_whitespace()));
                if c == '_' {
                    // Within a word it is a letter: some_name.
                    opens &= !before.is_some_and(char::is_alphanumeric);
                    closes &= !after.is_some_and(char::is_alphanumeric);
                }
                if (opens || closes) && (c != '~' || len == 2) {
                    put(&mut bits, &mut words);
                    bits.push(Bit { text: rest[..len].to_owned(), look: Look::default(), sign: Some(Sign { sign: c, len, left: len, opens, closes }) });
                } else {
                    words.push_str(&rest[..len]);
                }
                i += len;
            }
            'h' | 'H' | 'w' | 'W' if links == 0 && !before.is_some_and(char::is_alphanumeric) => match address(rest) {
                Some(len) => {
                    put(&mut bits, &mut words);
                    bits.push(linked(&rest[..len], &whole_address(&rest[..len])));
                    i += len;
                }
                None => {
                    words.push(c);
                    i += 1;
                }
            },
            _ => {
                words.push(c);
                i += c.len_utf8();
            }
        }
    }
    put(&mut bits, &mut words);
    bits
}

fn linked(text: &str, to: &str) -> Bit {
    Bit { text: text.to_owned(), look: Look { link: Some(to.into()), ..Look::default() }, sign: None }
}

/// The rows of backticks of a text, read from its beginning on.
#[derive(Default)]
struct Ticks {
    /// Rows so long are not closed any more.
    open: Vec<usize>,
}

impl Ticks {
    /// How long the row is that `text` begins with, and how far behind it the next one of
    /// exactly that length begins.
    fn code(&mut self, text: &str) -> (usize, Option<usize>) {
        let row = |from: usize| text[from..].bytes().take_while(|b| *b == b'`').count();
        let len = row(0);
        if self.open.contains(&len) {
            return (len, None);
        }
        let mut at = len;
        while let Some(found) = text[at..].find('`') {
            let from = at + found;
            let other = row(from);
            if other == len {
                return (len, Some(from - len));
            }
            at = from + other;
        }
        self.open.push(len);
        (len, None)
    }
}

/// Where each `[` is shut. Those in code or behind a backslash are none.
fn brackets(text: &str) -> HashMap<usize, usize> {
    let (mut shut, mut open, mut ticks, mut at) = (HashMap::new(), vec![], Ticks::default(), 0);
    while let Some(byte) = text.as_bytes().get(at) {
        match byte {
            b'\\' => at += 1,
            b'`' => {
                let (len, end) = ticks.code(&text[at..]);
                at += len - 1 + end.map_or(0, |end| end + len);
            }
            b'[' => open.push(at),
            b']' => _ = open.pop().map(|from| shut.insert(from, at)),
            _ => {}
        }
        at += 1;
    }
    shut
}

/// Has each closing sign look for the nearest one that opens, by the rules of CommonMark.
fn pair(bits: &mut [Bit]) {
    const MARKS: [Mark; 3] = [Mark::Strike, Mark::Bold, Mark::Italic];
    // The bits that may still open something, and before which one there is none for a closing
    // sign of the same kind.
    let mut open: Vec<usize> = vec![];
    let mut none_before: HashMap<(char, usize, bool), usize> = HashMap::new();
    // How many of each mark begin at a bit, less those that end there.
    let mut begin = vec![[0_i32; MARKS.len()]; bits.len()];
    let mut at = 0;
    while at < bits.len() {
        let Some(closer) = bits[at].sign.filter(|s| s.closes) else {
            open.extend(bits[at].sign.map(|_| at));
            at += 1;
            continue;
        };
        let kind = (closer.sign, closer.len % 3, closer.opens);
        let fits = |k: usize| {
            bits[k].sign.is_some_and(|o| {
                let odd = (o.closes || closer.opens) && (o.len + closer.len) % 3 == 0 && !(o.len % 3 == 0 && closer.len % 3 == 0);
                o.sign == closer.sign && (o.sign == '~' || !odd)
            })
        };
        let none = none_before.get(&kind).copied().unwrap_or(0);
        let Some(found) = (0..open.len()).rev().take_while(|n| open[*n] >= none).find(|n| fits(open[*n])) else {
            none_before.insert(kind, at);
            open.extend(closer.opens.then_some(at));
            at += 1;
            continue;
        };
        // What stands open between the two stays without its other half.
        open.truncate(found + 1);
        let k = open[found];
        let take = if closer.left >= 2 && bits[k].sign.is_some_and(|o| o.left >= 2) { 2 } else { 1 };
        let mark = if closer.sign == '~' { 0 } else { 3 - take };
        begin[k + 1][mark] += 1;
        begin[at][mark] -= 1;
        for end in [k, at] {
            let bit = &mut bits[end];
            bit.text.truncate(bit.text.len() - take);
            bit.sign = bit.sign.map(|s| Sign { left: s.left - take, ..s }).filter(|s| s.left > 0);
        }
        if bits[k].sign.is_none() {
            open.pop();
        }
        if bits[at].sign.is_none() {
            at += 1;
        }
    }
    let mut now = [0; MARKS.len()];
    for (bit, begin) in bits.iter_mut().zip(begin) {
        for (n, mark) in MARKS.into_iter().enumerate() {
            now[n] += begin[n];
            if now[n] > 0 {
                bit.look.set(mark, true);
            }
        }
    }
}

/// `[words](address "title")` at the beginning of `text`, with the words up to the bracket at
/// `end`: the words, the address, and how long it all is.
fn link(text: &str, end: usize) -> Option<(&str, String, usize)> {
    let inner = text.get(1..end)?;
    let mut rest = text.get(end + 1..)?.strip_prefix('(')?.trim_start();
    let mut address = String::new();
    let plain = |c: char, next: Option<char>| c == '\\' && next.is_some_and(|n| n.is_ascii_punctuation());
    if let Some(inside) = rest.strip_prefix('<') {
        let mut chars = inside.char_indices().peekable();
        let end = loop {
            match chars.next()? {
                (i, '>') => break i,
                (_, '\n' | '<') => return None,
                (_, c) if plain(c, chars.peek().map(|n| n.1)) => address.extend(chars.next().map(|n| n.1)),
                (_, c) => address.push(c),
            }
        };
        rest = &inside[end + 1..];
    } else {
        let (mut chars, mut open) = (rest.char_indices().peekable(), 0);
        let end = loop {
            match chars.next()? {
                (i, ')') if open == 0 => break i,
                (i, c) if c.is_whitespace() => break i,
                (_, '(') if open == NESTED => return None,
                (_, c) if plain(c, chars.peek().map(|n| n.1)) => address.extend(chars.next().map(|n| n.1)),
                (_, c) => {
                    match c {
                        '(' => open += 1,
                        ')' => open -= 1,
                        _ => {}
                    }
                    address.push(c);
                }
            }
        };
        rest = &rest[end..];
    }
    rest = rest.trim_start();
    if let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) {
        rest = rest[1..].split_once(quote)?.1.trim_start();
    }
    let rest = rest.strip_prefix(')')?;
    Some((inner, address, text.len() - rest.len()))
}

/// A letter written as `&name;` or by its number.
fn entity(text: &str) -> Option<(char, usize)> {
    let end = text.bytes().take(12).position(|b| b == b';')?;
    let name = text.get(1..end)?;
    let c = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code).filter(|c| !c.is_control() || *c == '\t')?
        }
    };
    Some((c, end + 1))
}

/// The web address that `text` begins with: how long it is. Signs that end a sentence are not
/// part of it.
pub(super) fn address(text: &str) -> Option<usize> {
    let starts = |with: &str| text.get(..with.len()).is_some_and(|s| s.eq_ignore_ascii_case(with)).then_some(with.len());
    let from = starts("https://").or_else(|| starts("http://")).or_else(|| starts("www."))?;
    let host = text[from..].chars().next().filter(|c| c.is_alphanumeric() || *c == '[')?;
    let mut end = text.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`')).unwrap_or(text.len());
    // How many brackets are shut that were not opened.
    let more = |shut: char, open: char| text[..end].matches(shut).count().saturating_sub(text[..end].matches(open).count());
    let (mut round, mut square) = (more(')', '('), more(']', '['));
    while let Some(c) = text[..end].chars().next_back() {
        match c {
            ')' if round > 0 => round -= 1,
            ']' if square > 0 => square -= 1,
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '_' | '~' | '\\' => {}
            _ => break,
        }
        end -= c.len_utf8();
    }
    let named = host == '[' || text.starts_with(|c: char| c.eq_ignore_ascii_case(&'h')) || text[from..end].contains('.');
    named.then_some(end)
}

/// The same with its scheme.
pub(super) fn whole_address(text: &str) -> String {
    if text.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("www.")) { format!("https://{text}") } else { text.to_owned() }
}

fn is_address(text: &str) -> bool {
    ["http://", "https://"].iter().any(|s| text.get(..s.len()).is_some_and(|t| t.eq_ignore_ascii_case(s)) && text.len() > s.len()) && !text.contains(|c: char| c.is_whitespace() || matches!(c, '<' | '>'))
}

fn is_mail(text: &str) -> bool {
    text.split_once('@').is_some_and(|(name, host)| !name.is_empty() && host.contains('.') && !host.contains('@')) && !text.contains(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '\\'))
}
