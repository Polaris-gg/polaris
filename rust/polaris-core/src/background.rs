//! Work of an agent that goes on after its turn: a dev server, a long build, a watcher, a
//! subagent in the background. The agent's program stays for it (`TurnRequest::next`), a strip
//! over the composer tells of it, and when some of it ends, the agent goes on by itself: a turn
//! that no prompt began (`orchestrationV2PendingBackgroundWork.ts`, `Notification.ts` and
//! `RestartBackgroundNote.ts` in the Electron app).
//!
//! Such a turn begins with a line that says what the agent heard. The line is kept as a step of
//! the thread, "Background": Polaris from before there was such a line shows it as one.

use crate::model::Message;
use crate::unseen::line;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Subagent,
    Command,
    /// It watches something, and tells the agent whenever there is news.
    Monitor,
    Other,
}

impl Kind {
    const ALL: [Kind; 4] = [Kind::Subagent, Kind::Command, Kind::Monitor, Kind::Other];

    fn one(self) -> &'static str {
        match self {
            Kind::Subagent => "subagent",
            Kind::Command => "command",
            Kind::Monitor => "monitor",
            Kind::Other => "background task",
        }
    }

    /// What the agent itself calls it, in what it is told of work that is lost.
    fn plain(self) -> &'static str {
        match self {
            Kind::Command => "shell",
            Kind::Other => "task",
            _ => self.one(),
        }
    }
}

/// Something an agent has going in the background.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Work {
    /// The agent's own name for it.
    pub id: String,
    pub kind: Kind,
    /// What it is about: a command's description, a subagent's title. May be empty.
    pub about: String,
    /// What its row goes by, where it is a subagent (`Thread::sub_named`).
    pub call: Option<String>,
}

/// The agent waits for some of it, and is not done before. A command such as a dev server can
/// run for hours, and nobody waits for that (`backgroundWorkHoldsCompletion`).
pub fn awaited(work: &[Work]) -> bool {
    work.iter().any(|w| w.kind != Kind::Command)
}

/// What the strip over the composer says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Strip {
    pub title: String,
    /// Each piece of work, and what its row goes by where it is a subagent.
    pub items: Vec<(String, Option<String>)>,
}

/// The words of the strip (`presentPendingBackgroundWork`). `None`: nothing goes on.
pub fn strip(work: &[Work]) -> Option<Strip> {
    let mut work: Vec<&Work> = work.iter().collect();
    work.sort_by_key(|w| w.kind);
    let waits = work.iter().any(|w| w.kind != Kind::Command);
    let title = match work[..] {
        [] => return None,
        [only] => match (only.about.trim(), waits) {
            ("", true) => format!("Waiting on a {}", only.kind.one()),
            ("", false) => format!("Running a {}", only.kind.one()),
            (about, true) => format!("Waiting on {} {}", only.kind.one(), line(about, 160)),
            (about, false) => format!("Running: {}", line(about, 160)),
        },
        _ => {
            let counts = Kind::ALL.map(|kind| (work.iter().filter(|w| w.kind == kind).count(), kind.one()));
            let groups: Vec<String> = counts.iter().filter(|(n, _)| *n > 0).map(|(n, one)| format!("{n} {one}{}", if *n == 1 { "" } else { "s" })).collect();
            format!("{} {}", if waits { "Waiting on" } else { "Running" }, listed(&groups))
        }
    };
    let items = work.iter().map(|w| (Some(line(&w.about, 160)).filter(|about| !about.is_empty()).unwrap_or_else(|| w.kind.one().to_owned()), w.call.clone())).collect();
    Some(Strip { title, items })
}

/// "a", "a and b", "a, b and c".
fn listed(all: &[String]) -> String {
    match all {
        [] => String::new(),
        [only] => only.clone(),
        [before @ .., last] => format!("{} and {last}", before.join(", ")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Failed,
    Stopped,
    /// It goes on, and had something to tell.
    Updated,
    Unknown,
}

/// What an agent heard of its work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub kind: Kind,
    pub about: String,
    pub outcome: Outcome,
    /// How a command ended.
    pub code: Option<i64>,
}

/// So much of what a piece of work is about stands in the line.
const ABOUT: usize = 80;

impl Report {
    /// `Command "Dev server"`, or `command` in the middle of a sentence.
    fn name(&self, first: bool) -> String {
        let one = self.kind.one();
        let one = if first { format!("{}{}", one[..1].to_uppercase(), &one[1..]) } else { one.to_owned() };
        match line(self.about.trim().lines().next().unwrap_or_default(), ABOUT) {
            about if about.is_empty() => one,
            about => format!("{one} \"{about}\""),
        }
    }

    fn exit(&self) -> String {
        self.code.filter(|_| self.kind == Kind::Command).map(|code| format!(" (exit {code})")).unwrap_or_default()
    }
}

/// What the line says (`backgroundWorkNotification`), and whether something failed. An agent that
/// goes on without a word of why had something going, and heard of that.
fn said(reports: &[Report]) -> (String, bool) {
    let outcome = |outcome| reports.iter().any(|r| r.outcome == outcome);
    let failed = outcome(Outcome::Failed);
    let words = match reports {
        [] => "Background task updated".to_owned(),
        [only] => {
            let verb = match only.outcome {
                Outcome::Failed => "failed",
                Outcome::Stopped => "was stopped",
                Outcome::Updated if only.kind == Kind::Monitor => "reported new output",
                Outcome::Updated => "updated",
                Outcome::Completed | Outcome::Unknown => "finished",
            };
            format!("{} {verb}{}", only.name(true), only.exit())
        }
        [first, rest @ ..] => {
            let verb = match () {
                () if failed => "failed",
                () if outcome(Outcome::Stopped) => "were stopped",
                () if outcome(Outcome::Updated) => "updated",
                () => "finished",
            };
            if reports.len() > 3 || reports.iter().all(|r| r.about.trim().is_empty()) {
                let kind = if rest.iter().all(|r| r.kind == first.kind) { first.kind } else { Kind::Other };
                format!("{} {}s {verb}", reports.len(), kind.one())
            } else {
                let names: Vec<String> = reports.iter().enumerate().map(|(i, r)| r.name(i == 0) + &r.exit()).collect();
                format!("{} {verb}", listed(&names))
            }
        }
    };
    (words, failed)
}

/// The name of the step that the line is kept as.
pub(crate) const NAME: &str = "Background";
/// What its id begins with: a tool of an agent may have that name too. The kind of the work and
/// the time follow.
const ID: &str = "polaris-wake-";

/// The line that begins a turn at `now` in which the agent goes on because of `reports`.
/// `messages`: those of the thread so far. No two turns of a thread begin at the same time, as
/// what is kept of each goes by that.
pub fn notice(messages: &[Message], reports: &[Report], now: u64) -> Message {
    let last = messages.iter().rev().find_map(Message::began);
    let at = last.map_or(now, |last| now.max(last + 1));
    let kind = match reports {
        [first, rest @ ..] if rest.iter().all(|r| r.kind == first.kind) => first.kind,
        _ => Kind::Other,
    };
    let (summary, is_error) = said(reports);
    Message::Tool { id: format!("{ID}{}-{at}", kind.plain()), name: NAME.to_owned(), summary, output: Some(String::new()), is_error }
}

/// `m` is such a line, and no step.
pub fn is(m: &Message) -> bool {
    at(m).is_some()
}

/// When the turn began that such a line begins.
pub fn at(m: &Message) -> Option<u64> {
    parts(m).map(|(_, at)| at)
}

/// What kind of work the line tells of.
pub fn kind(m: &Message) -> Kind {
    parts(m).map_or(Kind::Other, |(kind, _)| kind)
}

fn parts(m: &Message) -> Option<(Kind, u64)> {
    let Message::Tool { id, name, .. } = m else { return None };
    let (kind, at) = id.strip_prefix(ID).filter(|_| name == NAME)?.rsplit_once('-')?;
    Some((Kind::ALL.into_iter().find(|k| k.plain() == kind).unwrap_or(Kind::Other), at.parse().ok()?))
}

/// The latest turn of a thread was begun by the agent itself.
pub fn woke(messages: &[Message]) -> bool {
    messages.iter().rfind(|m| m.starts_turn()).is_some_and(is)
}

/// The work as it is kept with a thread while it goes on, in case it is lost: with Polaris, or
/// because it was stopped.
pub fn kept(work: &[Work]) -> Vec<String> {
    work.iter()
        .map(|w| match line(&w.about, 160) {
            about if about.is_empty() => format!("{}: id {}", w.kind.plain(), w.id),
            about => format!("{}: {about} (id {})", w.kind.plain(), w.id),
        })
        .collect()
}

/// What an agent is told ahead of its next prompt of work that is lost: it may still wait for it,
/// or count on it (`restartCancelledBackgroundWorkNote`).
pub fn lost(kept: &[String]) -> Option<String> {
    const MOST: usize = 10;
    let mut words = String::from("Note: this background work was stopped before it finished. It will not report back:");
    kept.iter().take(MOST).for_each(|one| words.push_str(&format!("\n- {one}")));
    if kept.len() > MOST {
        words.push_str(&format!("\n- and {} more", kept.len() - MOST));
    }
    (!kept.is_empty()).then_some(words)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::slice::from_ref;

    fn work(kind: Kind, about: &str) -> Work {
        Work { id: "b1".into(), kind, about: about.into(), call: (kind == Kind::Subagent).then(|| "toolu_1".to_owned()) }
    }

    fn report(kind: Kind, about: &str, outcome: Outcome) -> Report {
        Report { kind, about: about.into(), outcome, code: None }
    }

    #[test]
    fn the_strip_names_what_goes_on() {
        let title = |work: &[Work]| strip(work).map(|s| s.title).unwrap_or_default();
        let (server, tests) = (work(Kind::Command, "Dev server"), work(Kind::Command, "Tests"));
        let (reader, watcher) = (work(Kind::Subagent, "Read the tide log"), work(Kind::Monitor, "Build log"));
        assert_eq!(strip(&[]), None);
        assert_eq!(title(from_ref(&server)), "Running: Dev server");
        assert_eq!(title(&[work(Kind::Command, " ")]), "Running a command");
        assert_eq!(title(&[server.clone(), tests.clone()]), "Running 2 commands");
        assert_eq!(title(from_ref(&reader)), "Waiting on subagent Read the tide log");
        assert_eq!(title(&[work(Kind::Subagent, "")]), "Waiting on a subagent");
        assert_eq!(title(from_ref(&watcher)), "Waiting on monitor Build log");
        assert_eq!(title(&[work(Kind::Other, "")]), "Waiting on a background task");
        // Several: subagents first, and what the agent waits for decides the verb.
        let all = strip(&[server.clone(), watcher.clone(), reader.clone(), reader.clone()]).unwrap();
        assert_eq!(all.title, "Waiting on 2 subagents, 1 command and 1 monitor");
        assert_eq!(all.items[0], ("Read the tide log".to_owned(), Some("toolu_1".to_owned())));
        assert_eq!(all.items.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["Read the tide log", "Read the tide log", "Dev server", "Build log"]);
        // The agent is done with a dev server running, and not with a subagent.
        assert!(!awaited(&[server.clone(), tests]) && awaited(&[server, reader]) && awaited(&[watcher]) && !awaited(&[]));
    }

    #[test]
    fn the_line_says_what_the_agent_heard() {
        use Outcome::{Completed, Failed, Stopped, Updated};
        let one = |r: Report| said(&[r]).0;
        assert_eq!(one(Report { code: Some(0), ..report(Kind::Command, "Dev server", Completed) }), "Command \"Dev server\" finished (exit 0)");
        assert_eq!(said(&[Report { code: Some(1), ..report(Kind::Command, "Tests\nall of them", Failed) }]), ("Command \"Tests\" failed (exit 1)".to_owned(), true));
        assert_eq!(one(report(Kind::Command, "", Completed)), "Command finished");
        assert_eq!(one(report(Kind::Subagent, "Read the tide log", Stopped)), "Subagent \"Read the tide log\" was stopped");
        assert_eq!(one(report(Kind::Monitor, "Build log", Updated)), "Monitor \"Build log\" reported new output");
        assert_eq!(one(report(Kind::Other, "Upload", Updated)), "Background task \"Upload\" updated");
        assert_eq!(one(report(Kind::Command, &"x".repeat(100), Completed)), format!("Command \"{}…\" finished", "x".repeat(80)));
        // Several of them.
        let (a, b, c) = (report(Kind::Subagent, "A", Completed), Report { code: Some(0), ..report(Kind::Command, "B", Completed) }, report(Kind::Monitor, "C", Updated));
        assert_eq!(said(&[a.clone(), b.clone()]).0, "Subagent \"A\" and command \"B\" (exit 0) finished");
        assert_eq!(said(&[a.clone(), b.clone(), c.clone()]).0, "Subagent \"A\", command \"B\" (exit 0) and monitor \"C\" updated");
        assert_eq!(said(&[a.clone(), report(Kind::Subagent, "D", Failed)]), ("Subagent \"A\" and subagent \"D\" failed".to_owned(), true));
        assert_eq!(said(&[a.clone(), a.clone(), a.clone(), a.clone()]).0, "4 subagents finished");
        assert_eq!(said(&[a.clone(), b, c, a]).0, "4 background tasks updated");
        assert_eq!(said(&[report(Kind::Command, "", Stopped), report(Kind::Command, "", Completed)]).0, "2 commands were stopped");
        assert_eq!(said(&[]), ("Background task updated".to_owned(), false));
    }

    #[test]
    fn the_line_begins_a_turn_and_is_read_back() {
        let report = report(Kind::Command, "Dev server", Outcome::Completed);
        let line = notice(&[], std::slice::from_ref(&report), 1_798_550_000);
        assert!(is(&line) && line.starts_turn() && !line.is_prompt() && woke(std::slice::from_ref(&line)));
        assert_eq!((line.began(), kind(&line)), (Some(1_798_550_000), Kind::Command));
        // Kept as a step that is over, which older builds show.
        let json = serde_json::to_string(&line).unwrap();
        assert_eq!(json, r#"{"kind":"tool","id":"polaris-wake-shell-1798550000","name":"Background","summary":"Command \"Dev server\" finished","output":"","is_error":false}"#);
        assert!(is(&serde_json::from_str::<Message>(&json).unwrap()));
        // A turn that begins in the same second as the one before it has a time of its own.
        let prompt = Message::User { text: "go".into(), attachments: vec![], at: Some(1_798_550_000), steer: false };
        let talk = [prompt.clone(), notice(&[prompt], &[report.clone(), Report { kind: Kind::Monitor, ..report }], 1_798_550_000)];
        assert_eq!((talk[1].began(), kind(&talk[1])), (Some(1_798_550_001), Kind::Other));
        assert!(woke(&talk) && !woke(&talk[..1]) && !woke(&[]));
        // An agent's own tool of that name is a step like any other.
        let own = Message::Tool { id: "toolu_1".into(), name: NAME.into(), summary: String::new(), output: None, is_error: false };
        assert!(!is(&own) && !own.starts_turn() && own.began().is_none());
    }

    #[test]
    fn an_agent_is_told_of_work_that_is_lost() {
        assert_eq!(lost(&[]), None);
        let all = kept(&[work(Kind::Command, "Dev\nserver"), work(Kind::Subagent, "Read the tide log"), work(Kind::Other, "")]);
        assert_eq!(all, ["shell: Dev server (id b1)", "subagent: Read the tide log (id b1)", "task: id b1"]);
        assert_eq!(lost(&all[..1]).unwrap(), "Note: this background work was stopped before it finished. It will not report back:\n- shell: Dev server (id b1)");
        let many: Vec<String> = (0..12).map(|n| format!("shell: {n}")).collect();
        assert!(lost(&many).unwrap().ends_with("\n- shell: 9\n- and 2 more"));
    }

    /// Everything that looks for the turns of a thread finds those that no prompt began.
    #[test]
    fn a_turn_that_the_agent_began_is_a_turn() {
        let user = |text: &str, at: u64| Message::User { text: text.into(), attachments: vec![], at: Some(at), steer: false };
        let reply = |text: &str| Message::Assistant { text: text.into(), at: None };
        let mut talk = vec![user("build it", 100), reply("It is on its way."), Message::Error { text: "cut off".into() }];
        talk.push(notice(&talk, &[report(Kind::Command, "Production build", Outcome::Failed)], 160));
        talk.extend([reply("It does not compile."), user("mend it", 200), reply("Mended.")]);
        assert_eq!([0, 2, 3, 4, 5].map(|at| crate::context::turn_end(&talk, at)), [3, 3, 5, 5, 7]);
        // An error from before it is none of its own.
        assert_eq!((crate::queue::ended(&talk[..3]), crate::queue::ended(&talk[..5])), (crate::queue::Ended::Failed, crate::queue::Ended::Done));
        // In a fork the agent reads why it went on.
        let told = crate::context::carry("Harbor", &talk, &[], &[]);
        assert!(told.contains("\nIn the background: Command \"Production build\" failed\n") && !told.contains("Steps:"), "{told}");
        // What it used is that turn's, and the line is no tool of it.
        let mut t = crate::model::Thread::new("a".into(), "p".into(), crate::model::ProviderKind::Claude, "t".into(), 1);
        *t.messages = talk;
        let record = crate::model::UsageRecord { at: 170, project_id: "p".into(), provider: t.provider, model: "m".into(), cost_usd: 0.0, input_tokens: 7, output_tokens: 3, thread: Some("a".into()) };
        let used: Vec<(u64, usize)> = crate::thread_usage::turns(&t, &[record]).iter().map(|turn| (turn.input, turn.tools)).collect();
        assert_eq!(used, [(0, 0), (7, 0), (0, 0)]);
    }
}
