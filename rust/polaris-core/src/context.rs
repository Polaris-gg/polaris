//! Starting a fresh chat: a compact summary of an old thread, and the /init prompt.

use crate::model::{Answered, Message, Plan, Thread};
use crate::remark::{self, Lines};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

/// What `/init` does in Claude Code: have the agent learn the project and write it down.
pub const INIT_PROMPT: &str = "Look through this project and write down what a future session needs to know: what it is, how it is laid out, how to build, run and test it, and the conventions to follow. Save it as CLAUDE.md (or AGENTS.md if the project already uses that name), updating the file if it exists. Keep it short and concrete.";

fn clip(s: &str, max: usize) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= max {
        one
    } else {
        format!("{}…", one.chars().take(max).collect::<String>())
    }
}

/// Compresses a thread to what the next chat needs: what was asked, how each
/// request ended, and which files changed. No model call, so it is instant.
pub fn compact(thread: &Thread) -> String {
    let mut asks: Vec<(String, String)> = vec![];
    let mut files: Vec<String> = vec![];
    for m in &thread.messages {
        match m {
            Message::User { text, .. } => asks.push((clip(&readable(text), 300), String::new())),
            Message::Assistant { text, .. } => {
                if let Some(last) = asks.last_mut() {
                    last.1 = clip(text, 500); // the last reply of a request wins
                }
            }
            Message::Changes { files: fs } => {
                for f in fs {
                    if !files.contains(&f.path) {
                        files.push(f.path.clone());
                    }
                }
            }
            _ => {}
        }
    }
    // Keep the most recent requests; the budget favors the end of the chat.
    let skipped = asks.len().saturating_sub(12);
    let mut out = format!("Context from an earlier chat (\"{}\"), compressed. Use it as background; the work below is new.\n", thread.title);
    if skipped > 0 {
        out.push_str(&format!("({skipped} earlier requests left out)\n"));
    }
    for (ask, reply) in asks.iter().skip(skipped) {
        out.push_str(&format!("\n- Asked: {ask}\n"));
        if !reply.is_empty() {
            out.push_str(&format!("  Result: {reply}\n"));
        }
    }
    if !files.is_empty() {
        let shown: Vec<_> = files.iter().take(40).cloned().collect();
        out.push_str(&format!("\nFiles changed: {}\n", shown.join(", ")));
    }
    out
}

/// The most a fork carries to its agent of the chat it came from, and of one message of it.
const CARRY: usize = 24_000;
const CARRY_ONE: usize = 4_000;

/// `s` cut to `max` characters, saying so.
fn cut(s: &str, max: usize) -> String {
    let s = s.trim();
    match s.char_indices().nth(max) {
        Some((end, _)) => format!("{} […]", s[..end].trim_end()),
        None => s.to_owned(),
    }
}

/// Where the turn that message `at` is part of ends: where the next one starts (a prompt that
/// steered a turn is part of it), or at the end of the list.
pub fn turn_end(messages: &[Message], at: usize) -> usize {
    (at + 1..messages.len()).find(|&i| messages[i].starts_turn()).unwrap_or(messages.len())
}

/// What a forked chat tells its agent about the conversation it came from: the messages that
/// came along, word for word and oldest first, as far back as `CARRY` characters reach. Steps are
/// a line together, thoughts are left out, and a plan that was proposed (one of `plans`) is told
/// in place of the step that handed it in. No model call.
pub fn carry(title: &str, messages: &[Message], plans: &[Plan], answered: &[Answered]) -> String {
    told(format!("This chat was forked from an earlier one (\"{title}\"). What was said there follows, oldest first. It is background; the request after it is new.\n"), messages, plans, answered)
}

/// What a thread that went back to an earlier point of itself ("Edit from here") tells its
/// agent, which starts a session of its own again: what was said up to that point, as a fork
/// is told it. Nothing when nothing was said before it. `files_kept`: the files were not put
/// back, so they can hold what the turns that are gone did.
pub fn rewound(messages: &[Message], plans: &[Plan], answered: &[Answered], files_kept: bool) -> Option<String> {
    let mut intro = "This chat went back to an earlier point: what was said after that point is gone, and this is a new session. What was said up to there follows, oldest first. It is background; the request after it is new.\n".to_owned();
    if files_kept {
        intro.push_str("The files were left as they are now, so they can hold changes made after that point.\n");
    }
    (!messages.is_empty()).then(|| told(intro, messages, plans, answered))
}

/// What an agent is told that goes on from an earlier point of its own session (`marks.rs`), when
/// the files are not as they were there: it knows them as it left them.
pub const FILES_KEPT: &str = "This chat goes on from an earlier point, and what was said after that point is not part of it. The files were left as they are now, so they can hold changes made after that point.";

/// What a thread tells its agent when the session it had is gone, and a new one begins: all that
/// was said here, with what the thread began with and what its forks handed back.
pub fn lost(t: &Thread) -> String {
    let intro = "The session that this chat had is gone, and this is a new one. What was said so far follows, oldest first. It is background; the request after it is new.\n";
    let all = join(t.base.as_deref(), Some(told(intro.to_owned(), &t.messages, &t.plans, &t.answered)));
    t.handoffs.iter().filter(|h| !h.text.is_empty()).fold(all, |all, h| join(all.as_deref(), Some(h.text.clone()))).unwrap_or_default()
}

/// What a thread tells its agent of a fork that was merged back into it: `messages`, what was
/// said there and is not known here. `elsewhere`: the fork worked in this other folder, so what
/// it changed is not in this thread's.
pub fn merged(title: &str, messages: &[Message], plans: &[Plan], answered: &[Answered], elsewhere: Option<&std::path::Path>) -> String {
    let mut intro = format!("A fork of this chat (\"{title}\") was merged back into it. What was said in the fork and is not known here follows, oldest first. It is background; the request after it is new.\n");
    if let Some(folder) = elsewhere {
        intro.push_str(&format!("The fork worked in another folder, {}: the changes it made to files are there, not here.\n", folder.display()));
    }
    told(intro, messages, plans, answered)
}

/// What an agent that takes a thread over is told of `messages`: all that was said there, or
/// `again`, what was said since it had the thread last. `by`: who had it until now.
pub fn handed(by: &str, again: bool, messages: &[Message], plans: &[Plan], answered: &[Answered]) -> String {
    let intro = if again {
        format!("Another agent ({by}) had this chat since your last reply in it. What was said since then follows, oldest first. It is background; the request after it is new.\n")
    } else {
        format!("Another agent ({by}) had this chat until now, and you take it over. What was said so far follows, oldest first. It is background; the request after it is new.\n")
    };
    told(intro, messages, plans, answered)
}

/// Two pieces of carried context as one, the older first, parted the way a piece is parted
/// from the prompt it goes ahead of.
pub fn join(older: Option<&str>, newer: Option<String>) -> Option<String> {
    match (older, newer) {
        (Some(older), Some(newer)) => Some(format!("{older}\n---\n{newer}")),
        (Some(older), None) => Some(older.to_owned()),
        (None, newer) => newer,
    }
}

/// `intro`, then the messages word for word (see `carry`).
fn told(intro: String, messages: &[Message], plans: &[Plan], answered: &[Answered]) -> String {
    let mut parts: Vec<String> = vec![];
    let mut steps: Vec<String> = vec![];
    let flush = |steps: &mut Vec<String>, parts: &mut Vec<String>| {
        if !steps.is_empty() {
            parts.push(format!("Steps: {}", cut(&steps.join("; "), 600)));
            steps.clear();
        }
    };
    for m in messages {
        // That room was made in a session is nothing for another one.
        let asked = matches!(m, Message::User { text, attachments, .. } if crate::compaction::asked(text, attachments.len()));
        if asked || crate::compaction::is(m) {
            continue;
        }
        if let Message::Tool { id, name, summary, .. } = m {
            if crate::background::is(m) {
                flush(&mut steps, &mut parts);
                parts.push(format!("In the background: {summary}"));
            } else if let Some(plan) = plans.iter().find(|p| p.id == *id) {
                flush(&mut steps, &mut parts);
                parts.push(format!("Assistant proposed this plan:\n{}", cut(&plan.markdown, CARRY_ONE)));
            } else if let Some(a) = answered.iter().find(|a| a.id == *id) {
                flush(&mut steps, &mut parts);
                let said = a.pairs.iter().map(|(question, answer)| format!("- {question}\n  {answer}")).collect::<Vec<_>>().join("\n");
                parts.push(format!("Assistant asked, and the user answered:\n{}", cut(&said, CARRY_ONE)));
            } else {
                steps.push(clip(&format!("{name} {summary}"), 120));
            }
            continue;
        }
        flush(&mut steps, &mut parts);
        match m {
            Message::User { text, attachments, .. } => {
                let files: Vec<&str> = attachments.iter().map(|a| a.name.as_str()).collect();
                let with = if files.is_empty() { String::new() } else { format!("\n(attached: {})", files.join(", ")) };
                parts.push(format!("User: {}{with}", cut(text, CARRY_ONE)));
            }
            Message::Assistant { text, .. } if !text.trim().is_empty() => parts.push(format!("Assistant: {}", cut(text, CARRY_ONE))),
            Message::Changes { files } if !files.is_empty() => parts.push(format!("Files changed: {}", files.iter().take(40).map(|f| f.path.as_str()).collect::<Vec<_>>().join(", "))),
            Message::Error { text } => parts.push(format!("Error: {}", cut(text, 600))),
            _ => {}
        }
    }
    flush(&mut steps, &mut parts);
    // What was said last matters most: keep the end.
    let (mut from, mut used) = (parts.len(), 0);
    while from > 0 && (used + parts[from - 1].len() <= CARRY || from == parts.len()) {
        from -= 1;
        used += parts[from].len();
    }
    let mut out = intro;
    if from > 0 {
        out.push_str(&format!("({from} earlier parts left out)\n"));
    }
    for part in &parts[from..] {
        out.push('\n');
        out.push_str(part);
        out.push('\n');
    }
    out
}

/// What opens a quote of the assistant in a prompt: the Electron app's wording for clients that
/// show a prompt as text (`renderAssistantCitationsAsText`).
const QUOTE: &str = "> Assistant quote:";
/// Ahead of what the user says about the quote over it.
const COMMENT: &str = "Comment: ";

/// A reply, or a part of one, that a prompt answers, or lines of a file it is about, and what the
/// user says about just that.
///
/// The state file keeps it as text: the words alone, or with the comment as an agent reads it. A
/// version that knows no comments takes the whole for the quote.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct Quote {
    pub text: String,
    pub comment: String,
    /// The text is code: where it stands.
    pub lines: Option<Lines>,
}

impl Quote {
    /// What stands for it where there is one line: the comment, or else the quoted words.
    pub fn label(&self) -> &str {
        if self.comment.is_empty() { &self.text } else { &self.comment }
    }

    /// Sets the comment. That on a reply loses its empty lines: one ends it in a prompt.
    pub fn say(&mut self, comment: &str) {
        if self.lines.is_some() {
            comment.trim().clone_into(&mut self.comment);
            return;
        }
        self.comment = comment.lines().map(str::trim_end).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n").trim().to_owned();
    }
}

impl From<String> for Quote {
    fn from(kept: String) -> Self {
        if let Some((mut quotes, "")) = remark::read(&kept)
            && quotes.len() == 1
        {
            return quotes.remove(0);
        }
        match kept.rsplit_once(&format!("\n\n{COMMENT}")) {
            Some((text, comment)) => Quote { text: text.to_owned(), comment: comment.to_owned(), lines: None },
            None => Quote { text: kept, ..Quote::default() },
        }
    }
}

impl From<&str> for Quote {
    fn from(kept: &str) -> Self {
        kept.to_owned().into()
    }
}

impl From<Quote> for String {
    fn from(q: Quote) -> Self {
        match q.lines {
            Some(_) => remark::write(&[q]),
            None if q.comment.is_empty() => q.text,
            None => format!("{}\n\n{COMMENT}{}", q.text, q.comment),
        }
    }
}

/// The most of a reply that "Reply" quotes: enough to tell which reply is meant, and the agent
/// has the whole of it already.
pub const QUOTE_CHARS: usize = 400;

/// A reply as a quote of it shows it: its first `QUOTE_CHARS` characters.
pub fn excerpt(reply: &str) -> String {
    let reply = reply.trim();
    match reply.char_indices().nth(QUOTE_CHARS) {
        Some((end, _)) => format!("{}…", reply[..end].trim_end()),
        None => reply.to_owned(),
    }
}

/// A prompt with the quotes it answers ahead of it, each a block of its own with what the user
/// says about it under it, and with the comments on lines after it.
pub fn with_quotes(quotes: &[Quote], typed: &str) -> String {
    let mut out = String::new();
    for quote in quotes.iter().filter(|q| q.lines.is_none()) {
        out.push_str(QUOTE);
        for line in quote.text.lines() {
            out.push_str(if line.is_empty() { "\n>" } else { "\n> " });
            out.push_str(line);
        }
        out.push_str("\n\n");
        if !quote.comment.is_empty() {
            out.push_str(COMMENT);
            out.push_str(&quote.comment);
            out.push_str("\n\n");
        }
    }
    out.push_str(typed);
    out.truncate(out.trim_end().len());
    let about = remark::write(quotes);
    if !out.is_empty() && !about.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(&about);
    out
}

/// The quotes of a prompt, and its words: what [`with_quotes`] put together.
pub fn split_quotes(text: &str) -> (Vec<Quote>, &str) {
    let (mut quotes, mut rest) = (vec![], text);
    while let Some(after) = rest.strip_prefix(QUOTE).filter(|a| a.is_empty() || a.starts_with('\n')) {
        let (mut lines, mut tail) = (vec![], after.strip_prefix('\n').unwrap_or(after));
        while let Some(line) = tail.strip_prefix('>') {
            let (line, next) = line.split_once('\n').unwrap_or((line, ""));
            lines.push(line.strip_prefix(' ').unwrap_or(line));
            tail = next;
        }
        rest = tail.trim_start_matches('\n');
        let mut comment = "";
        if let Some(said) = rest.strip_prefix(COMMENT) {
            (comment, rest) = said.split_once("\n\n").unwrap_or((said, ""));
            rest = rest.trim_start_matches('\n');
        }
        quotes.push(Quote { text: lines.join("\n"), comment: comment.to_owned(), lines: None });
    }
    let (comments, words) = remark::split(rest);
    quotes.extend(comments);
    (quotes, words)
}

/// A prompt as a person reads it where there is only text: of what is about lines it says which
/// lines, and leaves them out.
pub fn readable(prompt: &str) -> Cow<'_, str> {
    let (comments, words) = remark::split(prompt);
    if comments.is_empty() {
        return prompt.into();
    }
    let said = comments.iter().filter_map(|q| {
        let lines = q.lines.as_ref()?.label();
        Some(if q.comment.is_empty() { lines } else { format!("{lines}: {}", q.comment) })
    });
    Some(words.to_owned()).filter(|w| !w.is_empty()).into_iter().chain(said).collect::<Vec<_>>().join("\n\n").into()
}

/// What a thread that begins with this prompt is about: what was typed, or else what is
/// commented on or quoted.
pub fn headline(prompt: &str) -> Cow<'_, str> {
    let (quotes, words) = split_quotes(prompt);
    match quotes.first().filter(|_| words.trim().is_empty()) {
        Some(Quote { lines: Some(lines), comment, .. }) if lines.on_page() && !comment.is_empty() => comment.clone().into(),
        Some(Quote { lines: Some(lines), .. }) if lines.in_terminal() || lines.on_page() => lines.label().into(),
        Some(Quote { lines: Some(lines), .. }) => format!("Review: {}", lines.label()).into(),
        Some(quote) => quote.label().to_owned().into(),
        None => words.into(),
    }
}

// ------------------------------------------------------------- where a quote was taken from

/// The letters and digits a reader sees of a text in Markdown. A reply and what was selected of it
/// have them in common: marks, link targets, the numbers of a list and the fences around code are
/// not in a selection.
pub fn bare(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut take = |s: &str| out.extend(s.chars().filter(|c| c.is_alphanumeric()));
    for line in text.lines() {
        let line = line.trim_start_matches([' ', '\t', '>']);
        if line.starts_with("```") || line.starts_with("~~~") {
            continue;
        }
        let mut rest = unlisted(line);
        while let Some((words, target)) = rest.split_once("](") {
            take(words);
            rest = target.split_once(')').map_or("", |(_, after)| after);
        }
        take(rest);
    }
    out
}

/// A line without the number or the checkbox that makes it an item of a list.
fn unlisted(line: &str) -> &str {
    let number = line.trim_start_matches(|c: char| c.is_ascii_digit());
    let item = number.strip_prefix(['.', ')']).filter(|_| number.len() < line.len()).or_else(|| line.strip_prefix(['-', '*', '+'])).and_then(|l| l.strip_prefix(' '));
    let Some(item) = item else { return line };
    let item = item.trim_start();
    ["[ ] ", "[x] ", "[X] "].iter().find_map(|b| item.strip_prefix(b)).unwrap_or(item)
}

/// The reply a quote was taken from: of those ahead of the message at `before`, the latest one
/// that says its words.
pub fn source_of(messages: &[Message], before: usize, quote: &str) -> Option<usize> {
    let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let (seen, all) = (bare(quote), plain(quote));
    messages[..before.min(messages.len())].iter().rposition(|m| match m {
        // Nothing but signs ("=>") is looked for as it stands.
        Message::Assistant { text, .. } if all.is_empty() => text.contains(quote.trim()),
        Message::Assistant { text, .. } => (!seen.is_empty() && bare(text).contains(&seen)) || plain(text).contains(&all),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FileChange, ProviderKind};

    fn user(text: &str, steer: bool) -> Message {
        Message::User { text: text.into(), attachments: vec![], at: None, steer }
    }

    fn reply(text: &str) -> Message {
        Message::Assistant { text: text.into(), at: None }
    }

    fn tool(name: &str, summary: &str) -> Message {
        Message::Tool { id: String::new(), name: name.into(), summary: summary.into(), output: None, is_error: false }
    }

    #[test]
    fn a_turn_ends_where_the_next_one_begins() {
        let msgs = [user("one", false), tool("Bash", "ls"), reply("done"), Message::Worked { secs: 4, stopped: false }, user("two", false), user("no, the other", true), reply("ok")];
        assert_eq!(turn_end(&msgs, 2), 4, "the reply's turn takes its Worked line along");
        assert_eq!(turn_end(&msgs, 0), 4, "from the prompt itself too");
        assert_eq!(turn_end(&msgs, 4), 7, "a steer is part of the turn it steered");
        assert_eq!(turn_end(&msgs, 6), 7);
        assert_eq!(turn_end(&msgs, 99), 7, "past the end is the end");
    }

    #[test]
    fn a_fork_carries_what_was_said() {
        let msgs = [
            user("Fix the login form\nand the test", false),
            Message::Thinking { text: "hm".into() },
            tool("Bash", "npm test"),
            tool("Read", "src/login.ts"),
            reply("Both fixed.\n\nThe test passes."),
            Message::Changes { files: vec![FileChange { path: "src/login.ts".into(), added: 3, removed: 1 }] },
            Message::Worked { secs: 9, stopped: false },
        ];
        let s = carry("Login", &msgs, &[], &[]);
        assert!(s.starts_with("This chat was forked from an earlier one (\"Login\")."), "{s}");
        // Word for word, lines kept; steps together on a line; thoughts and the clock left out.
        assert!(s.contains("\nUser: Fix the login form\nand the test\n"), "{s}");
        assert!(s.contains("\nSteps: Bash npm test; Read src/login.ts\n"), "{s}");
        assert!(s.contains("\nAssistant: Both fixed.\n\nThe test passes.\n"), "{s}");
        assert!(s.contains("\nFiles changed: src/login.ts\n") && !s.contains("hm") && !s.contains("left out"), "{s}");
        let order: Vec<usize> = ["User:", "Steps:", "Assistant:", "Files changed:"].iter().map(|k| s.find(k).unwrap()).collect();
        assert!(order.is_sorted(), "oldest first");
    }

    #[test]
    fn a_chat_that_went_back_is_told_what_was_said_up_to_there() {
        let msgs = [user("Fix the login form", false), reply("Fixed.")];
        let s = rewound(&msgs, &[], &[], true).unwrap();
        assert!(s.starts_with("This chat went back to an earlier point:") && s.contains("\nThe files were left as they are now"), "{s}");
        assert!(s.contains("\nUser: Fix the login form\n") && s.contains("\nAssistant: Fixed.\n"), "{s}");
        // With the files put back there is nothing to warn of; with nothing said, nothing to tell.
        assert!(!rewound(&msgs, &[], &[], false).unwrap().contains("The files were left"));
        assert_eq!(rewound(&[], &[], &[], true), None);
        // The summary a chat began with goes first.
        assert_eq!(join(Some("summary"), Some("said".into())).as_deref(), Some("summary\n---\nsaid"));
        assert_eq!(join(Some("summary"), None).as_deref(), Some("summary"));
        assert_eq!(join(None, Some("said".into())).as_deref(), Some("said"));
        assert_eq!(join(None, None), None);
    }

    #[test]
    fn a_fork_is_told_the_plan_that_was_proposed() {
        let step = |id: &str, name: &str| Message::Tool { id: id.into(), name: name.into(), summary: String::new(), output: None, is_error: false };
        let msgs = [user("Plan the sync", false), step("r1", "Read"), step("p1", "ExitPlanMode"), reply("The plan is with you.")];
        let plans = [Plan { id: "p1".into(), markdown: "# Sync\n\n1. Queue the edits.".into(), status: Default::default(), unfinished: false }];
        let s = carry("Sync", &msgs, &plans, &[]);
        assert!(s.contains("\nSteps: Read\n\nAssistant proposed this plan:\n# Sync\n\n1. Queue the edits.\n\nAssistant: The plan is with you.\n"), "{s}");
        // A plan step without its plan (an older build's state) is a step like any other.
        assert!(carry("Sync", &msgs, &[], &[]).contains("\nSteps: Read; ExitPlanMode\n"));
    }

    #[test]
    fn a_fork_is_told_what_the_user_answered() {
        let step = |id: &str, name: &str| Message::Tool { id: id.into(), name: name.into(), summary: "Which library?".into(), output: None, is_error: false };
        let msgs = [user("Export the notes", false), step("r1", "Read"), step("q1", "AskUserQuestion"), reply("dayjs it is.")];
        let answered = [Answered { id: "q1".into(), pairs: vec![("Which library?".into(), "dayjs".into()), ("Which outputs?".into(), "CSV, JSON".into())] }];
        let s = carry("Export", &msgs, &[], &answered);
        assert!(s.contains("\nSteps: Read Which library?\n\nAssistant asked, and the user answered:\n- Which library?\n  dayjs\n- Which outputs?\n  CSV, JSON\n\nAssistant: dayjs it is.\n"), "{s}");
        // A question that went without an answer is a step like any other.
        assert!(carry("Export", &msgs, &[], &[]).contains("\nSteps: Read Which library?; AskUserQuestion Which library?\n"));
    }

    #[test]
    fn a_thread_is_told_what_was_said_in_a_fork_of_it() {
        let msgs = [user("Try it with dayjs", false), reply("That works too.")];
        let s = merged("Export fork", &msgs, &[], &[], None);
        assert!(s.starts_with("A fork of this chat (\"Export fork\") was merged back into it."), "{s}");
        assert!(s.contains("\nUser: Try it with dayjs\n\nAssistant: That works too.\n") && !s.contains("folder"), "{s}");
        // Its files are elsewhere when it had a worktree of its own.
        assert!(merged("Export fork", &msgs, &[], &[], Some(std::path::Path::new("trees/export"))).contains("\nThe fork worked in another folder, trees/export: "));
    }

    #[test]
    fn a_long_chat_is_carried_from_its_end() {
        let long = "word ".repeat(1500); // 7500 characters: cut to 4000 a message
        let msgs: Vec<Message> = (0..12).flat_map(|i| [user(&format!("ask {i}"), false), reply(&format!("answer {i} {long}"))]).collect();
        let s = carry("Long", &msgs, &[], &[]);
        assert!(s.len() < CARRY + 6_000, "{}", s.len());
        assert!(s.contains("answer 11 word") && s.contains("ask 11") && !s.contains("ask 0\n"), "the end is kept, the start goes");
        assert!(s.contains("earlier parts left out)") && s.contains("[…]"), "and it says what is missing");
        // One message alone over the budget still goes along, cut.
        let one = carry("One", &[reply(&"x".repeat(30_000))], &[], &[]);
        assert!(one.contains("Assistant: xxx") && one.len() < 5_000);
    }

    #[test]
    fn a_prompt_with_comments_can_be_read_and_names_its_thread() {
        let file = crate::diff::FileDiff::whole("/p/src/queue.ts".into(), "one\ntwo\nthree");
        let comments = [remark::on_file("src/queue.ts", &file, 1, 2, "Why two?"), remark::on_file("src/queue.ts", &file, 3, 3, "Name it.")];
        let sent = with_quotes(&comments, "Look at these.");
        assert_eq!(readable(&sent), "Look at these.\n\nqueue.ts L1 to L2: Why two?\n\nqueue.ts L3: Name it.");
        assert_eq!((readable("Just words."), headline(&sent)), ("Just words.".into(), "Look at these.".into()));
        assert_eq!(headline(&with_quotes(&comments, "")), "Review: queue.ts L1 to L2");
        assert_eq!(headline(&with_quotes(&["the plan".into()], "")), "the plan");
        let excerpt = with_quotes(&[remark::on_terminal("Terminal 1", "1 failed", (7, 7))], "");
        assert_eq!((headline(&excerpt), readable(&excerpt)), ("Terminal 1 line 7".into(), "Terminal 1 line 7".into()));
        assert!(compact(&Thread { messages: vec![user(&sent, false)].into(), ..Thread::new("t".into(), "p".into(), crate::model::ProviderKind::Claude, "T".into(), 0) }).contains("- Asked: Look at these. queue.ts L1 to L2: Why two? queue.ts L3: Name it.\n"));
    }

    #[test]
    fn quotes_go_ahead_of_the_prompt_and_come_back_out() {
        let quotes: Vec<Quote> = vec!["first line\n\nthird line".into(), "another".into()];
        let sent = with_quotes(&quotes, "what about this?");
        assert_eq!(sent, "> Assistant quote:\n> first line\n>\n> third line\n\n> Assistant quote:\n> another\n\nwhat about this?");
        assert_eq!(split_quotes(&sent), (quotes.clone(), "what about this?"));
        // A quote sent with no words of one's own, and a prompt with no quote.
        assert_eq!(with_quotes(&quotes[1..], ""), "> Assistant quote:\n> another");
        assert_eq!(split_quotes("> Assistant quote:\n> another"), (vec!["another".into()], ""));
        assert_eq!(split_quotes("plain\n> not a quote of ours"), (vec![], "plain\n> not a quote of ours"));
        assert_eq!(split_quotes("> Assistant quote: said inline"), (vec![], "> Assistant quote: said inline"));
        assert_eq!(with_quotes(&[], "plain"), "plain");
    }

    #[test]
    fn what_is_said_about_a_quote_stands_under_it() {
        let mut quotes: Vec<Quote> = vec!["Use a mutex.".into(), "Or a channel.".into()];
        quotes[0].say("  Why?\n\n\nIt is one thread.  \n");
        assert_eq!(quotes[0].comment, "Why?\nIt is one thread.", "an empty line would end it");
        assert_eq!((quotes[0].label(), quotes[1].label()), ("Why?\nIt is one thread.", "Or a channel."));
        let sent = with_quotes(&quotes, "Tell me.\n\nPlease.");
        assert_eq!(sent, "> Assistant quote:\n> Use a mutex.\n\nComment: Why?\nIt is one thread.\n\n> Assistant quote:\n> Or a channel.\n\nTell me.\n\nPlease.");
        assert_eq!(split_quotes(&sent), (quotes.clone(), "Tell me.\n\nPlease."));
        // With nothing typed after it.
        let alone = with_quotes(&quotes[..1], "");
        assert_eq!(split_quotes(&alone), (quotes[..1].to_vec(), ""));
        quotes[0].say(" \n ");
        assert_eq!(quotes[0], "Use a mutex.".into(), "taken back");
    }

    #[test]
    fn the_state_file_keeps_a_quote_as_text() {
        let plain: Quote = "Use a mutex.".into();
        assert_eq!(serde_json::to_string(&plain).unwrap(), "\"Use a mutex.\"", "as before there were comments");
        let said = Quote { text: "Use a mutex.\n\nOr two.".into(), comment: "Why?".into(), lines: None };
        let kept = serde_json::to_string(&said).unwrap();
        assert_eq!(kept, "\"Use a mutex.\\n\\nOr two.\\n\\nComment: Why?\"");
        assert_eq!(serde_json::from_str::<Quote>(&kept).unwrap(), said);
    }

    #[test]
    fn a_quote_leads_back_to_the_reply_it_was_taken_from() {
        let all = [
            user("how?", false),
            reply("## Two ways\n\n1. Use a **mutex**, see [the docs](https://example.com/mutex).\n2. Or a `channel`.\n\n```rust\nlet a = b => c;\n```"),
            user("and then?", false),
            reply("- [x] Use a mutex\n- [ ] Test it"),
            user("> Assistant quote:\n> Use a mutex", false),
        ];
        // As it was drawn: no marks, no numbers, no link targets.
        assert_eq!(source_of(&all, 5, "Use a mutex, see the docs.\nOr a channel."), Some(1));
        assert_eq!(source_of(&all, 5, "Or a channel.\n\nlet a = b => c;"), Some(1), "over a fence");
        assert_eq!(source_of(&all, 5, "Use a mutex\nTest it"), Some(3));
        // "Reply" quotes the start of a reply as it was written.
        let Message::Assistant { text, .. } = &all[1] else { unreachable!() };
        assert_eq!(source_of(&all, 5, &excerpt(text)), Some(1));
        // The nearest one ahead of the message that quotes it.
        assert_eq!(source_of(&all, 5, "Use a mutex"), Some(3));
        assert_eq!(source_of(&all, 3, "Use a mutex"), Some(1));
        assert_eq!(source_of(&all, 1, "Use a mutex"), None);
        assert_eq!(source_of(&all, 99, "Use a semaphore"), None, "gone, or never said");
        assert_eq!(source_of(&all, 99, "how?"), None, "the user said it");
        assert_eq!(source_of(&all, 99, "=>"), Some(1), "signs alone are looked for as they are");
        assert_eq!(bare("> 12) one ](x\n3.5 two"), "one35two");
    }

    #[test]
    fn a_quote_of_a_reply_is_its_start() {
        assert_eq!(excerpt("  short one \n"), "short one");
        let long = "é".repeat(QUOTE_CHARS + 50);
        let cut = excerpt(&long);
        assert_eq!(cut.chars().count(), QUOTE_CHARS + 1, "characters, not bytes, and an ellipsis");
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn compacts() {
        let mut t = Thread::new("t".into(), "p".into(), ProviderKind::Claude, "Fix bug".into(), 0);
        t.messages.push(Message::User { text: "fix\nthe bug".into(), attachments: vec![], at: None, steer: false });
        t.messages.push(Message::Assistant { text: "first".into(), at: None });
        t.messages.push(Message::Assistant { text: "done".into(), at: None });
        t.messages.push(Message::Changes { files: vec![FileChange { path: "a.rs".into(), added: 1, removed: 0 }] });
        let s = compact(&t);
        assert!(s.contains("Asked: fix the bug") && s.contains("Result: done") && !s.contains("first"));
        assert!(s.contains("Files changed: a.rs"));
    }
}
