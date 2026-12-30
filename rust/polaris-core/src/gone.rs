//! "While you were gone": what came of a thread's work while nobody looked, told from its
//! messages. No model is asked.

use crate::background;
use crate::model::{FileChange, Message};

/// What went on in a part of a thread.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gone {
    /// The files its turns changed, each once, the one with the most changed lines first.
    pub files: Vec<FileChange>,
    /// When the turn began that changed them, if one did and its time was kept.
    pub turn: Option<u64>,
    /// How many turns ended, and how long they took.
    pub turns: usize,
    pub secs: u64,
    /// The steps that failed and were not made good afterwards, by their places.
    pub failed: Vec<usize>,
}

/// Where what is new to the user begins: behind the messages they had on screen, or, where that is
/// not known, with the last turn.
pub fn from(messages: &[Message], seen: Option<usize>) -> usize {
    seen.filter(|n| *n <= messages.len()).unwrap_or_else(|| messages.iter().rposition(Message::starts_turn).unwrap_or(0))
}

/// What went on from the message at `from` on.
pub fn since(messages: &[Message], from: usize) -> Gone {
    let (mut gone, mut changed) = (Gone::default(), 0);
    for (at, m) in messages.iter().enumerate().skip(from) {
        match m {
            Message::Worked { secs, .. } => (gone.turns, gone.secs) = (gone.turns + 1, gone.secs + secs),
            Message::Changes { files } if !files.is_empty() => {
                changed += 1;
                gone.turn = messages[..at].iter().rfind(|m| m.starts_turn()).and_then(Message::began);
                for file in files {
                    match gone.files.iter_mut().find(|known| known.path == file.path) {
                        Some(known) => (known.added, known.removed) = (known.added + file.added, known.removed + file.removed),
                        None => gone.files.push(file.clone()),
                    }
                }
            }
            Message::Tool { name, summary, output: Some(output), is_error, .. } if !looks(name) => {
                // Tried again, only the last try counts.
                let what = deed(name, summary);
                gone.failed.retain(|k| !matches!(&messages[*k], Message::Tool { name, summary, .. } if deed(name, summary) == what));
                // News from the background says it in its summary.
                if *is_error && (background::is(m) || !silent(output)) {
                    gone.failed.push(at);
                }
            }
            _ => {}
        }
    }
    if changed > 1 {
        gone.turn = None;
    }
    gone.files.sort_by_key(|f| std::cmp::Reverse(f.added + f.removed));
    gone
}

/// Tools that only look around, or talk to the user: that one of these found nothing is no news.
fn looks(name: &str) -> bool {
    const LOOK: [&str; 16] =
        ["read", "notebookread", "view", "grep", "glob", "ls", "search", "toolsearch", "webfetch", "websearch", "web_search", "todowrite", "exitplanmode", "askuserquestion", "bashoutput", "taskoutput"];
    LOOK.contains(&name.to_ascii_lowercase().as_str())
}

/// What a step was to do, to know another try at it by: a command by its program and the word
/// after it (`cd app && npm test -- sync` is "npm test"), news from the background by the name of
/// what ended, any other by all it says.
fn deed(name: &str, summary: &str) -> (bool, String) {
    let command = matches!(name.to_ascii_lowercase().as_str(), "bash" | "shell" | "exec" | "command" | "commandexecution" | "local_shell");
    if !command {
        let named = (name == background::NAME).then(|| summary.rfind('"')).flatten();
        return (false, named.map_or(summary, |end| &summary[..end]).trim().to_owned());
    }
    let mut parts = summary.split(['\n', ';', '|', '&']).map(str::trim).filter(|part| !part.is_empty());
    let first = parts.clone().next().unwrap_or_default();
    let does = parts.find(|part| !matches!(part.split_whitespace().next(), Some("cd" | "export" | "set" | "source" | "."))).unwrap_or(first);
    // `CI=1 npm test` is still that.
    let words = does.split_whitespace().skip_while(|word| word.split_once('=').is_some_and(|(name, _)| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')));
    (true, words.take(2).collect::<Vec<_>>().join(" "))
}

/// A command that said nothing but its code: that is how `grep`, `diff` and `test` say no.
fn silent(output: &str) -> bool {
    let said = output.trim().to_ascii_lowercase();
    said.is_empty() || said.strip_prefix("exit code").is_some_and(|code| code.trim_matches([':', ' ']) == "1")
}

/// The question that the end of a reply puts to the user: "Shall I update the docs, too?"
pub fn question(reply: &str) -> Option<&str> {
    const MARKS: [char; 8] = ['*', '_', '`', '"', '”', '’', ')', ' '];
    let line = reply.trim_end().lines().next_back()?.trim().trim_end_matches(MARKS);
    let said = line.strip_suffix(['?', '？'])?;
    let start = [". ", "! ", "? ", ": ", "。", "！", "？"].iter().filter_map(|end| said.rfind(end).map(|at| at + end.len())).max().unwrap_or(0);
    let asks = line[start..].trim_start_matches(['*', '_', '#', '>', '-', '`', ' ']);
    asks.chars().any(char::is_alphabetic).then_some(asks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt(at: u64) -> Message {
        Message::User { text: "go on".into(), attachments: vec![], at: Some(at), steer: false }
    }

    fn step(name: &str, summary: &str, output: Option<&str>, is_error: bool) -> Message {
        Message::Tool { id: "t".into(), name: name.into(), summary: summary.into(), output: output.map(str::to_owned), is_error }
    }

    fn ran(command: &str) -> Message {
        step("Bash", command, Some("ok"), false)
    }

    fn broke(command: &str) -> Message {
        step("Bash", command, Some("Exit code 1\n2 tests failed"), true)
    }

    fn changes(files: &[(&str, usize, usize)]) -> Message {
        Message::Changes { files: files.iter().map(|(path, added, removed)| FileChange { path: (*path).into(), added: *added, removed: *removed }).collect() }
    }

    #[test]
    fn what_is_new_begins_behind_what_was_seen() {
        let talk = [prompt(1), ran("ls"), prompt(2), ran("npm test")];
        assert_eq!(from(&talk, Some(1)), 1);
        assert_eq!(from(&talk, Some(4)), 4, "all of it was");
        assert_eq!(from(&talk, None), 2, "not kept: the last turn");
        assert_eq!(from(&talk, Some(9)), 2, "it was longer once, before the user went back in it");
        assert_eq!(from(&[], None), 0);
    }

    #[test]
    fn files_of_several_turns_are_told_once() {
        let worked = |secs| Message::Worked { secs, stopped: false };
        let talk = [prompt(10), changes(&[("a.ts", 2, 1), ("b.ts", 9, 0)]), worked(60), prompt(20), changes(&[("a.ts", 20, 3)]), worked(5), prompt(30), changes(&[])];
        let all = since(&talk, 0);
        assert_eq!(all.files.iter().map(|f| (f.path.as_str(), f.added, f.removed)).collect::<Vec<_>>(), [("a.ts", 22, 4), ("b.ts", 9, 0)]);
        assert_eq!((all.turns, all.secs, all.turn), (2, 65, None), "no one turn has all of them");
        let last = since(&talk, 3);
        assert_eq!((last.files.len(), last.turns, last.turn), (1, 1, Some(20)));
        // Seen from the middle of a turn: its files come at its end.
        assert_eq!(since(&talk, 1).turn, None);
        assert_eq!(since(&talk[..3], 1).turn, Some(10));
        assert_eq!(since(&talk, 8), Gone::default());
    }

    #[test]
    fn what_failed_counts_until_it_goes_well() {
        let failed = |talk: &[Message]| since(talk, 0).failed;
        assert_eq!(failed(&[broke("npm test"), step("Edit", "a.ts", Some(""), false), ran("npm test")]), [0; 0], "made good");
        assert_eq!(failed(&[broke("cd app && npm test"), ran("CI=1 npm test -- sync | tail -5")]), [0; 0], "said another way");
        assert_eq!(failed(&[broke("npm test"), ran("npm run build"), broke("npm test")]), [2], "once, where it failed last");
        assert_eq!(failed(&[broke("npm test"), broke("cargo test")]), [0, 1]);
        assert_eq!(failed(&[ran("npm test"), broke("npm test")]), [1]);
        // A file that could not be changed, and then could.
        let edit = |is_error| step("Edit", "src/a.ts", Some(if is_error { "String not found" } else { "" }), is_error);
        assert_eq!(failed(&[edit(true)]), [0]);
        assert_eq!(failed(&[edit(true), edit(false)]), [0; 0]);
        // Nothing was found, or it still runs: that is no failure.
        assert_eq!(failed(&[step("Bash", "grep -rn foo src", Some("Exit code 1"), true), step("Bash", "test -f x", Some(""), true), step("Grep", "foo", Some("bad pattern"), true)]), [0; 0]);
        assert_eq!(failed(&[step("Bash", "npm test", None, false)]), [0; 0]);
        assert_eq!(failed(&[step("Bash", "make", Some("Exit code 2"), true)]), [0], "but this is");
        // News from the background has no output, and says all in its summary.
        let ended = |about: &str, outcome, code| background::notice(&[], &[background::Report { kind: background::Kind::Command, about: about.into(), outcome, code }], 9);
        let (bad, good) = (|about| ended(about, background::Outcome::Failed, Some(2)), |about| ended(about, background::Outcome::Completed, Some(0)));
        assert_eq!(failed(&[ran("npm run build"), bad("Build"), good("Docs")]), [1]);
        assert_eq!(failed(&[bad("Build"), good("Build")]), [0; 0]);
    }

    #[test]
    fn a_command_is_known_by_what_it_runs() {
        let does = |command: &str| deed("Bash", command).1;
        assert_eq!(does("cd app && npm test -- sync 2>&1 | tail -5"), "npm test");
        assert_eq!(does("export A=1; source env.sh; cargo test -p core"), "cargo test");
        assert_eq!(does("RUST_LOG=debug cargo test"), "cargo test");
        assert_eq!(does("cd app"), "cd app", "there is nothing else");
        assert_eq!(does(""), "");
        assert_ne!(deed("Edit", "make"), deed("Bash", "make"));
    }

    #[test]
    fn a_reply_can_end_on_a_question() {
        assert_eq!(question("All done.\n\nI left the docs as they are. Should I update them, too?"), Some("Should I update them, too?"));
        assert_eq!(question("**Which one do you want: the queue or the lock?**\n"), Some("the queue or the lock?"));
        assert_eq!(question("- Shall I go on?"), Some("Shall I go on?"));
        assert_eq!(question("Soll ich weitermachen? (Es dauert.)"), None, "it does not end on it");
        assert_eq!(question("Why did it fail? The port was in use."), None);
        assert_eq!(question("全部完成。要更新文档吗？"), Some("要更新文档吗？"));
        assert_eq!(question("```\nx ? y\n```"), None);
        assert_eq!(question("?"), None);
        assert_eq!(question(""), None);
    }
}
