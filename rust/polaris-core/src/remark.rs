//! Comments on lines: what the user says about lines of a file, or of what changed in it, and how
//! an agent reads that (the Electron app's `reviewCommentContext.ts`). Lines of a terminal are
//! handed over the same way, with nothing said about them (`composerContextLegacySend.ts`).

use crate::context::Quote;
use crate::diff::{FileDiff, Line, Side};

/// How the lines of a text moved when it was edited: those before the first of them that changed
/// are where they were, and those after the last one stand further up or down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shift {
    from: usize,
    old: usize,
    new: usize,
}

impl Shift {
    pub fn between<T: PartialEq>(old: &[T], new: &[T]) -> Shift {
        let from = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        let left = old.len().min(new.len()) - from;
        let same = old.iter().rev().zip(new.iter().rev()).take(left).take_while(|(a, b)| a == b).count();
        Shift { from, old: old.len() - same, new: new.len() - same }
    }

    /// Where a line is now, all counted from 0. One that is gone: the nearest of those that came
    /// for it, or that it stood behind.
    pub fn moved(&self, line: usize) -> usize {
        match line {
            line if line < self.from => line,
            line if line >= self.old => line + self.new - self.old,
            line => line.min(self.new.max(1) - 1),
        }
    }
}

/// Where the lines stand that a comment is about, or an excerpt of a terminal, or which part of a
/// web page was pointed at.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Lines {
    /// What they were picked in: `branch`, `unstaged`, `turn:<number>` or `commit:<hash>` for a
    /// diff, `file:<path>` for a file, `terminal`, and `page`.
    pub section: String,
    /// The same for people: "Uncommitted", "Turn 3", "File comment", "Terminal". A page's title.
    pub title: String,
    /// The file, from the project's folder. The terminal's name, the page's address.
    pub path: String,
    /// "+12 to +15", "-3", "L5". "line 5" or "lines 5-7" of a terminal. "button#save" or
    /// "2 selected elements" of a page.
    pub range: String,
    /// The first and the last of them from 0: rows of the file's diff, or lines of the file.
    pub from: usize,
    pub to: usize,
    /// What they are written in: `diff`, or the file's ending.
    pub fence: String,
}

/// A line by its number, in the file as it was ([`Side::Old`]) or as it is.
pub type Spot = (Side, usize);

/// The most of the lines that goes along (`COMPOSER_CONTEXT_REVIEW_DIFF_MAX_CHARS`).
const CODE_MAX: usize = 32_000;
const CUT: &str = "\n… truncated …";
/// The sections of what stands in a terminal, and on a page.
const TERMINAL: &str = "terminal";
const PAGE: &str = "page";

impl Lines {
    /// They were written in a terminal.
    pub fn in_terminal(&self) -> bool {
        self.section == TERMINAL
    }

    /// They are no lines, but parts of a web page.
    pub fn on_page(&self) -> bool {
        self.section == PAGE
    }

    /// "queue.ts L12 to L15", "Terminal 1 line 5", "button#save on localhost:3000": what a chip
    /// calls them.
    pub fn label(&self) -> String {
        if self.in_terminal() {
            return format!("{} {}", self.path, self.range);
        }
        if self.on_page() {
            return format!("{} on {}", self.range, crate::browser::host(&self.path));
        }
        let name = self.path.rsplit(['/', '\\']).next().unwrap_or(&self.path);
        let range = match self.range.strip_prefix(['+', '-']) {
            Some(range) => format!("L{}{}", range.replace(" to +", " to L").replace(" to -", " to L"), if self.range.starts_with('-') { " (before)" } else { "" }),
            None => self.range.clone(),
        };
        format!("{name} {range}")
    }

    /// The first and the last of them in their file. `code`: what the comment holds of them.
    pub fn ends(&self, code: &str) -> Option<(Spot, Spot)> {
        if self.in_terminal() || self.on_page() {
            return None;
        }
        if self.section.starts_with("file:") {
            return Some(((Side::New, self.from + 1), (Side::New, self.to + 1)));
        }
        let (mut old, mut new, mut ends) = (0, 0, None);
        for line in code.lines() {
            if let Some(starts) = line.strip_prefix("@@ -").and_then(starts) {
                (old, new) = starts;
                continue;
            }
            let spot = match line.as_bytes().first() {
                Some(b'-') => (Side::Old, old),
                Some(b'+' | b' ') => (Side::New, new),
                _ => continue,
            };
            old += usize::from(!line.starts_with('+'));
            new += usize::from(!line.starts_with('-'));
            ends = Some((ends.map_or(spot, |(first, _)| first), spot));
        }
        ends
    }
}

/// The two numbers in what follows `@@ -` on a line that begins a part of a diff.
fn starts(head: &str) -> Option<(usize, usize)> {
    let (old, new) = head.split_once(" +")?;
    let first = |s: &str| s.split([',', ' ']).next()?.parse().ok();
    Some((first(old)?, first(new)?))
}

/// What a file's lines are written in, for the fence around them.
fn fence_of(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_lowercase();
    match name.rsplit_once('.') {
        Some((_, ending)) if !ending.is_empty() => ending.to_owned(),
        _ => "text".to_owned(),
    }
}

fn cut(code: String) -> String {
    match code.char_indices().nth(CODE_MAX) {
        Some((end, _)) => format!("{}{CUT}", &code[..end]),
        None => code,
    }
}

/// The line of a file that is there and nearest to this one: while a comment on it is being
/// written, somebody may have changed the file.
pub fn nearest(file: &FileDiff, (side, n): Spot) -> Option<Spot> {
    let lines = || file.hunks.iter().flat_map(|hunk| &hunk.lines);
    let on = |side: Side| {
        let (other, number): (Side, fn(&Line) -> usize) = if side == Side::Old { (Side::New, |l| l.old) } else { (Side::Old, |l| l.new) };
        lines().filter(|l| l.side != other).map(number).min_by_key(|m| m.abs_diff(n)).map(|m| (side, m))
    };
    on(side).or_else(|| on(if side == Side::Old { Side::New } else { Side::Old }))
}

/// A comment on lines of a file as it is ([`FileDiff::whole`]), by their numbers. `path`: what an
/// agent knows it by.
pub fn on_file(path: &str, file: &FileDiff, a: usize, b: usize, comment: &str) -> Quote {
    let (first, last) = (a.min(b).max(1), a.max(b).max(1));
    let code: Vec<&str> = file.hunks.iter().flat_map(|hunk| &hunk.lines).filter(|l| (first..=last).contains(&l.new)).map(|l| l.text.as_ref()).collect();
    let range = if first == last { format!("L{first}") } else { format!("L{first} to L{last}") };
    let lines = Lines { section: format!("file:{path}"), title: "File comment".into(), path: path.into(), range, from: first - 1, to: last - 1, fence: fence_of(path) };
    Quote { text: cut(code.join("\n")), comment: comment.trim().to_owned(), lines: Some(lines) }
}

fn mark(side: Side) -> &'static str {
    match side {
        Side::Both => " ",
        Side::Old => "-",
        Side::New => "+",
    }
}

/// "+12 to +15", or without the marks when the lines are not all of one kind.
fn range(lines: &[&Line]) -> String {
    let number = |l: &Line| if l.side == Side::Old { l.old } else { l.new };
    let (Some(first), Some(last)) = (lines.first(), lines.last()) else { return "line".into() };
    let mark = if lines.iter().all(|l| l.side == first.side) { mark(first.side).trim() } else { "" };
    match (number(first), number(last)) {
        (a, b) if a == b => format!("{mark}{a}"),
        (a, b) => format!("{mark}{a} to {mark}{b}"),
    }
}

/// A comment on lines of what changed in a file, from one to another. `None`: they are not there.
pub fn on_diff(section: &str, title: &str, file: &FileDiff, a: Spot, b: Spot, comment: &str) -> Option<Quote> {
    let find = |(side, n): Spot| {
        let is = |l: &Line| if side == Side::Old { l.side != Side::New && l.old == n } else { l.side != Side::Old && l.new == n };
        file.hunks.iter().enumerate().find_map(|(h, hunk)| Some((h, hunk.lines.iter().position(is)?)))
    };
    let (a, b) = (find(a)?, find(b)?);
    let (first, last) = (a.min(b), a.max(b));
    let (mut code, mut picked) = (vec![], vec![]);
    for (h, hunk) in file.hunks.iter().enumerate().take(last.0 + 1).skip(first.0) {
        let from = if h == first.0 { first.1 } else { 0 };
        let to = if h == last.0 { last.1 + 1 } else { hunk.lines.len() };
        let part = &hunk.lines[from..to];
        let numbers = |other: Side, number: fn(&Line) -> usize| {
            let mut on = part.iter().filter(|l| l.side != other).map(number);
            on.next().map_or((0, 0), |first| (first, on.count() + 1))
        };
        let ((old, olds), (new, news)) = (numbers(Side::New, |l| l.old), numbers(Side::Old, |l| l.new));
        code.push(format!("@@ -{old},{olds} +{new},{news} @@"));
        code.extend(part.iter().map(|l| format!("{}{}", mark(l.side), l.text)));
        picked.extend(part);
    }
    // Counted as if nothing was left out: the lines there are now, and those that went.
    let row = |(h, i): (usize, usize)| {
        let gone = file.hunks[..h].iter().flat_map(|hunk| &hunk.lines).filter(|l| l.side == Side::Old).count();
        file.hunks[h].start().1.saturating_sub(1) + gone + i
    };
    let lines = Lines { section: section.into(), title: title.into(), path: file.path.clone(), range: range(&picked), from: row(first), to: row(last), fence: "diff".into() };
    Some(Quote { text: cut(code.join("\n")), comment: comment.trim().to_owned(), lines: Some(lines) })
}

/// Lines of a terminal with this name: the first and the last of them, from 1.
pub fn on_terminal(name: &str, text: &str, (first, last): (usize, usize)) -> Quote {
    let range = if first == last { format!("line {first}") } else { format!("lines {first}-{last}") };
    let lines = Lines { section: TERMINAL.into(), title: "Terminal".into(), path: name.into(), range, from: first.saturating_sub(1), to: last.saturating_sub(1), fence: String::new() };
    Quote { text: cut(text.to_owned()), comment: String::new(), lines: Some(lines) }
}

/// Parts of the page at this address: what they are, and what is known of each of them.
pub fn on_page(title: &str, url: &str, targets: &str, parts: &str, comment: &str) -> Quote {
    // Each is a line of its own as an agent reads it.
    let line = |words: &str| words.split_whitespace().collect::<Vec<_>>().join(" ");
    let lines = Lines { section: PAGE.into(), title: line(title), path: line(url), range: line(targets), ..Lines::default() };
    Quote { text: cut(parts.to_owned()), comment: comment.trim().to_owned(), lines: Some(lines) }
}

// ------------------------------------------------------------------------- as an agent reads it

/// Around the excerpts of terminals, which are one list.
const LIST: &str = "<terminal_context>\n";
const LIST_END: &str = "\n</terminal_context>";
const OPEN: &str = "<review_comment ";
const CLOSE: &str = "</review_comment>";
/// Around what was pointed at on a page, and around the elements in it.
const MARKED: &str = "<preview_annotation>\n";
const MARKED_END: &str = "\n</preview_annotation>";
const PARTS: &str = "\n<element_context>\n";
const PARTS_END: &str = "\n</element_context>";
/// The first is written first, and read last.
const MARKS: [(char, &str); 4] = [('&', "&amp;"), ('<', "&lt;"), ('>', "&gt;"), ('"', "&quot;")];

/// What there is about lines and pages among `quotes`: the excerpts of terminals, then the rest.
pub(crate) fn write(quotes: &[Quote]) -> String {
    let about = quotes.iter().filter_map(|quote| Some((quote, quote.lines.as_ref()?)));
    let (excerpts, comments): (Vec<_>, Vec<_>) = about.partition(|(_, at)| at.in_terminal());
    let list = excerpts.into_iter().map(|(quote, at)| excerpt(quote, at)).collect::<Vec<_>>().join("\n");
    let list = (!list.is_empty()).then(|| format!("{LIST}{list}{LIST_END}"));
    list.into_iter().chain(comments.into_iter().map(|(quote, at)| if at.on_page() { marked(quote, at) } else { comment(quote, at) })).collect::<Vec<_>>().join("\n\n")
}

/// The page, what the user says, and what was pointed at.
fn marked(quote: &Quote, at: &Lines) -> String {
    // Set in, no line of it can be taken for one of these.
    let comment = quote.comment.replace('\n', "\n  ");
    let head = [("Page", &at.path), ("Title", &at.title), ("Comment", &comment), ("Targets", &at.range)];
    let head = head.iter().filter(|(_, words)| !words.is_empty()).map(|(name, words)| format!("{name}: {words}")).collect::<Vec<_>>().join("\n");
    let parts = if quote.text.is_empty() { String::new() } else { format!("{PARTS}{}{PARTS_END}", quote.text) };
    format!("{MARKED}{head}{parts}{MARKED_END}")
}

fn read_marked(text: &str) -> Option<(Quote, &str)> {
    let (inside, rest) = text.split_once(MARKED_END)?;
    let (head, parts) = match inside.split_once(PARTS) {
        Some((head, parts)) => (head, parts.strip_suffix(PARTS_END)?),
        None => (inside, ""),
    };
    let mut quote = on_page("", "", "", "", "");
    quote.text = parts.to_owned();
    let lines = quote.lines.as_mut()?;
    for line in head.split('\n') {
        if let Some(more) = line.strip_prefix("  ") {
            quote.comment.extend(["\n", more]);
            continue;
        }
        let (name, words) = line.split_once(": ")?;
        match name {
            "Page" => words.clone_into(&mut lines.path),
            "Title" => words.clone_into(&mut lines.title),
            "Targets" => words.clone_into(&mut lines.range),
            "Comment" => words.clone_into(&mut quote.comment),
            // The Electron app numbers them.
            "Id" => {}
            _ => return None,
        }
    }
    Some((quote, rest))
}

/// An entry of the list: the terminal and the lines, then each with its number.
fn excerpt(quote: &Quote, at: &Lines) -> String {
    let lines = quote.text.lines().enumerate().map(|(n, line)| format!("\n  {} | {line}", at.from + 1 + n));
    format!("- {}:{}", at.label(), lines.collect::<String>())
}

/// What the user says, then the lines as code.
fn comment(quote: &Quote, at: &Lines) -> String {
    let value = |s: &str| MARKS.iter().fold(s.to_owned(), |s, (mark, name)| s.replace(*mark, name));
    // Longer than any in what it holds, so the first of its kind ends it.
    let ticks = |s: &str| s.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(ticks(&quote.text).max(ticks(&quote.comment)).max(2) + 1);
    let (section, title, path, range) = (value(&at.section), value(&at.title), value(&at.path), value(&at.range));
    format!(
        "{OPEN}sectionId=\"{section}\" sectionTitle=\"{title}\" filePath=\"{path}\" rangeLabel=\"{range}\" startIndex=\"{}\" endIndex=\"{}\">\n{}\n\n{fence}{}\n{}\n{fence}\n{CLOSE}",
        at.from, at.to, quote.comment, at.fence, quote.text,
    )
}

/// What `text` begins with, the list or a comment, and what follows it.
pub(crate) fn read(text: &str) -> Option<(Vec<Quote>, &str)> {
    let Some(list) = text.strip_prefix(LIST) else {
        let (quote, rest) = text.strip_prefix(MARKED).map_or_else(|| read_comment(text), read_marked)?;
        return Some((vec![quote], rest));
    };
    let (list, rest) = list.split_once(LIST_END)?;
    Some((excerpts(list)?, rest))
}

/// The excerpts in such a list. `None`: somebody else wrote it.
fn excerpts(list: &str) -> Option<Vec<Quote>> {
    let mut found: Vec<Quote> = vec![];
    for line in list.split('\n') {
        if let Some(line) = line.strip_prefix("  ") {
            let (number, line) = line.split_once(" | ")?;
            number.parse::<usize>().ok()?;
            let text = &mut found.last_mut()?.text;
            text.extend(["\n", line]);
            continue;
        }
        let (name, numbers) = line.strip_prefix("- ")?.strip_suffix(':')?.rsplit_once(' ')?;
        let (name, _) = name.rsplit_once(" line")?;
        let (first, last) = numbers.split_once('-').unwrap_or((numbers, numbers));
        found.push(on_terminal(name, "", (first.parse().ok()?, last.parse().ok()?)));
    }
    found.iter_mut().for_each(|quote| drop(quote.text.drain(..quote.text.len().min(1))));
    Some(found)
}

fn read_comment(text: &str) -> Option<(Quote, &str)> {
    let (tag, inside) = text.strip_prefix(OPEN)?.split_once(">\n")?;
    let value = |name: &str| {
        let (_, after) = tag.split_once(&format!("{name}=\""))?;
        let raw = after.split_once('"')?.0;
        Some(MARKS.iter().rev().fold(raw.to_owned(), |s, (mark, name)| s.replace(name, &mark.to_string())))
    };
    let number = |name: &str| value(name)?.parse().ok();
    let mut at = 0;
    for line in inside.split('\n') {
        let (fence, kind) = line.split_at(line.len() - line.trim_start_matches('`').len());
        let end = at + line.len();
        // A comment can have code of its own in it: the fences of that are shorter.
        if fence.len() > 2
            && !kind.contains('`')
            && let Some((code, rest)) = inside[end..].split_once(&format!("\n{fence}\n{CLOSE}"))
            && !code.contains(fence)
        {
            let lines = Lines { section: value("sectionId")?, title: value("sectionTitle")?, path: value("filePath")?, range: value("rangeLabel")?, from: number("startIndex")?, to: number("endIndex")?, fence: kind.to_owned() };
            let comment = inside[..at].strip_suffix("\n\n").unwrap_or(&inside[..at]);
            return Some((Quote { text: code.strip_prefix('\n').unwrap_or(code).to_owned(), comment: comment.to_owned(), lines: Some(lines) }, rest));
        }
        at = end + 1;
    }
    None
}

/// What a prompt ends with that is about lines, and what stands ahead of it.
pub(crate) fn split(text: &str) -> (Vec<Quote>, &str) {
    let all = |mut rest: &str| {
        let mut found = vec![];
        while !rest.is_empty() {
            let (quotes, after) = read(rest)?;
            found.extend(quotes);
            rest = after.trim_start_matches('\n');
        }
        Some(found)
    };
    let mut begins: Vec<usize> = [LIST, OPEN, MARKED].iter().flat_map(|mark| text.match_indices(mark)).map(|(at, _)| at).filter(|&at| at == 0 || text[..at].ends_with("\n\n")).collect();
    begins.sort_unstable();
    begins.into_iter().find_map(|at| Some((all(&text[at..])?, text[..at].trim_end()))).unwrap_or((vec![], text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::{split_quotes, with_quotes};

    #[test]
    fn comments_go_along_with_their_lines() {
        let moved = |old: &str, new: &str| {
            let (old, new): (Vec<_>, Vec<_>) = (old.split(' ').collect(), new.split(' ').collect());
            let shift = Shift::between(&old, &new);
            (0..old.len()).map(|line| shift.moved(line)).collect::<Vec<_>>()
        };
        assert_eq!(moved("a b c", "a b c"), [0, 1, 2]);
        assert_eq!(moved("a b c", "a x y b c"), [0, 3, 4]);
        assert_eq!(moved("a b c", "a B c"), [0, 1, 2]);
        assert_eq!(moved("a b c", "a c"), [0, 0, 1], "what was said about one that is gone goes to the one before it");
        assert_eq!(moved("a b", "a"), [0, 0]);
        assert_eq!(moved("a a a", "a a a a"), [0, 1, 2]);
    }

    const PATCH: &str = "diff --git a/src/queue.ts b/src/queue.ts\n--- a/src/queue.ts\n+++ b/src/queue.ts\n@@ -3,4 +3,5 @@ class Queue\n three\n-four\n+four!\n+four and a half\n five\n six\n@@ -20,2 +21,1 @@\n twenty\n-twenty-one\n";

    fn file() -> FileDiff {
        crate::diff::parse(PATCH).remove(0)
    }

    fn on(a: Spot, b: Spot) -> Quote {
        on_diff("unstaged", "Uncommitted", &file(), a, b, " Why? ").unwrap()
    }

    #[test]
    fn a_comment_on_a_diff_holds_the_lines_as_a_patch() {
        let quote = on((Side::New, 4), (Side::New, 5));
        assert_eq!(quote.text, "@@ -0,0 +4,2 @@\n+four!\n+four and a half");
        assert_eq!(quote.comment, "Why?");
        let lines = quote.lines.unwrap();
        // Two lines above the hunk, "three" and the old "four" are ahead of it.
        assert_eq!((lines.range.as_str(), lines.from, lines.to, lines.fence.as_str()), ("+4 to +5", 4, 5, "diff"));
        assert_eq!(lines.label(), "queue.ts L4 to L5");
        assert_eq!(lines.ends(&quote.text), Some(((Side::New, 4), (Side::New, 5))));

        let gone = on((Side::Old, 4), (Side::Old, 4));
        let lines = gone.lines.unwrap();
        assert_eq!((gone.text.as_str(), lines.range.as_str(), lines.label().as_str()), ("@@ -4,1 +0,0 @@\n-four", "-4", "queue.ts L4 (before)"));
        assert_eq!(lines.ends(&gone.text), Some(((Side::Old, 4), (Side::Old, 4))));
    }

    #[test]
    fn lines_can_be_picked_upwards_and_over_what_is_left_out() {
        let quote = on((Side::Old, 21), (Side::New, 6));
        assert_eq!(quote.text, "@@ -5,2 +6,2 @@\n five\n six\n@@ -20,2 +21,1 @@\n twenty\n-twenty-one");
        let lines = quote.lines.unwrap();
        assert_eq!((lines.range.as_str(), lines.from, lines.to), ("6 to 21", 6, 22), "of several kinds, so without a mark");
        assert_eq!(lines.label(), "queue.ts 6 to 21");
        assert_eq!(lines.ends(&quote.text), Some(((Side::New, 6), (Side::Old, 21))));
        assert_eq!(on_diff("unstaged", "Uncommitted", &file(), (Side::New, 12), (Side::New, 12), "?"), None, "that one is not in sight");
    }

    #[test]
    fn a_comment_on_a_file_holds_its_lines() {
        let whole = |text: &str| FileDiff::whole("/p/x".into(), text);
        let quote = on_file("src/Queue.TS", &whole("one\r\ntwo\r\nthree\r\nfour"), 3, 2, "Swap them");
        assert_eq!(quote.text, "two\nthree");
        let lines = quote.lines.unwrap();
        assert_eq!(lines, Lines { section: "file:src/Queue.TS".into(), title: "File comment".into(), path: "src/Queue.TS".into(), range: "L2 to L3".into(), from: 1, to: 2, fence: "ts".into() });
        assert_eq!(lines.label(), "Queue.TS L2 to L3");
        assert_eq!(lines.ends(&quote.text), Some(((Side::New, 2), (Side::New, 3))));
        let fences = [".gitignore", "Makefile", "a.b/c", "x.tar.gz", "odd."].map(fence_of);
        assert_eq!(fences, ["gitignore", "text", "text", "gz", "text"]);
        // A whole large file is not a prompt.
        let long = on_file("a.txt", &whole(&"x".repeat(CODE_MAX + 5)), 1, 1, "?").text;
        assert!(long.ends_with("x\n… truncated …") && long.chars().count() == CODE_MAX + CUT.chars().count());
    }

    #[test]
    fn a_line_that_is_gone_has_a_nearest_one() {
        let at = |spot: Spot| nearest(&file(), spot);
        assert_eq!([at((Side::New, 5)), at((Side::New, 12)), at((Side::New, 90))], [Some((Side::New, 5)), Some((Side::New, 7)), Some((Side::New, 21))]);
        assert_eq!(at((Side::Old, 90)), Some((Side::Old, 21)));
        // Nothing of it was there before, or is there any more.
        let new = crate::diff::parse("diff --git a/a b/a\nnew file mode 100644\n--- /dev/null\n+++ b/a\n@@ -0,0 +1,2 @@\n+one\n+two\n");
        assert_eq!(nearest(&new[0], (Side::Old, 9)), Some((Side::New, 2)));
        assert_eq!(nearest(&FileDiff::new("a".into()), (Side::New, 1)), None);
    }

    #[test]
    fn comments_go_after_the_words_and_come_back_out() {
        let odd = on_file("a \"b\" & <c>.md", &FileDiff::whole("a".into(), "```ts\nlet a = 1;\n```"), 1, 3, "As in\n\n```\nlet b;\n```\n\nright?");
        let all = vec!["Use a mutex.".into(), on((Side::New, 4), (Side::New, 5)), odd];
        let sent = with_quotes(&all, "Please fix these.\n");
        assert_eq!(
            sent,
            "> Assistant quote:\n> Use a mutex.\n\nPlease fix these.\n\n\
            <review_comment sectionId=\"unstaged\" sectionTitle=\"Uncommitted\" filePath=\"src/queue.ts\" rangeLabel=\"+4 to +5\" startIndex=\"4\" endIndex=\"5\">\n\
            Why?\n\n```diff\n@@ -0,0 +4,2 @@\n+four!\n+four and a half\n```\n</review_comment>\n\n\
            <review_comment sectionId=\"file:a &quot;b&quot; &amp; &lt;c&gt;.md\" sectionTitle=\"File comment\" filePath=\"a &quot;b&quot; &amp; &lt;c&gt;.md\" rangeLabel=\"L1 to L3\" startIndex=\"0\" endIndex=\"2\">\n\
            As in\n\n```\nlet b;\n```\n\nright?\n\n````md\n```ts\nlet a = 1;\n```\n````\n</review_comment>"
        );
        assert_eq!(split_quotes(&sent), (all.clone(), "Please fix these."));
        // Nothing but comments, and words that only look like one.
        let alone = with_quotes(&all[1..], "");
        assert_eq!(split_quotes(&alone), (all[1..].to_vec(), ""));
        for words in ["Write <review_comment sectionId=\"x\"> there.", "One\n\n<review_comment >\nno\n</review_comment>"] {
            assert_eq!(split_quotes(words), (vec![], words));
        }
        // One that the user wrote on after is theirs.
        let more = format!("{alone}\n\nand this");
        assert_eq!(split_quotes(&more), (vec![], more.as_str()));
    }

    #[test]
    fn what_was_pointed_at_on_a_page_is_read_back() {
        let part = "- <SaveButton>:\n  html:\n    <p>\n    </preview_annotation>";
        let save = on_page("Harbor \n tides", "http://localhost:3000/a", "button#save", part, "Wider,\n\nplease:\nPage: 2");
        let place = on_page("", "https://example.com/", "1 marked region", "", "");
        let prompt = with_quotes(&[place.clone(), save.clone(), on((Side::New, 4), (Side::New, 5))], "Have a look");
        let (quotes, words) = split_quotes(&prompt);
        assert_eq!((quotes.len(), words), (3, "Have a look"));
        assert_eq!(quotes[..2], [place.clone(), save.clone()]);
        assert_eq!([&place, &save].map(|q| q.lines.as_ref().unwrap().label()), ["1 marked region on example.com", "button#save on localhost:3000"]);
        assert_eq!(Quote::from(String::from(save.clone())), save);
        // The Electron app has a number for it, too, and what somebody else wrote stays as it is.
        let from = "<preview_annotation>\nId: annotation_1\nPage: http://localhost:3000/\nTargets: 2 drawings\n</preview_annotation>";
        assert_eq!(split_quotes(from).0[0].lines.as_ref().unwrap().label(), "2 drawings on localhost:3000");
        let other = "<preview_annotation>\nHello\n</preview_annotation>";
        assert_eq!(split_quotes(other), (vec![], other));
        // A thread that begins with it is named after what was said about it.
        assert_eq!(crate::context::headline(&with_quotes(&[on_page("", "http://a.b/", "p", "", "Wider")], "")), "Wider");
        assert_eq!(crate::context::headline(&with_quotes(&[place], "")), "1 marked region on example.com");
    }

    #[test]
    fn excerpts_of_terminals_go_in_one_list_ahead_of_the_comments() {
        let one = on_terminal("Terminal 1", "$ npm test\n\n  2 failed | 1 passed", (12, 14));
        // It went over two rows.
        let two = on_terminal("My: line 2", "- a long line:", (3, 4));
        let three = on_terminal("Terminal 1", "done", (20, 20));
        assert_eq!([&one, &two, &three].map(|q| q.lines.as_ref().unwrap().label()), ["Terminal 1 lines 12-14", "My: line 2 lines 3-4", "Terminal 1 line 20"]);
        assert_eq!(one.lines.as_ref().unwrap().ends("+ no line of a file"), None);
        let comment = on((Side::Old, 4), (Side::Old, 4));
        let sent = with_quotes(&[comment.clone(), one.clone(), "Use a mutex.".into(), two.clone(), three.clone()], "Why?");
        let (words, about) = sent.split_once("\n\nWhy?\n\n").unwrap();
        assert_eq!(words, "> Assistant quote:\n> Use a mutex.");
        let list = "<terminal_context>\n- Terminal 1 lines 12-14:\n  12 | $ npm test\n  13 | \n  14 |   2 failed | 1 passed\n- My: line 2 lines 3-4:\n  3 | - a long line:\n- Terminal 1 line 20:\n  20 | done\n</terminal_context>\n\n<review_comment ";
        assert!(about.starts_with(list), "{about}");
        assert_eq!(split_quotes(&sent), (vec!["Use a mutex.".into(), one.clone(), two, three, comment], "Why?"));
        // One by itself, as the state file keeps it.
        assert_eq!(split_quotes(&with_quotes(std::slice::from_ref(&one), "")), (vec![one.clone()], ""));
        assert_eq!(serde_json::from_str::<Quote>(&serde_json::to_string(&one).unwrap()).unwrap(), one);
        // Somebody else's list stays what it is: words.
        for words in ["<terminal_context>\n- Terminal 1 line 2:\nno\n</terminal_context>", "<terminal_context>\n  1 | no\n</terminal_context>", "<terminal_context>\nnot closed"] {
            assert_eq!(split_quotes(words), (vec![], words));
        }
    }

    #[test]
    fn the_state_file_keeps_a_comment_as_an_agent_reads_it() {
        let quote = on((Side::New, 3), (Side::Old, 4));
        let kept = serde_json::to_string(&quote).unwrap();
        assert!(kept.starts_with("\"<review_comment sectionId="), "{kept}");
        assert_eq!(serde_json::from_str::<Quote>(&kept).unwrap(), quote);
    }
}
