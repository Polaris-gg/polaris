//! The list of steps an agent keeps while it works: what Claude Code writes with `TodoWrite`,
//! or builds with `TaskCreate` and `TaskUpdate`; what Codex tells with `turn/plan/updated`, an
//! ACP agent with its `plan` update, and OpenCode with its `todowrite` tool. The composer shows
//! it as "Tasks" while the turn runs (the Electron app's `todo_list` plan and
//! `ComposerTasksBadge.tsx`).

use serde_json::Value;

/// More steps than this get no row of segments beside the count (`MAX_TASK_SEGMENTS`).
pub const MAX_SEGMENTS: usize = 10;

/// How far a step is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Pending,
    Running,
    Completed,
}

/// A step as the agent tells it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Todo {
    pub text: String,
    pub status: Status,
}

/// What `TaskUpdate` changes about a task.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub status: Option<Status>,
    pub text: Option<String>,
    /// The task is taken off the list.
    pub gone: bool,
}

/// What a tool call does to the agent's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// The whole list anew (`TodoWrite`).
    Write(Vec<Todo>),
    /// A task is added (`TaskCreate`). Its number comes with the result of the call `call`.
    Create { call: String, text: String },
    /// A task changes (`TaskUpdate`), by its number.
    Update { task: String, change: Change },
}

impl Op {
    /// One line for the step the call makes in the conversation: what is worked on now, the
    /// task that was added, or what became of a task.
    pub fn summary(&self) -> String {
        match self {
            Op::Write(todos) => match todos.iter().find(|todo| todo.status == Status::Running) {
                Some(doing) => doing.text.clone(),
                None => format!("{} of {} done", todos.iter().filter(|todo| todo.status == Status::Completed).count(), todos.len()),
            },
            Op::Create { text, .. } => text.clone(),
            Op::Update { task, change } => {
                let became = match (change.gone, change.status) {
                    (true, _) => " removed",
                    (_, Some(Status::Completed)) => " completed",
                    (_, Some(Status::Running)) => " started",
                    (_, Some(Status::Pending)) => " put back",
                    (_, None) => "",
                };
                match &change.text {
                    Some(text) => format!("#{task}{became}: {text}"),
                    None => format!("#{task}{became}"),
                }
            }
        }
    }
}

/// What a tool call does to the list, if the tool is one of the list's (`claudeTodoSteps` for
/// `TodoWrite`). `call`: the call's own id.
pub fn op(call: &str, tool: &str, input: &Value) -> Option<Op> {
    // The Agent SDK hands a tool's input over wrapped in a record.
    let input = if input["type"] == "record" { &input["value"] } else { input };
    let words = |v: &Value| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let status = |v: &Value| match v.as_str() {
        Some("completed") => Status::Completed,
        Some("in_progress") => Status::Running,
        _ => Status::Pending,
    };
    match tool {
        "TodoWrite" => {
            let todos = input["todos"].as_array().map(Vec::as_slice).unwrap_or_default();
            Some(Op::Write(todos.iter().filter_map(|todo| Some(Todo { text: words(&todo["content"])?, status: status(&todo["status"]) })).collect()))
        }
        "TaskCreate" => Some(Op::Create { call: call.to_owned(), text: words(&input["subject"])? }),
        "TaskUpdate" => {
            // The number comes as text; a number is taken as well.
            let task = words(&input["taskId"]).or_else(|| input["taskId"].as_u64().map(|n| n.to_string()))?;
            let gone = input["status"] == "deleted";
            let change = Change { status: (!gone && input["status"].is_string()).then(|| status(&input["status"])), text: words(&input["subject"]), gone };
            Some(Op::Update { task, change })
        }
        _ => None,
    }
}

/// A whole list from steps told as `{<key>: "words", "status": "..."}`: Codex's
/// `turn/plan/updated` (`step`, and `inProgress`) and an ACP agent's `plan` (`content`, and
/// `in_progress`). A step without words is "Step N", as in the Electron app.
pub fn written(steps: &Value, key: &str) -> Op {
    let steps = steps.as_array().map(Vec::as_slice).unwrap_or_default();
    let step = |(place, step): (usize, &Value)| Todo {
        text: step[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map_or_else(|| format!("Step {}", place + 1), str::to_owned),
        status: match step["status"].as_str() {
            Some("completed") => Status::Completed,
            Some("in_progress" | "inProgress") => Status::Running,
            _ => Status::Pending,
        },
    };
    Op::Write(steps.iter().enumerate().map(step).collect())
}

/// The number of the task a `TaskCreate` call made, from what the call answered
/// ("Task #3 created successfully: …").
fn created(output: &str) -> Option<String> {
    let rest = output.trim_start().strip_prefix("Task #")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    (!digits.is_empty() && rest[digits.len()..].starts_with(" created successfully")).then_some(digits)
}

/// A step of the list on show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub text: String,
    pub status: Status,
    /// How long it took, in milliseconds, once it is completed and that is known.
    pub took_ms: Option<u64>,
    /// When its clock started.
    anchor_ms: Option<u64>,
    /// Its number, for a task made with `TaskCreate`.
    task: Option<String>,
}

/// What the composer's "Tasks" line says (`activeComposerTasksProgress`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress<'a> {
    /// The step that is worked on; else the next one; else the last.
    pub step: &'a str,
    pub done: usize,
    pub total: usize,
}

/// A thread's list of steps.
#[derive(Clone, Debug, Default)]
pub struct List {
    steps: Vec<Step>,
    /// `TaskCreate` calls whose results have not come: the call, and what the task says.
    asked: Vec<(String, String)>,
    /// The running turn wrote to the list.
    touched: bool,
}

impl List {
    /// A turn starts. The list stays out of sight until this turn writes to it: only the
    /// running turn's own list is shown, as in the Electron app. Tasks keep their numbers, so
    /// that a later turn can still change them.
    pub fn begin(&mut self) {
        self.touched = false;
        self.asked.clear();
    }

    /// The steps to show: none until the running turn has written to the list.
    pub fn steps(&self) -> &[Step] {
        if self.touched { &self.steps } else { &[] }
    }

    pub fn progress(&self) -> Option<Progress<'_>> {
        let steps = self.steps();
        let at = |status: Status| steps.iter().find(|s| s.status == status);
        let current = at(Status::Running).or_else(|| at(Status::Pending)).or(steps.last())?;
        Some(Progress { step: &current.text, done: steps.iter().filter(|s| s.status == Status::Completed).count(), total: steps.len() })
    }

    /// What the agent did to its list, at the time `now_ms` (milliseconds since 1970).
    pub fn apply(&mut self, op: Op, now_ms: u64) {
        match op {
            Op::Write(todos) => self.set(todos.into_iter().map(|todo| (None, todo)).collect(), now_ms),
            // Nothing to show yet: the task has no number until the call's result is in.
            Op::Create { call, text } => {
                self.asked.retain(|(asked, _)| *asked != call);
                self.asked.push((call, text));
            }
            Op::Update { task, change } => {
                let mut next = self.told();
                // A task this list has not heard of: made before the app was started.
                let Some(at) = next.iter().position(|(number, _)| number.as_deref() == Some(task.as_str())) else { return };
                if change.gone {
                    next.remove(at);
                } else {
                    if let Some(status) = change.status {
                        next[at].1.status = status;
                    }
                    if let Some(text) = change.text {
                        next[at].1.text = text;
                    }
                }
                self.set(next, now_ms);
            }
        }
    }

    /// A tool call's result: that of a `TaskCreate` call which went through adds its task.
    pub fn result(&mut self, call: &str, output: &str, is_error: bool, now_ms: u64) {
        let Some(at) = self.asked.iter().position(|(asked, _)| asked == call) else { return };
        let (_, text) = self.asked.remove(at);
        let Some(task) = created(output).filter(|_| !is_error) else { return };
        let mut next = self.told();
        if next.iter().all(|(number, _)| number.as_deref() != Some(task.as_str())) {
            next.push((Some(task), Todo { text, status: Status::Pending }));
            self.set(next, now_ms);
        }
    }

    /// The list as the agent told it: each step with its task's number, if it has one.
    fn told(&self) -> Vec<(Option<String>, Todo)> {
        self.steps.iter().map(|s| (s.task.clone(), Todo { text: s.text.clone(), status: s.status })).collect()
    }

    /// Takes the list as it is now, and works out how long each step took from when the steps
    /// changed (`withPlanStepDurations` in the Electron app's server).
    fn set(&mut self, next: Vec<(Option<String>, Todo)>, now_ms: u64) {
        let before = std::mem::take(&mut self.steps);
        let was = |place: usize, task: &Option<String>, text: &str| match task {
            // A task keeps its number, whatever it is called now.
            Some(number) => before.iter().find(|s| s.task.as_ref() == Some(number)),
            // A written list has places only: other words in a place are another step, which
            // must not take over the timing of the one that stood there.
            None => before.get(place).filter(|s| s.task.is_none() && s.text == text),
        };
        let newly_done = next.iter().enumerate().any(|(place, (task, todo))| todo.status == Status::Completed && was(place, task, &todo.text).is_none_or(|s| s.status != Status::Completed));
        // Of several steps completed at once, the first is timed from its own start; the
        // others, unless they were being worked on, from now.
        let mut one_timed = false;
        let steps = next
            .into_iter()
            .enumerate()
            .map(|(place, (task, todo))| {
                let prior = was(place, &task, &todo.text);
                let (anchor_ms, took_ms) = match todo.status {
                    Status::Completed => match prior {
                        Some(done) if done.status == Status::Completed => (None, done.took_ms),
                        _ => {
                            let from = if prior.is_some_and(|s| s.status == Status::Running) || !one_timed { prior.and_then(|s| s.anchor_ms) } else { None };
                            one_timed = true;
                            (None, Some(now_ms.saturating_sub(from.unwrap_or(now_ms))).filter(|ms| *ms > 0))
                        }
                    },
                    Status::Running => (Some(prior.filter(|s| s.status == Status::Running).and_then(|s| s.anchor_ms).unwrap_or(now_ms)), None),
                    // A step that waits is timed from the last time one before it was completed.
                    Status::Pending => (Some(prior.filter(|s| !newly_done && s.status == Status::Pending).and_then(|s| s.anchor_ms).unwrap_or(now_ms)), None),
                };
                Step { text: todo.text, status: todo.status, took_ms, anchor_ms, task }
            })
            .collect();
        self.steps = steps;
        self.touched = true;
    }
}

/// A length of time as the list tells it (`formatDuration`): "420ms", "3.2s", "41s", "2m 5s".
pub fn took(ms: u64) -> String {
    if ms < 1_000 {
        return format!("{}ms", ms.max(1));
    }
    if ms < 10_000 {
        let tenths = (ms as f64 / 100.0).round() / 10.0;
        return if tenths >= 10.0 { "10s".to_owned() } else { format!("{tenths:.1}s") };
    }
    let secs = (ms as f64 / 1_000.0).round() as u64;
    if ms < 60_000 {
        return format!("{secs}s");
    }
    let parts = [(secs / 3_600, "h"), (secs % 3_600 / 60, "m"), (secs % 60, "s")];
    parts.iter().filter(|(n, _)| *n > 0).map(|(n, unit)| format!("{n}{unit}")).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn todo(text: &str, status: Status) -> Todo {
        Todo { text: text.into(), status }
    }

    fn shown(list: &List) -> Vec<(&str, Status, Option<u64>)> {
        list.steps().iter().map(|s| (s.text.as_str(), s.status, s.took_ms)).collect()
    }

    #[test]
    fn a_written_list_is_read_as_the_electron_app_reads_it() {
        use Status::*;
        let input = json!({"todos": [
            {"content": " Read the code ", "status": "completed", "activeForm": "Reading the code"},
            {"content": "Fix the drain", "status": "in_progress"},
            {"content": "Test it", "status": "pending"},
            {"content": "   ", "status": "pending"},
            {"status": "pending"},
            "junk",
            {"content": "Odd one", "status": "weird"},
        ]});
        let read = Op::Write(vec![todo("Read the code", Completed), todo("Fix the drain", Running), todo("Test it", Pending), todo("Odd one", Pending)]);
        assert_eq!(op("c1", "TodoWrite", &input), Some(read.clone()));
        // The Agent SDK's wrapping is seen through.
        assert_eq!(op("c1", "TodoWrite", &json!({"type": "record", "value": input})), Some(read));
        // A list that is not one empties what is shown, as the Electron app has it.
        assert_eq!(op("c1", "TodoWrite", &json!({"todos": "none"})), Some(Op::Write(vec![])));
        assert_eq!(op("c1", "Bash", &json!({"command": "ls"})), None);
        assert_eq!(op("c1", "TaskList", &json!({})), None);
    }

    #[test]
    fn tasks_are_made_and_changed_by_their_numbers() {
        use Status::*;
        assert_eq!(op("c1", "TaskCreate", &json!({"subject": " Write tests ", "description": "All of them"})), Some(Op::Create { call: "c1".into(), text: "Write tests".into() }));
        assert_eq!(op("c1", "TaskCreate", &json!({"description": "No subject"})), None);
        assert_eq!(op("c2", "TaskUpdate", &json!({"taskId": "2", "status": "in_progress"})), Some(Op::Update { task: "2".into(), change: Change { status: Some(Running), ..Default::default() } }));
        assert_eq!(op("c2", "TaskUpdate", &json!({"taskId": 2, "subject": "Write more tests"})), Some(Op::Update { task: "2".into(), change: Change { text: Some("Write more tests".into()), ..Default::default() } }));
        assert_eq!(op("c2", "TaskUpdate", &json!({"taskId": "2", "status": "deleted"})), Some(Op::Update { task: "2".into(), change: Change { gone: true, ..Default::default() } }));
        assert_eq!(op("c2", "TaskUpdate", &json!({"status": "completed"})), None);

        let mut list = List::default();
        let make = |list: &mut List, call: &str, text: &str, answer: &str, failed: bool| {
            list.apply(Op::Create { call: call.into(), text: text.into() }, 0);
            list.result(call, answer, failed, 0);
        };
        // A task shows once its call has answered with its number.
        list.apply(Op::Create { call: "a".into(), text: "Read".into() }, 0);
        assert!(list.steps().is_empty() && list.progress().is_none());
        list.result("a", "Task #1 created successfully: Read", false, 0);
        make(&mut list, "b", "Fix", "Task #2 created successfully: Fix", false);
        // A call that failed, or answered something else, adds nothing.
        make(&mut list, "c", "Refused", "Task #3 created successfully: Refused", true);
        make(&mut list, "d", "Unclear", "Could not create the task", false);
        list.result("zz", "Task #9 created successfully: Nobody asked", false, 0);
        assert_eq!(shown(&list), [("Read", Pending, None), ("Fix", Pending, None)]);

        let change = |list: &mut List, task: &str, change: Change| list.apply(Op::Update { task: task.into(), change }, 0);
        change(&mut list, "2", Change { status: Some(Running), text: Some("Fix the drain".into()), gone: false });
        change(&mut list, "1", Change { status: Some(Completed), ..Default::default() });
        // A number the list has not heard of changes nothing.
        change(&mut list, "7", Change { status: Some(Completed), ..Default::default() });
        assert_eq!(shown(&list), [("Read", Completed, None), ("Fix the drain", Running, None)]);
        assert_eq!(list.progress(), Some(Progress { step: "Fix the drain", done: 1, total: 2 }));
        change(&mut list, "1", Change { gone: true, ..Default::default() });
        assert_eq!(shown(&list), [("Fix the drain", Running, None)]);
    }

    #[test]
    fn the_line_names_the_step_that_is_worked_on() {
        use Status::*;
        let mut list = List::default();
        assert_eq!(list.progress(), None);
        list.apply(Op::Write(vec![todo("Read", Completed), todo("Fix", Pending), todo("Test", Running), todo("Ship", Pending)]), 0);
        assert_eq!(list.progress(), Some(Progress { step: "Test", done: 1, total: 4 }));
        // Nothing is worked on: the next one. All done: the last.
        list.apply(Op::Write(vec![todo("Read", Completed), todo("Fix", Pending), todo("Test", Pending)]), 0);
        assert_eq!(list.progress(), Some(Progress { step: "Fix", done: 1, total: 3 }));
        list.apply(Op::Write(vec![todo("Read", Completed), todo("Fix", Completed)]), 0);
        assert_eq!(list.progress(), Some(Progress { step: "Fix", done: 2, total: 2 }));
        // The next turn's list is its own: the old one is out of sight until it writes.
        list.begin();
        assert!(list.steps().is_empty() && list.progress().is_none());
        list.apply(Op::Write(vec![todo("Again", Running)]), 0);
        assert_eq!(list.progress(), Some(Progress { step: "Again", done: 0, total: 1 }));
        // An empty list shows nothing.
        list.apply(Op::Write(vec![]), 0);
        assert_eq!(list.progress(), None);
    }

    #[test]
    fn a_task_from_an_earlier_turn_can_still_be_changed() {
        use Status::*;
        let mut list = List::default();
        list.apply(Op::Create { call: "a".into(), text: "Read".into() }, 0);
        list.result("a", "Task #1 created successfully: Read", false, 0);
        list.begin();
        assert!(list.steps().is_empty());
        list.apply(Op::Update { task: "1".into(), change: Change { status: Some(Running), ..Default::default() } }, 0);
        assert_eq!(shown(&list), [("Read", Running, None)]);
    }

    #[test]
    fn steps_are_timed_from_when_they_changed() {
        use Status::*;
        let mut list = List::default();
        let write = |list: &mut List, at: u64, steps: &[(&str, Status)]| list.apply(Op::Write(steps.iter().map(|(text, status)| todo(text, *status)).collect()), at);
        write(&mut list, 1_000, &[("Read", Running), ("Fix", Pending), ("Test", Pending)]);
        write(&mut list, 4_000, &[("Read", Completed), ("Fix", Running), ("Test", Pending)]);
        assert_eq!(shown(&list), [("Read", Completed, Some(3_000)), ("Fix", Running, None), ("Test", Pending, None)]);
        // The same list again changes no timing.
        write(&mut list, 5_000, &[("Read", Completed), ("Fix", Running), ("Test", Pending)]);
        write(&mut list, 9_500, &[("Read", Completed), ("Fix", Completed), ("Test", Running)]);
        assert_eq!(shown(&list), [("Read", Completed, Some(3_000)), ("Fix", Completed, Some(5_500)), ("Test", Running, None)]);
        // A step done without having been worked on is timed from the last completion.
        write(&mut list, 10_000, &[("A", Pending), ("B", Pending)]);
        write(&mut list, 12_000, &[("A", Completed), ("B", Pending)]);
        write(&mut list, 15_000, &[("A", Completed), ("B", Completed)]);
        assert_eq!(shown(&list), [("A", Completed, Some(2_000)), ("B", Completed, Some(3_000))]);
        // Two done at once: the first from its start, the other took no time that is known.
        write(&mut list, 20_000, &[("C", Pending), ("D", Pending)]);
        write(&mut list, 21_000, &[("C", Completed), ("D", Completed)]);
        assert_eq!(shown(&list), [("C", Completed, Some(1_000)), ("D", Completed, None)]);
        // Other words in a place are another step: it does not take over the timing.
        write(&mut list, 30_000, &[("E", Running)]);
        write(&mut list, 31_000, &[("F", Completed)]);
        assert_eq!(shown(&list), [("F", Completed, None)]);
    }

    #[test]
    fn a_list_told_step_by_step_is_read() {
        use Status::*;
        // Codex (`turn/plan/updated`), as its app-server writes it.
        let codex = json!([{"step": "Inspect package.json", "status": "inProgress"}, {"step": " Inspect tsconfig.json ", "status": "pending"}, {"step": "Report completion", "status": "completed"}]);
        assert_eq!(written(&codex, "step"), Op::Write(vec![todo("Inspect package.json", Running), todo("Inspect tsconfig.json", Pending), todo("Report completion", Completed)]));
        // An ACP agent (`plan`): other names for the same, and a step without words.
        let acp = json!([{"content": "inspect package.json", "priority": "medium", "status": "in_progress"}, {"content": "", "priority": "medium", "status": "pending"}, {"priority": "low"}]);
        assert_eq!(written(&acp, "content"), Op::Write(vec![todo("inspect package.json", Running), todo("Step 2", Pending), todo("Step 3", Pending)]));
        assert_eq!(written(&json!(null), "step"), Op::Write(vec![]));
    }

    #[test]
    fn a_call_is_told_in_one_line() {
        use Status::*;
        let write = |todos: &[(&str, Status)]| Op::Write(todos.iter().map(|(text, status)| todo(text, *status)).collect()).summary();
        assert_eq!(write(&[("Read the code", Completed), ("Fix the drain", Running), ("Test it", Pending)]), "Fix the drain");
        assert_eq!(write(&[("Read the code", Completed), ("Fix the drain", Pending)]), "1 of 2 done");
        assert_eq!(write(&[]), "0 of 0 done");
        assert_eq!(Op::Create { call: "c1".into(), text: "Write the test".into() }.summary(), "Write the test");
        let update = |change: Change| Op::Update { task: "3".into(), change }.summary();
        assert_eq!(update(Change { status: Some(Completed), ..Default::default() }), "#3 completed");
        assert_eq!(update(Change { status: Some(Running), ..Default::default() }), "#3 started");
        assert_eq!(update(Change { status: Some(Pending), ..Default::default() }), "#3 put back");
        assert_eq!(update(Change { gone: true, ..Default::default() }), "#3 removed");
        assert_eq!(update(Change { text: Some("Test the drain".into()), ..Default::default() }), "#3: Test the drain");
    }

    #[test]
    fn a_length_of_time_reads_as_in_the_electron_app() {
        let said: Vec<String> = [0, 1, 999, 1_000, 3_240, 9_949, 9_950, 10_000, 41_400, 59_500, 60_000, 61_000, 125_000, 3_600_000, 3_661_000].iter().map(|ms| took(*ms)).collect();
        assert_eq!(said, ["1ms", "1ms", "999ms", "1.0s", "3.2s", "9.9s", "10s", "10s", "41s", "60s", "1m", "1m 1s", "2m 5s", "1h", "1h 1m 1s"]);
    }
}
