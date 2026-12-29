//! The agents a Codex agent starts for a part of its work. The app-server tells of them on the
//! turn's own connection, each under a thread of its own: what one does goes under its row
//! (`subagent.rs`), and the end of its turn is not the end of ours (`CodexAdapterV2.ts` in the
//! Electron app).

use super::items::{tool_item, tool_result};
use super::turn::Tally;
use crate::background::{Kind, Outcome, Report, Work};
use crate::model::SubStatus;
use crate::provider::{AgentEvent, SubState, doing, short};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

#[derive(Default)]
pub(super) struct Agents {
    /// By Codex's name for the agent, which is its thread's.
    all: BTreeMap<String, Agent>,
    /// The calls that made a row.
    rows: HashSet<String>,
}

#[derive(Default)]
struct Agent {
    /// Its row goes by the agent's name now. What came of the agent before that is `held`.
    known: bool,
    held: Vec<AgentEvent>,
    /// Another subagent started it. That is a step of the other one, and this one has no row.
    inner: bool,
    /// What it is for, if this program started it.
    title: String,
    /// The call that did, which its row goes by.
    call: Option<String>,
    /// It works.
    at_work: bool,
    /// Its turn that runs.
    turn: Option<String>,
    /// It began in this turn of ours, and how it ended was not told yet.
    open: bool,
    /// It said something itself.
    said: bool,
    /// How it ended last, until that is asked for.
    report: Option<Report>,
    tally: Tally,
    model: Option<String>,
}

impl Agents {
    /// Some agent has not finished yet.
    pub fn at_work(&self) -> bool {
        self.all.values().any(|agent| agent.at_work)
    }

    /// Whether the agent of `thread` has not.
    pub fn works(&self, thread: &str) -> bool {
        self.all.get(thread).is_some_and(|agent| agent.at_work)
    }

    /// Those that have not, as work that goes on beside the turn and after it.
    pub fn work(&self) -> impl Iterator<Item = Work> {
        let at_work = self.all.iter().filter(|(_, agent)| agent.at_work);
        at_work.map(|(thread, agent)| {
            // One from before this program is found by its thread.
            let call = (!agent.inner).then(|| agent.call.as_ref().unwrap_or(thread).clone());
            Work { id: thread.clone(), kind: Kind::Subagent, about: agent.title.clone(), call }
        })
    }

    /// Their turns that run: the thread of each, and the turn's name.
    pub fn running(&self) -> impl Iterator<Item = (&str, &str)> {
        self.all.iter().filter_map(|(thread, agent)| Some((thread.as_str(), agent.turn.as_deref()?)))
    }

    /// Those that ended since this was asked for last. One that another agent started is its
    /// concern.
    pub fn ended(&mut self) -> Vec<Report> {
        let all = self.all.values_mut().filter_map(|agent| agent.report.take().filter(|_| !agent.inner));
        all.collect()
    }

    /// What they took in and gave out since the last time, with the model where it is known.
    pub fn spent(&mut self) -> impl Iterator<Item = (Option<&str>, (u64, u64))> {
        let all = self.all.values_mut().map(|agent| (agent.model.as_deref(), agent.tally.take()));
        all.filter(|(_, spent)| *spent != (0, 0))
    }

    /// An item of the turn's own thread, begun or (`done`) over. `None`: it is not about agents.
    /// Waiting for one, or giving it more to do, is no step of its own.
    pub fn call(&mut self, item: &Value, done: bool) -> Option<Vec<AgentEvent>> {
        let word = Word::of(item)?;
        let id = item["id"].as_str().unwrap_or_default();
        let starts = word.starts.as_ref().map(|(title, _)| title.clone());
        let mut out = vec![];
        if let Some((title, prompt)) = word.starts {
            let row = |state: SubState| AgentEvent::SubState { id: id.to_owned(), state };
            if self.rows.insert(id.to_owned()) {
                out.push(AgentEvent::ToolUse { id: id.to_owned(), name: "Agent".into(), summary: title.clone() });
                out.push(row(SubState { title: Some(title), prompt, status: Some(SubStatus::Running), background: true, ..Default::default() }));
            }
            for thread in &word.threads {
                out.push(row(SubState { task: Some(thread.clone()), ..Default::default() }));
            }
            if done {
                let failed = word.threads.is_empty();
                if failed {
                    out.push(row(SubState { status: Some(SubStatus::Failed), ..Default::default() }));
                }
                out.push(AgentEvent::ToolResult { id: id.to_owned(), output: String::new(), is_error: failed });
            }
        }
        for thread in word.threads {
            let agent = self.all.entry(thread).or_default();
            if let Some(title) = &starts {
                agent.open |= !agent.known;
                (agent.title, agent.call) = (title.clone(), Some(id.to_owned()));
            }
            agent.known = true;
            agent.model = agent.model.take().or_else(|| item["model"].as_str().filter(|m| !m.is_empty()).map(str::to_owned));
            out.append(&mut agent.held);
        }
        for (thread, status, message) in word.ends {
            let agent = self.all.entry(thread.clone()).or_default();
            let end = agent.end(&thread, status, message);
            if agent.known {
                out.extend(end);
            }
        }
        Some(out)
    }

    /// Codex says something of a thread that is not the turn's own.
    pub fn news(&mut self, thread: &str, method: &str, p: &Value) -> Vec<AgentEvent> {
        let agent = self.all.entry(thread.to_owned()).or_default();
        let mut out = vec![];
        match method {
            "thread/status/changed" => agent.at_work = p["status"]["type"] == "active",
            "thread/settings/updated" => agent.model = p["threadSettings"]["model"].as_str().map(str::to_owned).or(agent.model.take()),
            "turn/started" => {
                (agent.at_work, agent.open, agent.said, agent.report) = (true, true, false, None);
                agent.turn = p["turn"]["id"].as_str().map(str::to_owned);
                out.push(state(thread, SubState { status: Some(SubStatus::Running), ..Default::default() }));
            }
            "turn/completed" => {
                (agent.at_work, agent.turn) = (false, None);
                let status = match p["turn"]["status"].as_str() {
                    Some("completed") => SubStatus::Completed,
                    Some("failed") => SubStatus::Failed,
                    _ => SubStatus::Stopped,
                };
                out.extend(agent.end(thread, status, p["turn"]["error"]["message"].as_str()));
            }
            "thread/tokenUsage/updated" => {
                agent.tally.told(&p["tokenUsage"], true);
                out.push(state(thread, SubState { tokens: p["tokenUsage"]["total"]["totalTokens"].as_u64(), ..Default::default() }));
            }
            "item/started" => out.extend(self.step(thread, &p["item"], false)),
            "item/completed" => out.extend(self.step(thread, &p["item"], true)),
            _ => {}
        }
        let agent = self.all.entry(thread.to_owned()).or_default();
        if agent.known {
            return out;
        }
        if !agent.inner {
            agent.held.append(&mut out);
        }
        vec![]
    }

    /// An item of an agent's own thread. What it writes and thinks comes whole.
    fn step(&mut self, thread: &str, item: &Value, done: bool) -> Vec<AgentEvent> {
        let under = |event: AgentEvent| AgentEvent::Sub { parent: thread.to_owned(), event: Box::new(event) };
        let begins = |name: String, summary: String| {
            [
                state(thread, SubState { doing: Some(doing(&name, &summary)), ..Default::default() }),
                under(AgentEvent::ToolUse { id: item["id"].as_str().unwrap_or_default().to_owned(), name, summary }),
            ]
        };
        if let Some(word) = Word::of(item) {
            for inner in word.threads.into_iter().chain(word.ends.into_iter().map(|(inner, ..)| inner)) {
                let agent = self.all.entry(inner).or_default();
                agent.inner = true;
                if let Some((title, _)) = &word.starts {
                    agent.title.clone_from(title);
                }
            }
            return match word.starts {
                Some((title, _)) if !done => begins("Agent".into(), title).into(),
                Some(_) => vec![under(AgentEvent::ToolResult { id: item["id"].as_str().unwrap_or_default().to_owned(), output: String::new(), is_error: item["status"] == "failed" })],
                None => vec![],
            };
        }
        match item["type"].as_str() {
            Some("agentMessage") if done => {
                let Some(text) = item["text"].as_str().filter(|text| !text.trim().is_empty()) else { return vec![] };
                self.all.entry(thread.to_owned()).or_default().said = true;
                vec![under(AgentEvent::Text(text.to_owned()))]
            }
            Some("reasoning") if done => {
                let parts: Vec<&str> = item["summary"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                if parts.is_empty() { vec![] } else { vec![under(AgentEvent::Thinking(parts.join("\n\n")))] }
            }
            _ if done => tool_result(item).into_iter().map(under).collect(),
            _ => tool_item(item).map(|(_, name, summary)| begins(name, summary).into()).unwrap_or_default(),
        }
    }
}

impl Agent {
    /// The agent came to its end, which more than one message says. `message`: what it left
    /// behind, or why it failed.
    fn end(&mut self, thread: &str, status: SubStatus, message: Option<&str>) -> Vec<AgentEvent> {
        self.at_work = false;
        if !std::mem::take(&mut self.open) {
            return vec![];
        }
        let outcome = match status {
            SubStatus::Failed => Outcome::Failed,
            SubStatus::Stopped => Outcome::Stopped,
            _ => Outcome::Completed,
        };
        self.report = Some(Report { kind: Kind::Subagent, about: self.title.clone(), outcome, code: None });
        let message = message.filter(|m| !m.trim().is_empty()).and_then(|m| match status {
            SubStatus::Failed => Some(AgentEvent::Error(short(m, 400))),
            // Its own words were shown as it said them.
            _ if self.said => None,
            _ => Some(AgentEvent::Text(m.to_owned())),
        });
        let mut out: Vec<AgentEvent> = message.map(|event| AgentEvent::Sub { parent: thread.to_owned(), event: Box::new(event) }).into_iter().collect();
        out.push(state(thread, SubState { status: Some(status), ..Default::default() }));
        out
    }
}

/// How the agent of `thread` is doing. Its row is found by that name.
fn state(thread: &str, state: SubState) -> AgentEvent {
    AgentEvent::SubState { id: thread.to_owned(), state: SubState { task: Some(thread.to_owned()), ..state } }
}

/// What an item says about agents, in either of the forms Codex has for it.
#[derive(Default)]
struct Word<'a> {
    /// An agent starts: its title, and what it is asked.
    starts: Option<(String, Option<String>)>,
    /// The agents it speaks of, or to.
    threads: Vec<String>,
    /// Agents that came to an end, and what they left behind.
    ends: Vec<(String, SubStatus, Option<&'a str>)>,
}

impl<'a> Word<'a> {
    fn of(item: &'a Value) -> Option<Word<'a>> {
        let mut word = Word::default();
        match item["type"].as_str()? {
            // One item for each thing that happens to an agent, with a path for its name.
            "subAgentActivity" => {
                let thread = item["agentThreadId"].as_str()?.to_owned();
                match item["kind"].as_str() {
                    Some("completed") => word.ends.push((thread, SubStatus::Completed, None)),
                    Some("interrupted") => word.ends.push((thread, SubStatus::Stopped, None)),
                    Some("started") => {
                        word.starts = Some((title(item["agentPath"].as_str().unwrap_or_default()), None));
                        word.threads.push(thread);
                    }
                    _ => word.threads.push(thread),
                }
            }
            // The call of a tool. Whom it started is known when that is over.
            "collabAgentToolCall" => {
                let tool = item["tool"].as_str();
                if tool == Some("spawnAgent") {
                    let prompt = item["prompt"].as_str().filter(|p| !p.trim().is_empty());
                    let first = prompt.and_then(|p| p.trim().lines().next()).map(|line| short(line, 80));
                    word.starts = Some((first.unwrap_or_else(|| "Subagent".into()), prompt.map(str::to_owned)));
                }
                // To wait for one says nothing of it. Those that are spoken to have a row, be it
                // from an earlier turn.
                if !matches!(tool, Some("wait" | "listAgents")) {
                    word.threads = item["receiverThreadIds"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
                }
                for (thread, state) in item["agentsStates"].as_object().into_iter().flatten() {
                    let status = match state["status"].as_str() {
                        Some("completed") => SubStatus::Completed,
                        Some("errored") => SubStatus::Failed,
                        Some("interrupted" | "shutdown" | "notFound") => SubStatus::Stopped,
                        _ => continue,
                    };
                    word.ends.push((thread.clone(), status, state["message"].as_str()));
                }
            }
            _ => return None,
        }
        Some(word)
    }
}

/// `/root/read_the_tests` names an agent that reads the tests.
fn title(path: &str) -> String {
    let words = path.rsplit('/').next().unwrap_or_default().replace('_', " ");
    let mut letters = words.trim().chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => "Subagent".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::steer::Stage;
    use super::super::turn::Turn;
    use super::*;
    use crate::model::{Message, ProviderKind, Thread};
    use serde_json::json;

    /// A turn of thread `M`, and what the app makes of it.
    struct Run {
        turn: Turn,
        thread: Thread,
        /// The steps and words of the reply.
        reply: Vec<String>,
    }

    impl Run {
        fn new() -> Run {
            let mut run = Run { turn: Turn::default(), thread: Thread::new("t".into(), "p".into(), ProviderKind::Codex, "Agents".into(), 0), reply: vec![] };
            run.turn.own = "M".into();
            run.hear("M", "turn/started", json!({"turn": {"id": "M1", "status": "inProgress"}}));
            run
        }

        /// Codex tells something of `thread`.
        fn hear(&mut self, thread: &str, method: &str, mut p: Value) {
            p["threadId"] = json!(thread);
            for event in self.turn.told(method, &p) {
                match event {
                    AgentEvent::SubState { id, state } => self.thread.sub_state(&id, state, 5),
                    AgentEvent::Sub { parent, event } => assert!(self.thread.sub_event(&parent, *event), "news of an agent without a row"),
                    AgentEvent::ToolUse { name, summary, .. } => self.reply.push(format!("{name} {summary}")),
                    AgentEvent::ToolResult { is_error, .. } => self.reply.push(if is_error { "failed" } else { "ok" }.into()),
                    AgentEvent::Text(words) => self.reply.push(words),
                    AgentEvent::Error(why) => self.reply.push(format!("error: {why}")),
                    _ => {}
                }
            }
        }

        fn begins(&mut self, thread: &str, item: Value) {
            self.hear(thread, "item/started", json!({"item": item}));
        }

        fn ends(&mut self, thread: &str, item: Value) {
            self.hear(thread, "item/completed", json!({"item": item}));
        }

        /// The turn itself is over, whoever still works.
        fn over(&self) -> bool {
            self.turn.stage() == Stage::Over
        }

        /// An agent's turn begins, or comes to an end.
        fn works(&mut self, thread: &str) {
            self.hear(thread, "thread/status/changed", json!({"status": {"type": "active", "activeFlags": []}}));
            self.hear(thread, "turn/started", json!({"turn": {"id": thread, "status": "inProgress"}}));
        }

        fn done(&mut self, thread: &str, status: &str) {
            self.hear(thread, "thread/status/changed", json!({"status": {"type": "idle"}}));
            self.hear(thread, "turn/completed", json!({"turn": {"id": thread, "status": status, "error": if status == "failed" { json!({"message": "out of room"}) } else { Value::Null }}}));
        }

        /// An agent's title, how it is doing, and its steps.
        fn row(&self, at: usize) -> (&str, SubStatus, Vec<String>) {
            let sub = &self.thread.subagents[at];
            let steps = sub.steps.iter().map(|m| match m {
                Message::Tool { name, summary, output, .. } => format!("{name} {summary} > {}", output.as_deref().unwrap_or("?")),
                Message::Assistant { text, .. } => text.clone(),
                Message::Thinking { text } => format!("({text})"),
                Message::Error { text } => format!("error: {text}"),
                _ => "?".into(),
            });
            (&sub.title, sub.status, steps.collect())
        }
    }

    fn says(id: &str, text: &str) -> Value {
        json!({"type": "agentMessage", "id": id, "text": text})
    }

    /// As Codex 0.156 told it (`subagent_v2` among the Electron app's recordings).
    #[test]
    fn the_end_of_an_agent_is_not_the_end_of_the_turn() {
        let mut run = Run::new();
        let event = |id: &str, kind: &str| json!({"type": "subAgentActivity", "id": id, "kind": kind, "agentThreadId": "A", "agentPath": "/root/say_hello"});
        let wait = json!({"type": "collabAgentToolCall", "id": "c2", "tool": "wait", "receiverThreadIds": [], "prompt": null, "agentsStates": {}});
        run.begins("M", event("c1", "started"));
        run.ends("M", event("c1", "started"));
        run.works("A");
        run.begins("M", wait.clone());
        run.hear("A", "item/agentMessage/delta", json!({"itemId": "m1", "delta": "Hel"}));
        run.ends("A", says("m1", "Hello."));
        assert_eq!(run.row(0), ("Say hello", SubStatus::Running, vec!["Hello.".into()]));
        run.done("A", "completed");
        assert!(run.row(0).1 == SubStatus::Completed && !run.over(), "the turn goes on");
        run.begins("M", event("c3", "completed"));
        run.ends("M", event("c3", "completed"));
        run.ends("M", wait);
        run.hear("M", "item/agentMessage/delta", json!({"itemId": "m2", "delta": "It said hello."}));
        assert!(!run.over());
        run.done("M", "completed");
        assert!(run.over() && !run.turn.goes_on());
        // None of its words are in the reply, and waiting for it is no step.
        assert_eq!(run.reply, ["Agent Say hello", "ok", "It said hello."]);
        assert_eq!((run.thread.subagents.len(), run.row(0).2), (1, vec!["Hello.".into()]));
    }

    /// The older form (`subagent`): who was started is known when the call is over.
    #[test]
    fn agents_that_a_tool_call_starts() {
        let mut run = Run::new();
        let call = |id: &str, tool: &str, prompt: Value, to: Value, states: Value| json!({"type": "collabAgentToolCall", "id": id, "tool": tool, "status": "completed", "prompt": prompt, "receiverThreadIds": to, "agentsStates": states});
        run.begins("M", call("c1", "spawnAgent", json!("Read package.json.\nChange nothing."), json!([]), json!({})));
        run.begins("M", call("c2", "spawnAgent", json!("Read tsconfig.json."), json!([]), json!({})));
        // One is faster than the news of it.
        run.works("A");
        run.ends("A", json!({"type": "reasoning", "id": "r1", "summary": ["**Reading**"]}));
        assert_eq!(run.row(0), ("Read package.json.", SubStatus::Running, vec![]));
        run.ends("M", call("c1", "spawnAgent", json!("Read package.json.\nChange nothing."), json!(["A"]), json!({"A": {"status": "pendingInit", "message": null}})));
        run.ends("M", call("c2", "spawnAgent", json!("Read tsconfig.json."), json!(["B"]), json!({"B": {"status": "pendingInit", "message": null}})));
        assert_eq!(run.row(0).2, ["(**Reading**)"]);
        let sed = json!({"type": "commandExecution", "id": "x1", "command": "sed -n 1,240p package.json", "exitCode": 0, "aggregatedOutput": "{}"});
        run.begins("A", sed.clone());
        assert_eq!(run.thread.subagents[0].doing.as_deref(), Some("Running sed -n 1,240p package.json"));
        run.ends("A", sed);
        run.hear("A", "thread/tokenUsage/updated", json!({"turnId": "A", "tokenUsage": {"total": {"totalTokens": 1200, "inputTokens": 1100, "outputTokens": 100}, "last": {"inputTokens": 1100, "outputTokens": 100}}}));
        run.done("A", "completed");
        // It said nothing itself: what it left behind comes with the answer to those who wait.
        run.works("B");
        run.ends("M", call("c3", "wait", Value::Null, json!(["A", "B"]), json!({"A": {"status": "completed", "message": "{}"}, "B": {"status": "completed", "message": "It extends the base."}})));
        assert_eq!(run.row(0), ("Read package.json.", SubStatus::Completed, vec!["(**Reading**)".into(), "Bash sed -n 1,240p package.json > {}".into()]));
        assert_eq!(run.row(1), ("Read tsconfig.json.", SubStatus::Completed, vec!["It extends the base.".into()]));
        assert_eq!((run.thread.subagents[0].prompt.as_str(), run.thread.subagents[0].tokens), ("Read package.json.\nChange nothing.", Some(1200)));
        assert_eq!(run.reply, ["Agent Read package.json.", "Agent Read tsconfig.json.", "ok", "ok"]);
        assert_eq!(run.turn.spent("gpt"), [("gpt".to_owned(), 1100, 100)]);
        // One that could not be started.
        run.begins("M", call("c4", "spawnAgent", json!("One more"), json!([]), json!({})));
        run.ends("M", call("c4", "spawnAgent", json!("One more"), json!([]), json!({})));
        assert_eq!((run.row(2).1, run.reply.last().map(String::as_str)), (SubStatus::Failed, Some("failed")));
        assert!(!run.turn.agents.at_work());
    }

    /// `subagent_v2_nested`: an agent starts one of its own.
    #[test]
    fn an_agent_of_an_agent_is_a_step_of_that_one() {
        let mut run = Run::new();
        let event = |id: &str, kind: &str, who: &str, path: &str| json!({"type": "subAgentActivity", "id": id, "kind": kind, "agentThreadId": who, "agentPath": path});
        run.begins("M", event("c1", "started", "A", "/root/level_1"));
        run.works("A");
        run.begins("A", event("c2", "started", "B", "/root/level_1/level_2"));
        run.ends("A", event("c2", "started", "B", "/root/level_1/level_2"));
        run.works("B");
        run.ends("B", says("m1", "Deep down."));
        run.begins("A", event("c3", "completed", "B", "/root/level_1/level_2"));
        assert!(run.turn.agents.at_work());
        run.done("B", "completed");
        run.ends("A", says("m2", "It is done."));
        run.done("A", "failed");
        assert_eq!(run.thread.subagents.len(), 1);
        assert_eq!(run.row(0), ("Level 1", SubStatus::Failed, vec!["Agent Level 2 > ".into(), "It is done.".into(), "error: out of room".into()]));
        assert!(!run.turn.agents.at_work());
        assert_eq!(run.reply, ["Agent Level 1"]);
    }

    #[test]
    fn an_agent_can_outlive_the_turn_that_started_it() {
        let mut run = Run::new();
        run.begins("M", json!({"type": "subAgentActivity", "id": "c1", "kind": "started", "agentThreadId": "A", "agentPath": "/root/watch_the_log"}));
        assert!(run.turn.work().is_empty(), "it has not begun");
        run.works("A");
        run.done("M", "completed");
        // It is found by the call that made its row, and one that it starts has none.
        run.begins("A", json!({"type": "subAgentActivity", "id": "c2", "kind": "started", "agentThreadId": "B", "agentPath": "/root/watch_the_log/read_it"}));
        run.works("B");
        let work = |id: &str, about: &str, call: Option<&str>| Work { id: id.into(), kind: Kind::Subagent, about: about.into(), call: call.map(str::to_owned) };
        assert!(run.over() && run.turn.outlived && run.turn.goes_on());
        assert_eq!(run.turn.work(), [work("A", "Watch the log", Some("c1")), work("B", "Read it", None)]);
        assert_eq!(run.turn.running().collect::<Vec<_>>(), [("A", "A"), ("B", "B")]);
        run.done("B", "completed");
        run.done("A", "failed");
        assert!(!run.turn.goes_on() && run.turn.running().next().is_none());
        let report = Report { kind: Kind::Subagent, about: "Watch the log".into(), outcome: Outcome::Failed, code: None };
        assert_eq!((run.turn.agents.ended(), run.turn.agents.ended()), (vec![report], vec![]));
        // A turn that fails says why once.
        run.hear("M", "turn/started", json!({"turn": {"id": "M2"}}));
        run.hear("M", "error", json!({"willRetry": false, "error": {"message": "out of room"}}));
        run.done("M", "failed");
        assert!(run.over() && run.turn.failed);
        assert_eq!(run.reply[1..], ["error: out of room".to_owned()]);
    }

    /// `subagent_continue`: an agent is given more to do, be it in a later turn.
    #[test]
    fn an_agent_that_is_woken_has_its_row() {
        let mut run = Run::new();
        run.thread.sub_state("c0", SubState { title: Some("Read the tests".into()), task: Some("A".into()), status: Some(SubStatus::Completed), ..Default::default() }, 1);
        let call = |tool: &str, state: &str| json!({"type": "collabAgentToolCall", "id": tool, "tool": tool, "prompt": "More", "receiverThreadIds": ["A"], "agentsStates": {"A": {"status": state, "message": "What it said before."}}});
        run.begins("M", call("sendInput", "running"));
        run.works("A");
        assert_eq!(run.row(0).1, SubStatus::Running);
        // This program did not start it. Its row goes by its thread.
        let work = run.turn.work();
        assert_eq!(work[0].call.as_deref(), Some("A"));
        run.thread.subs_stop(9, &work);
        assert_eq!(run.row(0).1, SubStatus::Running, "it goes on when the turn is over");
        run.ends("A", says("m1", "More."));
        run.done("A", "interrupted");
        assert_eq!(run.row(0), ("Read the tests", SubStatus::Stopped, vec!["More.".into()]));
        // What is said of its end once more changes nothing.
        run.ends("M", call("closeAgent", "completed"));
        assert_eq!(run.row(0), ("Read the tests", SubStatus::Stopped, vec!["More.".into()]));
        assert_eq!(run.reply, [""; 0]);
    }

    /// A request for leave names only the item, and it may be an agent's.
    #[test]
    fn the_files_of_an_agents_change_are_known() {
        let mut run = Run::new();
        run.begins("A", json!({"type": "fileChange", "id": "f1", "changes": [{"path": "src/a.rs"}]}));
        assert_eq!(run.turn.files["f1"], ["src/a.rs"]);
    }
}
