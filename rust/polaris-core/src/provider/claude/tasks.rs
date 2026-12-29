//! What Claude Code has going in the background, and what became of it.
//!
//! It lists its tasks whenever one begins or ends (`background_tasks_changed`), and tells of each
//! one's beginning and end besides (`task_started`, `task_notification`). When one ends after the
//! turn, it goes on by itself a moment later: a new `init`. What it heard of is what ended since it
//! was last at work.

use crate::background::{Kind, Outcome, Report, Work};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

struct Task {
    kind: Kind,
    about: String,
    /// The tool call that started it.
    call: Option<String>,
    /// It runs next to the agent, which does not wait for it with a tool call.
    background: bool,
    /// A subagent started it, and is the one to hear of it.
    owned: bool,
}

#[derive(Default)]
pub(super) struct Tasks {
    /// Those it told of, by its names for them.
    known: HashMap<String, Task>,
    /// Those that go on in the background, the oldest first.
    running: Vec<String>,
    /// It lists them, so nothing else says what goes on.
    lists: bool,
    /// The calls of its `Monitor` tool. Such a task is a command like any other to it.
    monitors: HashSet<String>,
    /// What ended and it has not gone on with, each with the prompt before it.
    ended: Vec<(u32, Report)>,
    prompts: u32,
}

impl Tasks {
    /// Takes in what a line says of them.
    pub(super) fn note(&mut self, v: &Value) {
        if v["type"] == "assistant" {
            let calls = v["message"]["content"].as_array().into_iter().flatten().filter(|b| b["type"] == "tool_use" && b["name"] == "Monitor");
            self.monitors.extend(calls.filter_map(|b| b["id"].as_str().map(str::to_owned)));
            return;
        }
        if v["type"] != "system" {
            return;
        }
        match v["subtype"].as_str() {
            Some("background_tasks_changed") => {
                self.lists = true;
                // Housekeeping of its own is no work.
                let tasks = v["tasks"].as_array().into_iter().flatten().filter(|task| task["ambient"] != true);
                self.running = tasks
                    .filter_map(|task| {
                        let id = task["task_id"].as_str()?;
                        self.know(id, task).background = true;
                        Some(id.to_owned())
                    })
                    .collect();
            }
            Some("task_started") if v["ambient"] != true && v["skip_transcript"] != true => {
                let Some(id) = v["task_id"].as_str() else { return };
                let monitor = v["tool_use_id"].as_str().is_some_and(|call| self.monitors.contains(call));
                let task = self.know(id, v);
                if monitor {
                    task.kind = Kind::Monitor;
                }
                if v["is_backgrounded"] == true {
                    self.began(id);
                }
            }
            Some("task_updated") if v["patch"]["is_backgrounded"] == true => {
                if let Some(id) = v["task_id"].as_str().filter(|id| self.known.contains_key(*id)) {
                    self.began(id);
                }
            }
            Some("task_notification") => {
                let Some(id) = v["task_id"].as_str() else { return };
                if !self.lists {
                    self.running.retain(|one| one != id);
                }
                // What a tool call waited for is no news, and neither is a subagent's own.
                if let Some(task) = self.known.remove(id).filter(|task| task.background && !task.owned) {
                    let outcome = match v["status"].as_str() {
                        Some("completed") => Outcome::Completed,
                        Some("failed") => Outcome::Failed,
                        Some("stopped" | "killed") => Outcome::Stopped,
                        _ => Outcome::Unknown,
                    };
                    // A subagent's summary is what it said last.
                    let code = v["summary"].as_str().filter(|_| task.kind == Kind::Command).and_then(exit_code);
                    self.ended.push((self.prompts, Report { kind: task.kind, about: task.about, outcome, code }));
                }
            }
            _ => {}
        }
    }

    /// What a line about the task `id` says of it is added to what is known.
    fn know(&mut self, id: &str, said: &Value) -> &mut Task {
        let task = self.known.entry(id.to_owned()).or_insert_with(|| Task { kind: Kind::Other, about: String::new(), call: None, background: false, owned: false });
        match said["task_type"].as_str() {
            Some("local_agent") => task.kind = Kind::Subagent,
            Some("local_bash") if task.kind != Kind::Monitor => task.kind = Kind::Command,
            _ => {}
        }
        if let Some(about) = said["description"].as_str().filter(|about| !about.trim().is_empty()) {
            task.about = about.to_owned();
        }
        if let Some(call) = said["tool_use_id"].as_str() {
            task.call = Some(call.to_owned());
        }
        task.owned |= said["owned_by_subagent"] == true || said["spawn_depth"].as_u64().is_some_and(|depth| depth > 1);
        task
    }

    fn began(&mut self, id: &str) {
        if let Some(task) = self.known.get_mut(id) {
            task.background = true;
        }
        if !self.lists && !self.running.iter().any(|one| one == id) {
            self.running.push(id.to_owned());
        }
    }

    /// Everything that goes on, for the user.
    pub(super) fn work(&self) -> Vec<Work> {
        let one = |id: &String| {
            let task = self.known.get(id)?;
            Some(Work { id: id.clone(), kind: task.kind, about: task.about.clone(), call: task.call.clone().filter(|_| task.kind == Kind::Subagent) })
        };
        self.running.iter().filter_map(one).collect()
    }

    pub(super) fn go_on(&self) -> bool {
        !self.running.is_empty()
    }

    /// Something ended and it has not gone on with that: it may be about to.
    pub(super) fn news(&self) -> bool {
        !self.ended.is_empty()
    }

    /// It is given a prompt. What ended before the prompt ahead of this one is no news any more:
    /// it was told with that.
    pub(super) fn prompted(&mut self) {
        self.prompts += 1;
        self.ended.retain(|(at, _)| at + 1 >= self.prompts);
    }

    /// It went on with what ended: that is no news from here on.
    pub(super) fn reports(&mut self) -> Vec<Report> {
        let reports: Vec<Report> = std::mem::take(&mut self.ended).into_iter().map(|(_, report)| report).collect();
        if !reports.is_empty() {
            return reports;
        }
        // Nothing ended: what watches something has seen it.
        let mut watching = self.running.iter().filter_map(|id| self.known.get(id)).filter(|task| task.kind == Kind::Monitor);
        match (watching.next(), watching.next()) {
            (Some(one), None) => vec![Report { kind: Kind::Monitor, about: one.about.clone(), outcome: Outcome::Updated, code: None }],
            _ => vec![],
        }
    }
}

/// `Background command "Tests" failed with exit code 1`: the number after the name, which may have
/// anything in it.
fn exit_code(summary: &str) -> Option<i64> {
    let after = summary.rsplit_once('"').map_or(summary, |(_, after)| after);
    let (_, number) = after.rsplit_once("exit code ")?;
    number.split(|c: char| !c.is_ascii_digit() && c != '-').next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn started(id: &str, kind: &str, about: &str, background: bool) -> Value {
        json!({"type": "system", "subtype": "task_started", "task_id": id, "tool_use_id": format!("call-{id}"), "description": about, "is_backgrounded": background, "task_type": kind})
    }

    fn listed(tasks: &[(&str, &str, &str)]) -> Value {
        let tasks: Vec<Value> = tasks.iter().map(|(id, kind, about)| json!({"task_id": id, "task_type": kind, "description": about})).collect();
        json!({"type": "system", "subtype": "background_tasks_changed", "tasks": tasks})
    }

    fn over(id: &str, status: &str, summary: &str) -> Value {
        json!({"type": "system", "subtype": "task_notification", "task_id": id, "status": status, "summary": summary})
    }

    fn names(tasks: &Tasks) -> Vec<(Kind, String)> {
        tasks.work().into_iter().map(|w| (w.kind, w.about)).collect()
    }

    #[test]
    fn its_list_says_what_goes_on() {
        let mut tasks = Tasks::default();
        tasks.note(&json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "call-m", "name": "Monitor", "input": {}}]}}));
        // The list comes ahead of what is told of each of them, or after it.
        tasks.note(&listed(&[("s", "local_bash", "Dev server")]));
        tasks.note(&started("s", "local_bash", "Dev server", true));
        tasks.note(&started("m", "local_bash", "Build log", true));
        assert_eq!(names(&tasks), [(Kind::Command, "Dev server".to_owned())], "only the list counts");
        let mut quiet = listed(&[("s", "local_bash", "Dev server"), ("m", "local_bash", "Build log"), ("a", "local_agent", "Read the log"), ("w", "local_workflow", "")]);
        quiet["tasks"].as_array_mut().unwrap().push(json!({"task_id": "z", "task_type": "local_bash", "description": "Its own", "ambient": true}));
        tasks.note(&quiet);
        tasks.note(&started("a", "local_agent", "Read the log", true));
        assert_eq!(names(&tasks), [(Kind::Command, "Dev server".into()), (Kind::Monitor, "Build log".into()), (Kind::Subagent, "Read the log".into()), (Kind::Other, String::new())]);
        assert_eq!(tasks.work().iter().map(|w| w.call.as_deref()).collect::<Vec<_>>(), [None, None, Some("call-a"), None], "a subagent has a page of its own");
        // The steps a tool call waits for are none, and neither is the end of one news.
        tasks.note(&started("f", "local_bash", "Tests", false));
        tasks.note(&over("f", "completed", "Tests"));
        assert!(tasks.go_on() && !tasks.news());
        tasks.note(&listed(&[]));
        assert!(!tasks.go_on() && names(&tasks).is_empty());
    }

    #[test]
    fn one_that_lists_nothing_tells_of_each() {
        let mut tasks = Tasks::default();
        tasks.note(&started("s", "local_bash", "Dev server", true));
        tasks.note(&started("t", "local_bash", "Tests", false));
        assert_eq!(names(&tasks), [(Kind::Command, "Dev server".to_owned())]);
        // Moved to the background later.
        tasks.note(&json!({"type": "system", "subtype": "task_updated", "task_id": "t", "patch": {"is_backgrounded": true}}));
        assert_eq!(names(&tasks).len(), 2);
        tasks.note(&over("s", "stopped", "Background command \"Dev server\" was stopped"));
        tasks.note(&over("t", "failed", "Background command \"Tests\" failed with exit code 101"));
        assert!(!tasks.go_on() && tasks.news());
        let report = |about: &str, outcome, code| Report { kind: Kind::Command, about: about.into(), outcome, code };
        assert_eq!(tasks.reports(), [report("Dev server", Outcome::Stopped, None), report("Tests", Outcome::Failed, Some(101))]);
        assert!(!tasks.news() && tasks.reports().is_empty());
    }

    #[test]
    fn it_goes_on_with_what_it_has_not_heard() {
        let end = |tasks: &mut Tasks, id: &str| {
            tasks.note(&started(id, "local_bash", id, true));
            tasks.note(&over(id, "completed", ""));
        };
        let mut tasks = Tasks::default();
        tasks.prompted();
        end(&mut tasks, "a");
        // It ended while a prompt was worked on, or after it: the next one may still be ahead of it.
        tasks.prompted();
        assert!(tasks.news());
        end(&mut tasks, "b");
        tasks.prompted();
        assert_eq!(tasks.reports().iter().map(|r| r.about.as_str()).collect::<Vec<_>>(), ["b"]);
        // What a subagent started is for that one to hear of.
        let mut own = started("c", "local_bash", "c", true);
        own["owned_by_subagent"] = true.into();
        tasks.note(&own);
        let mut nested = started("d", "local_agent", "d", true);
        nested["spawn_depth"] = 2.into();
        tasks.note(&nested);
        tasks.note(&over("c", "completed", ""));
        tasks.note(&over("d", "completed", ""));
        // And what it never told of, such as what a program before it left behind.
        tasks.note(&over("e", "stopped", "Orphaned by a previous Claude Code process exit and reported in an aggregate summary."));
        assert!(!tasks.news() && tasks.reports().is_empty());
    }

    #[test]
    fn what_watches_something_has_news_and_goes_on() {
        let mut tasks = Tasks::default();
        tasks.monitors.extend(["call-m".to_owned(), "call-n".to_owned()]);
        tasks.note(&started("m", "local_bash", "Build log", true));
        assert_eq!(tasks.reports(), [Report { kind: Kind::Monitor, about: "Build log".into(), outcome: Outcome::Updated, code: None }]);
        assert!(tasks.go_on());
        // With two of them, nobody knows which.
        tasks.note(&started("n", "local_bash", "Test log", true));
        assert!(tasks.reports().is_empty());
        tasks.note(&over("m", "completed", "Monitor \"Build log\" stream ended"));
        assert_eq!(tasks.reports(), [Report { kind: Kind::Monitor, about: "Build log".into(), outcome: Outcome::Completed, code: None }]);
    }

    #[test]
    fn how_a_command_ended_stands_behind_its_name() {
        assert_eq!(exit_code("Background command \"Background sleep test\" completed (exit code 0)"), Some(0));
        assert_eq!(exit_code("Background command \"print \"exit code 7\"\" failed with exit code -1073741819"), Some(-1073741819));
        assert_eq!(exit_code("Background command \"exit code 7\" was stopped"), None);
        assert_eq!(exit_code("Tests"), None);
    }
}
