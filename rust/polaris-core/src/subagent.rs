//! Agents that another agent starts for a part of its work (Claude Code's `Agent` tool; the
//! Electron app's subagent rows, `V2SubagentGroup` and `V2LifecycleRow`).
//!
//! A subagent is known by the tool call that started it. That call stays in the thread's
//! messages as the plain step it is, so a build from before still shows it; what the subagent
//! itself did (its steps, what it said, how it ended) is kept beside the messages, in
//! `Thread::subagents`, and the timeline draws the call as a subagent row when there is one.

use crate::background::Work;
use crate::model::{Message, SubStatus, Subagent, Thread};
use crate::provider::{AgentEvent, SubState};

impl Thread {
    pub fn subagent(&self, id: &str) -> Option<&Subagent> {
        self.subagents.iter().find(|s| s.id == id)
    }

    /// The subagent that goes by `name`: that of the call that started it, or the provider's.
    pub fn sub_named(&self, name: &str) -> Option<&Subagent> {
        self.subagent(name).or_else(|| self.subagents.iter().rev().find(|s| s.task.as_deref() == Some(name)))
    }

    /// A subagent began, or how it is doing changed. One that is not known yet is noted when
    /// the news says what it is (a title); news of an agent that was resumed under another
    /// call reaches it through the provider's own name for it (`task`).
    pub fn sub_state(&mut self, id: &str, state: SubState, now: u64) {
        let known = self.subagents.iter().position(|s| s.id == id).or_else(|| state.task.as_ref().and_then(|task| self.subagents.iter().position(|s| s.task.as_ref() == Some(task))));
        let sub = match known {
            Some(i) => &mut self.subagents[i],
            None => {
                let Some(title) = state.title.clone() else { return };
                self.subagents.push(Subagent { id: id.to_owned(), task: None, title, kind: None, prompt: String::new(), status: SubStatus::Running, background: false, doing: None, steps: vec![], started_at: now, ended_at: None, tokens: None });
                self.subagents.last_mut().unwrap()
            }
        };
        if let Some(title) = state.title.filter(|t| !t.trim().is_empty()) {
            sub.title = title;
        }
        if let Some(prompt) = state.prompt.filter(|p| !p.is_empty()) {
            sub.prompt = prompt;
        }
        sub.task = state.task.or(sub.task.take());
        sub.kind = state.kind.or(sub.kind.take());
        sub.doing = state.doing.or(sub.doing.take());
        sub.tokens = state.tokens.or(sub.tokens);
        sub.background |= state.background;
        if let Some(status) = state.status {
            sub.status = status;
            sub.ended_at = (status != SubStatus::Running).then_some(now);
        }
    }

    /// Something the subagent `parent` ([`Thread::sub_named`]) did: it goes to its own steps.
    /// `false`: there is no such subagent.
    pub fn sub_event(&mut self, parent: &str, event: AgentEvent) -> bool {
        let Some(id) = self.sub_named(parent).map(|s| s.id.clone()) else { return false };
        let Some(sub) = self.subagents.iter_mut().find(|s| s.id == id) else { return false };
        match event {
            AgentEvent::Text(text) => match sub.steps.last_mut() {
                Some(Message::Assistant { text: said, .. }) => {
                    said.push_str("\n\n");
                    said.push_str(&text);
                }
                _ => sub.steps.push(Message::Assistant { text, at: None }),
            },
            AgentEvent::Thinking(text) => sub.steps.push(Message::Thinking { text }),
            AgentEvent::ToolUse { id, name, summary } => sub.steps.push(Message::Tool { id, name, summary, output: None, is_error: false }),
            AgentEvent::ToolAbout { id, summary: words } => {
                if let Some(Message::Tool { summary, .. }) = step(&mut sub.steps, &id) {
                    *summary = words;
                }
            }
            AgentEvent::ToolResult { id, output, is_error } => {
                if let Some(Message::Tool { output: out, is_error: failed, .. }) = step(&mut sub.steps, &id) {
                    (*out, *failed) = (Some(output), is_error);
                }
            }
            AgentEvent::Error(text) => sub.steps.push(Message::Error { text }),
            _ => {}
        }
        true
    }

    /// The call that started a subagent has its result. An agent that works in the foreground
    /// is done with that; one in the background has only been started.
    pub fn sub_result(&mut self, id: &str, is_error: bool, now: u64) {
        if let Some(sub) = self.subagents.iter_mut().find(|s| s.id == id && !s.background && s.status == SubStatus::Running) {
            sub.status = if is_error { SubStatus::Failed } else { SubStatus::Completed };
            sub.ended_at = Some(now);
        }
    }

    /// The turn is over: an agent still at work went with it, unless it is part of the `work` that
    /// goes on.
    pub fn subs_stop(&mut self, now: u64, work: &[Work]) {
        let goes_on: Vec<String> = work.iter().filter_map(|w| self.sub_named(w.call.as_ref()?)).map(|s| s.id.clone()).collect();
        for sub in self.subagents.iter_mut().filter(|s| s.status == SubStatus::Running && !goes_on.contains(&s.id)) {
            sub.status = SubStatus::Stopped;
            sub.ended_at = Some(now);
        }
    }
}

/// The last step among `messages` that goes by the id.
pub fn step<'a>(messages: &'a mut [Message], id: &str) -> Option<&'a mut Message> {
    messages.iter_mut().rev().find(|m| matches!(m, Message::Tool { id: step, .. } if step == id))
}

/// The app has started and no turn runs: an agent that was still at work when the app closed
/// went with its turn, when the thread last changed. `true`: there was one.
pub fn stop_all(threads: &mut [Thread]) -> bool {
    let mut changed = false;
    for t in threads.iter_mut().filter(|t| t.subagents.iter().any(|s| s.status == SubStatus::Running)) {
        t.subs_stop(t.updated_at, &[]);
        changed = true;
    }
    changed
}

/// How a group of subagents is doing, as its row says it (`summarizeSubagentStatuses`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Working,
    Failed,
    Completed,
    Inactive,
}

/// The row's two lines for a group: "2 subagents", and "1 working" or "✓ completed".
pub fn summary(group: &[&Subagent]) -> (String, String, Tone) {
    let count = |status: SubStatus| group.iter().filter(|s| s.status == status).count();
    let (working, failed, stopped) = (count(SubStatus::Running), count(SubStatus::Failed), count(SubStatus::Stopped));
    let label = format!("{} subagent{}", group.len(), if group.len() == 1 { "" } else { "s" });
    let (status, tone) = if working > 0 {
        (format!("{working} working"), Tone::Working)
    } else if failed > 0 {
        (format!("{failed} failed"), Tone::Failed)
    } else if stopped > 0 {
        (format!("{stopped} stopped"), Tone::Inactive)
    } else {
        ("✓ completed".to_owned(), Tone::Completed)
    };
    (label, status, tone)
}

/// One agent's status word (`STATUS_VISUALS`).
pub fn status_label(status: SubStatus) -> &'static str {
    match status {
        SubStatus::Running => "Running",
        SubStatus::Completed => "Completed",
        SubStatus::Failed => "Failed",
        SubStatus::Stopped => "Stopped",
    }
}

/// The line under an agent's title: what it is doing while it works, and afterwards the first
/// line of what it said last.
pub fn detail(sub: &Subagent) -> Option<String> {
    let line = |s: &str| s.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_owned);
    if sub.status == SubStatus::Running {
        return sub.doing.as_deref().and_then(line);
    }
    sub.steps.iter().rev().find_map(|m| if let Message::Assistant { text, .. } = m { line(text) } else { None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::background::Kind;
    use crate::model::ProviderKind;

    fn thread() -> Thread {
        Thread::new("t".into(), "p".into(), ProviderKind::Claude, "Subagents".into(), 0)
    }

    fn started(title: &str) -> SubState {
        SubState { title: Some(title.into()), status: Some(SubStatus::Running), ..Default::default() }
    }

    #[test]
    fn a_request_says_which_subagent_it_comes_from() {
        let mut t = thread();
        t.sub_state("call1", SubState { task: Some("child-7".into()), ..started("Audit math.ts") }, 10);
        let ask = |helper: Option<&str>| crate::provider::Ask { helper: helper.map(str::to_owned), ..Default::default() };
        assert_eq!(t.asked_by(&ask(None)), None, "the agent itself");
        assert_eq!(t.asked_by(&ask(Some("child-7"))), Some("Audit math.ts"));
        assert_eq!(t.asked_by(&ask(Some("child-8"))), Some("Subagent"), "one that nobody told of");
    }

    #[test]
    fn a_subagent_gathers_its_own_steps() {
        let mut t = thread();
        t.sub_state("call1", started("Audit math.ts"), 10);
        assert!(t.sub_event("call1", AgentEvent::Thinking("look first".into())));
        assert!(t.sub_event("call1", AgentEvent::ToolUse { id: "c1".into(), name: "Read".into(), summary: "src/math.ts".into() }));
        assert!(t.sub_event("call1", AgentEvent::ToolResult { id: "c1".into(), output: "export const add".into(), is_error: false }));
        // What a step is about may be known only later (a web search of Codex's).
        assert!(t.sub_event("call1", AgentEvent::ToolUse { id: "c2".into(), name: "WebSearch".into(), summary: String::new() }));
        assert!(t.sub_event("call1", AgentEvent::ToolAbout { id: "c2".into(), summary: "ticket prices".into() }));
        assert!(t.sub_event("call1", AgentEvent::Text("One bug.".into())));
        assert!(t.sub_event("call1", AgentEvent::Text("Fixed it.".into())));
        assert!(!t.sub_event("nobody", AgentEvent::Text("lost".into())), "no such subagent");
        let sub = t.subagent("call1").unwrap();
        assert_eq!(sub.steps.len(), 4);
        assert!(matches!(&sub.steps[1], Message::Tool { name, output: Some(out), is_error: false, .. } if name == "Read" && out == "export const add"));
        assert!(matches!(&sub.steps[2], Message::Tool { name, summary, .. } if name == "WebSearch" && summary == "ticket prices"));
        assert!(matches!(&sub.steps[3], Message::Assistant { text, .. } if text == "One bug.\n\nFixed it."));
        // Nothing of it went into the thread's own messages.
        assert!(t.messages.is_empty());
    }

    #[test]
    fn news_updates_what_is_known_and_keeps_the_rest() {
        let mut t = thread();
        t.sub_state("call1", SubState { kind: Some("Explore".into()), prompt: Some("Find the tests".into()), task: Some("a44".into()), ..started("Find tests") }, 10);
        t.sub_state("call1", SubState { doing: Some("Reading src/math.ts".into()), tokens: Some(5400), ..Default::default() }, 12);
        let sub = t.subagent("call1").unwrap();
        assert_eq!((sub.title.as_str(), sub.kind.as_deref(), sub.prompt.as_str()), ("Find tests", Some("Explore"), "Find the tests"));
        assert_eq!((sub.doing.as_deref(), sub.tokens, sub.status, sub.started_at), (Some("Reading src/math.ts"), Some(5400), SubStatus::Running, 10));
        t.sub_state("call1", SubState { status: Some(SubStatus::Completed), ..Default::default() }, 30);
        let sub = t.subagent("call1").unwrap();
        assert_eq!((sub.status, sub.ended_at), (SubStatus::Completed, Some(30)));
        // News without a title of an agent nobody knows says nothing worth noting.
        t.sub_state("call9", SubState { doing: Some("x".into()), ..Default::default() }, 31);
        assert_eq!(t.subagents.len(), 1);
    }

    #[test]
    fn an_agent_resumed_under_another_call_is_the_same_agent() {
        let mut t = thread();
        t.sub_state("call1", SubState { task: Some("a44".into()), status: Some(SubStatus::Completed), ..started("Audit math.ts") }, 10);
        // `SendMessage` wakes it: the news comes under the new call, with the agent's own name.
        t.sub_state("call2", SubState { task: Some("a44".into()), ..started("Audit math.ts") }, 50);
        assert_eq!(t.subagents.len(), 1);
        let sub = t.subagent("call1").unwrap();
        assert_eq!((sub.status, sub.ended_at), (SubStatus::Running, None));
    }

    #[test]
    fn nothing_is_left_running_when_the_app_starts() {
        let mut t = thread();
        t.sub_state("done", SubState { status: Some(SubStatus::Completed), ..started("Check the build") }, 10);
        t.sub_state("cut", started("Watch the logs"), 12);
        t.updated_at = 30;
        let mut all = vec![t, thread()];
        assert!(stop_all(&mut all));
        assert_eq!(all[0].subagent("cut").map(|s| (s.status, s.ended_at)), Some((SubStatus::Stopped, Some(30))), "stopped when the thread last changed");
        assert_eq!(all[0].subagent("done").map(|s| (s.status, s.ended_at)), Some((SubStatus::Completed, Some(10))));
        assert!(!stop_all(&mut all), "nothing left to change");
    }

    #[test]
    fn the_calls_result_ends_a_foreground_agent_only() {
        let mut t = thread();
        t.sub_state("front", started("Check the build"), 10);
        t.sub_state("back", SubState { background: true, ..started("Watch the logs") }, 10);
        t.sub_result("front", false, 20);
        t.sub_result("back", false, 11);
        assert_eq!(t.subagent("front").map(|s| (s.status, s.ended_at)), Some((SubStatus::Completed, Some(20))));
        assert_eq!(t.subagent("back").map(|s| s.status), Some(SubStatus::Running), "only started so far");
        // A failed call is a failed agent; a result that comes again changes nothing.
        t.sub_state("bad", started("Break it"), 12);
        t.sub_result("bad", true, 13);
        t.sub_result("bad", false, 14);
        assert_eq!(t.subagent("bad").map(|s| (s.status, s.ended_at)), Some((SubStatus::Failed, Some(13))));
        // What still runs when the turn ends went with it, unless it goes on in the background.
        let goes_on = Work { id: "a7".into(), kind: Kind::Subagent, about: "Watch the logs".into(), call: Some("back".into()) };
        t.subs_stop(30, &[goes_on]);
        assert_eq!(t.subagent("back").map(|s| s.status), Some(SubStatus::Running));
        t.subs_stop(40, &[]);
        assert_eq!(t.subagent("back").map(|s| (s.status, s.ended_at)), Some((SubStatus::Stopped, Some(40))));
        assert_eq!(t.subagent("front").map(|s| s.status), Some(SubStatus::Completed));
    }

    #[test]
    fn a_group_says_how_it_is_doing() {
        let mut t = thread();
        for id in ["a", "b", "c"] {
            t.sub_state(id, started(id), 1);
        }
        let all = |t: &Thread| summary(&t.subagents.iter().collect::<Vec<_>>());
        assert_eq!(all(&t), ("3 subagents".into(), "3 working".into(), Tone::Working));
        t.sub_result("a", false, 2);
        t.sub_result("b", true, 2);
        assert_eq!(all(&t), ("3 subagents".into(), "1 working".into(), Tone::Working));
        t.sub_result("c", false, 3);
        assert_eq!(all(&t), ("3 subagents".into(), "1 failed".into(), Tone::Failed));
        assert_eq!(summary(&[t.subagent("a").unwrap()]), ("1 subagent".into(), "✓ completed".into(), Tone::Completed));
        t.sub_state("d", started("d"), 4);
        t.subs_stop(5, &[]);
        assert_eq!(summary(&[t.subagent("d").unwrap()]), ("1 subagent".into(), "1 stopped".into(), Tone::Inactive));
    }

    #[test]
    fn the_line_under_a_title_is_what_it_does_then_what_it_said() {
        let mut t = thread();
        t.sub_state("a", SubState { doing: Some("Reading src/math.ts".into()), ..started("Audit") }, 1);
        assert_eq!(detail(t.subagent("a").unwrap()).as_deref(), Some("Reading src/math.ts"));
        t.sub_event("a", AgentEvent::Text("\n  Found one bug.\nIt is fixed.".into()));
        t.sub_result("a", false, 2);
        assert_eq!(detail(t.subagent("a").unwrap()).as_deref(), Some("Found one bug."));
        t.sub_state("b", started("Quiet"), 1);
        assert_eq!(detail(t.subagent("b").unwrap()), None);
    }

    #[test]
    fn subagents_are_kept_with_the_thread_and_old_files_have_none() {
        let mut t = thread();
        t.sub_state("call1", SubState { kind: Some("Explore".into()), ..started("Find tests") }, 10);
        t.sub_event("call1", AgentEvent::Text("Two files.".into()));
        let json = serde_json::to_string(&t).unwrap();
        let back: Thread = serde_json::from_str(&json).unwrap();
        assert_eq!(back.subagents.len(), 1);
        assert_eq!((back.subagents[0].title.as_str(), back.subagents[0].steps.len()), ("Find tests", 1));
        let plain = serde_json::to_string(&thread()).unwrap();
        assert!(!plain.contains("subagents"), "{plain}");
        assert!(serde_json::from_str::<Thread>(&plain).unwrap().subagents.is_empty());
    }
}
