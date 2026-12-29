//! What Codex asks in the middle of a turn: leave to act, or questions. Its app-server sends a
//! request of its own for each and waits for the answer.

use crate::catalog::Access;
use crate::provider::{ASKED, Answer, Ask, AskKind, Choice, Decision, Offer, Question, TurnRequest, elicit, whole};
use serde_json::{Value, json};
use std::collections::HashMap;

/// A request Codex waits on.
pub(super) struct Pending {
    /// The JSON-RPC id the answer goes back under.
    pub rpc: Value,
    /// The helper that asks, as in [`Ask::helper`].
    pub helper: Option<String>,
    pub kind: Asked,
    /// What "always allow this session" allows (see [`RULE`]).
    pub rules: Vec<String>,
}

/// The rules that "always allow this session" leaves start with this. Codex forgets what it
/// was allowed with its process, which seldom outlives a turn here: the app keeps the rules and
/// hands them to the thread's later turns ([`TurnRequest::allowed`]). A command is allowed by
/// its exact words, a change by its files and wider permissions by the very set of them; a
/// request that names none of these is asked each time.
pub(crate) const RULE: &str = "codex-";

fn command_rule(command: &str) -> String {
    format!("{RULE}command:{command}")
}

fn file_rule(path: &str) -> String {
    format!("{RULE}file:{path}")
}

/// The answer to a request that needs no user: what was allowed for the session in an earlier
/// turn, and what comes where the mode does not ask (allowed under full access, as the
/// Electron app does it; refused where nobody is there). Questions, and what an MCP server
/// asks, are put wherever somebody is.
pub(super) fn ours(req: &TurnRequest, kind: AskKind, rules: &[String]) -> Option<Decision> {
    match kind {
        AskKind::Questions | AskKind::App => (!req.two_way()).then_some(Decision::Decline),
        _ if !rules.is_empty() && rules.iter().all(|rule| req.allowed.contains(rule)) => Some(Decision::Approve),
        _ if req.can_ask() => None,
        _ => Some(if req.access == Access::Full { Decision::Approve } else { Decision::Decline }),
    }
}

/// How a request wants its answer.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Asked {
    /// `item/commandExecution/requestApproval` and `item/fileChange/requestApproval`.
    Approval,
    /// `execCommandApproval` and `applyPatchApproval`: the app-server's earlier names.
    LegacyApproval,
    /// `item/permissions/requestApproval`: what is asked for.
    Permissions(Value),
    /// `mcpServer/elicitation/request`: the request itself, which says what it takes.
    App(Value),
    /// `item/tool/requestUserInput`: each question's text with the id its answer goes under.
    Questions(Vec<(String, String)>),
}

/// What `v` says, if it says anything.
fn words(v: &Value) -> Option<String> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

/// The questions in a message of Codex's that it does not wait on: it goes on with what it does,
/// and the answer is a message like any other. The message is an item that is there whole.
pub(super) fn later(item: &Value) -> Option<Ask> {
    let id = words(&item["id"]).filter(|_| item["delivery"] == "async")?;
    let questions: Vec<Question> = item["questions"]
        .as_array()?
        .iter()
        .filter_map(|q| {
            let options = q["options"].as_array().into_iter().flatten().filter_map(words);
            let options = options.map(|label| Choice { label, description: String::new() }).collect();
            Some(Question { header: "Question".into(), question: words(&q["title"])?, options, ..Default::default() })
        })
        .collect();
    (!questions.is_empty()).then(|| Ask { id, kind: AskKind::Questions, tool: crate::questions::TOOL.into(), questions, later: true, ..Default::default() })
}

/// The answer to a request that nobody needs to be asked, as leave could not be given here: a
/// form of an MCP server's to fill in, or one that does not belong to a turn.
pub(super) fn at_once(method: &str, p: &Value) -> Option<Value> {
    let asks = method == "mcpServer/elicitation/request";
    (asks && (!p["turnId"].is_string() || !elicit::takes(p, Decision::Approve))).then(|| elicit::answer(p, Decision::Decline))
}

/// A request of the app-server that the user answers: what to show them, and how the answer
/// is to be worded, and the rules that allow the like of it (see [`RULE`]). `rpc`: the name of
/// the request itself. `files`: the files of the changes announced so far, by the item.
pub(super) fn ask_of(method: &str, rpc: &Value, p: &Value, files: &HashMap<String, Vec<String>>) -> Option<(Ask, Asked, Vec<String>)> {
    let leave = |id: String, kind: AskKind, tool: &str, detail: Option<String>| Ask { id, kind, tool: tool.to_owned(), detail: whole(&detail.unwrap_or_default(), ASKED), ..Default::default() };
    Some(match method {
        "item/commandExecution/requestApproval" => {
            let id = words(&p["approvalId"]).or_else(|| words(&p["itemId"]))?;
            let command = words(&p["command"]);
            let rules = command.iter().map(|c| command_rule(c)).collect();
            (leave(id, AskKind::Command, "Bash", command.or_else(|| words(&p["reason"]))), Asked::Approval, rules)
        }
        "item/fileChange/requestApproval" => {
            let id = words(&p["itemId"])?;
            let paths = files.get(&id).map(Vec::as_slice).unwrap_or_default();
            let detail = (!paths.is_empty()).then(|| paths.join("\n")).or_else(|| words(&p["reason"])).or_else(|| words(&p["grantRoot"]));
            (leave(id, AskKind::FileChange, "Edit", detail), Asked::Approval, paths.iter().map(|path| file_rule(path)).collect())
        }
        "execCommandApproval" => {
            let id = words(&p["approvalId"]).or_else(|| words(&p["callId"]))?;
            let command = p["command"].as_array().map(|c| c.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")).filter(|c| !c.is_empty());
            let rules = command.iter().map(|c| command_rule(c)).collect();
            (leave(id, AskKind::Command, "Bash", command.or_else(|| words(&p["reason"]))), Asked::LegacyApproval, rules)
        }
        "applyPatchApproval" => {
            let id = words(&p["callId"])?;
            let mut paths: Vec<&str> = p["fileChanges"].as_object().into_iter().flat_map(|changes| changes.keys()).map(String::as_str).collect();
            paths.sort_unstable();
            let detail = (!paths.is_empty()).then(|| paths.join("\n")).or_else(|| words(&p["reason"]));
            (leave(id, AskKind::FileChange, "Edit", detail), Asked::LegacyApproval, paths.iter().map(|path| file_rule(path)).collect())
        }
        "item/permissions/requestApproval" => {
            let id = words(&p["itemId"])?;
            let (kind, wants) = permissions(&p["permissions"]);
            let said: Vec<String> = words(&p["reason"]).into_iter().chain(wants).collect();
            // Declined it gets none of them, and the turn goes on either way.
            let offers = [Decision::Decline, Decision::ApproveForSession, Decision::Approve].map(Offer::of).into();
            let ask = Ask { offers, ..leave(id, kind, "request_permissions", Some(said.join("\n"))) };
            (ask, Asked::Permissions(p["permissions"].clone()), vec![format!("{RULE}permissions:{}", p["permissions"])])
        }
        // A server can ask several things at once, all under its own name.
        "mcpServer/elicitation/request" => {
            let id = format!("mcp-elicitation:{}:{rpc}", p["serverName"].as_str().unwrap_or_default());
            let ask = Ask { offers: elicit::offers(p), ..leave(id, AskKind::App, &elicit::app(p), words(&p["message"])) };
            (ask, Asked::App(p.clone()), vec![])
        }
        "item/tool/requestUserInput" => {
            let id = words(&p["itemId"])?;
            let mut ids = vec![];
            let mut questions = vec![];
            for q in p["questions"].as_array().into_iter().flatten() {
                let (Some(name), Some(question)) = (words(&q["id"]), words(&q["question"])) else { continue };
                let options = q["options"].as_array().into_iter().flatten();
                let options = options.filter_map(|o| Some(Choice { label: words(&o["label"])?, description: words(&o["description"]).unwrap_or_default() })).collect();
                ids.push((question.clone(), name));
                questions.push(Question { header: words(&q["header"]).unwrap_or_default(), question, options, multi: false, choices_only: false });
            }
            if questions.is_empty() {
                return None;
            }
            (Ask { id, kind: AskKind::Questions, tool: "request_user_input".into(), questions, ..Default::default() }, Asked::Questions(ids), vec![])
        }
        _ => return None,
    })
}

/// What permissions stand for: the kind of leave, and each of them on a line of its own.
fn permissions(asked: &Value) -> (AskKind, Vec<String>) {
    let files = &asked["fileSystem"];
    let mut wants = vec![];
    if asked["network"]["enabled"] == true {
        wants.push("Use the network".to_owned());
    }
    let mut want = |access: &str, path: String| {
        let line = format!("{} {path}", match access {
            "read" => "Read",
            "write" => "Write",
            _ => "Keep out of",
        });
        if !wants.contains(&line) {
            wants.push(line);
        }
    };
    for access in ["write", "read"] {
        files[access].as_array().into_iter().flatten().filter_map(Value::as_str).for_each(|path| want(access, path.to_owned()));
    }
    for entry in files["entries"].as_array().into_iter().flatten() {
        let path = &entry["path"];
        let path = match path["type"].as_str() {
            Some("special") => match (path["value"]["kind"].as_str(), path["value"]["subpath"].as_str().or(path["value"]["path"].as_str())) {
                (Some("root"), _) => "everything on this computer".to_owned(),
                (Some("tmpdir" | "slash_tmp"), _) => "the folder for temporary files".to_owned(),
                (Some("project_roots"), None) => "the project".to_owned(),
                (Some("project_roots"), Some(part)) => format!("{part} in the project"),
                (kind, path) => path.or(kind).unwrap_or("something it did not name").to_owned(),
            },
            _ => path["path"].as_str().or(path["pattern"].as_str()).unwrap_or("something it did not name").to_owned(),
        };
        want(entry["access"].as_str().unwrap_or_default(), path);
    }
    let any = |verb: &str| wants.iter().any(|line| line.starts_with(verb));
    let kind = if any("Write ") { AskKind::FileChange } else if any("Read ") { AskKind::FileRead } else { AskKind::Command };
    (kind, wants)
}

/// The result an answered request is settled with.
pub(super) fn reply(kind: &Asked, answer: &Answer) -> Value {
    match kind {
        Asked::Permissions(asked) => match answer.decision {
            Decision::Approve => json!({"permissions": asked, "scope": "turn"}),
            Decision::ApproveForSession | Decision::AlwaysAllow => json!({"permissions": asked, "scope": "session"}),
            Decision::Decline | Decision::Cancel => json!({"permissions": {}, "scope": "turn"}),
        },
        Asked::App(p) => elicit::answer(p, answer.decision),
        Asked::Approval => json!({"decision": match answer.decision {
            Decision::Approve => "accept",
            Decision::ApproveForSession | Decision::AlwaysAllow => "acceptForSession",
            Decision::Decline => "decline",
            Decision::Cancel => "cancel",
        }}),
        Asked::LegacyApproval => json!({"decision": match answer.decision {
            Decision::Approve => json!("approved"),
            Decision::ApproveForSession | Decision::AlwaysAllow => json!("approved_for_session"),
            Decision::Decline => json!({"denied": {"rejection": "User declined the request."}}),
            Decision::Cancel => json!("abort"),
        }}),
        // Each answer under its question's id; a question that was not answered has none.
        Asked::Questions(ids) => {
            let answered = !matches!(answer.decision, Decision::Decline | Decision::Cancel);
            let given = ids.iter().filter(|_| answered).filter_map(|(question, id)| {
                let (_, said) = answer.answers.iter().find(|(asked, _)| asked == question)?;
                Some((id.clone(), json!({"answers": [said]})))
            });
            json!({"answers": given.collect::<serde_json::Map<String, Value>>()})
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(access: Access, somebody_answers: bool) -> TurnRequest {
        crate::provider::test_request(crate::model::ProviderKind::Codex, access, somebody_answers)
    }

    fn answer(decision: Decision) -> Answer {
        Answer { id: "x".into(), decision, answers: vec![] }
    }

    #[test]
    fn leave_for_a_command_is_put_to_the_user() {
        let none = HashMap::new();
        let p = json!({"threadId":"t","turnId":"u","itemId":"call_1","approvalId":null,"command":"npm test -- checkout","cwd":"/p","reason":"Run the tests outside the sandbox?","startedAtMs":1});
        let (ask, kind, rules) = ask_of("item/commandExecution/requestApproval", &json!(7), &p, &none).unwrap();
        assert_eq!(ask, Ask { id: "call_1".into(), kind: AskKind::Command, tool: "Bash".into(), detail: "npm test -- checkout".into(), ..Default::default() });
        assert_eq!(kind, Asked::Approval);
        assert_eq!(rules, ["codex-command:npm test -- checkout"]);
        // A request of its own name is answered under that; without a command the reason says
        // it, and nothing is allowed for later: the same reason may stand for another command.
        let p = json!({"itemId":"call_1","approvalId":"appr_7","reason":"Needs the network"});
        let (ask, _, rules) = ask_of("item/commandExecution/requestApproval", &json!(7), &p, &none).unwrap();
        assert_eq!((ask.id.as_str(), ask.detail.as_str(), rules.len()), ("appr_7", "Needs the network", 0));
        // The earlier names of the same.
        let p = json!({"conversationId":"t","callId":"call_2","command":["git","push"],"cwd":"/p","parsedCmd":[]});
        let (ask, kind, rules) = ask_of("execCommandApproval", &json!(7), &p, &none).unwrap();
        assert_eq!((ask.id.as_str(), ask.kind, ask.detail.as_str(), kind), ("call_2", AskKind::Command, "git push", Asked::LegacyApproval));
        assert_eq!(rules, ["codex-command:git push"]);
        // What is not a request for the user.
        assert!(ask_of("item/commandExecution/requestApproval", &json!(7), &json!({}), &none).is_none());
        assert!(ask_of("account/chatgptAuthTokens/refresh", &json!(7), &json!({"itemId":"i"}), &none).is_none());
    }

    #[test]
    fn leave_for_a_file_change_names_the_files() {
        // The request names only the item: the files are those the item was announced with.
        let files = HashMap::from([("fc_1".to_owned(), vec!["src/a.rs".to_owned(), "src/b.rs".to_owned()])]);
        let p = json!({"threadId":"t","turnId":"u","itemId":"fc_1","reason":null,"startedAtMs":1});
        let (ask, kind, rules) = ask_of("item/fileChange/requestApproval", &json!(7), &p, &files).unwrap();
        assert_eq!(ask, Ask { id: "fc_1".into(), kind: AskKind::FileChange, tool: "Edit".into(), detail: "src/a.rs\nsrc/b.rs".into(), ..Default::default() });
        assert_eq!((kind, rules), (Asked::Approval, vec!["codex-file:src/a.rs".to_owned(), "codex-file:src/b.rs".to_owned()]));
        // A change whose files are not known says why it asks, and is asked each time.
        let unknown = json!({"itemId":"fc_9","reason":"Write outside the workspace","grantRoot":"/etc"});
        let (ask, _, rules) = ask_of("item/fileChange/requestApproval", &json!(7), &unknown, &files).unwrap();
        assert_eq!((ask.detail.as_str(), rules.len()), ("Write outside the workspace", 0));
        let patch = json!({"conversationId":"t","callId":"call_3","fileChanges":{"src/b.rs":{"type":"update","unified_diff":""},"src/a.rs":{"type":"add","content":""}}});
        let (ask, kind, rules) = ask_of("applyPatchApproval", &json!(7), &patch, &files).unwrap();
        assert_eq!((ask.id.as_str(), ask.kind, ask.detail.as_str(), kind), ("call_3", AskKind::FileChange, "src/a.rs\nsrc/b.rs", Asked::LegacyApproval));
        assert_eq!(rules, ["codex-file:src/a.rs", "codex-file:src/b.rs"]);
        // However many there are.
        let many: Vec<String> = (0..60).map(|n| format!("src/piers/{n}.rs")).collect();
        let (ask, ..) = ask_of("item/fileChange/requestApproval", &json!(7), &p, &HashMap::from([("fc_1".to_owned(), many.clone())])).unwrap();
        assert_eq!(ask.detail, many.join("\n"));
    }

    #[test]
    fn what_needs_no_user_is_answered_at_once() {
        let rules = [command_rule("npm test"), file_rule("src/a.rs")];
        // Somebody is there and the mode asks: the user answers, unless they allowed all of it
        // for the session in an earlier turn.
        let mut req = request(Access::Supervised, true);
        assert_eq!(ours(&req, AskKind::Command, &rules[..1]), None);
        req.allowed = vec![rules[0].clone(), "Bash(npm test:*)".into()];
        assert_eq!(ours(&req, AskKind::Command, &rules[..1]), Some(Decision::Approve));
        assert_eq!(ours(&req, AskKind::FileChange, &rules), None, "one of the two files was not allowed");
        assert_eq!(ours(&req, AskKind::Command, &[]), None, "a request without a rule is asked each time");
        // Full access allows what still comes; where nobody is there it is declined.
        assert_eq!(ours(&request(Access::Full, true), AskKind::FileChange, &[]), Some(Decision::Approve));
        assert_eq!(ours(&request(Access::Supervised, false), AskKind::Command, &[]), Some(Decision::Decline));
        // Questions are the user's in every mode, and nobody's where nobody is there.
        assert_eq!(ours(&request(Access::Full, true), AskKind::Questions, &[]), None);
        assert_eq!(ours(&request(Access::Full, false), AskKind::Questions, &[]), Some(Decision::Decline));
    }

    #[test]
    fn answers_are_worded_as_the_app_server_expects() {
        let said = |kind: &Asked, decision: Decision| reply(kind, &answer(decision))["decision"].clone();
        assert_eq!(said(&Asked::Approval, Decision::Approve), "accept");
        assert_eq!(said(&Asked::Approval, Decision::ApproveForSession), "acceptForSession");
        assert_eq!(said(&Asked::Approval, Decision::Decline), "decline");
        assert_eq!(said(&Asked::Approval, Decision::Cancel), "cancel");
        assert_eq!(said(&Asked::LegacyApproval, Decision::Approve), "approved");
        assert_eq!(said(&Asked::LegacyApproval, Decision::ApproveForSession), "approved_for_session");
        assert_eq!(said(&Asked::LegacyApproval, Decision::Decline), json!({"denied": {"rejection": "User declined the request."}}));
        assert_eq!(said(&Asked::LegacyApproval, Decision::Cancel), "abort");
    }

    #[test]
    fn codexs_questions_are_put_to_the_user_and_answered_by_their_ids() {
        let p = json!({"threadId":"t","turnId":"u","itemId":"q_1","isBlocking":true,"questions":[
            {"id":"runner","header":"Runner","question":"Which test runner should the script use?","options":[{"label":"vitest","description":"Already a dev dependency"},{"label":"jest","description":""}]},
            {"id":"name","header":"Name","question":"What should the script be called?","isOther":true},
            {"id":"","question":"No id"},
            {"id":"empty","question":"  "}]});
        let (ask, kind, rules) = ask_of("item/tool/requestUserInput", &json!(7), &p, &HashMap::new()).unwrap();
        assert_eq!((ask.id.as_str(), ask.kind, ask.questions.len()), ("q_1", AskKind::Questions, 2));
        assert_eq!(ask.questions[0], Question {
            header: "Runner".into(),
            question: "Which test runner should the script use?".into(),
            options: vec![Choice { label: "vitest".into(), description: "Already a dev dependency".into() }, Choice { label: "jest".into(), description: String::new() }],
            multi: false,
            choices_only: false,
        });
        assert!(ask.questions[1].options.is_empty() && rules.is_empty());
        // The answers come under the questions' words and go back under their ids.
        let given = Answer { id: "q_1".into(), decision: Decision::Approve, answers: vec![("Which test runner should the script use?".into(), "vitest".into()), ("What should the script be called?".into(), "test:quick".into())] };
        assert_eq!(reply(&kind, &given), json!({"answers": {"runner": {"answers": ["vitest"]}, "name": {"answers": ["test:quick"]}}}));
        // Declined: no answers.
        assert_eq!(reply(&kind, &answer(Decision::Decline)), json!({"answers": {}}));
        assert!(ask_of("item/tool/requestUserInput", &json!(7), &json!({"itemId":"q_2","questions":[]}), &HashMap::new()).is_none());
    }

    /// `keeps an asynchronous Codex question actionable after the turn completes` among the
    /// Electron app's tests.
    #[test]
    fn a_question_codex_does_not_wait_on_is_one_all_the_same() {
        let item = json!({"type": "agentMessage", "id": "m_1", "text": "Which branch?", "delivery": "async", "questions": [
            {"title": "Which branch?", "options": ["main", "dev", " "]}, {"title": "Anything else?", "options": null}, {"title": ""}]});
        let ask = later(&item).unwrap();
        assert_eq!((ask.id.as_str(), ask.kind, ask.later), ("m_1", AskKind::Questions, true));
        let said: Vec<_> = ask.questions.iter().map(|q| (q.header.as_str(), q.question.as_str(), q.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>())).collect();
        assert_eq!(said, [("Question", "Which branch?", vec!["main", "dev"]), ("Question", "Anything else?", vec![])]);
        assert!(!ask.questions[0].multi && !ask.questions[0].choices_only);
        // A message like any other, and one whose questions say nothing.
        assert!(later(&json!({"type": "agentMessage", "id": "m_2", "text": "Done.", "delivery": null, "questions": null})).is_none());
        assert!(later(&json!({"type": "agentMessage", "id": "m_3", "text": "?", "delivery": "async", "questions": []})).is_none());
    }

    #[test]
    fn wider_permissions_are_asked_for_by_name() {
        let ask = |p: Value| ask_of("item/permissions/requestApproval", &json!(7), &p, &HashMap::new()).unwrap();
        let wants = json!({"network": {"enabled": true}, "fileSystem": {"read": ["/p/.npmrc"], "write": ["/p/node_modules"], "entries": null}});
        let (asked, kind, rules) = ask(json!({"threadId": "t", "turnId": "u", "itemId": "perm_1", "cwd": "/p", "reason": "Install what the tests need", "permissions": wants}));
        assert_eq!((asked.id.as_str(), asked.kind), ("perm_1", AskKind::FileChange));
        assert_eq!(asked.detail, "Install what the tests need\nUse the network\nWrite /p/node_modules\nRead /p/.npmrc");
        // It gets just what it asked for, or nothing.
        assert_eq!(reply(&kind, &answer(Decision::Approve)), json!({"permissions": wants, "scope": "turn"}));
        assert_eq!(reply(&kind, &answer(Decision::ApproveForSession)), json!({"permissions": wants, "scope": "session"}));
        assert_eq!(reply(&kind, &answer(Decision::Decline)), json!({"permissions": {}, "scope": "turn"}));
        // Allowed for the session, the very same is not asked for again in a later turn.
        let mut req = request(Access::AutoEdits, true);
        assert_eq!(ours(&req, asked.kind, &rules), None);
        req.allowed.extend(rules);
        let more = json!({"itemId": "perm_2", "permissions": {"network": {"enabled": true}}});
        assert_eq!(ours(&req, AskKind::Command, &ask(more.clone()).2), None);
        assert_eq!(ours(&req, AskKind::FileChange, &ask(json!({"itemId": "perm_3", "permissions": wants})).2), Some(Decision::Approve));
        assert_eq!((ask(more.clone()).0.kind, ask(more).0.detail.as_str()), (AskKind::Command, "Use the network"));
        // The newer way to name places.
        let entries = json!([
            {"access": "read", "path": {"type": "path", "path": "/etc/hosts"}},
            {"access": "read", "path": {"type": "special", "value": {"kind": "root"}}},
            {"access": "deny", "path": {"type": "glob_pattern", "pattern": "**/.env"}},
        ]);
        let (asked, ..) = ask(json!({"itemId": "perm_4", "reason": null, "permissions": {"network": null, "fileSystem": {"entries": entries}}}));
        assert_eq!((asked.kind, asked.detail.as_str()), (AskKind::FileRead, "Read /etc/hosts\nRead everything on this computer\nKeep out of **/.env"));
    }

    #[test]
    fn what_an_mcp_server_asks_is_put_to_the_user() {
        let method = "mcpServer/elicitation/request";
        let p = json!({"mode": "form", "message": "Allow ChatGPT to use Safari?", "serverName": "computer-use", "threadId": "t", "turnId": "u",
            "_meta": {"persist": "always"}, "requestedSchema": {"type": "object", "properties": {}}});
        assert_eq!(at_once(method, &p), None);
        let (asked, kind, rules) = ask_of(method, &json!(7), &p, &HashMap::new()).unwrap();
        assert_eq!((asked.id.as_str(), asked.kind, asked.tool.as_str(), asked.detail.as_str()), ("mcp-elicitation:computer-use:7", AskKind::App, "Safari", "Allow ChatGPT to use Safari?"));
        assert_eq!(asked.offers.iter().map(|o| o.decision).collect::<Vec<_>>(), [Decision::Cancel, Decision::Decline, Decision::AlwaysAllow, Decision::Approve]);
        assert_eq!(reply(&kind, &answer(Decision::AlwaysAllow)), json!({"action": "accept", "_meta": {"persist": "always"}, "content": {}}));
        // It is asked in every mode, as it is not Codex that asks; where nobody is, it is refused.
        assert_eq!(ours(&request(Access::Full, true), asked.kind, &rules), None);
        assert_eq!(ours(&request(Access::Full, false), asked.kind, &rules), Some(Decision::Decline));
        // Nobody here can fill a form in, and between two turns nobody is asked.
        let mut typed = p.clone();
        typed["requestedSchema"]["required"] = json!(["email"]);
        assert_eq!(at_once(method, &typed), Some(json!({"action": "decline"})));
        let mut early = p;
        early["turnId"] = Value::Null;
        assert_eq!(at_once(method, &early), Some(json!({"action": "decline"})));
        assert_eq!(at_once("item/tool/requestUserInput", &json!({})), None);
    }
}
