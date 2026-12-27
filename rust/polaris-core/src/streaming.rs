//! How a reply's text reaches the window while its turn runs: the Electron app's "Response
//! streaming" setting and `orchestration-v2/assistantStreaming.ts`. Agents send text a few
//! words at a time, and Markdown that is half written changes shape as it grows: a list is a
//! paragraph until its second line, a code block is prose until its fence closes. So by default
//! a paragraph or code block shows once it is complete.

use serde::{Deserialize, Serialize};

/// When the text of a running turn shows (the Electron app's `ResponseStreamingMode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", from = "String")]
pub enum Mode {
    /// A message shows when the agent has finished it.
    Turn,
    /// Each paragraph or code block shows as soon as it is complete.
    #[default]
    Paragraph,
    /// Every piece shows as it arrives. The Electron app retired this one (a saved `token`
    /// reads as `paragraph` there); it is how this app showed text before, and stays a choice.
    Token,
}

impl From<String> for Mode {
    /// A value this build does not know is the default, not a state file that cannot be read.
    fn from(name: String) -> Self {
        match name.as_str() {
            "turn" => Mode::Turn,
            "token" => Mode::Token,
            _ => Mode::Paragraph,
        }
    }
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Paragraph, Mode::Turn, Mode::Token];

    pub fn is_default(&self) -> bool {
        *self == Mode::default()
    }

    /// The Electron app's words for its two (`RESPONSE_STREAMING_MODE_LABELS`).
    pub fn label(self) -> &'static str {
        match self {
            Mode::Turn => "Wait for the full response",
            Mode::Paragraph => "Show finished paragraphs",
            Mode::Token => "Show text as it is written",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Mode::Turn => "Text appears once the agent finishes its turn.",
            Mode::Paragraph => "Each paragraph or code block appears as soon as it is complete.",
            Mode::Token => "Every few words appear as the agent writes them. Unfinished Markdown can change shape.",
        }
    }
}

impl std::fmt::Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// At least this long between two showings of one message, in milliseconds.
pub const PACE: u64 = 400;

/// A message that has not grown for this long shows as far as it goes, in milliseconds. Not
/// every agent says when it has finished a piece of text (the Electron app's adapters always
/// do), and what was written must not wait out of sight on a sentence that does not come.
pub const STALL: u64 = 1500;

/// How much of a message that is still being written shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gate {
    /// Bytes of the message's text that show: always a whole number of characters.
    pub shown: usize,
    /// When more of it last showed, in milliseconds.
    at: Option<u64>,
    /// How long the text was when it was last seen to grow, and when that was.
    fed: Option<(usize, u64)>,
}

impl Gate {
    /// For a message of which `shown` bytes show already: what an agent adds to text that was
    /// there before it was watched.
    pub fn after(shown: usize) -> Self {
        Self { shown, ..Self::default() }
    }

    /// The message is `text` at `now` (milliseconds on any steady clock): call it when the text
    /// grows, and now and then while it does not. Returns how much of it shows from now on,
    /// which is never less than before.
    pub fn grew(&mut self, mode: Mode, text: &str, now: u64) -> usize {
        if self.fed.is_none_or(|(len, _)| len != text.len()) {
            self.fed = Some((text.len(), now));
        }
        match mode {
            Mode::Turn => {}
            Mode::Token => self.shown = text.len(),
            Mode::Paragraph => {
                if self.fed.is_some_and(|(_, at)| now.saturating_sub(at) >= STALL) {
                    self.shown = text.len();
                } else if self.at.is_none_or(|at| now.saturating_sub(at) >= PACE) {
                    let ready = boundary(text);
                    if ready > self.shown {
                        (self.shown, self.at) = (ready, Some(now));
                    }
                }
            }
        }
        self.shown
    }

    /// The agent finished the message: all of it shows.
    pub fn done(&mut self, text: &str) -> usize {
        self.shown = text.len();
        self.shown
    }
}

/// Where `text` can be cut so that what comes before will not change shape as more arrives: after
/// the last blank line or closing code fence, or before the last list item or heading, outside an
/// open code block. 0 when there is no such place yet.
///
/// Only finished lines count, so an unfinished last line never shows, with one exception: a list
/// item's start may be on it, because a tight list has no blank lines and would otherwise land
/// all at once. A section title (a heading, or a line of only bold text) holds the cut until a
/// line of content follows it, so a title never stands alone over a block that is still being
/// written. (`splitBufferedAssistantText`.)
pub fn boundary(text: &str) -> usize {
    // The fence that is open: its character, how many of them, and its indent.
    let mut open: Option<(u8, usize, usize)> = None;
    let mut cut = 0;
    let mut start = 0;
    let mut title_waits = false;
    loop {
        let end = text[start..].find('\n').map(|i| start + i);
        let line = text[start..end.unwrap_or(text.len())].trim_end_matches([' ', '\t', '\r']);
        if open.is_none() && start > 0 && !title_waits && starts_list_item(line) {
            cut = start;
        }
        let Some(end) = end else { break };
        if let Some((mark, count, indent)) = fence(line) {
            match open {
                None => {
                    open = Some((mark, count, indent));
                    title_waits = false;
                }
                // CommonMark: a closing fence is at least as long, may be indented up to three
                // spaces more than its opener, and carries nothing after it.
                Some((m, n, at)) if mark == m && count >= n && indent <= at + 3 && line.len() == indent + count => {
                    open = None;
                    cut = end + 1;
                }
                Some(_) => {}
            }
        } else if open.is_none() && line.is_empty() && start > 0 {
            if !title_waits {
                cut = end + 1;
            }
        } else if open.is_none() {
            if start > 0 && !title_waits && is_heading(line) {
                cut = start;
            }
            title_waits = is_section_title(line);
        }
        start = end + 1;
    }
    cut
}

/// An opening or closing code fence, at any indent (fences inside list items are indented past
/// the marker): its character, how many of them, and the indent.
fn fence(line: &str) -> Option<(u8, usize, usize)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    let rest = &line.as_bytes()[indent..];
    let mark = *rest.first().filter(|c| matches!(c, b'`' | b'~'))?;
    let count = rest.iter().take_while(|c| **c == mark).count();
    (count >= 3).then_some((mark, count, indent))
}

/// A bullet or a number, then a blank, then something: at any indent, so nested items count. A
/// marker with nothing after it yet is not one, so a `-` or `1.` the agent is still writing
/// never counts.
fn starts_list_item(line: &str) -> bool {
    let rest = line.trim_start_matches([' ', '\t']);
    let after = match rest.as_bytes().first() {
        Some(b'-' | b'*' | b'+') => &rest[1..],
        Some(c) if c.is_ascii_digit() => {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            match rest.as_bytes().get(digits) {
                Some(b'.' | b')') if digits <= 9 => &rest[digits + 1..],
                _ => return false,
            }
        }
        _ => return false,
    };
    after.starts_with([' ', '\t'])
}

/// `# Title` and its like, with no indent: it ends the paragraph or list above it even with no
/// blank line between them.
fn is_heading(line: &str) -> bool {
    let hashes = line.bytes().take_while(|c| *c == b'#').count();
    (1..=6).contains(&hashes) && matches!(line.as_bytes().get(hashes), None | Some(b' ' | b'\t'))
}

/// A heading indented at most three spaces, or a line of only bold text (`**Results**`,
/// `**Results**:`), which agents often write for one.
fn is_section_title(line: &str) -> bool {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return false;
    }
    let rest = &line[indent..];
    if is_heading(rest) {
        return true;
    }
    let bold = rest.strip_suffix(':').unwrap_or(rest);
    let Some(inner) = bold.strip_prefix("**").and_then(|b| b.strip_suffix("**")) else { return false };
    // One stretch of bold and nothing else: no `**` inside, and no star against the closing ones.
    !inner.is_empty() && !inner.contains("**") && !inner.ends_with('*')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What shows and what waits.
    fn split(text: &str) -> (&str, &str) {
        text.split_at(boundary(text))
    }

    #[test]
    fn finished_paragraphs_show_and_the_unfinished_line_waits() {
        assert_eq!(split("First"), ("", "First"));
        assert_eq!(split("First\n"), ("", "First\n"));
        assert_eq!(split("First\n\nSec"), ("First\n\n", "Sec"));
        assert_eq!(split("First\n\nSecond\n\nThird"), ("First\n\nSecond\n\n", "Third"));
        // A line of blanks ends a paragraph too, and Windows line ends count as line ends.
        assert_eq!(split("First\r\n \t\r\nSec"), ("First\r\n \t\r\n", "Sec"));
        // A no-break space is content, not a blank line.
        assert_eq!(split("First\n\u{a0}\nSec"), ("", "First\n\u{a0}\nSec"));
        // Blank lines a reply begins with are a cut like any other: what shows then is blank,
        // and it is for the window not to draw a message of blanks.
        assert_eq!(split("\n\nFirst"), ("\n\n", "First"));
        assert_eq!(split("\nFirst"), ("", "\nFirst"));
    }

    #[test]
    fn code_fences_stay_whole() {
        assert_eq!(split("Intro\n\n```ts\nx()\n\n"), ("Intro\n\n", "```ts\nx()\n\n"));
        assert_eq!(split("```ts\nx()\n```\nrest"), ("```ts\nx()\n```\n", "rest"));
        // A shorter run, another character or words after it do not close a fence.
        assert_eq!(split("````\na\n```\n\nb\n"), ("", "````\na\n```\n\nb\n"));
        assert_eq!(split("```\na\n~~~\n\nb\n"), ("", "```\na\n~~~\n\nb\n"));
        assert_eq!(split("```\na\n``` not the end\n\nb\n"), ("", "```\na\n``` not the end\n\nb\n"));
        assert_eq!(split("~~~\na\n\n~~~~\nb"), ("~~~\na\n\n~~~~\n", "b"));
        // In a list item the fence is indented, and its closing one may be indented a little more.
        assert_eq!(split("- item\n\n  ```\n  a\n\n  b\n     ```\nnext"), ("- item\n\n  ```\n  a\n\n  b\n     ```\n", "next"));
        assert_eq!(split("```\na\n    ```\n\nb\n"), ("", "```\na\n    ```\n\nb\n"));
        // List items and headings inside a code block are code.
        assert_eq!(split("```md\n- a\n- b\n# c\n"), ("", "```md\n- a\n- b\n# c\n"));
    }

    #[test]
    fn list_items_show_one_by_one() {
        // The start of the next item is the cut, even on the unfinished last line.
        assert_eq!(split("Steps:\n- one\n- tw"), ("Steps:\n- one\n", "- tw"));
        assert_eq!(split("1. one\n2. two\n  - nested"), ("1. one\n2. two\n", "  - nested"));
        assert_eq!(split("1) one\n2) t"), ("1) one\n", "2) t"));
        // A marker the agent is still writing is not an item yet, and neither are these.
        for waiting in ["- one\n-", "- one\n- ", "- one\n1.", "- one\n12", "- one\n-x", "- one\n1234567890. x", "- one\n**b"] {
            assert_eq!(split(waiting).0, "", "{waiting:?}");
        }
        // The first line of a reply is never a cut: there is nothing before it.
        assert_eq!(split("- one"), ("", "- one"));
    }

    #[test]
    fn a_section_title_waits_for_its_content() {
        assert_eq!(split("Intro\n\n## Results\n\n"), ("Intro\n\n", "## Results\n\n"));
        assert_eq!(split("**Results**\n\nBody\n\nNext"), ("**Results**\n\nBody\n\n", "Next"));
        assert_eq!(split("**Results**:\n\n- one\n- two"), ("**Results**:\n\n- one\n", "- two"));
        // A heading ends the paragraph above it without a blank line; a bold line continues it.
        assert_eq!(split("Intro\n# Title\ntext"), ("Intro\n", "# Title\ntext"));
        assert_eq!(split("Intro\n**Bold**\ntext"), ("", "Intro\n**Bold**\ntext"));
        // Not titles: seven hashes, a hash against its word, bold with more beside it.
        for line in ["####### x", "#x", "**a** and **b**", "**a***", "****", "**a", "    # code"] {
            assert!(!is_section_title(line), "{line:?}");
        }
        for line in ["#", "## Two", "   ### Three", "**Bold**", "**Bold**:", "**a*b**", "***a**"] {
            assert!(is_section_title(line), "{line:?}");
        }
        assert!(is_heading("###### six") && !is_heading(" # indented") && !is_heading("plain"));
    }

    #[test]
    fn the_cut_only_moves_forward_and_never_splits_a_character() {
        let reply = "Here is what I found. Ünïcödé ✓\n\n## Plan\n\n1. Read `a.rs`\n2. Change it\n   - carefully\n\n```rust\nfn main() {\n\n    println!(\"hi\");\n}\n```\n\n**Result**\n\nIt works — every test passes.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\nDone.";
        let mut last = 0;
        for end in (0..=reply.len()).filter(|i| reply.is_char_boundary(*i)) {
            let cut = boundary(&reply[..end]);
            assert!(cut >= last && cut <= end && reply.is_char_boundary(cut), "at {end}: {cut} after {last}");
            // What shows never ends inside a code block.
            assert_eq!(reply[..cut].matches("```").count() % 2, 0, "at {end}");
            last = cut;
        }
        assert_eq!(&reply[last..], "Done.");
    }

    #[test]
    fn a_gate_paces_what_shows() {
        // The Electron app's own case: finished paragraphs, no more often than every 400 ms.
        let mut gate = Gate::default();
        assert_eq!(gate.grew(Mode::Paragraph, "First", 0), 0);
        assert_eq!(gate.grew(Mode::Paragraph, "First\n\nSec", 10), 7);
        assert_eq!(gate.grew(Mode::Paragraph, "First\n\nSecond\n\nThi", 100), 7, "too soon after the last showing");
        assert_eq!(gate.grew(Mode::Paragraph, "First\n\nSecond\n\nThird", 410), 15);
        assert_eq!(gate.done("First\n\nSecond\n\nThird"), 20);

        // Nothing ready does not start the wait.
        let mut gate = Gate::default();
        assert_eq!(gate.grew(Mode::Paragraph, "First", 0), 0);
        assert_eq!(gate.grew(Mode::Paragraph, "First\n\n", 1), 7);

        // A paragraph that was finished during the wait shows when that is over, without more text.
        let mut gate = Gate::default();
        assert_eq!(gate.grew(Mode::Paragraph, "First\n\nSec", 0), 7);
        assert_eq!(gate.grew(Mode::Paragraph, "First\n\nSecond\n\nThi", 100), 7);
        assert_eq!(gate.grew(Mode::Paragraph, "First\n\nSecond\n\nThi", 399), 7);
        assert_eq!(gate.grew(Mode::Paragraph, "First\n\nSecond\n\nThi", 400), 15);

        let mut whole = Gate::default();
        assert_eq!(whole.grew(Mode::Turn, "First\n\nSecond\n\n", 500), 0);
        assert_eq!(whole.done("First\n\nSecond\n\nThird"), 20);

        let mut live = Gate::default();
        assert_eq!(live.grew(Mode::Token, "Fir", 0), 3);
        assert_eq!(live.grew(Mode::Token, "First\n\nSec", 1), 10);
    }

    #[test]
    fn a_writer_that_stops_shows_what_it_has() {
        // No end was told and nothing more comes: the half sentence shows after a moment.
        let mut gate = Gate::default();
        assert_eq!(gate.grew(Mode::Paragraph, "First\n\nSecond is not fin", 0), 7);
        assert_eq!(gate.grew(Mode::Paragraph, "First\n\nSecond is not fin", STALL - 1), 7);
        assert_eq!(gate.grew(Mode::Paragraph, "First\n\nSecond is not fin", STALL), 24);
        // It writes on: paragraphs again, and never less than shows.
        assert_eq!(gate.grew(Mode::Paragraph, "First\n\nSecond is not finished", STALL + 10), 24);
        assert_eq!(gate.grew(Mode::Paragraph, "First\n\nSecond is not finished.\n\nThird", STALL + 500), 32);
        // The wait is counted from the last growth, not from the first.
        let mut gate = Gate::default();
        assert_eq!(gate.grew(Mode::Paragraph, "One", 0), 0);
        assert_eq!(gate.grew(Mode::Paragraph, "One two", STALL - 1), 0);
        assert_eq!(gate.grew(Mode::Paragraph, "One two", STALL), 0);
        assert_eq!(gate.grew(Mode::Paragraph, "One two", 2 * STALL - 1), 7);
        // Who asked for whole answers waits for the end, however long.
        let mut whole = Gate::default();
        assert_eq!(whole.grew(Mode::Turn, "First", 0), 0);
        assert_eq!(whole.grew(Mode::Turn, "First", 10 * STALL), 0);

        // What was there before the agent wrote on shows from the start.
        let mut gate = Gate::after(5);
        assert_eq!(gate.grew(Mode::Paragraph, "FirstSec", 0), 5);
        assert_eq!(gate.grew(Mode::Paragraph, "FirstSecond\n\nThi", 500), 13);
    }

    #[test]
    fn modes_are_saved_by_the_electron_apps_names() {
        assert_eq!(serde_json::to_string(&Mode::ALL).unwrap(), r#"["paragraph","turn","token"]"#);
        let read: Vec<Mode> = serde_json::from_str(r#"["turn","paragraph","token","something new"]"#).unwrap();
        assert_eq!(read, [Mode::Turn, Mode::Paragraph, Mode::Token, Mode::Paragraph]);
        assert!(Mode::default().is_default() && !Mode::Turn.is_default());
    }
}
