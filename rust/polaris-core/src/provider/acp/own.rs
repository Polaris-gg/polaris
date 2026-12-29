//! What two agents ask over ACP in requests of their own, beside those of the protocol: Grok
//! Build in `x.ai/…` (the Electron app's `XAiAcpExtension`) and Cursor in `cursor/…` (its docs,
//! "Cursor extension methods"). Both have questions for the user, and both hold a turn back until
//! somebody has decided on their plan. The questions go to the user like those of any agent. The
//! plan becomes the thread's card, and the agent is told to stop there: what is to become of it
//! goes to the agent with the next message, as with Claude Code.

use super::picked_of;
use crate::provider::{Ask, AskKind, Choice, PLAN_CAPTURED, Question, short};
use crate::todo::{Op, Status, Todo};
use serde_json::{Map, Value, json};

/// Shown where Grok ends its planning and nothing says what the plan is.
const NO_PLAN: &str = "# No plan written yet\n\nThe agent ended its planning without writing a plan.";

/// Whose words an answer has to be put in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Whose {
    Grok,
    Cursor,
}

/// A request that is one of theirs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Own {
    Questions(Whose),
    Plan(Whose),
}

/// What kind of request `method` is, and what it says. Grok writes its names with a `_` before
/// them or without, and may wrap the request once more under its name.
pub(super) fn request<'a>(method: &str, params: &'a Value) -> Option<(Own, &'a Value)> {
    let own = match plain(method) {
        "x.ai/ask_user_question" => Own::Questions(Whose::Grok),
        "x.ai/exit_plan_mode" => Own::Plan(Whose::Grok),
        "cursor/ask_question" => Own::Questions(Whose::Cursor),
        "cursor/create_plan" => Own::Plan(Whose::Cursor),
        _ => return None,
    };
    let wrapped = params["method"].as_str().is_some_and(|inner| plain(inner) == plain(method)) && params["params"].is_object();
    Some((own, if wrapped { &params["params"] } else { params }))
}

fn plain(method: &str) -> &str {
    method.strip_prefix('_').unwrap_or(method)
}

fn words(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// The questions of a request that can be answered, each with its options: what the agent takes
/// for one, and what the user reads.
fn asked(whose: Whose, params: &Value) -> Vec<(&Value, Vec<(&Value, Choice)>)> {
    let questions = params["questions"].as_array().into_iter().flatten().map(|q| (q, options(whose, q)));
    // Cursor takes only its options, so there is no answer to a question that has none.
    questions.filter(|(q, options)| text(whose, q).is_some() && (whose == Whose::Grok || !options.is_empty())).collect()
}

fn text(whose: Whose, question: &Value) -> Option<&str> {
    words(match whose {
        Whose::Grok => &question["question"],
        Whose::Cursor => &question["prompt"],
    })
}

fn options(whose: Whose, question: &Value) -> Vec<(&Value, Choice)> {
    let listed = question["options"].as_array().map(Vec::as_slice).unwrap_or_default();
    let label = |o: &Value| words(&o["label"]).map(|label| short(label, 512));
    listed
        .iter()
        .filter_map(|o| {
            let named = label(o);
            // Grok goes by the label, Cursor by the id.
            let (value, label) = match whose {
                Whose::Grok => (&o["label"], named?),
                Whose::Cursor => {
                    let id = words(&o["id"])?;
                    // Two of one name are told apart by it.
                    let twice = listed.iter().filter(|other| named.is_some() && label(other) == named).count() > 1;
                    (&o["id"], if twice { format!("{} ({id})", named.unwrap_or_default()) } else { named.unwrap_or_else(|| short(id, 512)) })
                }
            };
            Some((value, Choice { label, description: words(&o["description"]).unwrap_or_default().to_owned() }))
        })
        .collect()
}

/// The questions as the user sees them. `None`: nothing in them can be answered.
pub(super) fn ask_of(whose: Whose, params: &Value, rpc: &Value) -> Option<Ask> {
    let header = words(&params["title"]).map_or_else(|| "Question".to_owned(), |title| short(title, 80));
    let questions: Vec<Question> = asked(whose, params)
        .into_iter()
        .map(|(q, options)| Question {
            header: header.clone(),
            question: text(whose, q).unwrap_or_default().chars().take(8000).collect(),
            multi: !options.is_empty() && (q["multiSelect"] == true || q["allowMultiple"] == true),
            choices_only: whose == Whose::Cursor,
            options: options.into_iter().map(|(_, choice)| choice).collect(),
        })
        .collect();
    if questions.is_empty() {
        return None;
    }
    let id = words(&params["toolCallId"]).map_or_else(|| format!("question#{rpc}"), str::to_owned);
    Some(Ask { id, kind: AskKind::Questions, tool: "question".into(), detail: String::new(), questions, offers: vec![] })
}

/// Questions the user turned down, or that nobody is there to answer.
pub(super) fn unanswered(whose: Whose) -> Value {
    match whose {
        Whose::Grok => json!({"outcome": "cancelled"}),
        Whose::Cursor => json!({"outcome": {"outcome": "skipped", "reason": "The user gave no answer."}}),
    }
}

/// Questions whose turn was stopped.
pub(super) fn stopped(whose: Whose) -> Value {
    match whose {
        Whose::Grok => unanswered(whose),
        Whose::Cursor => json!({"outcome": {"outcome": "cancelled"}}),
    }
}

/// What the agent is told of the user's answers. `None`: one of them it could not take.
pub(super) fn answered(whose: Whose, params: &Value, answers: &[(String, String)]) -> Option<Value> {
    if answers.is_empty() {
        return Some(unanswered(whose));
    }
    let given = asked(whose, params).into_iter().zip(answers).map(|((q, options), (_, said))| {
        let several = q["multiSelect"] == true || q["allowMultiple"] == true;
        (q, picked_of(said.trim(), &options).filter(|picked| several || picked.len() == 1), several, said.trim())
    });
    match whose {
        Whose::Grok => {
            let (mut picks, mut notes) = (Map::new(), Map::new());
            for (q, picked, several, said) in given.filter(|(.., said)| !said.is_empty()) {
                let name = q["question"].as_str().unwrap_or_default().to_owned();
                match &picked {
                    // It wants to hear again what it showed of the option that was picked.
                    Some(picked) if !several => {
                        let option = q["options"].as_array().into_iter().flatten().find(|o| &o["label"] == picked[0]);
                        if let Some(preview) = option.and_then(|o| words(&o["preview"])) {
                            notes.insert(name.clone(), json!({"preview": preview}));
                        }
                    }
                    Some(_) => {}
                    None => {
                        notes.insert(name.clone(), json!({"notes": said}));
                    }
                }
                picks.insert(name, picked.map_or_else(|| json!(["Other"]), |picked| json!(picked)));
            }
            let mut answer = json!({"outcome": "accepted", "answers": picks});
            if !notes.is_empty() {
                answer["annotations"] = Value::Object(notes);
            }
            Some(answer)
        }
        Whose::Cursor => {
            let answers: Option<Vec<Value>> = given.map(|(q, picked, ..)| Some(json!({"questionId": q["id"], "selectedOptionIds": picked?}))).collect();
            Some(json!({"outcome": {"outcome": "answered", "answers": answers?}}))
        }
    }
}

/// The plan an agent wants a decision on. `written`: what Grok wrote into its plan file in this
/// turn, for where the request does not say it once more.
pub(super) fn plan_of(whose: Whose, params: &Value, written: Option<&str>) -> String {
    match whose {
        Whose::Grok => words(&params["planContent"]).or(written.map(str::trim).filter(|plan| !plan.is_empty())).unwrap_or(NO_PLAN).to_owned(),
        Whose::Cursor => cursors_plan(params),
    }
}

/// Cursor tells the plan, its name and its steps apart. All of them are what is decided on, and
/// what an agent is given to carry out: the steps that the plan does not name follow it.
fn cursors_plan(params: &Value) -> String {
    let plan = words(&params["plan"]).or(words(&params["overview"])).unwrap_or_default();
    let mut text = match words(&params["name"]).filter(|_| !plan.starts_with('#')) {
        Some(name) => format!("# {name}\n\n{plan}"),
        None => plan.to_owned(),
    };
    let steps = |todos: &Value| -> Vec<String> {
        let todos = todos.as_array().map(Vec::as_slice).unwrap_or_default();
        todos.iter().filter_map(|todo| words(&todo["content"])).filter(|step| !plan.contains(step)).map(|step| format!("- {step}")).collect()
    };
    let phases = params["phases"].as_array().filter(|phases| !phases.is_empty());
    let groups: Vec<(Option<&str>, Vec<String>)> = match phases {
        Some(phases) => phases.iter().map(|phase| (words(&phase["name"]), steps(&phase["todos"]))).collect(),
        None => vec![(None, steps(&params["todos"]))],
    };
    if groups.iter().any(|(_, steps)| !steps.is_empty()) {
        text += "\n\n## Steps";
        for (name, steps) in groups.iter().filter(|(_, steps)| !steps.is_empty()) {
            if let Some(name) = name {
                text += &format!("\n\n### {name}");
            }
            text += &format!("\n\n{}", steps.join("\n"));
        }
    }
    text.trim().to_owned()
}

/// What the agent is told of its plan: the user has it, and nothing is decided yet.
pub(super) fn plan_kept(whose: Whose) -> Value {
    match whose {
        Whose::Grok => json!({"outcome": "abandoned", "feedback": PLAN_CAPTURED}),
        Whose::Cursor => json!({"outcome": {"outcome": "rejected", "reason": PLAN_CAPTURED}}),
    }
}

/// The plan that Grok keeps in a file of its session while it plans.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Written {
    pub path: String,
    pub text: String,
}

/// What a tool call of Grok's writes into that file, if it is what the call does.
pub(super) fn plan_written(call: &Value) -> Option<Written> {
    if !matches!(call["sessionUpdate"].as_str(), Some("tool_call" | "tool_call_update")) {
        return None;
    }
    let given = &call["rawInput"];
    let named = words(&given["file_path"]).or(words(&given["path"])).zip(given["content"].as_str());
    let changed = call["content"].as_array().into_iter().flatten().filter(|part| part["type"] == "diff").filter_map(|part| words(&part["path"]).zip(part["newText"].as_str()));
    let (path, text) = named.into_iter().chain(changed).find(|(path, _)| is_plan_file(path))?;
    Some(Written { path: path.to_owned(), text: text.to_owned() })
}

/// `~/.grok/sessions/<folder>/<session>/plan.md`, or the same below `$GROK_HOME`. A `plan.md` of
/// the project, or a folder `.grok` in it, is none of Grok's own.
fn is_plan_file(path: &str) -> bool {
    let path = path.trim().replace('\\', "/");
    if path.split('/').any(|part| part == "..") {
        return false;
    }
    let sessions = |home: &str| {
        let below = path.strip_prefix(home.trim_end_matches('/'))?.strip_prefix("/sessions/")?;
        below.strip_suffix("/plan.md").filter(|folders| !folders.is_empty())
    };
    let own = std::env::var("GROK_HOME").ok().map(|home| home.trim().replace('\\', "/")).filter(|home| !home.is_empty());
    if own.is_some_and(|home| sessions(&home).is_some()) {
        return true;
    }
    path.find("/.grok/").is_some_and(|at| is_home(&path[..at]) && sessions(&path[..at + "/.grok".len()]).is_some())
}

/// Whether somebody's own folder is at `dir`: of this computer, or by its place on another one.
fn is_home(dir: &str) -> bool {
    let ours = |name: &str| std::env::var(name).is_ok_and(|home| !home.trim().is_empty() && home.replace('\\', "/").trim_end_matches('/').eq_ignore_ascii_case(dir));
    let parent = dir.rsplit_once('/').filter(|(_, name)| !name.is_empty()).map(|(parent, _)| parent);
    let users = |parent: &str| matches!(parent.as_bytes(), [drive, b':', rest @ ..] if drive.is_ascii_alphabetic() && rest.eq_ignore_ascii_case(b"/users"));
    dir == "~" || dir == "/root" || ours("HOME") || ours("USERPROFILE") || parent.is_some_and(|parent| parent == "/home" || parent == "/Users" || users(parent))
}

/// Cursor's list of steps as it tells of it (`cursor/update_todos`), whole or only what is new.
/// `known`: the list so far, each step under its id.
pub(super) fn todos(known: &mut Vec<(String, Todo)>, params: &Value) -> Op {
    if params["merge"] != true {
        known.clear();
    }
    for todo in params["todos"].as_array().into_iter().flatten() {
        let id = todo["id"].as_str().map_or_else(|| todo["id"].to_string(), str::to_owned);
        let status = match todo["status"].as_str() {
            Some("completed") => Status::Completed,
            Some("in_progress") => Status::Running,
            _ => Status::Pending,
        };
        let at = known.iter().position(|(other, _)| *other == id);
        match (at, words(&todo["content"])) {
            (Some(at), _) if todo["status"] == "cancelled" => drop(known.remove(at)),
            (Some(at), text) => {
                known[at].1.status = status;
                if let Some(text) = text {
                    known[at].1.text = text.to_owned();
                }
            }
            (None, Some(text)) if todo["status"] != "cancelled" => known.push((id, Todo { text: text.to_owned(), status })),
            (None, _) => {}
        }
    }
    Op::Write(known.iter().map(|(_, todo)| todo.clone()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(answers: &[&str]) -> Vec<(String, String)> {
        answers.iter().map(|said| (String::new(), (*said).to_owned())).collect()
    }

    /// As a real Grok sent it (the Electron app's recording `plan_questions`).
    fn groks_question() -> Value {
        json!({"method": "x.ai/ask_user_question", "params": {"sessionId": "s", "toolCallId": "ask-1", "mode": "plan", "questions": [
            {"id": "schema", "question": "Strict schemas or UI flexibility?", "multiSelect": null, "options": [
                {"label": "Strict schemas (Recommended)", "description": "Favor precise contracts."}, {"label": "UI flexibility", "description": "Favor looser shapes.", "preview": "type Any = unknown;"}]}]}})
    }

    #[test]
    fn a_request_is_known_with_and_without_its_wrapping() {
        let wrapped = groks_question();
        let (own, params) = request("_x.ai/ask_user_question", &wrapped).unwrap();
        assert_eq!((own, params), (Own::Questions(Whose::Grok), &wrapped["params"]));
        assert_eq!(request("x.ai/ask_user_question", &wrapped["params"]), Some((Own::Questions(Whose::Grok), &wrapped["params"])));
        let plan = json!({"toolCallId": "p", "planContent": "# Exit plan"});
        assert_eq!(request("_x.ai/exit_plan_mode", &plan), Some((Own::Plan(Whose::Grok), &plan)));
        assert_eq!(request("cursor/create_plan", &plan).map(|(own, _)| own), Some(Own::Plan(Whose::Cursor)));
        assert_eq!(request("cursor/ask_question", &plan).map(|(own, _)| own), Some(Own::Questions(Whose::Cursor)));
        assert_eq!(request("session/request_permission", &plan), None);
    }

    #[test]
    fn groks_questions_are_answered_under_their_words() {
        let request = groks_question();
        let params = &request["params"];
        let ask = ask_of(Whose::Grok, params, &json!(7)).unwrap();
        assert_eq!((ask.id.as_str(), ask.kind, ask.questions.len()), ("ask-1", AskKind::Questions, 1));
        let q = &ask.questions[0];
        assert_eq!((q.header.as_str(), q.question.as_str(), q.multi, q.choices_only), ("Question", "Strict schemas or UI flexibility?", false, false));
        assert_eq!(q.options[0], Choice { label: "Strict schemas (Recommended)".into(), description: "Favor precise contracts.".into() });
        // The recording's answer, word for word.
        let answer = |said_: &[&str]| answered(Whose::Grok, params, &said(said_)).unwrap();
        assert_eq!(answer(&["Strict schemas (Recommended)"]), json!({"outcome": "accepted", "answers": {"Strict schemas or UI flexibility?": ["Strict schemas (Recommended)"]}}));
        // What was shown with an option goes back with it; the user's own words are a note.
        assert_eq!(answer(&["UI flexibility"])["annotations"], json!({"Strict schemas or UI flexibility?": {"preview": "type Any = unknown;"}}));
        assert_eq!(answer(&["neither, ask Ann"]), json!({"outcome": "accepted", "answers": {"Strict schemas or UI flexibility?": ["Other"]}, "annotations": {"Strict schemas or UI flexibility?": {"notes": "neither, ask Ann"}}}));
        assert_eq!(answer(&[]), json!({"outcome": "cancelled"}));
        assert_eq!(stopped(Whose::Grok), json!({"outcome": "cancelled"}));
    }

    #[test]
    fn several_options_go_back_one_by_one() {
        let params = json!({"questions": [
            {"question": "Which piers?", "multiSelect": true, "options": [{"label": "North", "preview": "n"}, {"label": "South, old"}, {"label": "East"}]},
            {"question": "Why?", "options": []}]});
        let ask = ask_of(Whose::Grok, &params, &json!(3)).unwrap();
        assert_eq!((ask.id.as_str(), ask.questions[0].multi, ask.questions[1].multi), ("question#3", true, false));
        assert!(ask.questions[1].options.is_empty() && !ask.questions[1].choices_only, "it is answered in words");
        let answer = answered(Whose::Grok, &params, &said(&["North, South, old", "They leak."])).unwrap();
        assert_eq!(answer["answers"], json!({"Which piers?": ["North", "South, old"], "Why?": ["Other"]}));
        assert_eq!(answer["annotations"], json!({"Why?": {"notes": "They leak."}}), "no preview where several may be picked");
    }

    #[test]
    fn cursors_questions_are_answered_by_their_ids() {
        // The docs' example, with a second question.
        let params = json!({"toolCallId": "call_123", "title": "Need input", "questions": [
            {"id": "q1", "prompt": "Which mode should I use?", "options": [{"id": "agent", "label": "Agent"}, {"id": "plan", "label": "Plan"}], "allowMultiple": false},
            {"id": "q2", "prompt": "Which piers?", "options": [{"id": "n", "label": "Pier"}, {"id": "s", "label": "Pier"}, {"id": "e", "label": "East"}], "allowMultiple": true},
            {"id": "q3", "prompt": "Anything else?", "options": []}]});
        let ask = ask_of(Whose::Cursor, &params, &json!(1)).unwrap();
        assert_eq!((ask.id.as_str(), ask.questions.len(), ask.questions[0].header.as_str()), ("call_123", 2, "Need input"));
        assert!(ask.questions.iter().all(|q| q.choices_only), "it takes no words of the user's own");
        assert_eq!(ask.questions[1].options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Pier (n)", "Pier (s)", "East"]);
        assert_eq!(
            answered(Whose::Cursor, &params, &said(&["Plan", "Pier (s), East"])),
            Some(json!({"outcome": {"outcome": "answered", "answers": [{"questionId": "q1", "selectedOptionIds": ["plan"]}, {"questionId": "q2", "selectedOptionIds": ["s", "e"]}]}}))
        );
        assert_eq!(answered(Whose::Cursor, &params, &said(&["Agent, Plan", "East"])), None, "only one of them can be the answer");
        assert_eq!(answered(Whose::Cursor, &params, &said(&["whatever", "East"])), None);
        assert_eq!(answered(Whose::Cursor, &params, &[]).unwrap()["outcome"]["outcome"], "skipped");
        assert_eq!(stopped(Whose::Cursor), json!({"outcome": {"outcome": "cancelled"}}));
        assert_eq!(ask_of(Whose::Cursor, &json!({"questions": [{"id": "q", "prompt": "Why?", "options": []}]}), &json!(1)), None);
    }

    #[test]
    fn a_plan_is_all_that_is_decided_on() {
        let grok = |params: Value, written: Option<&str>| plan_of(Whose::Grok, &params, written);
        assert_eq!(grok(json!({"planContent": " # Exit plan\n\n- Step one\n"}), Some("old")), "# Exit plan\n\n- Step one");
        assert_eq!(grok(json!({"planContent": null}), Some("# From the file\n")), "# From the file");
        assert!(grok(json!({}), Some(" \n")).starts_with("# No plan written yet"));
        // Cursor tells the name and the steps beside the plan.
        let step = |content: &str| json!({"id": content, "content": content, "status": "pending"});
        let plan = |params: Value| plan_of(Whose::Cursor, &params, None);
        assert_eq!(plan(json!({"name": "Tabs", "plan": "Move the tabs.", "todos": [step("Read tabs.ts"), step("Move the tabs")]})), "# Tabs\n\nMove the tabs.\n\n## Steps\n\n- Read tabs.ts");
        assert_eq!(plan(json!({"name": "Tabs", "plan": "# Tabs, moved\n\nDo it.", "todos": []})), "# Tabs, moved\n\nDo it.");
        assert_eq!(plan(json!({"overview": "Short.", "plan": "", "phases": [{"name": "First", "todos": [step("a1")]}, {"name": "Then", "todos": []}]})), "Short.\n\n## Steps\n\n### First\n\n- a1");
        assert_eq!(plan_kept(Whose::Cursor)["outcome"]["outcome"], "rejected", "nothing is accepted before the user says so");
        assert_eq!(plan_kept(Whose::Grok), json!({"outcome": "abandoned", "feedback": PLAN_CAPTURED}));
    }

    #[test]
    fn groks_plan_file_is_told_from_a_plan_of_the_project() {
        for own in ["/home/ann/.grok/sessions/-home-ann-harbor/0190/plan.md", "/Users/ann/.grok/sessions/x/y/plan.md", "C:\\Users\\Ann\\.grok\\sessions\\x\\y\\plan.md", "/root/.grok/sessions/x/plan.md", "~/.grok/sessions/x/plan.md"] {
            assert!(is_plan_file(own), "{own}");
        }
        for other in ["docs/plan.md", "/home/ann/harbor/.grok/sessions/x/plan.md", "/home/ann/.grok/sessions/plan.md", "/home/ann/.grok/plan.md", "/home/ann/.grok/sessions/x/../../../harbor/plan.md", "/home/ann/.grok/sessions/x/notes.md", "/home/ann/.grok/sessions/x/my-plan.md"] {
            assert!(!is_plan_file(other), "{other}");
        }
        let path = "/home/ann/.grok/sessions/x/y/plan.md";
        let call = json!({"sessionUpdate": "tool_call", "toolCallId": "w1", "kind": "edit", "rawInput": {"file_path": path, "content": "# Plan"}});
        assert_eq!(plan_written(&call), Some(Written { path: path.into(), text: "# Plan".into() }));
        let update = json!({"sessionUpdate": "tool_call_update", "toolCallId": "w1", "status": "completed", "content": [{"type": "content", "content": {"type": "text", "text": "ok"}}, {"type": "diff", "path": path, "oldText": null, "newText": "# Plan 2"}]});
        assert_eq!(plan_written(&update).unwrap().text, "# Plan 2");
        assert_eq!(plan_written(&json!({"sessionUpdate": "tool_call", "toolCallId": "w2", "rawInput": {"path": "plan.md", "content": "x"}})), None);
        assert_eq!(plan_written(&json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": path}})), None);
    }

    #[test]
    fn cursors_steps_are_told_whole_or_in_part() {
        let mut known = vec![];
        let step = |id: &str, content: &str, status: &str| json!({"id": id, "content": content, "status": status});
        let mut tell = |merge: bool, steps: Vec<Value>| match todos(&mut known, &json!({"toolCallId": "t", "todos": steps, "merge": merge})) {
            Op::Write(todos) => todos.into_iter().map(|todo| (todo.text, todo.status)).collect::<Vec<_>>(),
            other => panic!("{other:?}"),
        };
        let all = tell(false, vec![step("1", "Read", "completed"), step("2", "Write", "in_progress"), step("3", "Test", "pending")]);
        assert_eq!(all, [("Read".into(), Status::Completed), ("Write".into(), Status::Running), ("Test".into(), Status::Pending)]);
        let merged = tell(true, vec![step("2", "Write it", "completed"), step("3", "Test", "cancelled"), step("4", "Ship", "in_progress"), step("9", "Never", "cancelled")]);
        assert_eq!(merged, [("Read".into(), Status::Completed), ("Write it".into(), Status::Completed), ("Ship".into(), Status::Running)]);
        assert_eq!(tell(false, vec![step("5", "Anew", "pending")]), [("Anew".into(), Status::Pending)]);
    }
}
