//! The sub-agents of a turn over ACP, as the thread is told of them (`subagent.rs`). The call
//! that starts one makes its row. What it does comes apart from the turn's own output, under the
//! name of its session, which the agent gives when that call returns: OpenCode tells it in
//! messages of its own kind (`opencode/session/child_update`), Grok Build as the `session/update`
//! of a session that is not the turn's, with more in words of its own (`wakes.rs`). Cursor only
//! says of one that it is done (`cursor/task`).

use super::steps::{Tools, map_update, tool_output};
use super::{Calls, words};
use crate::model::SubStatus;
use crate::provider::{AgentEvent, SubState, doing, short};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct Subs {
    /// Calls of theirs, apart from the turn's own.
    tools: Tools,
    /// The calls that made a row, each with what the row began with.
    rows: HashMap<String, SubState>,
    /// Those whose sub-agent has no name yet, in the order they came.
    unnamed: Vec<String>,
    /// Sessions whose row knows them.
    known: HashSet<String>,
    /// Sessions that a sub-agent started. They have no row: the call that did is a step of that
    /// sub-agent's.
    nested: HashSet<String>,
    /// What came of a session before its row knew it.
    held: HashMap<String, Vec<AgentEvent>>,
    /// The message each is writing: its id, whether it is a thought, and its words so far. A
    /// sub-agent's messages are handed on whole.
    writing: HashMap<String, (String, bool, String)>,
    /// Sessions that have had something to say.
    spoke: HashSet<String>,
}

/// Whether the call `u` starts a sub-agent. OpenCode names its tool beside the kind, Grok in the
/// title or, once it has said more, as the variant of the input.
pub(super) fn starts(u: &Value) -> bool {
    let is = |value: &Value, names: &[&str]| value.as_str().is_some_and(|name| names.iter().any(|one| name.eq_ignore_ascii_case(one)));
    let input = &u["rawInput"];
    is(&u["name"], &["subagent", "task"]) && u["kind"] == "think"
        || input["prompt"].is_string() && (is(&u["title"], &["task", "spawn_subagent"]) || is(&input["variant"], &["task", "spawn_subagent", "cursortask"]) || input["subagent_type"].is_string())
}

/// What a call that started a sub-agent says of it when it returns.
#[derive(Debug, PartialEq)]
enum Told {
    /// Its session. How it is doing comes apart (OpenCode).
    Session(String),
    /// Its session, and that it works on (Grok).
    Works(String),
    /// Its session and what it had to say: the call waited for it (older builds of Grok).
    Over(String, String),
}

fn told(u: &Value) -> Option<Told> {
    if let Some(session) = words(&u["rawOutput"]["metadata"]["sessionID"]) {
        return Some(Told::Session(session.to_owned()));
    }
    let answer = tool_output(u);
    let mut session = None;
    let mut rest = vec![];
    for line in answer.lines() {
        let name = ["agent id:", "subagent_id:"].iter().find_map(|label| {
            let (before, after) = line.trim().split_at_checked(label.len())?;
            let name = after.split_whitespace().next()?.trim_matches(['"', '\'']);
            (before.eq_ignore_ascii_case(label) && !name.is_empty()).then_some(name)
        });
        match name {
            Some(name) => session = session.or(Some(name.to_owned())),
            None => rest.push(line),
        }
    }
    let started = answer.to_ascii_lowercase().contains("started in background") || answer.contains("get_command_or_subagent_output");
    session.map(|session| if started { Told::Works(session) } else { Told::Over(session, rest.join("\n").trim().to_owned()) })
}

impl Subs {
    pub fn new(calls: Calls) -> Subs {
        Subs { tools: Tools::new(calls), ..Subs::default() }
    }

    /// A sub-agent as the call that starts it tells of it, in OpenCode's words or in Grok's.
    fn begun(&self, input: &Value) -> Option<SubState> {
        input["prompt"].as_str()?;
        let said = |keys: &[&str]| keys.iter().find_map(|key| words(&input[*key])).map(str::to_owned);
        Some(SubState {
            // One that is given more to do is named; its row is there already.
            task: said(&["sessionID", "resume_from", "resume"]),
            title: said(&["description"]).or_else(|| Some("Subagent".to_owned())),
            kind: said(&["agent", "subagent_type", "subagentType"]),
            prompt: said(&["prompt"]),
            status: Some(SubStatus::Running),
            // OpenCode's always do. Grok says so, here or when the call returns.
            background: self.tools.calls == Calls::InputLater || input["background"] == true || input["run_in_background"] == true,
            ..Default::default()
        })
    }

    /// The turn's own call `u`, as it became `events`: one that starts a sub-agent.
    pub fn call(&mut self, u: &Value, events: &[AgentEvent]) -> Vec<AgentEvent> {
        let Some(id) = u["toolCallId"].as_str() else { return vec![] };
        let mut out = vec![];
        if events.iter().any(|e| matches!(e, AgentEvent::ToolUse { name, .. } if name == "Task"))
            && let Some(state) = self.begun(&u["rawInput"])
        {
            out.push(AgentEvent::SubState { id: id.to_owned(), state: state.clone() });
            self.rows.insert(id.to_owned(), state);
            self.unnamed.push(id.to_owned());
        }
        // Whatever is said of the call after its sub-agent has a name is no news of that one.
        if !self.unnamed.iter().any(|call| call == id) {
            return out;
        }
        let over = |status: SubStatus| AgentEvent::SubState { id: id.to_owned(), state: SubState { status: Some(status), ..Default::default() } };
        match (u["status"].as_str(), told(u)) {
            (Some("completed"), Some(Told::Session(session))) => out.extend(self.name(id, &session, false)),
            (Some("completed"), Some(Told::Works(session))) => out.extend(self.name(id, &session, true)),
            (Some("completed"), Some(Told::Over(session, found))) => {
                out.extend(self.name(id, &session, false));
                out.extend(self.last_words(&session, Some(&found)));
            }
            (Some("completed"), None) => out.push(over(SubStatus::Completed)),
            (Some("failed"), _) => {
                self.unnamed.retain(|call| call != id);
                out.push(over(SubStatus::Failed));
            }
            _ => {}
        }
        out
    }

    /// The sub-agent of the call `id` goes by the name of its `session`: its row hears so, and
    /// then what came of it before. `works`: the call returned, and it works on.
    fn name(&mut self, id: &str, session: &str, works: bool) -> Vec<AgentEvent> {
        self.unnamed.retain(|call| call != id);
        self.known.insert(session.to_owned());
        let begun = self.rows.get(id).cloned().unwrap_or_default();
        let state = SubState { task: Some(session.to_owned()), status: works.then_some(SubStatus::Running), background: works || begun.background, ..begun };
        let mut out = vec![AgentEvent::SubState { id: id.to_owned(), state }];
        out.extend(self.held.remove(session).unwrap_or_default());
        out
    }

    /// Grok says that a sub-agent has begun in `session`. Its row mostly knows that by then, from
    /// the call that started it. Else it is the row of the same title, or the only one whose
    /// sub-agent has no name yet; and one that no call of the turn's started gets a step here.
    pub fn began(&mut self, session: &str, title: Option<&str>, kind: Option<&str>) -> Vec<AgentEvent> {
        let mut out = vec![];
        self.spoke.remove(session);
        if !self.known.contains(session) {
            let titled = |id: &&String| self.rows.get(*id).is_some_and(|row| row.title.as_deref() == title);
            let only = Some(&self.unnamed).filter(|all| all.len() == 1).and_then(|all| all.first());
            let id = match self.unnamed.iter().find(titled).or(only) {
                Some(id) => id.clone(),
                None => {
                    let title = title.unwrap_or("Subagent").to_owned();
                    out.push(AgentEvent::ToolUse { id: session.to_owned(), name: "Task".into(), summary: title.clone() });
                    out.push(AgentEvent::ToolResult { id: session.to_owned(), output: String::new(), is_error: false });
                    self.rows.insert(session.to_owned(), SubState { title: Some(title), ..Default::default() });
                    session.to_owned()
                }
            };
            out.extend(self.name(&id, session, true));
        }
        out.push(state(session, SubState { kind: kind.map(str::to_owned), status: Some(SubStatus::Running), ..Default::default() }));
        out
    }

    /// The one in `session` was started by a sub-agent.
    pub fn nests(&mut self, session: &str) {
        self.held.remove(session);
        self.nested.insert(session.to_owned());
    }

    /// Whether the call `u` only waits for sub-agents that have a row (Grok).
    pub fn awaits(&self, u: &Value) -> bool {
        let known = |id: &Value| id.as_str().is_some_and(|id| self.known.contains(id));
        u["rawInput"]["task_ids"].as_array().is_some_and(|ids| !ids.is_empty() && ids.iter().all(known))
    }

    /// News of a sub-agent's session, as OpenCode tells it (`opencode/session/child_update`).
    pub fn news(&mut self, told: &Value) -> Vec<AgentEvent> {
        let Some(session) = told["childSessionId"].as_str().filter(|_| told["parentSessionId"] == told["rootSessionId"]) else { return vec![] };
        if told["type"] == "status" {
            let error = [&told["error"]["message"], &told["error"]["data"]["message"], &told["error"]].into_iter().find_map(|e| e.as_str());
            let status = match told["status"].as_str() {
                Some("created" | "running") => SubStatus::Running,
                Some("completed") => SubStatus::Completed,
                Some("failed") => SubStatus::Failed,
                _ => SubStatus::Stopped,
            };
            return self.fares(session, SubState { status: Some(status), ..Default::default() }, error);
        }
        let mut update = told["update"].clone();
        // The title of a step is led by the sub-agent's, which its row has.
        if let (Some(title), Some(own)) = (update["title"].as_str(), told["title"].as_str())
            && let Some(rest) = title.strip_prefix(own).and_then(|rest| rest.strip_prefix(": "))
        {
            update["title"] = json!(rest);
        }
        self.did(session, &update)
    }

    /// What the sub-agent in `session` does, told as in a session of the turn's.
    pub fn did(&mut self, session: &str, update: &Value) -> Vec<AgentEvent> {
        let mut out = vec![];
        let message = update["messageId"].as_str().unwrap_or_default();
        for event in map_update(update, &mut self.tools) {
            let (thought, words) = match event {
                AgentEvent::Text(words) => (false, words),
                AgentEvent::Thinking(words) => (true, words),
                AgentEvent::ToolUse { .. } | AgentEvent::ToolResult { .. } => {
                    out.extend(self.wrote(session));
                    if let AgentEvent::ToolUse { name, summary, .. } = &event {
                        out.push(state(session, SubState { doing: Some(doing(name, summary)), ..Default::default() }));
                    }
                    out.push(under(session, event));
                    continue;
                }
                _ => continue,
            };
            if self.writing.get(session).is_some_and(|(id, was, _)| id != message || *was != thought) {
                out.extend(self.wrote(session));
            }
            self.writing.entry(session.to_owned()).or_insert_with(|| (message.to_owned(), thought, String::new())).2.push_str(&words);
        }
        self.hand(session, out)
    }

    /// How the one in `session` is doing now, and what went wrong.
    pub fn fares(&mut self, session: &str, now: SubState, error: Option<&str>) -> Vec<AgentEvent> {
        // One that only counts its tokens writes on.
        let mut out: Vec<AgentEvent> = now.status.and_then(|_| self.wrote(session)).into_iter().collect();
        out.extend(error.map(|error| under(session, AgentEvent::Error(short(error, 400)))));
        out.push(state(session, now));
        self.hand(session, out)
    }

    /// The last that the one in `session` had to say: what it was writing, and where it has said
    /// nothing at all, what the agent says that it `found`.
    pub fn last_words(&mut self, session: &str, found: Option<&str>) -> Vec<AgentEvent> {
        let mut out: Vec<AgentEvent> = self.wrote(session).into_iter().collect();
        if let Some(found) = found.map(str::trim).filter(|found| !found.is_empty())
            && self.spoke.insert(session.to_owned())
        {
            out.push(under(session, AgentEvent::Text(found.to_owned())));
        }
        self.hand(session, out)
    }

    /// `out` is of the sub-agent in `session`: it waits until a row knows that one.
    fn hand(&mut self, session: &str, out: Vec<AgentEvent>) -> Vec<AgentEvent> {
        if self.known.contains(session) {
            return out;
        }
        if !self.nested.contains(session) {
            self.held.entry(session.to_owned()).or_default().extend(out);
        }
        vec![]
    }

    /// The message the sub-agent was writing, which is whole.
    fn wrote(&mut self, session: &str) -> Option<AgentEvent> {
        let (_, thought, words) = self.writing.remove(session)?;
        if !thought {
            self.spoke.insert(session.to_owned());
        }
        Some(under(session, if thought { AgentEvent::Thinking(words) } else { AgentEvent::Text(words) }))
    }

    /// Cursor tells of a sub-agent of the turn's (`cursor/task`, "Notify client about subagent
    /// task completion"), beside the call that started it: `tools` are the turn's.
    pub fn reported(told: &Value, tools: &mut Tools) -> Vec<AgentEvent> {
        let Some(id) = words(&told["toolCallId"]) else { return vec![] };
        let title = words(&told["description"]).unwrap_or("Subagent").to_owned();
        let over = told["durationMs"].is_number() || !tools.running.contains(id);
        let mut out = vec![];
        // Its place in the talk, where the call has none yet.
        if tools.seen.insert(id.to_owned()) {
            out.push(AgentEvent::ToolUse { id: id.to_owned(), name: "Task".into(), summary: title.clone() });
            if over {
                out.push(AgentEvent::ToolResult { id: id.to_owned(), output: String::new(), is_error: false });
            }
        }
        let kind = words(&told["subagentType"]).or(words(&told["subagentType"]["custom"])).filter(|kind| *kind != "unspecified");
        let state = SubState {
            task: words(&told["agentId"]).map(str::to_owned),
            title: Some(title),
            kind: kind.map(str::to_owned),
            prompt: words(&told["prompt"]).map(str::to_owned),
            status: Some(if over { SubStatus::Completed } else { SubStatus::Running }),
            ..Default::default()
        };
        out.push(AgentEvent::SubState { id: id.to_owned(), state });
        out
    }
}

/// Something the sub-agent in `session` did.
fn under(session: &str, event: AgentEvent) -> AgentEvent {
    AgentEvent::Sub { parent: session.to_owned(), event: Box::new(event) }
}

/// How the sub-agent in `session` is doing: its row is found by that name.
fn state(session: &str, state: SubState) -> AgentEvent {
    AgentEvent::SubState { id: session.to_owned(), state: SubState { task: Some(session.to_owned()), ..state } }
}

#[cfg(test)]
mod tests {
    use super::super::Asks;
    use super::super::steps::{tool_name, tool_summary};
    use super::super::turn::{Turn, notification};
    use super::super::wakes::Wakes;
    use super::*;
    use crate::catalog::Access;
    use crate::model::{Message, ProviderKind, Subagent, Thread};
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    /// The turn's session, that of its sub-agent and that of another.
    const US: &str = "00000000-0000-4000-8000-000000000001";
    const CHILD: &str = "00000000-0000-4000-8000-000000000002";
    const OTHER: &str = "00000000-0000-4000-8000-000000000003";

    fn turn(tx: &tokio::sync::mpsc::UnboundedSender<AgentEvent>) -> Turn<'_> {
        let mut turn = Turn::new(tx, Access::Full);
        (turn.session, turn.asks, turn.paragraphs) = (Some(US.into()), Asks::Grok, true);
        (turn.subs, turn.wakes) = (Subs::new(Calls::Plain), Wakes::new("polaris-1"));
        turn
    }

    fn thread() -> Thread {
        Thread::new("t".into(), "p".into(), ProviderKind::Grok, "x".into(), 0)
    }

    /// `update` in the session `session`, under the prompt `prompt`.
    fn update(session: &str, prompt: &str, update: Value) -> Value {
        json!({"method": "session/update", "params": {"sessionId": session, "update": update, "_meta": {"promptId": prompt}}})
    }

    fn chunk(session: &str, prompt: &str, kind: &str, text: &str) -> Value {
        update(session, prompt, json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}}))
    }

    /// Something Grok says in words of its own.
    fn grok(news: Value) -> Value {
        json!({"method": "_x.ai/session_notification", "params": {"sessionId": US, "update": news}})
    }

    fn at(session: &str, prompt: Option<&str>) -> Value {
        let mut params = json!({"sessionId": session, "entries": []});
        if let Some(prompt) = prompt {
            params["runningPromptId"] = json!(prompt);
        }
        json!({"method": "_x.ai/queue/changed", "params": params})
    }

    /// A tool of Grok's, by what it says of itself.
    fn tool(name: &str, kind: &str) -> Value {
        json!({"x.ai/tool": {"version": 1, "name": name, "kind": kind, "namespace": "grok_build"}})
    }

    fn answer(text: &str) -> Value {
        json!([{"type": "content", "content": {"type": "text", "text": text}}])
    }

    /// Hears `messages`: the thread is told of sub-agents as the app does it, and what is of the
    /// turn itself comes back.
    fn hear(turn: &mut Turn<'_>, rx: &mut UnboundedReceiver<AgentEvent>, thread: &mut Thread, messages: &[Value]) -> Vec<AgentEvent> {
        messages.iter().for_each(|message| notification(message, turn));
        let mut own = vec![];
        while let Ok(event) = rx.try_recv() {
            match event {
                AgentEvent::SubState { id, state } => thread.sub_state(&id, state, 5),
                AgentEvent::Sub { parent, event } => assert!(thread.sub_event(&parent, *event), "news of an agent without a row"),
                other => {
                    if let AgentEvent::ToolResult { id, is_error, .. } = &other {
                        thread.sub_result(id, *is_error, 5);
                    }
                    own.push(other);
                }
            }
        }
        own
    }

    /// What a sub-agent did, a line for each step.
    fn steps(sub: &Subagent) -> Vec<String> {
        let line = |step: &Message| match step {
            Message::Assistant { text, .. } => format!("says {text}"),
            Message::Thinking { text } => format!("thinks {text}"),
            Message::Tool { name, summary, output, .. } => format!("{name} {summary} -> {}", output.as_deref().unwrap_or("…")),
            Message::Error { text } => format!("fails {text}"),
            _ => "?".into(),
        };
        sub.steps.iter().map(line).collect()
    }

    /// As Grok 4.7 tells it (from a recorded run): the call returns at once, the prompt is over
    /// while the sub-agent works, and Grok goes on when that one reports.
    #[test]
    fn groks_sub_agent_has_a_row_and_its_own_steps() {
        let (tx, mut rx) = unbounded_channel();
        let (mut turn, mut thread) = (turn(&tx), thread());
        let mut heard = |messages: &[Value]| {
            let own = hear(&mut turn, &mut rx, &mut thread, messages);
            (own, thread.subagents.clone(), turn.wakes.any())
        };
        let (call, theirs) = ("call-19d2ab22-0", "call-d5448d70-0");
        let started = format!("Subagent started in background.\nsubagent_id: {CHILD}\ndescription: Sleep then reply done\n\nWhen you need its result, use get_command_or_subagent_output with task_ids=[\"{CHILD}\"] and a positive timeout_ms.");
        let (own, subs, stays) = heard(&[
            at(US, Some("polaris-1")),
            update(US, "polaris-1", json!({"sessionUpdate": "tool_call", "toolCallId": call, "title": "spawn_subagent", "rawInput": {"description": "Sleep then reply done", "prompt": "Run 'sleep 20'.", "background": true}, "_meta": tool("spawn_subagent", "task")})),
            update(US, "polaris-1", json!({"sessionUpdate": "tool_call_update", "toolCallId": call, "kind": "other", "title": "Sleep then reply done", "locations": [], "rawInput": {"variant": "Task", "prompt": "Run 'sleep 20'.", "description": "Sleep then reply done", "run_in_background": true, "task_id": null}, "_meta": tool("spawn_subagent", "task")})),
            update(US, "polaris-1", json!({"sessionUpdate": "tool_call_update", "toolCallId": call, "status": "completed", "content": answer(&started), "rawOutput": {"type": "Text", "text": started}})),
            grok(json!({"sessionUpdate": "subagent_spawned", "subagent_id": CHILD, "parent_session_id": US, "parent_prompt_id": "polaris-1", "child_session_id": CHILD, "subagent_type": "general-purpose", "description": "Sleep then reply done", "model": "grok-4.7"})),
            at(CHILD, Some("theirs")),
            chunk(CHILD, "theirs", "user_message_chunk", "Run 'sleep 20'."),
            chunk(CHILD, "theirs", "agent_thought_chunk", "The user "),
            chunk(US, "polaris-1", "agent_message_chunk", "It is "),
            chunk(CHILD, "theirs", "agent_thought_chunk", "wants a nap."),
            chunk(CHILD, "theirs", "agent_message_chunk", "I'll sleep."),
            chunk(US, "polaris-1", "agent_message_chunk", "on its way."),
            update(CHILD, "theirs", json!({"sessionUpdate": "tool_call", "toolCallId": theirs, "title": "run_terminal_command", "rawInput": {"command": "sleep 20", "description": "Sleep"}, "_meta": tool("run_terminal_command", "execute")})),
            update(CHILD, "theirs", json!({"sessionUpdate": "tool_call_update", "toolCallId": theirs, "kind": "execute", "title": "Execute `sleep 20`", "content": answer("Sleep"), "locations": [], "rawInput": {"variant": "Bash", "command": "sleep 20", "description": "Sleep", "is_background": false}, "_meta": tool("run_terminal_command", "execute")})),
            grok(json!({"sessionUpdate": "subagent_progress", "subagent_id": CHILD, "parent_session_id": US, "child_session_id": CHILD, "duration_ms": 10066, "tool_call_count": 0, "tokens_used": 2912, "tools_used": []})),
            at(US, None),
            grok(json!({"sessionUpdate": "turn_completed", "prompt_id": "polaris-1", "stop_reason": "end_turn"})),
        ]);
        let text = |text: &str| AgentEvent::Text(text.into());
        let done = |output: &str| AgentEvent::ToolResult { id: call.into(), output: output.into(), is_error: false };
        assert_eq!(own, [AgentEvent::ToolUse { id: call.into(), name: "Task".into(), summary: "Sleep then reply done".into() }, done(&started), text("It is "), text("on its way.")]);
        assert_eq!(subs.len(), 1);
        assert_eq!((subs[0].id.as_str(), subs[0].title.as_str(), subs[0].kind.as_deref(), subs[0].prompt.as_str()), (call, "Sleep then reply done", Some("general-purpose"), "Run 'sleep 20'."));
        assert_eq!((subs[0].status, subs[0].background, subs[0].tokens, subs[0].doing.as_deref()), (SubStatus::Running, true, Some(2912), Some("Running sleep 20")));
        assert_eq!(steps(&subs[0]), ["thinks The user wants a nap.", "says I'll sleep.", "Bash sleep 20 -> …"]);
        assert!(stays, "the sub-agent works on");

        let wake = format!("subagent-completed-{CHILD}");
        let (own, subs, stays) = heard(&[
            update(CHILD, "theirs", json!({"sessionUpdate": "tool_call_update", "toolCallId": theirs, "status": "completed", "title": "[bg] sleep 20 (call-d54)", "content": answer("Process is still running."), "rawOutput": {"type": "BackgroundTaskStarted", "task_id": theirs}})),
            // That it waits for its own command is a step of its own.
            update(CHILD, "theirs", json!({"sessionUpdate": "tool_call", "toolCallId": "w", "title": "get_command_or_subagent_output", "rawInput": {"task_ids": [theirs], "timeout_ms": 15000}, "_meta": tool("get_command_or_subagent_output", "background_task_action")})),
            update(CHILD, "theirs", json!({"sessionUpdate": "tool_call_update", "toolCallId": "w", "kind": "other", "title": "Get task output: call-d5448d70-0", "rawInput": {"variant": "TaskOutput", "task_ids": [theirs], "timeout_ms": 15000}, "_meta": tool("get_command_or_subagent_output", "background_task_action")})),
            update(CHILD, "theirs", json!({"sessionUpdate": "tool_call_update", "toolCallId": "w", "status": "completed", "title": "sleep 20 (call-d54)", "rawOutput": {"type": "TaskOutput", "Result": {"task_id": theirs, "status": "completed", "exit_code": 0, "output": "slept"}}})),
            chunk(CHILD, "theirs", "agent_message_chunk", "SUBAGENT_"),
            chunk(CHILD, "theirs", "agent_message_chunk", "DONE"),
            grok(json!({"sessionUpdate": "subagent_finished", "subagent_id": CHILD, "child_session_id": CHILD, "status": "completed", "tool_calls": 2, "tokens_used": 13890, "output": "SUBAGENT_DONE", "will_wake": true})),
            at(US, None),
            at(US, Some(&wake)),
            chunk(US, &wake, "agent_message_chunk", "It has slept."),
        ]);
        assert_eq!(own, [text("\n\nIt has slept.")], "another prompt begins a paragraph");
        let waited = r#"TaskOutput {"task_ids":["call-d5448d70-0"],"timeout_ms":15000,"variant":"TaskOutput"} -> slept"#;
        assert_eq!(steps(&subs[0])[2..], ["Bash sleep 20 -> Process is still running.", waited, "says SUBAGENT_DONE"]);
        assert_eq!((subs.len(), subs[0].status, subs[0].tokens), (1, SubStatus::Completed, Some(13890)));
        assert!(stays, "Grok goes on with what it reported");

        let (own, _, stays) = heard(&[grok(json!({"sessionUpdate": "turn_completed", "prompt_id": wake, "stop_reason": "end_turn", "usage": {"inputTokens": 22756, "outputTokens": 250}}))]);
        assert!(own.is_empty() && !stays, "{own:?}");
        assert_eq!(turn.more, Some((22756, 250)), "the prompt's answer counts only itself");
    }

    /// As older builds told it (from a recorded run): the call waits for its sub-agent, which
    /// has no name until then.
    #[test]
    fn sub_agents_that_a_call_waits_for_are_told_apart_when_it_returns() {
        let (tx, mut rx) = unbounded_channel();
        let (mut turn, mut thread) = (turn(&tx), thread());
        let begins = |id: &str, about: &str, prompt: &str| update(US, "p", json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": "Task", "rawInput": {"description": about, "prompt": prompt, "subagent_type": "generalPurpose", "model": "composer-2.5-fast"}}));
        let returns = |id: &str, found: &str, child: &str| {
            let text = format!("{found}\n\nAgent ID: {child} (can be used with the `resume` parameter to send a follow-up after it completes)");
            update(US, "p", json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": "completed", "rawOutput": {"type": "Text", "text": text}}))
        };
        hear(&mut turn, &mut rx, &mut thread, &[begins("c1", "Explore the server", "Audit apps/server."), begins("c2", "Explore the client", "Audit apps/web."), chunk(CHILD, "q", "agent_message_chunk", "Mapping its layout."), chunk(OTHER, "r", "agent_message_chunk", "# Web")]);
        let subs = &thread.subagents;
        assert_eq!((subs.len(), subs[0].status, subs[1].status, subs[0].background), (2, SubStatus::Running, SubStatus::Running, false));
        assert!(subs.iter().all(|sub| sub.steps.is_empty()), "nobody can say yet whose words those are");
        let thought = chunk(CHILD, "q", "agent_thought_chunk", "All read.");
        hear(&mut turn, &mut rx, &mut thread, &[thought, returns("c1", "Server audit complete.", CHILD), returns("c2", "Web audit complete.", OTHER)]);
        let subs = &thread.subagents;
        assert_eq!((steps(&subs[0]), steps(&subs[1])), (vec!["says Mapping its layout.".to_owned(), "thinks All read.".into()], vec!["says # Web".to_owned()]));
        assert_eq!((subs[0].status, subs[1].status, subs[0].kind.as_deref(), subs[0].task.as_deref()), (SubStatus::Completed, SubStatus::Completed, Some("generalPurpose"), Some(CHILD)));
        // Of one that has said nothing itself, there is what the call returned.
        hear(&mut turn, &mut rx, &mut thread, &[begins("c3", "Count the piers", "How many?"), returns("c3", "Seven.", "00000000-0000-4000-8000-000000000004")]);
        assert_eq!((steps(&thread.subagents[2]), thread.subagents[2].status), (vec!["says Seven.".to_owned()], SubStatus::Completed));
    }

    #[test]
    fn grok_says_how_a_sub_agent_ended() {
        let (tx, mut rx) = unbounded_channel();
        let (mut turn, mut thread) = (turn(&tx), thread());
        let begun = |child: &str, about: &str| grok(json!({"sessionUpdate": "subagent_spawned", "child_session_id": child, "description": about, "subagent_type": "explore"}));
        let over = |child: &str, rest: Value| {
            let mut news = json!({"sessionUpdate": "subagent_finished", "child_session_id": child});
            news.as_object_mut().unwrap().extend(rest.as_object().unwrap().clone());
            grok(news)
        };
        let begins = |id: &str, about: &str| update(US, "p", json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": "spawn_subagent", "rawInput": {"description": about, "prompt": "Go."}}));
        // Where the call does not name it, the words it was started with do.
        hear(&mut turn, &mut rx, &mut thread, &[begins("c1", "Read the log"), begins("c2", "Read the chart"), begun(OTHER, "Read the chart"), begun(CHILD, "Read the ship's log")]);
        let named = |thread: &Thread| thread.subagents.iter().map(|sub| (sub.id.clone(), sub.task.clone().unwrap_or_default())).collect::<Vec<_>>();
        assert_eq!(named(&thread), [("c1".to_owned(), CHILD.to_owned()), ("c2".to_owned(), OTHER.to_owned())]);
        // One that nothing here started has a step for itself; one of a sub-agent's does not.
        let nested = json!({"method": "x.ai/session/update", "params": {"sessionId": CHILD, "update": {"sessionUpdate": "subagent_spawned", "child_session_id": "k2", "description": "Look closer"}}});
        let own = hear(&mut turn, &mut rx, &mut thread, &[begun("k1", "Check the lights"), nested, chunk("k2", "q", "agent_message_chunk", "Closer.")]);
        assert_eq!(own, [AgentEvent::ToolUse { id: "k1".into(), name: "Task".into(), summary: "Check the lights".into() }, AgentEvent::ToolResult { id: "k1".into(), output: String::new(), is_error: false }]);
        assert_eq!((thread.subagents.len(), thread.subagents[2].title.as_str(), thread.subagents[2].status), (3, "Check the lights", SubStatus::Running));

        hear(&mut turn, &mut rx, &mut thread, &[over(CHILD, json!({"status": "failed", "error": "No such log.", "tokens_used": 12})), over(OTHER, json!({"status": "cancelled"})), over("k1", json!({"status": "completed", "output": "All lit."}))]);
        let ends: Vec<_> = thread.subagents.iter().map(|sub| (sub.status, steps(sub))).collect();
        assert_eq!(ends, [(SubStatus::Failed, vec!["fails No such log.".to_owned()]), (SubStatus::Stopped, vec![]), (SubStatus::Completed, vec!["says All lit.".to_owned()])]);
        turn.wakes.answered();
        assert!(!turn.wakes.any(), "none of them wakes it");
        // Given more to do, it works again in the row it has.
        let more = json!({"sessionUpdate": "tool_call", "toolCallId": "c3", "title": "spawn_subagent", "rawInput": {"description": "Read on", "prompt": "The rest.", "resume_from": OTHER}});
        hear(&mut turn, &mut rx, &mut thread, &[update(US, "p", more), begun(OTHER, "Read on")]);
        assert_eq!((thread.subagents.len(), thread.subagents[1].title.as_str(), thread.subagents[1].status), (3, "Read on", SubStatus::Running));
        assert!(turn.wakes.any());
    }

    #[test]
    fn to_wait_for_a_sub_agent_is_no_step() {
        let (tx, mut rx) = unbounded_channel();
        let (mut turn, mut thread) = (turn(&tx), thread());
        let waits = |id: &str, on: &[&str]| {
            let first = json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": "get_command_or_subagent_output", "rawInput": {"task_ids": on}, "_meta": tool("get_command_or_subagent_output", "background_task_action")});
            let then = json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "kind": "other", "title": "Get task output", "rawInput": {"variant": "TaskOutput", "task_ids": on}, "_meta": tool("get_command_or_subagent_output", "background_task_action")});
            let last = json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": "completed", "content": answer("=== Task ===")});
            [first, then, last].map(|one| update(US, "p", one))
        };
        hear(&mut turn, &mut rx, &mut thread, &[grok(json!({"sessionUpdate": "subagent_spawned", "child_session_id": CHILD, "description": "Read the log"}))]);
        assert_eq!(hear(&mut turn, &mut rx, &mut thread, &waits("w1", &[CHILD])), []);
        let own = hear(&mut turn, &mut rx, &mut thread, &waits("w2", &[CHILD, "call-1"]));
        assert!(matches!(&own[..], [AgentEvent::ToolUse { name, .. }, AgentEvent::ToolResult { .. }] if name == "TaskOutput"), "{own:?}");
    }

    #[test]
    fn the_answer_of_a_call_names_its_sub_agent() {
        let answers = |text: &str| told(&json!({"content": answer(text)}));
        assert_eq!(answers(&format!("Subagent started in background.\nsubagent_id: {CHILD}\n")), Some(Told::Works(CHILD.into())));
        assert_eq!(answers(&format!("Found it.\nIn the log.\n\nAgent ID: {CHILD} (can be used …)")), Some(Told::Over(CHILD.into(), "Found it.\nIn the log.".into())));
        assert_eq!(answers("There is no such type of subagent."), None);
        assert_eq!(answers("Agent ID:"), None);
        assert_eq!(told(&json!({"rawOutput": {"metadata": {"sessionID": "k", "status": "running"}}})), Some(Told::Session("k".into())));
    }

    #[test]
    fn calls_that_start_a_sub_agent_are_known_by_name() {
        let shown = |call: Value| (tool_name(&call), tool_summary(&call));
        let input = json!({"description": "Read the log", "prompt": "Go."});
        for title in ["Task", "spawn_subagent"] {
            assert_eq!(shown(json!({"title": title, "rawInput": input})), ("Task".into(), "Read the log".into()));
        }
        assert_eq!(tool_name(&json!({"title": "Read the log", "kind": "other", "rawInput": {"variant": "Task", "prompt": "Go."}})), "Task");
        // One with a like name that is no such call.
        assert_eq!(tool_name(&json!({"title": "Task", "rawInput": {"subject": "Write tests"}})), "Task");
        assert!(!starts(&json!({"title": "Task", "rawInput": {"subject": "Write tests"}})));
        // Grok's other tools have a name of their own beside the title. Another agent's do not.
        let monitor = |meta: Value| json!({"title": "Start monitor: Watch the tide", "kind": "other", "rawInput": {"variant": "Monitor", "command": "tail -f tide.log", "description": "Watch the tide"}, "_meta": meta});
        assert_eq!(shown(monitor(tool("monitor", "monitor"))), ("Monitor".into(), "tail -f tide.log".into()));
        assert_eq!(tool_name(&monitor(Value::Null)), "Start monitor: Watch the tide");
    }

    #[test]
    fn cursor_tells_of_a_sub_agent_that_is_done() {
        let (tx, mut rx) = unbounded_channel();
        let (mut turn, mut thread) = (turn(&tx), thread());
        (turn.asks, turn.paragraphs) = (Asks::Plain, false);
        let task = |id: &str, rest: Value| {
            let mut params = json!({"toolCallId": id, "description": "Explore the piers", "prompt": "Which are free?", "subagentType": "explore"});
            params.as_object_mut().unwrap().extend(rest.as_object().unwrap().clone());
            json!({"method": "cursor/task", "params": params})
        };
        // Beside a call that is known, and is over later.
        let call = |status: &str| update(US, "p", json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "title": "Explore the piers", "kind": "other", "status": status}));
        hear(&mut turn, &mut rx, &mut thread, &[call("in_progress"), task("c1", json!({}))]);
        let sub = &thread.subagents[0];
        assert_eq!((sub.id.as_str(), sub.title.as_str(), sub.kind.as_deref(), sub.prompt.as_str(), sub.status), ("c1", "Explore the piers", Some("explore"), "Which are free?", SubStatus::Running));
        hear(&mut turn, &mut rx, &mut thread, &[call("completed")]);
        assert_eq!(thread.subagents[0].status, SubStatus::Completed);
        // And without one: it gets the step it needs to be seen.
        let own = hear(&mut turn, &mut rx, &mut thread, &[task("c2", json!({"durationMs": 5400, "agentId": "a7", "subagentType": {"custom": "harbor-master"}}))]);
        assert!(matches!(&own[..], [AgentEvent::ToolUse { id, name, .. }, AgentEvent::ToolResult { .. }] if id == "c2" && name == "Task"), "{own:?}");
        let sub = &thread.subagents[1];
        assert_eq!((sub.status, sub.kind.as_deref(), sub.task.as_deref()), (SubStatus::Completed, Some("harbor-master"), Some("a7")));
        hear(&mut turn, &mut rx, &mut thread, &[task("c3", json!({"subagentType": "unspecified"}))]);
        assert_eq!((thread.subagents[2].kind.as_deref(), thread.subagents[2].status), (None, SubStatus::Completed));
    }
}
