//! What Grok has going in the background in the turn's own session: commands and monitors, which
//! it tells of in words of its own (`wakes.rs`), and sub-agents. Most of them wake it when they
//! are over, or when they have news (the Electron app's `XAiAcpExtension`). OpenCode has a list of
//! its own ([`Tasks::are`]).

use super::wakes::{HELPER_OVER, TASK_OVER, TOLD};
use super::words;
use crate::background::{Kind, Outcome, Report, Work};
use crate::model::SubStatus;
use crate::provider::{AgentEvent, short};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Default)]
pub(super) struct Tasks {
    /// What runs, in the order it began, and whether Grok has listed it as such.
    running: Vec<(Work, bool)>,
    /// What has ended: a late word of one does not begin it anew.
    over: HashSet<String>,
    /// What Grok goes on because of, each with the name of its prompt then, or how that begins.
    reports: Vec<(String, Report)>,
    /// The call that started each command, by the command's name.
    calls: HashMap<String, String>,
    /// The calls that end some, and which.
    kills: HashMap<String, Vec<String>>,
}

impl Tasks {
    pub fn work(&self) -> Vec<Work> {
        self.running.iter().map(|(work, _)| work.clone()).collect()
    }

    /// All of it, by the agent's own records ([`super::Family`]).
    pub fn are(&mut self, work: Vec<Work>) {
        self.running = work.into_iter().map(|work| (work, true)).collect();
    }

    pub fn any(&self) -> bool {
        !self.running.is_empty()
    }

    /// Whether a sub-agent works.
    pub fn helpers(&self) -> bool {
        self.running.iter().any(|(work, _)| work.kind == Kind::Subagent)
    }

    pub fn has(&self, id: &str) -> bool {
        self.running.iter().any(|(work, _)| work.id == id)
    }

    fn begins(&mut self, work: Work, listed: bool) {
        if self.over.contains(&work.id) {
            return;
        }
        match self.running.iter_mut().find(|(known, _)| known.id == work.id) {
            Some((_, was)) => *was |= listed,
            None => self.running.push((work, listed)),
        }
    }

    fn ends(&mut self, id: &str) -> Option<Work> {
        self.over.insert(id.to_owned());
        let at = self.running.iter().position(|(work, _)| work.id == id)?;
        Some(self.running.remove(at).0)
    }

    /// The sub-agent in `session` has begun.
    pub fn helper_began(&mut self, session: &str, title: Option<&str>) {
        self.over.remove(session);
        self.begins(Work { id: session.to_owned(), kind: Kind::Subagent, about: title.unwrap_or_default().to_owned(), call: Some(session.to_owned()) }, false);
    }

    /// It is over. The name of the prompt that Grok goes on with comes back, where it `wakes` it.
    pub fn helper_over(&mut self, session: &str, status: SubStatus, wakes: bool) -> Option<String> {
        let about = self.ends(session).map(|work| work.about).unwrap_or_default();
        let outcome = match status {
            SubStatus::Failed => Outcome::Failed,
            SubStatus::Stopped => Outcome::Stopped,
            _ => Outcome::Completed,
        };
        wakes.then(|| self.report(format!("{HELPER_OVER}{session}"), Report { kind: Kind::Subagent, about, outcome, code: None }))
    }

    fn report(&mut self, prompt: String, report: Report) -> String {
        self.reports.push((prompt.clone(), report));
        prompt
    }

    /// What Grok says of a command or a monitor. The name of the prompt that it goes on with
    /// because of that comes back, and what is left to say of the call that started it.
    pub fn note(&mut self, update: &Value) -> (Option<String>, Option<AgentEvent>) {
        let nothing = (None, None);
        if update["sessionUpdate"] == "background_tasks" {
            self.listed(update["tasks"].as_array().map_or(&[], Vec::as_slice));
            return nothing;
        }
        let end = &update["task_snapshot"];
        let Some(id) = words(&end["task_id"]).or(words(&update["task_id"])).or(words(&update["tool_call_id"])) else { return nothing };
        match update["sessionUpdate"].as_str() {
            Some("task_backgrounded") => {
                if let Some(call) = words(&update["tool_call_id"]) {
                    self.calls.insert(id.to_owned(), call.to_owned());
                }
                self.begins(work_of(id, &Value::Null, update), false);
                nothing
            }
            Some("monitor_event") => {
                let known = self.running.iter().find(|(work, _)| work.id == id).map(|(work, _)| work.about.clone());
                let about = known.unwrap_or_else(|| words(&update["description"]).unwrap_or_default().to_owned());
                let report = Report { kind: Kind::Monitor, about, outcome: Outcome::Updated, code: None };
                // However often it has news before Grok looks at that.
                if !self.reports.iter().any(|(_, told)| *told == report) {
                    self.report(TOLD.to_owned(), report);
                }
                nothing
            }
            Some("task_completed") => {
                let known = self.ends(id);
                let Work { kind, about, .. } = known.filter(|work| !work.about.is_empty()).unwrap_or_else(|| work_of(id, end, update));
                let code = end["exit_code"].as_i64();
                let outcome = match code {
                    _ if end["explicitly_killed"] == true => Outcome::Stopped,
                    Some(code) if code != 0 => Outcome::Failed,
                    _ => Outcome::Completed,
                };
                // Else the turn that runs has waited for it.
                let wakes = update["will_wake"] == true;
                let prompt = wakes.then(|| self.report(format!("{TASK_OVER}{id}"), Report { kind, about, outcome, code: code.filter(|_| kind == Kind::Command) }));
                // The call returned when the command went to the background. This is what came of it.
                let last = self.calls.remove(id).zip(end["output"].as_str());
                (prompt, last.map(|(id, output)| AgentEvent::ToolResult { id, output: output.to_owned(), is_error: outcome == Outcome::Failed }))
            }
            _ => nothing,
        }
    }

    /// All that Grok lists of its commands and monitors, over or not.
    fn listed(&mut self, tasks: &[Value]) {
        let runs: Vec<(&str, &Value)> = tasks.iter().filter(|task| task["status"] == "running").filter_map(|task| Some((words(&task["task_id"])?, task))).collect();
        // One that it does not list any more is over as well.
        let gone = self.running.iter().filter(|(work, listed)| *listed && !runs.iter().any(|(id, _)| *id == work.id));
        for id in gone.map(|(work, _)| work.id.clone()).collect::<Vec<_>>() {
            self.ends(&id);
        }
        for (id, task) in runs {
            self.begins(work_of(id, task, &Value::Null), true);
        }
    }

    /// The turn's own call `u`. What one of them ends is over when that call is done: Grok does not
    /// say so apart.
    pub fn call(&mut self, u: &Value) {
        let (Some(id), input) = (u["toolCallId"].as_str(), &u["rawInput"]) else { return };
        let kills = u["title"].as_str().is_some_and(|title| title.contains("kill_command_or_subagent")) || input["variant"].as_str().is_some_and(|variant| variant.to_ascii_lowercase().starts_with("kill"));
        if kills || self.kills.contains_key(id) {
            let one = [&input["task_id"], &input["taskId"]];
            let named = input["task_ids"].as_array().into_iter().flatten().chain(one).filter_map(words).map(str::to_owned);
            self.kills.entry(id.to_owned()).or_default().extend(named);
        }
        match u["status"].as_str() {
            Some("completed") => {
                for task in self.kills.remove(id).unwrap_or_default() {
                    self.ends(&task);
                }
            }
            // It may run on.
            Some("failed") => drop(self.kills.remove(id)),
            _ => {}
        }
    }

    /// What Grok goes on because of under `prompt`, as far as it has said so. It is told once.
    pub fn reports(&mut self, prompt: &str) -> Vec<Report> {
        let of = |name: &str| if name == TOLD { prompt.starts_with(TOLD) } else { prompt == name };
        self.reports.extract_if(.., |(name, _)| of(name)).map(|(_, report)| report).collect()
    }

    /// As [`Tasks::reports`], from the name of the prompt alone.
    pub fn guess(&self, prompt: &str) -> Vec<Report> {
        let named = [TASK_OVER, HELPER_OVER].iter().find_map(|over| prompt.strip_prefix(over));
        let mut of = self.running.iter().map(|(work, _)| work).filter(|work| match named {
            Some(id) => work.id == id,
            None => prompt.starts_with(TOLD) && work.kind == Kind::Monitor,
        });
        match (of.next(), of.next()) {
            (Some(work), None) => vec![Report { kind: work.kind, about: work.about.clone(), outcome: if named.is_some() { Outcome::Unknown } else { Outcome::Updated }, code: None }],
            _ => vec![],
        }
    }
}

/// A command or a monitor, as Grok lists it or says how it ended (`task`), and as it tells of it
/// otherwise.
fn work_of(id: &str, task: &Value, update: &Value) -> Work {
    const MONITOR: &str = "[monitor]";
    let (shown, watches) = (words(&task["display_command"]), words(&update["monitor_description"]));
    let monitor = task["kind"] == "monitor" || watches.is_some() || shown.is_some_and(|shown| shown.starts_with(MONITOR));
    let shown = shown.map(|shown| shown.strip_prefix(MONITOR).unwrap_or(shown).trim());
    let about = watches.or(words(&task["description"])).or(words(&update["description"])).or(shown).or(words(&task["command"])).or(words(&update["command"]));
    Work { id: id.to_owned(), kind: if monitor { Kind::Monitor } else { Kind::Command }, about: short(about.unwrap_or_default(), 200), call: None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn abouts(tasks: &Tasks) -> Vec<(Kind, String)> {
        tasks.work().into_iter().map(|work| (work.kind, work.about)).collect()
    }

    /// As Grok 1.0.44 tells it (from recorded runs, with other commands).
    #[test]
    fn a_command_is_followed_to_its_end() {
        let mut tasks = Tasks::default();
        assert_eq!(tasks.note(&json!({"sessionUpdate": "task_backgrounded", "tool_call_id": "call-1", "task_id": "t1", "command": "npm run build", "cwd": "/harbor", "description": "Build the site"})), (None, None));
        let listed = |status: &str| json!({"sessionUpdate": "background_tasks", "tasks": [{"task_id": "t1", "command": "npm run build", "description": "Build the site", "kind": "bash", "status": status}]});
        tasks.note(&listed("running"));
        assert_eq!((abouts(&tasks), tasks.helpers()), (vec![(Kind::Command, "Build the site".to_owned())], false));
        let ended = json!({"sessionUpdate": "task_completed", "task_snapshot": {"task_id": "t1", "command": "npm run build", "output": "2 errors\n", "exit_code": 2, "kind": "bash", "description": "Build the site"}, "will_wake": true});
        let (prompt, last) = tasks.note(&ended);
        assert_eq!((prompt.as_deref(), last), (Some("task-completed-t1"), Some(AgentEvent::ToolResult { id: "call-1".into(), output: "2 errors\n".into(), is_error: true })));
        // Late words of it change nothing.
        tasks.note(&listed("running"));
        assert!(!tasks.any());
        let report = Report { kind: Kind::Command, about: "Build the site".into(), outcome: Outcome::Failed, code: Some(2) };
        assert_eq!(tasks.reports("task-completed-t2"), []);
        assert_eq!((tasks.reports("task-completed-t1"), tasks.reports("task-completed-t1")), (vec![report], vec![]));
        // One that the turn waited for wakes nobody, and one that Grok lists no more is over too.
        tasks.note(&json!({"sessionUpdate": "background_tasks", "tasks": [{"task_id": "t3", "command": "npm start", "kind": "bash", "status": "running"}, {"task_id": "t4", "command": "make", "kind": "bash", "status": "running"}]}));
        assert_eq!(abouts(&tasks), [(Kind::Command, "npm start".to_owned()), (Kind::Command, "make".into())]);
        assert_eq!(tasks.guess("task-completed-t4"), [Report { kind: Kind::Command, about: "make".into(), outcome: Outcome::Unknown, code: None }]);
        assert_eq!(tasks.note(&json!({"sessionUpdate": "task_completed", "task_snapshot": {"task_id": "t4", "exit_code": 0, "output": "ok"}, "will_wake": false})), (None, None));
        tasks.note(&json!({"sessionUpdate": "background_tasks", "tasks": []}));
        assert!(!tasks.any() && tasks.guess("task-completed-t3").is_empty());
    }

    #[test]
    fn a_monitor_tells_its_news_until_it_is_over() {
        let mut tasks = Tasks::default();
        tasks.note(&json!({"sessionUpdate": "task_backgrounded", "tool_call_id": "call-1", "task_id": "m1", "command": "tail -f tide.log", "description": "tail", "monitor_description": "Watch the tide"}));
        let news = json!({"sessionUpdate": "monitor_event", "task_id": "m1", "description": "Watch the tide", "event_text": "rising"});
        assert_eq!((tasks.note(&news), tasks.note(&news)), ((None, None), (None, None)));
        let updated = Report { kind: Kind::Monitor, about: "Watch the tide".into(), outcome: Outcome::Updated, code: None };
        assert_eq!((tasks.reports("notifications-7"), tasks.guess("notifications-8")), (vec![updated.clone()], vec![updated]));
        // Its command is over: there is no code to tell of it.
        let (prompt, _) = tasks.note(&json!({"sessionUpdate": "task_completed", "task_snapshot": {"task_id": "m1", "display_command": "[monitor] tail -f tide.log", "exit_code": 0, "kind": "monitor"}, "will_wake": true}));
        assert_eq!(tasks.reports(&prompt.unwrap()), [Report { kind: Kind::Monitor, about: "Watch the tide".into(), outcome: Outcome::Completed, code: None }]);
        assert_eq!(work_of("m2", &json!({"display_command": "[monitor] tail -f a.log"}), &Value::Null), Work { id: "m2".into(), kind: Kind::Monitor, about: "tail -f a.log".into(), call: None });
    }

    #[test]
    fn a_call_ends_what_it_names_once_it_is_done() {
        let mut tasks = Tasks::default();
        for id in ["t1", "t2", "t3"] {
            tasks.note(&json!({"sessionUpdate": "task_backgrounded", "task_id": id, "command": "sleep 60"}));
        }
        let left = |tasks: &Tasks| tasks.work().into_iter().map(|work| work.id).collect::<Vec<_>>();
        tasks.call(&json!({"toolCallId": "k1", "title": "kill_command_or_subagent", "rawInput": {"task_ids": ["t1", "t2"]}}));
        tasks.call(&json!({"toolCallId": "k2", "title": "Stop t3", "rawInput": {"variant": "KillTask", "task_id": "t3"}}));
        assert_eq!(left(&tasks), ["t1", "t2", "t3"]);
        tasks.call(&json!({"toolCallId": "k1", "status": "completed"}));
        tasks.call(&json!({"toolCallId": "k2", "status": "failed"}));
        assert_eq!(left(&tasks), ["t3"], "one that failed proves nothing");
    }

    #[test]
    fn a_sub_agent_that_is_given_more_to_do_works_again() {
        let mut tasks = Tasks::default();
        tasks.helper_began("a", Some("Read the log"));
        assert!(tasks.helpers() && tasks.has("a"));
        assert_eq!(tasks.work(), [Work { id: "a".into(), kind: Kind::Subagent, about: "Read the log".into(), call: Some("a".into()) }]);
        assert_eq!(tasks.helper_over("a", SubStatus::Completed, true).as_deref(), Some("subagent-completed-a"));
        assert_eq!(tasks.reports("subagent-completed-a"), [Report { kind: Kind::Subagent, about: "Read the log".into(), outcome: Outcome::Completed, code: None }]);
        tasks.helper_began("a", Some("Read on"));
        assert!(tasks.any());
        assert_eq!(tasks.helper_over("a", SubStatus::Stopped, false), None);
        assert!(!tasks.any() && tasks.reports("subagent-completed-a").is_empty());
    }
}
