//! What an ACP agent says and does (`session/update`), as events.

use super::{Calls, subs};
use crate::compaction::Compaction;
use crate::provider::{AgentEvent, GIVEN, short, whole};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// The tool calls of a turn.
#[derive(Debug, Default)]
pub struct Tools {
    /// Calls already announced.
    pub(super) seen: HashSet<String>,
    /// Calls that wait for their input ([`Calls::InputLater`]), as they came.
    held: HashMap<String, Value>,
    /// Calls the agent has not said to be over.
    pub(super) running: HashSet<String>,
    /// What kind each call is of, as the agent said: its request for leave may not say it again.
    pub(super) kinds: HashMap<String, String>,
    /// Calls of which no more is shown, whatever is still said of them: one that handed in a
    /// plan is over with it, and to wait for a sub-agent is no step of its own.
    pub(super) hushed: HashSet<String>,
    pub(super) calls: Calls,
}

impl Tools {
    pub fn new(calls: Calls) -> Tools {
        Tools { calls, ..Tools::default() }
    }
}

/// One `session/update` as events. `tools` remembers which calls were announced.
pub fn map_update(u: &Value, tools: &mut Tools) -> Vec<AgentEvent> {
    let text = || u["content"]["text"].as_str().filter(|t| !t.is_empty()).map(str::to_owned);
    match u["sessionUpdate"].as_str() {
        Some("agent_message_chunk") => text().map(AgentEvent::Text).into_iter().collect(),
        Some("agent_thought_chunk") => text().map(AgentEvent::Thinking).into_iter().collect(),
        Some("tool_call") | Some("tool_call_update") => tool_events(u, tools),
        Some("usage_update") => {
            vec![AgentEvent::Context { used: u["used"].as_u64(), window: u["size"].as_u64() }]
        }
        // The agent's list of steps, whole each time. One without entries says nothing, as in
        // the Electron app (`parseSessionUpdateEvent`).
        Some("plan") if u["entries"].as_array().is_some_and(|e| !e.is_empty()) => vec![AgentEvent::Todo(crate::todo::written(&u["entries"], "content"))],
        // The same under the later names: a plan with an id, which can be taken back.
        Some("plan_update") => {
            let (plan, words) = (&u["plan"], |v: &Value| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned));
            let written = match plan["type"].as_str() {
                Some("items") => return vec![AgentEvent::Todo(crate::todo::written(&plan["entries"], "content"))],
                // Not steps but a text: a plan to decide on.
                Some("markdown") => words(&plan["content"]),
                Some("file") => words(&plan["uri"]).map(|file| format!("Plan file: {file}")),
                _ => None,
            };
            written.map_or_else(Vec::new, |markdown| proposed(plan["planId"].as_str().unwrap_or_default(), markdown).into())
        }
        Some("plan_removed") => vec![AgentEvent::Todo(crate::todo::Op::Write(vec![]))],
        // The agent sums the talk up. How much room that made it does not say.
        Some("compaction_update") => vec![AgentEvent::Compaction(match u["status"].as_str() {
            Some("completed") => Compaction::Done { before: None, after: None },
            Some("failed") => Compaction::Failed,
            Some("cancelled") => Compaction::Stopped,
            _ => Compaction::Running,
        })],
        _ => vec![],
    }
}

/// A plan is a step of the turn that is over with it.
pub(super) fn proposed(id: &str, markdown: String) -> [AgentEvent; 2] {
    [AgentEvent::Plan { id: id.to_owned(), markdown }, AgentEvent::ToolResult { id: id.to_owned(), output: String::new(), is_error: false }]
}

fn tool_events(u: &Value, tools: &mut Tools) -> Vec<AgentEvent> {
    let Some(id) = u["toolCallId"].as_str().filter(|id| !tools.hushed.contains(*id)) else { return vec![] };
    if let Some(kind) = u["kind"].as_str() {
        tools.kinds.insert(id.to_owned(), kind.to_owned());
    }
    match u["status"].as_str() {
        Some("pending" | "in_progress") => tools.running.insert(id.to_owned()),
        Some("completed" | "failed") => tools.running.remove(id),
        _ => false,
    };
    let mut out = vec![];
    if !tools.seen.contains(id) {
        // The agent has not said yet what the call does: the step waits for its next update.
        // (Grok gives its tool's bare name first, and says at once after that of what kind it is.)
        let later = tools.calls == Calls::InputLater && u["status"] == "pending" || is_groks(u) && u["kind"].is_null();
        if later && u["sessionUpdate"] == "tool_call" {
            tools.held.insert(id.to_owned(), u.clone());
            return out;
        }
        let whole = tools.held.remove(id).map(|call| completed_by(call, u));
        let call = whole.as_ref().unwrap_or(u);
        tools.seen.insert(id.to_owned());
        out.push(AgentEvent::ToolUse { id: id.to_owned(), name: tool_name(call), summary: tool_summary(call) });
    }
    let failed = u["status"] == "failed";
    if failed || u["status"] == "completed" {
        out.push(AgentEvent::ToolResult { id: id.to_owned(), output: tool_output(u), is_error: failed });
    }
    out
}

/// A call that was announced without its input, as a later update completes it: what the
/// update says replaces what the call said.
fn completed_by(mut call: Value, update: &Value) -> Value {
    let says = |value: &Value| match value {
        Value::Null => false,
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
        _ => true,
    };
    for (key, value) in update.as_object().into_iter().flatten().filter(|(_, value)| says(value)) {
        call[key.as_str()] = value.clone();
    }
    call
}

/// Whether a call is of one of Grok's own tools, by what it says of itself.
fn is_groks(u: &Value) -> bool {
    u["_meta"]["x.ai/tool"].is_object()
}

/// The names the UI already knows from Claude Code, by ACP's tool kind.
pub(super) fn tool_name(u: &Value) -> String {
    if subs::starts(u) {
        return "Task".into();
    }
    // OpenCode names its tool beside the kind: a search for files is not one for text.
    if u["name"] == "glob" {
        return "Glob".into();
    }
    match u["kind"].as_str() {
        Some("execute") => "Bash".into(),
        Some("edit" | "delete" | "move") => "Edit".into(),
        Some("read") => "Read".into(),
        Some("search") => "Grep".into(),
        Some("fetch") => "WebFetch".into(),
        Some("think") => "Think".into(),
        // Grok's own go by the names of Claude Code's: "Monitor", "TaskOutput".
        _ => short(u["rawInput"]["variant"].as_str().filter(|_| is_groks(u)).or(u["title"].as_str()).unwrap_or("tool"), 40),
    }
}

/// What a step was given (see [`AgentEvent::ToolUse`]).
pub(super) fn tool_summary(u: &Value) -> String {
    let raw = &u["rawInput"];
    for key in ["command", "CommandLine", "command_line", "commandLine", "pattern", "path", "file_path", "filePath", "url", "query", "description", "code"] {
        if let Some(s) = raw[key].as_str().filter(|s| !s.is_empty()) {
            return whole(s, GIVEN);
        }
    }
    if let Some(path) = u["locations"][0]["path"].as_str() {
        return whole(path, GIVEN);
    }
    let (name, title) = (tool_name(u), u["title"].as_str().unwrap_or_default());
    // A step that has its name from the title, or from the input, says more with what it was given.
    let named = name == title || is_groks(u) && raw["variant"] == name.as_str();
    match raw.as_object() {
        Some(all) if named && !all.is_empty() => whole(&raw.to_string(), GIVEN),
        _ if named => String::new(),
        _ => whole(title, GIVEN),
    }
}

pub(super) fn tool_output(u: &Value) -> String {
    let mut out = String::new();
    for c in u["content"].as_array().into_iter().flatten() {
        match c["type"].as_str() {
            Some("content") => out.push_str(c["content"]["text"].as_str().unwrap_or_default()),
            Some("diff") => {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(&format!("{}\n", c["path"].as_str().unwrap_or_default()));
            }
            Some("terminal") => {}
            _ => {}
        }
    }
    if out.is_empty() {
        let raw = &u["rawOutput"];
        // The last two are Grok's.
        for said in [&raw["combinedOutput"], &raw["combined_output"], &raw["output"], &raw["text"], &raw["Result"]["output"]] {
            if let Some(s) = said.as_str() {
                return s.to_owned();
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tools() -> Tools {
        Tools::default()
    }

    #[test]
    fn text_and_thoughts() {
        let m = json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Hi"}});
        assert_eq!(map_update(&m, &mut tools()), vec![AgentEvent::Text("Hi".into())]);
        let t = json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"hm"}});
        assert_eq!(map_update(&t, &mut tools()), vec![AgentEvent::Thinking("hm".into())]);
        assert!(map_update(&json!({"sessionUpdate":"agent_message_chunk","content":{"text":""}}), &mut tools()).is_empty());
        assert!(map_update(&json!({"sessionUpdate":"user_message_chunk","content":{"text":"x"}}), &mut tools()).is_empty());
    }

    #[test]
    fn a_tool_is_announced_once_and_finished() {
        let mut seen = tools();
        let start = json!({"sessionUpdate":"tool_call","toolCallId":"t1","kind":"execute","title":"Run ls","status":"pending","rawInput":{"command":"ls -la"}});
        assert_eq!(map_update(&start, &mut seen), vec![AgentEvent::ToolUse { id: "t1".into(), name: "Bash".into(), summary: "ls -la".into() }]);
        let running = json!({"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"in_progress"});
        assert!(map_update(&running, &mut seen).is_empty());
        let done = json!({"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"completed","content":[{"type":"content","content":{"type":"text","text":"a\nb"}}]});
        assert_eq!(map_update(&done, &mut seen), vec![AgentEvent::ToolResult { id: "t1".into(), output: "a\nb".into(), is_error: false }]);
    }

    #[test]
    fn a_compaction_is_told_as_it_goes() {
        // As OpenCode 2 writes it.
        let on = |status: &str| map_update(&json!({"sessionUpdate":"compaction_update","compactionId":"m1","status":status,"summary":null}), &mut tools());
        assert_eq!(on("in_progress"), [AgentEvent::Compaction(Compaction::Running)]);
        assert_eq!(on("completed"), [AgentEvent::Compaction(Compaction::Done { before: None, after: None })]);
        assert_eq!(on("cancelled"), [AgentEvent::Compaction(Compaction::Stopped)]);
        assert_eq!(on("failed"), [AgentEvent::Compaction(Compaction::Failed)]);
        // The words of the summary as they come are for the agent itself.
        assert!(map_update(&json!({"sessionUpdate":"compaction_summary_chunk","compactionId":"m1","content":{"type":"text","text":"So far"}}), &mut tools()).is_empty());
    }

    #[test]
    fn the_agents_list_of_steps_is_read_from_its_plan() {
        use crate::todo::{Op, Status, Todo};
        let step = |text: &str, status: Status| Todo { text: text.into(), status };
        // As Grok writes it (from a recorded run).
        let plan = json!({"sessionUpdate":"plan","entries":[{"content":"inspect package.json","priority":"medium","status":"in_progress"},{"content":"inspect tsconfig.json","priority":"medium","status":"pending"},{"content":"report completion","priority":"medium","status":"completed"}]});
        let list = Op::Write(vec![step("inspect package.json", Status::Running), step("inspect tsconfig.json", Status::Pending), step("report completion", Status::Completed)]);
        assert_eq!(map_update(&plan, &mut tools()), vec![AgentEvent::Todo(list.clone())]);
        assert!(map_update(&json!({"sessionUpdate":"plan","entries":[]}), &mut tools()).is_empty());
        // The later names: a plan with an id, in one of several shapes, which can be taken back.
        let update = json!({"sessionUpdate":"plan_update","plan":{"planId":"p1","type":"items","entries":plan["entries"]}});
        assert_eq!(map_update(&update, &mut tools()), vec![AgentEvent::Todo(list)]);
        // A text is a plan to decide on, and no list.
        let written = |plan: Value| map_update(&json!({"sessionUpdate":"plan_update","plan":plan}), &mut tools());
        assert_eq!(written(json!({"planId":"p1","type":"markdown","content":"# Plan\n"})), proposed("p1", "# Plan".into()));
        assert_eq!(written(json!({"planId":"p1","type":"file","uri":"file:///p/plan.md"})), proposed("p1", "Plan file: file:///p/plan.md".into()));
        assert!(written(json!({"planId":"p1","type":"markdown","content":" "})).is_empty() && written(json!({"planId":"p1","type":"song"})).is_empty());
        assert_eq!(map_update(&json!({"sessionUpdate":"plan_removed","planId":"p1"}), &mut tools()), vec![AgentEvent::Todo(Op::Write(vec![]))]);
    }

    #[test]
    fn an_update_for_an_unseen_tool_announces_it_and_a_failure_is_an_error() {
        let failed = json!({"sessionUpdate":"tool_call_update","toolCallId":"t2","kind":"edit","title":"Edit a.rs","status":"failed","locations":[{"path":"/p/a.rs"}],"rawOutput":{"output":"no such file"}});
        let ev = map_update(&failed, &mut tools());
        assert_eq!(ev[0], AgentEvent::ToolUse { id: "t2".into(), name: "Edit".into(), summary: "/p/a.rs".into() });
        assert_eq!(ev[1], AgentEvent::ToolResult { id: "t2".into(), output: "no such file".into(), is_error: true });
    }

    #[test]
    fn a_step_keeps_the_whole_command() {
        let command = format!("cd /p &&\n  npm test -- {}", "tide ".repeat(60).trim_end());
        let start = json!({"sessionUpdate":"tool_call","toolCallId":"t1","kind":"execute","rawInput":{"command":command}});
        assert_eq!(map_update(&start, &mut tools()), [AgentEvent::ToolUse { id: "t1".into(), name: "Bash".into(), summary: command }]);
    }

    /// As OpenCode 2.6 sends them (from a recorded run): the call while the model still writes
    /// its input, then what it does.
    #[test]
    fn a_call_announced_without_its_input_waits_for_it() {
        let mut calls = Tools::new(Calls::InputLater);
        let cwd = "C:/work/repo";
        let first = json!({"sessionUpdate":"tool_call","toolCallId":"c1","name":"shell","title":"shell","kind":"execute","status":"pending","locations":[{"path":cwd}],"rawInput":{"cwd":cwd}});
        assert!(map_update(&first, &mut calls).is_empty(), "nothing to show yet");
        let starts = json!({"sessionUpdate":"tool_call_update","toolCallId":"c1","status":"in_progress","kind":"execute","title":"git status --short","locations":[{"path":cwd}],"rawInput":{"command":"git status --short","workdir":cwd}});
        assert_eq!(map_update(&starts, &mut calls), vec![AgentEvent::ToolUse { id: "c1".into(), name: "Bash".into(), summary: "git status --short".into() }]);
        assert!(map_update(&starts, &mut calls).is_empty(), "announced once");
        let done = json!({"sessionUpdate":"tool_call_update","toolCallId":"c1","status":"completed","locations":[{"path":cwd}],"content":[{"type":"content","content":{"type":"text","text":" M a.rs\n"}}],"rawOutput":{"metadata":{"exit":0}}});
        assert_eq!(map_update(&done, &mut calls), vec![AgentEvent::ToolResult { id: "c1".into(), output: " M a.rs\n".into(), is_error: false }]);

        // One that is over before it said more: it shows as what it was announced as.
        let read = json!({"sessionUpdate":"tool_call","toolCallId":"c2","name":"read","title":"read","kind":"read","status":"pending","locations":[],"rawInput":{}});
        assert!(map_update(&read, &mut calls).is_empty());
        let failed = json!({"sessionUpdate":"tool_call_update","toolCallId":"c2","status":"failed","locations":[],"content":[{"type":"content","content":{"type":"text","text":"No such file"}}]});
        assert_eq!(map_update(&failed, &mut calls), vec![
            AgentEvent::ToolUse { id: "c2".into(), name: "Read".into(), summary: "read".into() },
            AgentEvent::ToolResult { id: "c2".into(), output: "No such file".into(), is_error: true },
        ]);

        // Any other agent says what a call does with the call.
        let said = json!({"sessionUpdate":"tool_call","toolCallId":"t1","kind":"execute","title":"Run ls","status":"pending","rawInput":{"command":"ls"}});
        assert_eq!(map_update(&said, &mut tools()), vec![AgentEvent::ToolUse { id: "t1".into(), name: "Bash".into(), summary: "ls".into() }]);
    }

    #[test]
    fn opencodes_tools_go_by_the_names_the_ui_knows() {
        let call = |name: &str, kind: &str, input: Value| json!({"toolCallId":"c","name":name,"title":name,"kind":kind,"rawInput":input});
        let shown = |call: &Value| (tool_name(call), tool_summary(call));
        assert_eq!(shown(&call("glob", "search", json!({"pattern":"**/*.rs","path":"/repo"}))), ("Glob".into(), "**/*.rs".into()));
        assert_eq!(shown(&call("grep", "search", json!({"pattern":"fn main","path":"/repo"}))), ("Grep".into(), "fn main".into()));
        assert_eq!(shown(&call("subagent", "think", json!({"description":"check the tests","prompt":"Run them all."}))), ("Task".into(), "check the tests".into()));
        assert_eq!(tool_name(&call("task", "think", json!({}))), "Task");
        assert_eq!(tool_name(&call("ponder", "think", json!({}))), "Think", "another tool of that kind is no subagent");
        assert_eq!(shown(&call("edit", "edit", json!({"path":"/repo/a.rs","oldString":"a","newString":"b"}))), ("Edit".into(), "/repo/a.rs".into()));
        assert_eq!(shown(&call("execute", "other", json!({"code":"print(1)\nprint(2)"}))), ("execute".into(), "print(1)\nprint(2)".into()));
        // A tool of another kind has its name once, and what it was given beside it.
        assert_eq!(shown(&call("harbor_book", "other", json!({"boat":"Heron","days":3}))), ("harbor_book".into(), r#"{"boat":"Heron","days":3}"#.into()));
        assert_eq!(shown(&call("todo", "other", Value::Null)), ("todo".into(), String::new()));
        // An agent that names no tool keeps ACP's kinds.
        assert_eq!(tool_name(&json!({"kind":"think","title":"Thinking"})), "Think");

        // What an edit says, and the file it changed on a line of its own.
        let edited = json!({"content":[{"type":"content","content":{"type":"text","text":"Edited NOTES.md (1 replacement)"}},{"type":"diff","path":"/repo/NOTES.md","oldText":"a","newText":"b"}]});
        assert_eq!(tool_output(&edited), "Edited NOTES.md (1 replacement)\n/repo/NOTES.md\n");
    }
}
