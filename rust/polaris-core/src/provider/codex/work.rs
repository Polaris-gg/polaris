//! The commands that Codex has running. One that still runs when its turn is over is work in the
//! background (`crate::background`): Codex tells when it ends, but does not go on with that by
//! itself. It is told so, as the prompt of a turn that nobody asked for (`CodexAdapterV2.ts` in
//! the Electron app).

use super::items::script;
use crate::background::{Kind, Outcome, Report, Work};
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Commands {
    running: Vec<Running>,
    /// Those that ended after their turn, each with what Codex is told of it.
    ended: Vec<(Report, String)>,
}

struct Running {
    /// The step that it is.
    item: String,
    /// The thread whose turn started it: the agent's own, or a subagent's.
    thread: String,
    /// Codex's name for the process. It leaves that out for a command that needed leave.
    process: Option<String>,
    line: String,
    stands: Stands,
    /// Codex itself pressed Ctrl+C in it, in the turn that runs.
    broken_off: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stands {
    /// Its turn runs.
    Inside,
    /// Its turn is over, and it goes on.
    Beyond,
    /// Its turn was stopped, or failed: it is to end as well.
    Unwanted,
    /// Codex was asked to end it.
    Ending,
}

impl Commands {
    /// Takes in what Codex tells of `thread`. `own`: the agent's own one. Only that hears how its
    /// commands ended.
    pub(super) fn note(&mut self, method: &str, p: &Value, thread: &str, own: &str) {
        if method == "item/commandExecution/terminalInteraction" {
            let broken_off = p["stdin"].as_str().is_some_and(|keys| keys.contains('\u{3}'));
            for command in self.running.iter_mut().filter(|c| broken_off && p["itemId"] == *c.item) {
                command.broken_off = true;
            }
            return;
        }
        let item = &p["item"];
        let Some(id) = item["id"].as_str().filter(|_| item["type"] == "commandExecution") else { return };
        let known = self.running.iter().position(|c| c.item == id);
        match (method, known) {
            ("item/started", _) => {
                let process = item["processId"].as_str().map(str::to_owned);
                match known {
                    Some(at) => self.running[at].process = process.or(self.running[at].process.take()),
                    None => self.running.push(Running {
                        item: id.to_owned(),
                        thread: thread.to_owned(),
                        process,
                        line: item["command"].as_str().unwrap_or_default().to_owned(),
                        stands: Stands::Inside,
                        broken_off: false,
                    }),
                }
            }
            ("item/completed", Some(at)) => {
                let command = self.running.remove(at);
                if command.stands == Stands::Beyond && command.thread == own && !command.broken_off {
                    self.ended.push((report(item), told(item)));
                }
            }
            _ => {}
        }
    }

    /// The turn of `thread` is over. What it left running goes on if it ended `well`.
    pub(super) fn turn_over(&mut self, thread: &str, well: bool) {
        for command in self.running.iter_mut().filter(|c| c.thread == thread) {
            command.broken_off = false;
            if command.stands == Stands::Inside {
                command.stands = if well { Stands::Beyond } else { Stands::Unwanted };
            }
        }
    }

    pub(super) fn work(&self) -> impl Iterator<Item = Work> {
        let beyond = self.running.iter().filter(|c| c.stands == Stands::Beyond);
        beyond.map(|c| Work { id: c.process.as_ref().unwrap_or(&c.item).clone(), kind: Kind::Command, about: script(&c.line), call: None })
    }

    /// Some ended that Codex was not told of yet.
    pub(super) fn any_ended(&self) -> bool {
        !self.ended.is_empty()
    }

    /// Those, and the words that tell Codex.
    pub(super) fn ended(&mut self) -> (Vec<Report>, String) {
        let (reports, words): (Vec<_>, Vec<_>) = std::mem::take(&mut self.ended).into_iter().unzip();
        (reports, words.join("\n\n"))
    }

    /// What Codex is to be asked to end, once each.
    pub(super) fn unwanted(&mut self) -> Vec<Value> {
        let unwanted = self.running.iter_mut().filter(|c| c.stands == Stands::Unwanted);
        unwanted
            .filter_map(|c| {
                c.stands = Stands::Ending;
                Some(json!({"threadId": c.thread, "processId": c.process.as_ref()?}))
            })
            .collect()
    }

    /// All that runs: the thread of each, and the process as far as it is known.
    pub(super) fn all(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        self.running.iter().map(|c| (c.thread.as_str(), c.process.as_deref()))
    }
}

fn report(item: &Value) -> Report {
    let code = item["exitCode"].as_i64();
    let outcome = match code {
        Some(0) => Outcome::Completed,
        Some(_) => Outcome::Failed,
        None => Outcome::Unknown,
    };
    Report { kind: Kind::Command, about: script(item["command"].as_str().unwrap_or_default()), outcome, code }
}

/// So much of a command, and of the end of what it wrote, Codex is told.
const LINE: usize = 200;
const TAIL: usize = 1000;

/// What Codex is told of a command that ended (`codexBackgroundCommandDetail`).
fn told(item: &Value) -> String {
    let code = item["exitCode"].as_i64().map(|code| format!(" (exit {code})")).unwrap_or_default();
    let line = item["command"].as_str().unwrap_or_default();
    let line = match line.char_indices().nth(LINE) {
        Some((at, _)) => format!("{}...", &line[..at]),
        None => line.to_owned(),
    };
    let mut words = format!("Background command completed{code}: {line}");
    let output = item["aggregatedOutput"].as_str().unwrap_or_default().trim_end();
    if !output.is_empty() {
        let tail = last(output, TAIL);
        words.push_str(&format!("\n\nOutput tail:\n{}{tail}", if tail.len() < output.len() { "..." } else { "" }));
    }
    words
}

/// The last `max` characters of a text, one at least.
pub(super) fn last(text: &str, max: usize) -> &str {
    let from = text.char_indices().rev().nth(max.saturating_sub(1)).map_or(0, |(at, _)| at);
    &text[from..]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, process: Option<&str>, more: Value) -> Value {
        let mut item = json!({"type": "commandExecution", "id": id, "processId": process, "command": "/bin/bash -lc 'npm run dev'", "status": "inProgress"});
        item.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap_or_default());
        json!({"item": item})
    }

    fn ended(id: &str, code: i64) -> Value {
        item(id, None, json!({"status": "completed", "exitCode": code, "aggregatedOutput": "ready\n"}))
    }

    #[test]
    fn a_command_that_outlives_its_turn_goes_on_and_codex_hears_how_it_ends() {
        let mut all = Commands::default();
        all.note("item/started", &item("c1", Some("417"), json!({})), "t", "t");
        all.note("item/started", &item("c2", None, json!({})), "t", "t");
        assert_eq!(all.work().count(), 0, "it may end with the turn yet");
        all.note("item/completed", &ended("c2", 0), "t", "t");
        assert!(!all.any_ended(), "in its turn Codex sees that itself");
        all.turn_over("t", true);
        assert_eq!(all.work().collect::<Vec<_>>(), [Work { id: "417".into(), kind: Kind::Command, about: "npm run dev".into(), call: None }]);
        // Another turn leaves it alone, whatever becomes of that.
        all.turn_over("t", false);
        assert!(all.work().count() == 1 && all.unwanted().is_empty());
        all.note("item/completed", &ended("c1", 1), "t", "t");
        assert!(all.any_ended() && all.work().count() == 0);
        let (reports, words) = all.ended();
        assert_eq!(reports, [Report { kind: Kind::Command, about: "npm run dev".into(), outcome: Outcome::Failed, code: Some(1) }]);
        assert_eq!(words, "Background command completed (exit 1): /bin/bash -lc 'npm run dev'\n\nOutput tail:\nready");
        assert!(!all.any_ended() && all.all().count() == 0);
    }

    #[test]
    fn what_a_stopped_turn_ran_is_to_end() {
        let mut all = Commands::default();
        all.note("item/started", &item("c1", Some("417"), json!({})), "t", "t");
        // One that needed leave has no process as far as anybody knows.
        all.note("item/started", &item("c2", None, json!({})), "t", "t");
        all.note("item/started", &item("c3", Some("418"), json!({})), "helper", "t");
        all.turn_over("t", false);
        assert_eq!(all.unwanted(), [json!({"threadId": "t", "processId": "417"})]);
        assert!(all.unwanted().is_empty() && all.work().count() == 0);
        assert_eq!(all.all().collect::<Vec<_>>(), [("t", Some("417")), ("t", None), ("helper", Some("418"))]);
        all.note("item/completed", &ended("c1", -1), "t", "t");
        assert!(!all.any_ended(), "that is no news");
        // A subagent's goes on like the agent's own, but it is none of the agent's concern.
        all.turn_over("helper", true);
        assert_eq!(all.work().count(), 1);
        all.note("item/completed", &ended("c3", 0), "helper", "t");
        assert!(!all.any_ended() && all.work().count() == 0);
    }

    #[test]
    fn what_codex_broke_off_itself_is_no_news_to_it() {
        let mut all = Commands::default();
        let presses = |keys: &str| json!({"itemId": "c1", "processId": "417", "stdin": keys});
        all.note("item/started", &item("c1", Some("417"), json!({})), "t", "t");
        all.turn_over("t", true);
        // It only looks what there is to read.
        all.note("item/commandExecution/terminalInteraction", &presses(""), "t", "t");
        all.turn_over("t", true);
        all.note("item/commandExecution/terminalInteraction", &presses("\u{3}"), "t", "t");
        all.note("item/completed", &ended("c1", 130), "t", "t");
        assert!(!all.any_ended());
        // One that did not end of it goes on, and its end is news in a later turn.
        all.note("item/started", &item("c1", Some("419"), json!({})), "t", "t");
        all.note("item/commandExecution/terminalInteraction", &presses("\u{3}"), "t", "t");
        all.turn_over("t", true);
        all.note("item/completed", &ended("c1", 0), "t", "t");
        assert!(all.any_ended());
    }

    /// The Electron app's own cases.
    #[test]
    fn codex_is_told_what_a_command_was_and_what_it_wrote_last() {
        let item = |command: &str, code: Option<i64>, output: Option<&str>| json!({"command": command, "exitCode": code, "aggregatedOutput": output});
        assert_eq!(told(&item("npm run build", Some(0), Some("built\n"))), "Background command completed (exit 0): npm run build\n\nOutput tail:\nbuilt");
        assert_eq!(told(&item("sleep 5", None, None)), "Background command completed: sleep 5");
        let (long, wrote) = ("x".repeat(201), "ü".repeat(1001));
        let words = told(&item(&long, Some(2), Some(&wrote)));
        assert_eq!(words, format!("Background command completed (exit 2): {}...\n\nOutput tail:\n...{}", "x".repeat(200), "ü".repeat(1000)));
        assert_eq!((last("größe", 3), last("ab", 3), last("", 3)), ("öße", "ab", ""));
    }
}
