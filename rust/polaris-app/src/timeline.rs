//! Which rows the timeline shows for a thread's messages, and the words of its work rows. It
//! follows the Electron app: `deriveMessagesTimelineRows` and `deriveTurnFolds` in
//! `apps/web/src/components/chat/MessagesTimeline.logic.ts`, and `summarizeToolGroup` and
//! `liveWorkEntryLabel` in `packages/client-runtime/src/work-log/presentation.ts`.
//!
//! A finished turn folds to its last answer under "Worked for …". A running turn folds nothing:
//! "Working for …" stands under its prompt, its messages and step groups follow in order, and
//! its last line says what is going on: the steps it is at, or "Thinking".

use polaris_core::{background, compaction};
use polaris_core::lineage::Handoff;
use polaris_core::model::{Message, Thread};
use std::ops::Range;

/// Offset of a turn's fold in the set of open rows; a group of steps is there under its first
/// message's index.
pub const TURN_KEY: usize = 3_000_000;

/// The key under which a row of subagents is opened: this plus the index of the first call.
pub const SUB_KEY: usize = 6_000_000;

/// The key under which a plan's card is unfolded: this plus the index of the call that
/// proposed it.
pub const PLAN_KEY: usize = 9_000_000;

/// One row of the timeline. Indexes are into the thread's messages.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// "Worked for 42s" over a finished turn that begins at `at`.
    Fold { at: usize, secs: u64, open: bool },
    /// The running turn's head: "Working for 12s".
    Working,
    /// A prompt, an answer, a changes card or an error. An answer is `settled` when its turn is
    /// over and it is the turn's last: only then does it get its footer and the wider gap.
    Message { at: usize, settled: bool },
    /// A thought on a line of its own: one with no step around it, or the thread's latest, kept
    /// in sight while the steps around it are out of sight.
    Thought { at: usize },
    /// One tool call with nothing around it.
    Step { at: usize },
    /// Steps on one summary line that a click lists.
    Group { range: Range<usize>, open: bool },
    /// The running turn's latest steps on one line, which says what the step at `show` does.
    Live { range: Range<usize>, show: usize, open: bool },
    /// "Thinking": the turn runs and no step says more. `range` holds the steps behind it when
    /// the latest of them failed; a click lists them.
    Thinking { range: Option<Range<usize>>, open: bool },
    /// The subagents that the tool calls in `range` started, on one line that a click lists.
    Subagents { range: Range<usize>, open: bool },
    /// The plan that the tool call at `at` proposed, on a card of its own.
    Plan { at: usize },
    /// "Run interrupted", where the user stopped a turn. `early`: before anything had come.
    Stopped { at: usize, early: bool },
    /// The agent summed the talk up here, or does so now (`active`): a line across the timeline.
    Compaction { at: usize, active: bool },
    /// The agent went on by itself here: what it heard of its work in the background begins a
    /// turn, as a prompt would.
    Woke { at: usize },
}

impl Row {
    /// A row of the work log. Those that follow one another read as one list.
    pub fn is_work(&self) -> bool {
        matches!(self, Row::Thought { .. } | Row::Step { .. } | Row::Group { .. } | Row::Live { .. } | Row::Thinking { .. } | Row::Subagents { .. })
    }

    /// The first message the row stands for, if it stands for any.
    pub fn first(&self) -> Option<usize> {
        match self {
            Row::Fold { at, .. } | Row::Message { at, .. } | Row::Thought { at } | Row::Step { at } | Row::Plan { at } | Row::Stopped { at, .. } | Row::Compaction { at, .. } | Row::Woke { at } => Some(*at),
            Row::Group { range, .. } | Row::Live { range, .. } | Row::Subagents { range, .. } => Some(range.start),
            Row::Thinking { range, .. } => range.as_ref().map(|r| r.start),
            Row::Working => None,
        }
    }
}

/// A divider of the timeline for a fork, or for one that was merged back (`V2LifecycleRow.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForkMark {
    /// This thread began as a copy of another: the one to open, unless it is gone.
    From(Option<String>),
    /// Another thread was forked from this one here.
    To(String),
    /// The agent was handed another one's talk here: the thread's handoff at this place.
    Handoff(usize),
}

/// The fork marks of `thread` among `all`, each with the message it stands ahead of, in the
/// order they show: where the thread came from, then what was forked from it, then what was
/// handed over. That goes with a prompt, so its mark waits for the next one after it came.
pub fn fork_marks(thread: &Thread, all: &[Thread]) -> Vec<(usize, ForkMark)> {
    let from = thread.fork.as_ref().map(|f| (f.at, ForkMark::From(all.iter().any(|o| o.id == f.from).then(|| f.from.clone()))));
    let to = all.iter().filter_map(|o| o.fork.as_ref().filter(|f| f.from == thread.id && !f.detached).map(|f| (f.at, ForkMark::To(o.id.clone()))));
    let next = |at: usize| (at..thread.messages.len()).find(|&i| thread.messages[i].is_prompt()).unwrap_or(thread.messages.len());
    // Another agent that was picked for the thread takes it over with the next prompt, not before.
    let taken = |h: &Handoff| h.from.is_some() || next(h.at) < thread.messages.len();
    let handed = thread.handoffs.iter().enumerate().filter(|(_, h)| taken(h)).map(|(k, h)| (next(h.at), ForkMark::Handoff(k)));
    let mut out: Vec<(usize, ForkMark)> = from.into_iter().chain(to).chain(handed).collect();
    out.sort_by_key(|(at, _)| *at);
    out
}

/// Where in `rows` a mark for the point ahead of message `at` goes: before the first row that
/// stands for that message or a later one, or after them all.
pub fn slot(rows: &[Row], at: usize) -> usize {
    rows.iter().position(|r| r.first().is_some_and(|f| f >= at)).unwrap_or(rows.len())
}

pub fn is_work(m: &Message) -> bool {
    matches!(m, Message::Tool { .. } | Message::Thinking { .. }) && !compaction::is(m) && !background::is(m)
}

/// The changed files that the answer at `at` shows on a card of its own, over its footer
/// (`AssistantTimelineRow`): those of its turn, if it is the turn's last answer.
pub fn card_in(msgs: &[Message], at: usize) -> Option<usize> {
    let turn = msgs.get(at + 1..)?.iter().take_while(|m| !m.starts_turn());
    let mut card = None;
    for (k, m) in turn.enumerate() {
        match m {
            Message::Assistant { .. } => return None,
            Message::Changes { files } if card.is_none() && !files.is_empty() => card = Some(at + 1 + k),
            _ => {}
        }
    }
    card
}

/// A step with something to show: every tool call, and a thought that has words.
fn shows(m: &Message) -> bool {
    match m {
        Message::Thinking { text } => !text.trim().is_empty(),
        Message::Tool { .. } => true,
        _ => false,
    }
}

/// The parts of a finished turn (`lo..hi`, after its prompt) that its fold hides: everything but
/// its last answer (its last steps, if it never answered), file changes, errors and what was
/// said to steer it.
pub fn folded_away(msgs: &[Message], lo: usize, hi: usize) -> Vec<Range<usize>> {
    let mut units = Vec::new();
    let mut i = lo;
    while i < hi {
        let mut j = i + 1;
        if is_work(&msgs[i]) {
            while j < hi && is_work(&msgs[j]) {
                j += 1;
            }
        }
        if !matches!(msgs[i], Message::Worked { .. }) && !msgs[i].is_blank() {
            units.push(i..j);
        }
        i = j;
    }
    let answer = units.iter().rposition(|u| matches!(msgs[u.start], Message::Assistant { .. }));
    let Some(keep) = answer.or(units.len().checked_sub(1)) else { return units };
    units
        .into_iter()
        .enumerate()
        .filter(|(k, u)| *k != keep && !matches!(msgs[u.start], Message::Changes { .. } | Message::Error { .. } | Message::User { .. }))
        .map(|(_, u)| u)
        .collect()
}

/// The timeline of `msgs` from `start` on. `live`: the thread's last turn is running. `open`
/// tells whether the row under a key was opened: [`TURN_KEY`] plus a turn's first index for its
/// fold, a group's first index for its steps.
#[cfg(test)]
pub fn rows(msgs: &[Message], start: usize, live: bool, open: &dyn Fn(usize) -> bool) -> Vec<Row> {
    rows_with(msgs, start, live, open, &|_| None, &|_| false)
}

/// [`rows`] for a thread with subagents. `sub` says of a tool call's id whether the call
/// started a subagent, and whether that one is still at work. Such calls are no steps of a
/// group: those that follow one another get one row, opened under [`SUB_KEY`] plus the first
/// call's index. `plan` says of a tool call's id whether the call proposed a plan: its card
/// follows the call's step, and stays in sight when the turn is folded (the Electron app folds
/// work and answers, never a proposed plan).
pub fn rows_with(msgs: &[Message], start: usize, live: bool, open: &dyn Fn(usize) -> bool, sub: &dyn Fn(&str) -> Option<bool>, plan: &dyn Fn(&str) -> bool) -> Vec<Row> {
    let n = msgs.len();
    let planned = |k: usize| matches!(&msgs[k], Message::Tool { id, .. } if plan(id));
    let agent = |k: usize| match &msgs[k] {
        Message::Tool { id, .. } => sub(id),
        _ => None,
    };
    // The running turn begins after the last prompt that started one: a steer starts none, so
    // its head stays under the prompt that did.
    let head = live.then(|| msgs.iter().rposition(Message::starts_turn).map_or(0, |p| p + 1));
    let in_turn = |i: usize| head.is_some_and(|h| i >= h);
    // The latest thought stays in sight, however much is folded, until there is a newer one.
    let latest = msgs.iter().rposition(|m| matches!(m, Message::Thinking { .. })).filter(|k| shows(&msgs[*k]));
    let runs = |k: usize| match &msgs[k] {
        Message::Tool { output, .. } => output.is_none(),
        // A thought is still being thought only while nothing has come after it.
        Message::Thinking { .. } => live && k + 1 == n,
        _ => false,
    };
    // The files on the card at `k` stand in the answer they belong to.
    let carded = |k: usize| {
        let answer = (start..k).rev().take_while(|j| !msgs[*j].starts_turn()).find(|j| matches!(msgs[*j], Message::Assistant { .. }));
        !in_turn(k) && answer.is_some_and(|a| card_in(msgs, a) == Some(k))
    };
    let mut out = Vec::new();
    let mut hide: Vec<Range<usize>> = Vec::new();
    // A row already says what the turn is doing.
    let mut busy = false;
    let mut failed: Option<Range<usize>> = None;
    if head.is_some_and(|h| h < start) {
        out.push(Row::Working);
    }
    let mut i = start;
    while i < n {
        if head == Some(i) {
            out.push(Row::Working);
        }
        let m = &msgs[i];
        // A turn begins after its prompt. What was sent to steer it is part of it.
        if !m.starts_turn() && (i == start || msgs[i - 1].starts_turn()) {
            hide.clear();
            let hi = msgs[i..].iter().position(Message::starts_turn).map_or(n, |p| i + p);
            // One that the user stopped stays open (`deriveTurnFolds`): it has no head either.
            let secs = msgs[i..hi].iter().find_map(|m| if let Message::Worked { secs, stopped: false } = m { Some(*secs) } else { None });
            if let Some(secs) = secs.filter(|_| !in_turn(i)) {
                let folded = folded_away(msgs, i, hi);
                // A compaction folds away with other work, and alone it stays.
                if folded.iter().any(|r| !compaction::is(&msgs[r.start])) || msgs[i..hi].iter().any(is_work) {
                    let is_open = open(TURN_KEY + i);
                    out.push(Row::Fold { at: i, secs, open: is_open });
                    if !is_open {
                        hide = folded;
                    }
                }
            }
        }
        if hide.iter().any(|r| r.contains(&i)) {
            if latest == Some(i) {
                out.push(Row::Thought { at: i });
            }
            if planned(i) {
                out.push(Row::Plan { at: i });
            }
            i += 1;
            continue;
        }
        if agent(i).is_some() {
            let mut j = i + 1;
            while j < n && agent(j).is_some() {
                j += 1;
            }
            // Agents still at work say what the turn is doing.
            busy |= in_turn(i) && (i..j).any(|k| agent(k) == Some(true));
            out.push(Row::Subagents { range: i..j, open: open(SUB_KEY + i) });
            i = j;
            continue;
        }
        if is_work(m) {
            let mut j = i + 1;
            // A plan's card follows its step: the steps after it are a list of their own.
            while j < n && is_work(&msgs[j]) && agent(j).is_none() && !planned(j - 1) {
                j += 1;
            }
            let range = i..j;
            let seen: Vec<usize> = range.clone().filter(|&k| shows(&msgs[k])).collect();
            let is_open = open(i);
            // The thought shows on a line of its own unless the group's row or list shows it.
            let thought = |shown: Option<usize>| latest.filter(|k| range.contains(k) && !is_open && shown != Some(*k)).map(|at| Row::Thought { at });
            let last = seen.last().copied();
            if in_turn(i) && j == n {
                // The turn's latest steps: one line for what runs now, or for the last that ran.
                let running = seen.iter().rev().copied().find(|&k| runs(k));
                if running.is_none() && last.is_some_and(|k| matches!(msgs[k], Message::Tool { is_error: true, .. })) {
                    // A step that failed says nothing about now: "Thinking" stands for the group.
                    out.extend(thought(None));
                    failed = Some(range);
                } else if let Some(show) = running.or(last) {
                    out.extend(thought(Some(show)));
                    out.push(Row::Live { range, show, open: is_open });
                    busy = true;
                }
            } else if let Some(show) = seen.iter().rev().copied().find(|&k| in_turn(k) && matches!(msgs[k], Message::Tool { output: None, .. })) {
                // Steps the turn has moved on from while one of them still runs.
                out.extend(thought(None));
                out.push(Row::Live { range, show, open: is_open });
                busy = true;
            } else if let &[only] = seen.as_slice() {
                // One step with nothing around it is a row of its own (the Electron app's lone
                // `work` row): a call, or a thought, which its own words stand for. A group
                // around it would only say "Thought" again.
                out.push(if matches!(msgs[only], Message::Tool { .. }) { Row::Step { at: only } } else { Row::Thought { at: only } });
            } else if !seen.is_empty() {
                out.extend(thought(None));
                out.push(Row::Group { range, open: is_open });
            }
            if planned(j - 1) {
                out.push(Row::Plan { at: j - 1 });
            }
            i = j;
            continue;
        }
        match m {
            Message::Worked { stopped: true, .. } => out.push(Row::Stopped { at: i, early: i == 0 || msgs[i - 1].starts_turn() }),
            Message::Worked { .. } => {}
            Message::Tool { .. } if background::is(m) => out.push(Row::Woke { at: i }),
            Message::Tool { .. } => {
                let active = in_turn(i) && compaction::runs(m);
                busy |= active;
                out.push(Row::Compaction { at: i, active });
            }
            Message::Changes { .. } if m.is_blank() || carded(i) => {}
            Message::Assistant { .. } => {
                let last = msgs[i + 1..].iter().take_while(|m| !m.starts_turn()).all(|m| !matches!(m, Message::Assistant { .. }));
                out.push(Row::Message { at: i, settled: last && !in_turn(i) });
            }
            _ => out.push(Row::Message { at: i, settled: true }),
        }
        i += 1;
    }
    if live {
        // Nothing has come yet: the head stands under the prompt alone.
        if !out.contains(&Row::Working) {
            out.push(Row::Working);
        }
        if !busy {
            let is_open = failed.as_ref().is_some_and(|r| open(r.start));
            out.push(Row::Thinking { range: failed, open: is_open });
        }
    }
    out
}

// ---------------------------------------------------------------------- words

/// What a tool call does: its icon, and how a summary counts it (`toolGroupAction`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Command,
    Edit,
    Read,
    Search,
    Web,
    Agent,
    Plan,
    /// The agent handed in a plan for the user to read before it builds.
    Propose,
    /// The agent put questions to the user.
    Ask,
    Other,
}

impl Action {
    pub fn of(name: &str) -> Action {
        match name.to_ascii_lowercase().as_str() {
            "bash" | "shell" | "exec" | "command" | "commandexecution" | "local_shell" | "bashoutput" => Action::Command,
            "read" | "notebookread" | "view" => Action::Read,
            "edit" | "multiedit" | "write" | "notebookedit" | "apply_patch" | "filechange" | "str_replace_based_edit_tool" => Action::Edit,
            "grep" | "glob" | "ls" | "search" | "toolsearch" => Action::Search,
            "webfetch" | "websearch" | "web_search" => Action::Web,
            "task" | "agent" => Action::Agent,
            "todowrite" => Action::Plan,
            "exitplanmode" => Action::Propose,
            "askuserquestion" => Action::Ask,
            _ => Action::Other,
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Action::Command => "terminal",
            Action::Read => "eye",
            Action::Edit => "square-pen",
            Action::Search => "search",
            Action::Web => "globe",
            Action::Agent => "bot",
            Action::Plan => "list-checks",
            Action::Propose => "pencil-ruler",
            Action::Ask => "message-circle",
            Action::Other => "wrench",
        }
    }

    /// Which kinds a summary names first (`summaryActionPriority`).
    fn rank(self) -> u8 {
        match self {
            Action::Command | Action::Edit | Action::Agent => 0,
            Action::Other => 2,
            _ => 1,
        }
    }

    /// "Ran 5 commands" (`toolGroupActionLabel`).
    fn counted(self, n: usize) -> String {
        let s = |one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        match self {
            Action::Command => format!("Ran {}", s("command", "commands")),
            Action::Edit => format!("Changed {}", s("file", "files")),
            Action::Read => format!("Read {}", s("file", "files")),
            Action::Search => format!("Searched code {}", s("time", "times")),
            Action::Web => format!("Searched the web {}", s("time", "times")),
            Action::Agent => format!("Ran {}", s("agent", "agents")),
            Action::Plan if n == 1 => "Updated the plan".to_owned(),
            Action::Plan => format!("Updated the plan {n} times"),
            Action::Propose if n == 1 => "Proposed a plan".to_owned(),
            Action::Propose => format!("Proposed {n} plans"),
            Action::Ask if n == 1 => "Asked a question".to_owned(),
            Action::Ask => format!("Asked {n} times"),
            Action::Other => format!("Used {}", s("tool", "tools")),
        }
    }
}

/// A group of steps as a sentence, with its icon: "Ran 5 commands and read 1 file"
/// (`summarizeToolGroup`, `toolGroupSummaryKind`). It names at most two kinds, commands, edits
/// and agents before the others, and counts what is left as other actions. A file edited twice
/// is one changed file.
pub fn summary(items: &[Message]) -> (&'static str, String) {
    let mut kinds: Vec<(Action, Vec<&str>)> = Vec::new();
    let mut thoughts = 0;
    for m in items {
        match m {
            Message::Tool { name, summary, .. } => {
                let a = Action::of(name);
                match kinds.iter_mut().find(|(k, _)| *k == a) {
                    Some((_, calls)) => calls.push(summary.trim()),
                    None => kinds.push((a, vec![summary.trim()])),
                }
            }
            Message::Thinking { .. } if shows(m) => thoughts += 1,
            _ => {}
        }
    }
    if kinds.is_empty() {
        return ("brain", if thoughts > 1 { format!("Thought (×{thoughts})") } else { "Thought".to_owned() });
    }
    let count = |a: Action, calls: &[&str]| {
        if a != Action::Edit {
            return calls.len();
        }
        let mut files: Vec<&str> = calls.iter().copied().filter(|c| !c.is_empty()).collect();
        files.sort_unstable();
        files.dedup();
        files.len() + calls.iter().filter(|c| c.is_empty()).count()
    };
    let mut picked: Vec<usize> = (0..kinds.len()).collect();
    picked.sort_by_key(|&k| (kinds[k].0.rank(), k));
    picked.truncate(2);
    picked.sort_unstable();
    let mut parts: Vec<String> = picked.iter().map(|&k| kinds[k].0.counted(count(kinds[k].0, &kinds[k].1))).collect();
    let rest: usize = kinds.iter().enumerate().filter(|(k, _)| !picked.contains(k)).map(|(_, (_, calls))| calls.len()).sum();
    if rest > 0 {
        parts.push(format!("Performed {rest} other {}", if rest == 1 { "action" } else { "actions" }));
    }
    for p in parts.iter_mut().skip(1) {
        if let Some(first) = p.get(..1).map(str::to_lowercase) {
            p.replace_range(..1, &first);
        }
    }
    let sentence = match parts.len() {
        0..=2 => parts.join(" and "),
        k => format!("{}, and {}", parts[..k - 1].join(", "), parts[k - 1]),
    };
    (if kinds.len() == 1 { kinds[0].0.icon() } else { "hammer" }, sentence)
}

/// One step in its own words (`workEntryDisplayLabel`): a command is its own text and an edit
/// its file; the rest say what was done, "Read src/queue.ts" or "Searched drain". A tool this
/// app has no words for keeps its name in front. On one line, and no more than its beginning:
/// the opened step shows it whole.
pub fn label(name: &str, summary: &str) -> String {
    let s = polaris_core::unseen::line(summary, 160);
    match (Action::of(name), s.is_empty()) {
        (Action::Command | Action::Edit, false) => s,
        (Action::Command, true) => "Ran a command".to_owned(),
        (Action::Edit, true) => "Changed a file".to_owned(),
        (Action::Read, false) => format!("Read {s}"),
        (Action::Read, true) => "Read file".to_owned(),
        (Action::Search, false) => format!("Searched {s}"),
        (Action::Search, true) => "Searched code".to_owned(),
        (Action::Web, false) => format!("Looked up {s}"),
        (Action::Web, true) => "Searched the web".to_owned(),
        (Action::Agent, false) => format!("Ran an agent: {s}"),
        (Action::Agent, true) => "Ran an agent".to_owned(),
        (Action::Plan, _) => "Updated the plan".to_owned(),
        (Action::Propose, _) => "Proposed a plan".to_owned(),
        (Action::Ask, false) => format!("Asked: {s}"),
        (Action::Ask, true) => "Asked a question".to_owned(),
        // Arguments as they are read badly on a line: the opened step has them ([`given`]).
        (Action::Other, false) if !s.starts_with('{') => format!("{name} {s}"),
        (Action::Other, _) => name.to_owned(),
    }
}

/// What a step was given, for the opened step: the arguments of a tool each on a line of its own,
/// and signs that nobody sees written out.
pub fn given(summary: &str) -> String {
    let summary = summary.trim();
    let listed = summary.starts_with('{').then(|| serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(summary).ok()).flatten();
    let listed = listed.and_then(|all| serde_json::to_string_pretty(&all).ok());
    polaris_core::unseen::written_out(listed.as_deref().unwrap_or(summary)).into_owned()
}

/// A tool call that stands alone (`singleToolCallLabel`): as in a list, but an edit says
/// "Changed 1 file", as its summary would.
pub fn lone_label(m: &Message) -> String {
    match m {
        Message::Tool { name, .. } if Action::of(name) == Action::Edit => summary(std::slice::from_ref(m)).1,
        Message::Tool { name, summary, .. } => label(name, summary),
        _ => String::new(),
    }
}

/// What the running turn's line says about the step it shows (`liveWorkEntryLabel`): a command
/// by its program, "Running cargo", a thought in its own words, anything else as its row would.
/// It stays in the present tense between two steps, so the line does not flicker.
pub fn live_label(m: &Message) -> String {
    match m {
        Message::Thinking { text } => thought_label(text, "Thinking"),
        Message::Tool { name, summary, .. } if Action::of(name) == Action::Command => format!("Running {}", program(summary).unwrap_or_else(|| "command".to_owned())),
        Message::Tool { name, summary, .. } => label(name, summary),
        _ => String::new(),
    }
}

/// A thought on one line: its own words without the marks of Markdown (`remarkThoughtPreview`), or
/// `fallback` ("Thinking", "Thought") when it has none.
pub fn thought_label(thought: &str, fallback: &str) -> String {
    /// More has no room on a line, in bytes.
    const READ: usize = 600;
    let start = &thought[..thought.floor_char_boundary(READ)];
    let words = crate::mdtable::plain(iced::widget::markdown::Content::parse(&crate::html::read(start)).items());
    let line = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() { fallback.to_owned() } else { line }
}

/// The program a command line runs: "cargo" for `cd rust && RUSTFLAGS=-Dwarnings cargo test`. A
/// part that only sets the scene (`cd`, `export`) is passed over while a later part runs something.
/// A line that begins with a word of the shell's own (`if`, `for`) names none, as there is no
/// telling what it will run.
fn program(command: &str) -> Option<String> {
    const SCENE: [&str; 7] = ["cd", "pushd", "popd", "export", "set", "source", "."];
    const SHELL: [&str; 17] = ["if", "for", "foreach", "while", "until", "case", "select", "function", "eval", "trap", "test", "[", "[[", "true", "false", "exit", "return"];
    const WRAP: [&str; 6] = ["sudo", "env", "time", "nohup", "exec", "command"];
    let assigns = |w: &str| w.split_once('=').is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !k.starts_with(|c: char| c.is_ascii_digit()));
    let mut scene = None;
    for part in command.replace("&&", ";").replace("||", ";").split([';', '|', '\n']) {
        let Some(word) = words(part).into_iter().find(|w| !assigns(w) && !WRAP.contains(&w.as_str())) else { continue };
        let name = word.rsplit(['/', '\\']).next().unwrap_or(&word);
        let name = name.strip_suffix(".exe").unwrap_or(name);
        if name.is_empty() || word.starts_with('#') {
            continue;
        }
        if SHELL.contains(&name) || name.starts_with(['(', '{', '$', '`', '!', '&', '<', '>', '@', '%']) {
            return None;
        }
        if !SCENE.contains(&name) {
            return Some(name.to_owned());
        }
        scene.get_or_insert_with(|| name.to_owned());
    }
    scene
}

/// The words of a command line; what stands in quotes is one word, without them.
fn words(line: &str) -> Vec<String> {
    let (mut out, mut word, mut quote) = (Vec::new(), String::new(), None);
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => word.push(c),
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c.is_whitespace() => {
                if !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
            }
            None => word.push(c),
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user() -> Message {
        Message::User { text: "go".into(), attachments: vec![], at: None, steer: false }
    }
    fn steer() -> Message {
        Message::User { text: "no, the other file".into(), attachments: vec![], at: None, steer: true }
    }
    fn say(s: &str) -> Message {
        Message::Assistant { text: s.into(), at: None }
    }
    fn files() -> Message {
        Message::Changes { files: vec![polaris_core::model::FileChange { path: "a.rs".into(), added: 1, removed: 0 }] }
    }

    #[test]
    fn calls_that_start_subagents_get_a_row_of_their_own() {
        let call = |id: &str, done: bool| Message::Tool { id: id.into(), name: if id.starts_with("agent") { "Agent" } else { "Read" }.into(), summary: id.into(), output: done.then(|| "ok".to_owned()), is_error: false };
        let msgs = [user(), call("a", true), call("agent1", true), call("agent2", true), call("b", true), call("c", true), say("done"), Message::Worked { secs: 9, stopped: false }];
        let sub = |id: &str| id.starts_with("agent").then_some(false);
        // The turn's fold is open: the steps around the agents keep to their own rows.
        let open = |key: usize| key == TURN_KEY + 1;
        assert_eq!(
            rows_with(&msgs, 0, false, &open, &sub, &|_| false),
            [
                Row::Message { at: 0, settled: true },
                Row::Fold { at: 1, secs: 9, open: true },
                Row::Step { at: 1 },
                Row::Subagents { range: 2..4, open: false },
                Row::Group { range: 4..6, open: false },
                Row::Message { at: 6, settled: true },
            ]
        );
        // Opened under its own key, and folded away with the rest of a finished turn's work.
        let both = |key: usize| key == TURN_KEY + 1 || key == SUB_KEY + 2;
        assert!(rows_with(&msgs, 0, false, &both, &sub, &|_| false).contains(&Row::Subagents { range: 2..4, open: true }));
        assert!(!rows_with(&msgs, 0, false, &|_| false, &sub, &|_| false).iter().any(|r| matches!(r, Row::Subagents { .. })));
        // Without subagents the same calls are plain steps of one group.
        assert!(rows(&msgs, 0, false, &open).contains(&Row::Group { range: 1..6, open: false }));
        // While the turn runs, agents at work are what it is doing: no "Thinking" under them.
        let running = [user(), call("agent1", false)];
        let at_work = |id: &str| id.starts_with("agent").then_some(true);
        assert_eq!(rows_with(&running, 0, true, &|_| false, &at_work, &|_| false), [Row::Message { at: 0, settled: true }, Row::Working, Row::Subagents { range: 1..2, open: false }]);
        // Once they are done and nothing else has come, the turn thinks again.
        assert_eq!(rows_with(&running, 0, true, &|_| false, &sub, &|_| false).last(), Some(&Row::Thinking { range: None, open: false }));
    }

    #[test]
    fn what_woke_the_agent_begins_a_turn_as_a_prompt_does() {
        let step = |id: &str| Message::Tool { id: id.into(), name: "Read".into(), summary: id.into(), output: Some(String::new()), is_error: false };
        let worked = |secs| Message::Worked { secs, stopped: false };
        let mut msgs = vec![user(), step("a"), say("The build runs."), worked(9)];
        msgs.push(background::notice(&msgs, &[], 100));
        // It is no step, stands on its own, and the turn it begins has its head and its fold.
        let first = [msg(0), Row::Fold { at: 1, secs: 9, open: false }, msg(2)];
        let woke = |rest: &[Row]| [&first[..], &[Row::Woke { at: 4 }], rest].concat();
        assert_eq!(rows(&msgs, 0, true, &|_| false), woke(&[Row::Working, Row::Thinking { range: None, open: false }]));
        msgs.extend([step("b"), step("c"), say("It is built."), worked(5)]);
        assert_eq!(rows(&msgs, 0, false, &|_| false), woke(&[Row::Fold { at: 5, secs: 5, open: false }, msg(7)]));
        let open = |key: usize| key == TURN_KEY + 5;
        assert_eq!(rows(&msgs, 0, false, &open), woke(&[Row::Fold { at: 5, secs: 5, open: true }, Row::Group { range: 5..7, open: false }, msg(7)]));
        // The words before it are the last of their turn, and can be answered or forked.
        assert!(!is_work(&msgs[4]) && msgs[4].starts_turn());
    }

    #[test]
    fn a_plan_gets_a_card_that_no_fold_hides() {
        let step = |name: &str, id: &str, done: bool| Message::Tool { id: id.into(), name: name.into(), summary: String::new(), output: done.then(String::new), is_error: false };
        let planned = |id: &str| id == "p1";
        let with = |msgs: &[Message], live: bool, open: &dyn Fn(usize) -> bool| rows_with(msgs, 0, live, open, &|_| None, &planned);
        let msgs = [user(), step("Read", "r1", true), step("ExitPlanMode", "p1", true), say("The plan is with you."), Message::Worked { secs: 9, stopped: false }];
        // Folded, the turn's steps are out of sight and the card is not.
        assert_eq!(with(&msgs, false, &|_| false), [msg(0), Row::Fold { at: 1, secs: 9, open: false }, Row::Plan { at: 2 }, msg(3)]);
        // Unfolded, the card stands under the steps that led to it.
        assert_eq!(with(&msgs, false, &|k| k == TURN_KEY + 1), [msg(0), Row::Fold { at: 1, secs: 9, open: true }, Row::Group { range: 1..3, open: false }, Row::Plan { at: 2 }, msg(3)]);
        // What the agent did after the plan is a list of its own, under the card.
        let msgs = [user(), step("ExitPlanMode", "p1", true), step("Read", "r1", true), say("done"), Message::Worked { secs: 5, stopped: false }];
        assert_eq!(with(&msgs, false, &|k| k == TURN_KEY + 1), [msg(0), Row::Fold { at: 1, secs: 5, open: true }, Row::Step { at: 1 }, Row::Plan { at: 1 }, Row::Step { at: 2 }, msg(3)]);
        // While the turn runs, the card shows as soon as the plan is in.
        let msgs = [user(), step("Read", "r1", true), step("ExitPlanMode", "p1", false)];
        assert_eq!(with(&msgs, true, &|_| false), [msg(0), Row::Working, Row::Live { range: 1..3, show: 2, open: false }, Row::Plan { at: 2 }]);
        // A turn that ends with its plan keeps the steps that led to it in sight, as its last.
        let msgs = [user(), step("Read", "r1", true), step("ExitPlanMode", "p1", true), Message::Worked { secs: 3, stopped: false }];
        assert_eq!(with(&msgs, false, &|_| false), [msg(0), Row::Fold { at: 1, secs: 3, open: false }, Row::Group { range: 1..3, open: false }, Row::Plan { at: 2 }]);
        // The call reads as what it did.
        assert_eq!(label("ExitPlanMode", "anything"), "Proposed a plan");
        assert_eq!(summary(&[step("Read", "r1", true), step("ExitPlanMode", "p1", true)]), ("hammer", "Read 1 file and proposed a plan".to_owned()));
        assert_eq!(summary(&[step("ExitPlanMode", "p1", true)]), ("pencil-ruler", "Proposed a plan".to_owned()));
        assert_eq!(slot(&[msg(0), Row::Plan { at: 2 }], 2), 1);
    }

    #[test]
    fn a_mark_goes_ahead_of_the_first_row_at_or_after_its_message() {
        let rows = [
            Row::Message { at: 0, settled: true },
            Row::Fold { at: 1, secs: 3, open: false },
            Row::Message { at: 3, settled: true },
            Row::Message { at: 5, settled: true },
            Row::Working,
            Row::Thinking { range: None, open: false },
        ];
        assert_eq!(slot(&rows, 0), 0);
        assert_eq!(slot(&rows, 5), 3, "ahead of the prompt that began the next turn");
        assert_eq!(slot(&rows, 4), 3, "a message without a row of its own: ahead of the next that has one");
        assert_eq!(slot(&rows, 9), rows.len(), "after everything when nothing came after it");
    }

    #[test]
    fn a_thread_shows_where_it_came_from_and_what_was_forked_from_it() {
        use polaris_core::model::{Fork, ProviderKind};
        let thread = |id: &str, fork: Option<(&str, usize)>| {
            let mut t = Thread::new(id.into(), "p".into(), ProviderKind::Claude, id.into(), 0);
            t.fork = fork.map(|(from, at)| Fork { from: from.into(), at, detached: false });
            t
        };
        let all = [thread("a", None), thread("b", Some(("a", 4))), thread("c", Some(("b", 4))), thread("d", Some(("a", 2))), thread("e", Some(("gone", 6)))];
        assert_eq!(fork_marks(&all[0], &all), [(2, ForkMark::To("d".into())), (4, ForkMark::To("b".into()))], "in the order they were forked at");
        assert_eq!(fork_marks(&all[1], &all), [(4, ForkMark::From(Some("a".into()))), (4, ForkMark::To("c".into()))], "where it came from goes first");
        assert_eq!(fork_marks(&all[4], &all), [(6, ForkMark::From(None))], "a source that was deleted cannot be opened");
        assert!(fork_marks(&all[3], &[]).iter().all(|(_, m)| *m == ForkMark::From(None)));
    }

    #[test]
    fn a_handed_over_talk_is_marked_ahead_of_the_prompt_that_told_of_it() {
        use polaris_core::{lineage::Who, model::ProviderKind};
        let mut t = Thread::new("a".into(), "p".into(), ProviderKind::Claude, "a".into(), 0);
        let who = Who { provider: ProviderKind::Claude, model: None };
        let handoff = |at: usize| Handoff { from: Some("b".into()), at, upto: 9, by: who.clone(), to: who.clone(), text: "said".into(), heard: false };
        *t.messages = vec![user(), say("1"), user(), say("2")];
        // One before the second prompt, one while its turn ran, one after it.
        t.handoffs = vec![handoff(2), handoff(3), handoff(4)];
        assert_eq!(fork_marks(&t, &[]), [(2, ForkMark::Handoff(0)), (4, ForkMark::Handoff(1)), (4, ForkMark::Handoff(2))]);
        t.messages.extend([user(), say("3")]);
        assert_eq!(fork_marks(&t, &[]), [(2, ForkMark::Handoff(0)), (4, ForkMark::Handoff(1)), (4, ForkMark::Handoff(2))]);
        // Another agent that is picked for the thread has not taken over before it is sent something.
        t.handoffs = vec![Handoff { from: None, ..handoff(6) }];
        assert_eq!(fork_marks(&t, &[]), []);
        t.messages.push(user());
        assert_eq!(fork_marks(&t, &[]), [(6, ForkMark::Handoff(0))]);
    }

    fn think(s: &str) -> Message {
        Message::Thinking { text: s.into() }
    }
    /// A tool call that has not come back yet.
    fn tool(name: &str) -> Message {
        Message::Tool { id: String::new(), name: name.into(), summary: String::new(), output: None, is_error: false }
    }
    fn done(name: &str) -> Message {
        Message::Tool { id: String::new(), name: name.into(), summary: String::new(), output: Some("ok".into()), is_error: false }
    }
    fn bad(name: &str) -> Message {
        Message::Tool { id: String::new(), name: name.into(), summary: String::new(), output: Some("no".into()), is_error: true }
    }
    fn call(name: &str, summary: &str) -> Message {
        Message::Tool { id: String::new(), name: name.into(), summary: summary.into(), output: Some("ok".into()), is_error: false }
    }
    fn msg(at: usize) -> Row {
        Row::Message { at, settled: true }
    }
    fn shut(msgs: &[Message], live: bool) -> Vec<Row> {
        rows(msgs, 0, live, &|_| false)
    }

    #[test]
    fn a_running_turn_folds_nothing_and_ends_in_what_it_is_doing() {
        let msgs = vec![user(), think("plan"), done("Bash"), say("a"), tool("Read")];
        assert_eq!(
            shut(&msgs, true),
            vec![
                msg(0),
                Row::Working,
                // The thread's latest thought, on its own line over the group that holds it.
                Row::Thought { at: 1 },
                Row::Group { range: 1..3, open: false },
                Row::Message { at: 3, settled: false },
                Row::Live { range: 4..5, show: 4, open: false },
            ]
        );
        // The same thread at rest: no head, no live line, and the lone call is a row of its own.
        assert_eq!(shut(&msgs, false), vec![msg(0), Row::Thought { at: 1 }, Row::Group { range: 1..3, open: false }, msg(3), Row::Step { at: 4 }]);
    }

    #[test]
    fn thinking_stands_in_while_no_step_says_more() {
        // Nothing has come yet.
        assert_eq!(shut(&[user()], true), vec![msg(0), Row::Working, Row::Thinking { range: None, open: false }]);
        // The answer is being written.
        assert_eq!(shut(&[user(), say("a")], true), vec![msg(0), Row::Working, Row::Message { at: 1, settled: false }, Row::Thinking { range: None, open: false }]);
        // A thought without words yet.
        assert_eq!(shut(&[user(), think(" ")], true), vec![msg(0), Row::Working, Row::Thinking { range: None, open: false }]);
        // The latest step failed: its group opens from "Thinking".
        let msgs = vec![user(), done("Read"), bad("Bash")];
        assert_eq!(shut(&msgs, true), vec![msg(0), Row::Working, Row::Thinking { range: Some(1..3), open: false }]);
        assert_eq!(rows(&msgs, 0, true, &|k| k == 1).last(), Some(&Row::Thinking { range: Some(1..3), open: true }));
    }

    #[test]
    fn the_live_line_shows_what_runs_or_what_ran_last() {
        // A thought being thought shows in the line itself, not twice.
        assert_eq!(shut(&[user(), think("x")], true), vec![msg(0), Row::Working, Row::Live { range: 1..2, show: 1, open: false }]);
        // Then a tool runs: the thought keeps a line of its own over it.
        let msgs = vec![user(), think("x"), tool("Bash")];
        assert_eq!(shut(&msgs, true), vec![msg(0), Row::Working, Row::Thought { at: 1 }, Row::Live { range: 1..3, show: 2, open: false }]);
        // Opened, the list shows the thought.
        assert_eq!(rows(&msgs, 0, true, &|k| k == 1), vec![msg(0), Row::Working, Row::Live { range: 1..3, show: 2, open: true }]);
        // The tool came back and nothing followed: the line stays on it.
        assert_eq!(shut(&[user(), done("Bash")], true), vec![msg(0), Row::Working, Row::Live { range: 1..2, show: 1, open: false }]);
        // Of two calls the one still out is shown, wherever it is.
        assert_eq!(shut(&[user(), tool("Bash"), done("Read")], true)[2], Row::Live { range: 1..3, show: 1, open: false });
        // Steps the turn has written past, with one still out, keep a live line.
        assert_eq!(shut(&[user(), tool("Task"), say("meanwhile")], true), vec![msg(0), Row::Working, Row::Live { range: 1..2, show: 1, open: false }, Row::Message { at: 2, settled: false }]);
    }

    #[test]
    fn a_thought_with_no_step_around_it_is_one_row() {
        // The answer is written under the thought that led to it: the thought's own line, and no
        // group that would say "Thought" under it.
        let msgs = vec![user(), think("plan"), say("a")];
        assert_eq!(shut(&msgs, true), vec![msg(0), Row::Working, Row::Thought { at: 1 }, Row::Message { at: 2, settled: false }, Row::Thinking { range: None, open: false }]);
        assert_eq!(shut(&msgs, false), vec![msg(0), Row::Thought { at: 1 }, msg(2)]);
        // So is one that is not the thread's latest.
        let msgs = vec![user(), think("a"), say("x"), think("b"), say("y")];
        assert_eq!(shut(&msgs, false), vec![msg(0), Row::Thought { at: 1 }, Row::Message { at: 2, settled: false }, Row::Thought { at: 3 }, msg(4)]);
        // One without words is no row at all, and does not make a group of the other.
        let msgs = vec![user(), think(" "), think("b"), say("y")];
        assert_eq!(shut(&msgs, false), vec![msg(0), Row::Thought { at: 2 }, msg(3)]);
        // Several keep their group, with the latest over it.
        let msgs = vec![user(), think("a"), think("b"), say("y")];
        assert_eq!(shut(&msgs, false), vec![msg(0), Row::Thought { at: 2 }, Row::Group { range: 1..3, open: false }, msg(3)]);
    }

    #[test]
    fn a_steer_keeps_the_head_under_the_prompt_it_steered() {
        let msgs = vec![user(), done("Bash"), steer(), tool("Read")];
        assert_eq!(shut(&msgs, true), vec![msg(0), Row::Working, Row::Step { at: 1 }, msg(2), Row::Live { range: 3..4, show: 3, open: false }]);
    }

    #[test]
    fn a_finished_turn_folds_to_its_last_answer() {
        let msgs = vec![user(), done("Bash"), say("a"), done("Read"), say("done"), Message::Worked { secs: 42, stopped: false }];
        assert_eq!(shut(&msgs, false), vec![msg(0), Row::Fold { at: 1, secs: 42, open: false }, msg(4)]);
        // Opened: every part, and only the last answer is settled.
        assert_eq!(
            rows(&msgs, 0, false, &|k| k == TURN_KEY + 1),
            vec![msg(0), Row::Fold { at: 1, secs: 42, open: true }, Row::Step { at: 1 }, Row::Message { at: 2, settled: false }, Row::Step { at: 3 }, msg(4)]
        );
        // A turn before the running one stays folded.
        let mut both = msgs.clone();
        both.extend([user(), tool("Bash")]);
        assert_eq!(shut(&both, true), vec![msg(0), Row::Fold { at: 1, secs: 42, open: false }, msg(4), msg(6), Row::Working, Row::Live { range: 7..8, show: 7, open: false }]);
    }

    #[test]
    fn folds_keep_steers_changes_errors_and_the_latest_thought_in_sight() {
        let err = Message::Error { text: "boom".into() };
        let msgs = vec![user(), done("Bash"), say("a"), steer(), err.clone(), think("why"), done("Read"), say("done"), Message::Worked { secs: 3, stopped: false }];
        assert_eq!(folded_away(&msgs, 1, 9), vec![1..2, 2..3, 5..7]);
        assert_eq!(shut(&msgs, false), vec![msg(0), Row::Fold { at: 1, secs: 3, open: false }, msg(3), msg(4), Row::Thought { at: 5 }, msg(7)]);
        // The steps after the last answer fold away too.
        let msgs = vec![done("Bash"), say("a"), done("Read"), say("done"), done("Bash"), Message::Worked { secs: 3, stopped: false }];
        assert_eq!(folded_away(&msgs, 0, 6), vec![0..1, 1..2, 2..3, 4..5]);
        // No answer: the last steps show.
        let msgs = vec![done("Bash"), Message::Worked { secs: 3, stopped: false }];
        assert!(folded_away(&msgs, 0, 2).is_empty());
        assert_eq!(shut(&msgs, false), vec![Row::Fold { at: 0, secs: 3, open: false }, Row::Step { at: 0 }]);
    }

    #[test]
    fn a_turn_that_was_stopped_stays_open_and_says_so() {
        let stopped = |secs: u64| Message::Worked { secs, stopped: true };
        let msgs = vec![user(), done("Bash"), say("a"), done("Read"), say("so far"), stopped(12), user()];
        assert_eq!(
            shut(&msgs, false),
            vec![msg(0), Row::Step { at: 1 }, Row::Message { at: 2, settled: false }, Row::Step { at: 3 }, msg(4), Row::Stopped { at: 5, early: false }, msg(6)]
        );
        // Stopped before anything had come.
        assert_eq!(shut(&[user(), stopped(0)], false), vec![msg(0), Row::Stopped { at: 1, early: true }]);
        // The files it had changed by then are on the card of what it had said.
        let mut msgs = vec![user(), say("so far"), stopped(3), files()];
        assert_eq!(shut(&msgs, false), vec![msg(0), msg(1), Row::Stopped { at: 2, early: false }]);
        assert_eq!(card_in(&msgs, 1), Some(3));
        msgs.remove(1);
        assert_eq!(shut(&msgs, false), vec![msg(0), Row::Stopped { at: 1, early: true }, msg(2)], "it had said nothing: they are on a card of their own");
    }

    #[test]
    fn a_turns_files_are_on_the_card_of_its_last_answer() {
        let msgs = vec![user(), say("a"), done("Edit"), say("done"), Message::Worked { secs: 4, stopped: false }, files(), user(), say("b")];
        assert_eq!((card_in(&msgs, 1), card_in(&msgs, 3), card_in(&msgs, 7)), (None, Some(5), None));
        assert_eq!(shut(&msgs, false), vec![msg(0), Row::Fold { at: 1, secs: 4, open: false }, msg(3), msg(6), msg(7)]);
        // The answer is above what the timeline shows: the files keep a row of their own.
        assert_eq!(rows(&msgs, 4, false, &|_| false), vec![msg(5), msg(6), msg(7)]);
        // So they do in a turn without an answer.
        let msgs = vec![user(), done("Edit"), files()];
        assert_eq!(shut(&msgs, false), vec![msg(0), Row::Step { at: 1 }, msg(2)]);
        // A place that was kept free for them and is not needed is nothing at all.
        let worked = || Message::Worked { secs: 4, stopped: false };
        let msgs = vec![user(), say("a"), worked(), Message::Changes { files: vec![] }, user(), done("Edit"), worked(), Message::Changes { files: vec![] }];
        assert_eq!(card_in(&msgs, 1), None);
        assert_eq!(shut(&msgs, false), vec![msg(0), msg(1), msg(4), Row::Fold { at: 5, secs: 4, open: false }, Row::Step { at: 5 }]);
    }

    #[test]
    fn a_compaction_is_a_line_and_no_step() {
        use polaris_core::compaction::{Compaction, note};
        let with = |before: Vec<Message>, news: &[Compaction], after: Vec<Message>| {
            let mut msgs = before;
            for n in news {
                note(&mut msgs, *n);
            }
            msgs.extend(after);
            msgs
        };
        let done_well = Compaction::Done { before: None, after: None };
        // While it runs it is what the turn is doing: nothing stands under it.
        let msgs = with(vec![user(), done("Bash"), done("Read")], &[Compaction::Running], vec![]);
        assert_eq!(shut(&msgs, true), vec![msg(0), Row::Working, Row::Group { range: 1..3, open: false }, Row::Compaction { at: 3, active: true }]);
        // Over, the agent goes on.
        let msgs = with(vec![user(), done("Bash")], &[Compaction::Running, done_well], vec![]);
        assert_eq!(shut(&msgs, true), vec![msg(0), Row::Working, Row::Step { at: 1 }, Row::Compaction { at: 2, active: false }, Row::Thinking { range: None, open: false }]);
        // The steps around it are lists of their own.
        let msgs = with(vec![user(), done("Bash"), done("Read")], &[done_well], vec![done("Bash"), done("Read"), say("done"), Message::Worked { secs: 9, stopped: false }]);
        let open = |k: usize| k == TURN_KEY + 1;
        let whole = vec![msg(0), Row::Fold { at: 1, secs: 9, open: true }, Row::Group { range: 1..3, open: false }, Row::Compaction { at: 3, active: false }, Row::Group { range: 4..6, open: false }, msg(6)];
        assert_eq!(rows(&msgs, 0, false, &open), whole);
        assert_eq!(shut(&msgs, false), vec![msg(0), Row::Fold { at: 1, secs: 9, open: false }, msg(6)], "it folds away with them");
        // With no other work in its turn it stays, and there is nothing to fold.
        let msgs = with(vec![user()], &[done_well], vec![say("done"), Message::Worked { secs: 9, stopped: false }]);
        assert_eq!(shut(&msgs, false), vec![msg(0), Row::Compaction { at: 1, active: false }, msg(2)]);
        // Nor when it was all there was to do.
        let msgs = with(vec![user()], &[done_well], vec![Message::Worked { secs: 9, stopped: false }]);
        assert_eq!(shut(&msgs, false), vec![msg(0), Row::Compaction { at: 1, active: false }]);
    }

    #[test]
    fn a_turn_cut_short_shows_all_of_it() {
        // No "Worked" marker and nothing running: stopped within its first second, or the app closed.
        let msgs = vec![user(), done("Bash"), done("Read"), say("so far")];
        assert_eq!(shut(&msgs, false), vec![msg(0), Row::Group { range: 1..3, open: false }, msg(3)]);
    }

    #[test]
    fn the_head_leads_when_the_running_turn_began_out_of_sight() {
        let msgs = vec![user(), done("Bash"), say("a"), tool("Read")];
        assert_eq!(rows(&msgs, 2, true, &|_| false), vec![Row::Working, Row::Message { at: 2, settled: false }, Row::Live { range: 3..4, show: 3, open: false }]);
    }

    #[test]
    fn work_rows_that_follow_one_another_are_one_list() {
        let list = shut(&[user(), think("x"), tool("Bash")], true);
        assert_eq!(list.iter().map(Row::is_work).collect::<Vec<_>>(), [false, false, true, true]);
    }

    #[test]
    fn a_group_reads_as_a_sentence() {
        let items = vec![done("Bash"), done("Read"), done("Bash"), think("x")];
        assert_eq!(summary(&items), ("hammer", "Ran 2 commands and read 1 file".to_owned()));
        assert_eq!(summary(&[done("Bash"), done("Bash")]), ("terminal", "Ran 2 commands".to_owned()));
        // Two edits of one file are one changed file; an edit that names none counts for itself.
        let items = vec![call("Edit", "src/a.rs"), done("Grep"), call("Write", "src/a.rs"), call("Edit", "src/b.rs"), done("Edit")];
        assert_eq!(summary(&items).1, "Changed 3 files and searched code 1 time");
        // At most two kinds are named, commands and edits first; the rest is counted.
        let items = vec![done("Read"), done("Grep"), done("Bash"), done("WebSearch"), done("Edit"), done("mcp__notes__list")];
        assert_eq!(summary(&items).1, "Ran 1 command, changed 1 file, and performed 4 other actions");
        let items = vec![done("Read"), done("Grep"), done("WebFetch")];
        assert_eq!(summary(&items).1, "Read 1 file, searched code 1 time, and performed 1 other action");
        assert_eq!(summary(&[done("TodoWrite"), done("Task"), done("Task")]).1, "Updated the plan and ran 2 agents");
        assert_eq!(summary(&[done("mcp__notes__list")]), ("wrench", "Used 1 tool".to_owned()));
        // Thoughts alone; one without words does not count.
        assert_eq!(summary(&[think("x")]), ("brain", "Thought".to_owned()));
        assert_eq!(summary(&[think("x"), think(" "), think("y")]).1, "Thought (×2)");
    }

    #[test]
    fn steps_read_as_what_was_done() {
        assert_eq!(label("Bash", "cargo test --lib"), "cargo test --lib");
        assert_eq!(label("Read", "src/queue.ts"), "Read src/queue.ts");
        assert_eq!(label("Edit", " src/math.ts "), "src/math.ts");
        assert_eq!(label("Grep", "drain"), "Searched drain");
        assert_eq!(label("WebFetch", "example.org"), "Looked up example.org");
        assert_eq!(label("Task", "check the tests"), "Ran an agent: check the tests");
        assert_eq!(label("TodoWrite", "anything"), "Updated the plan");
        // A tool this app has no words for keeps its name.
        assert_eq!(label("mcp__notes__list", "today"), "mcp__notes__list today");
        assert_eq!(label("mcp__notes__list", ""), "mcp__notes__list");
        assert_eq!(label("mcp__notes__list", r#"{"day":"today"}"#), "mcp__notes__list");
        assert_eq!(given(r#" {"day":"today","all":true} "#), "{\n  \"all\": true,\n  \"day\": \"today\"\n}");
        assert_eq!((given("{ npm test; }"), given("echo \u{202e}x\n")), ("{ npm test; }".to_owned(), "echo \\u{202e}x".to_owned()));
        // A long command is on one line, and that only begins it.
        assert_eq!(label("Bash", "cd rust &&\n  cargo test"), "cd rust && cargo test");
        assert_eq!(label("Bash", &"x".repeat(300)), format!("{}…", "x".repeat(160)));
        assert_eq!([label("Bash", ""), label("Read", ""), label("Edit", "")], ["Ran a command", "Read file", "Changed a file"]);
        // Alone, an edit reads as its summary would.
        assert_eq!(lone_label(&call("Edit", "src/math.ts")), "Changed 1 file");
        assert_eq!(lone_label(&call("Bash", "ls")), "ls");
    }

    #[test]
    fn the_live_line_names_the_program_and_stays_in_the_present() {
        assert_eq!(live_label(&call("Bash", "npm test -- export")), "Running npm");
        assert_eq!(live_label(&call("Bash", "cd rust && RUSTFLAGS=-Dwarnings cargo test")), "Running cargo");
        assert_eq!(live_label(&call("Bash", "sudo /usr/bin/apt-get update | tee log")), "Running apt-get");
        assert_eq!(live_label(&call("Bash", r#""C:\Program Files\Git\bin\git.exe" status"#)), "Running git");
        assert_eq!(live_label(&call("Bash", "cd rust")), "Running cd");
        assert_eq!(live_label(&call("Bash", "# all of them\nset -e\ncd rust\nmake all")), "Running make");
        for shell in ["for x in a b; do npm test; done", "cd rust && if [ -f a ]; then make; fi", "(cd rust; make)", "$tools = 5; make"] {
            assert_eq!(live_label(&call("Bash", shell)), "Running command", "{shell}");
        }
        assert_eq!(live_label(&call("Bash", "$HOME/.bun/bin/bun test")), "Running bun");
        assert_eq!(live_label(&done("Bash")), "Running command");
        assert_eq!(live_label(&call("Read", "src/a.rs")), "Read src/a.rs");
        assert_eq!(live_label(&think("  The queue\n drains twice. ")), "The queue drains twice.");
        assert_eq!(live_label(&think(" \n")), "Thinking");
    }

    #[test]
    fn a_thought_shows_its_own_words() {
        assert_eq!(thought_label("  The queue\n drains twice. ", "Thought"), "The queue drains twice.");
        assert_eq!(thought_label(" \n", "Thinking"), "Thinking");
        // Codex puts a title in bold over each of its thoughts.
        let thought = "**Planning the _first_ step**\n\nI look at `a_b.rs` and 2 * 3 * 4.\n\n- one\n- two\n\n> three";
        assert_eq!(thought_label(thought, "Thought"), "Planning the first step I look at a_b.rs and 2 * 3 * 4. one two three");
        assert!(thought_label(&"\u{e9}".repeat(5000), "Thought").len() <= 600);
    }
}
