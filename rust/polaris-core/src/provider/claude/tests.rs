use super::*;
use crate::provider::PLAN_CAPTURED;

fn request(access: Access, somebody_answers: bool) -> TurnRequest {
    super::super::test_request(crate::model::ProviderKind::Claude, access, somebody_answers)
}

fn has(args: &[OsString], flag: &str, value: &str) -> bool {
    args.windows(2).any(|pair| pair[0] == flag && pair[1] == value)
}

#[test]
fn a_turn_can_bring_its_own_mcp_servers() {
    let mut req = request(Access::Full, true);
    assert!(!args(&req).iter().any(|x| x == "--mcp-config"));
    req.mcp = Some("/p/roblox-mcp.json".into());
    assert!(has(&args(&req), "--mcp-config", "/p/roblox-mcp.json"));
}

#[test]
fn a_question_on_the_side_leaves_no_session() {
    let kept = |once| {
        let a = args(&TurnRequest { once, ..request(Access::Supervised, false) });
        (a.iter().any(|x| x == "--no-session-persistence"), has(&a, "--tools", ""))
    };
    assert_eq!((kept(Once::No), kept(Once::Looks), kept(Once::Words)), ((false, false), (true, false), (true, true)));
}

#[test]
fn a_turn_turns_to_the_user_where_somebody_answers() {
    for access in [Access::Supervised, Access::AutoEdits, Access::Auto, Access::Full] {
        // Its questions reach the user in every mode.
        let a = args(&request(access, true));
        assert!(has(&a, "--permission-prompt-tool", "stdio") && has(&a, "--input-format", "stream-json"), "{access:?}");
        assert!(request(access, true).two_way());
        // Leave to act is asked for in every mode but full access.
        assert_eq!(request(access, true).can_ask(), access != Access::Full, "{access:?}");
        // Nobody to ask (a pull request's description is written that way): as before.
        let a = args(&request(access, false));
        assert!(!a.iter().any(|x| x == "--permission-prompt-tool" || x == "--input-format"), "{access:?}");
        assert!(!request(access, false).two_way() && !request(access, false).can_ask());
    }
    // Pi is the one agent that is not spoken to this way yet.
    let mut other = request(Access::Supervised, true);
    other.provider = crate::model::ProviderKind::Pi;
    assert!(!other.two_way() && other.read_only());
    other.provider = crate::model::ProviderKind::Codex;
    assert!(other.two_way() && other.can_ask() && !other.read_only());
    // The project is read-only in the sandbox only where Supervised cannot ask.
    assert!(request(Access::Supervised, false).read_only());
    assert!(!request(Access::Supervised, true).read_only());
    assert!(!request(Access::Full, false).read_only());
}

#[test]
fn a_turn_that_plans_first_runs_in_plan_mode() {
    for access in [Access::Supervised, Access::AutoEdits, Access::Auto, Access::Full] {
        let mut req = request(access, true);
        assert!(has(&args(&req), "--permission-mode", access.claude_mode()), "{access:?}");
        req.plan = true;
        let a = args(&req);
        assert!(has(&a, "--permission-mode", "plan"), "{access:?}");
        assert_eq!(a.iter().filter(|x| *x == "--permission-mode").count(), 1);
        // The plan comes in over the way the agent asks for leave, and who is asked for
        // leave is the access mode's matter as before.
        assert!(has(&a, "--permission-prompt-tool", "stdio"), "{access:?}");
        assert_eq!(req.can_ask(), access != Access::Full, "{access:?}");
    }
}

#[test]
fn what_was_allowed_for_the_session_is_allowed_in_later_turns() {
    let mut req = request(Access::Supervised, true);
    req.allowed = vec!["Bash(npm test:*)".into(), "Edit".into()];
    assert!(has(&args(&req), "--allowedTools", "Bash(npm test:*),Edit"));
    req.access = Access::Auto;
    assert!(has(&args(&req), "--allowedTools", "Bash(npm test:*),Edit"));
    // Where nothing is asked there is nothing to allow.
    req.access = Access::Full;
    assert!(!args(&req).iter().any(|x| x == "--allowedTools"));
    // What Codex was allowed in the same thread is not Claude's to read.
    req.access = Access::Supervised;
    req.allowed = vec!["codex-command:git push, then more".into(), "Edit".into(), "codex-file:src/a.rs".into(), "acp-edits".into()];
    assert!(has(&args(&req), "--allowedTools", "Edit"));
    req.allowed.remove(1);
    assert!(!args(&req).iter().any(|x| x == "--allowedTools"));
}

const ASK: &str = r#"{"type":"control_request","request_id":"req_1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"npm test","description":"Run the tests"},"permission_suggestions":[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"npm test:*"}],"behavior":"allow","destination":"localSettings"}],"tool_use_id":"toolu_1"}}"#;

#[test]
fn a_permission_request_is_put_to_the_user() {
    let v: Value = serde_json::from_str(ASK).unwrap();
    assert_eq!(control(&v), Some(Control::Ask { id: "req_1".into() }));
    let ask = ask_of("req_1", &v["request"]);
    assert_eq!(ask, Ask { id: "req_1".into(), kind: AskKind::Command, tool: "Bash".into(), detail: "npm test".into(), ..Default::default() });
    // What the CLI says of the request comes first; the thing itself follows unless named.
    let titled = serde_json::json!({"tool_name": "Write", "input": {"file_path": "src/a.rs", "content": "x"}, "title": "Claude wants to write a file"});
    let ask = ask_of("r", &titled);
    assert_eq!((ask.kind, ask.detail.as_str()), (AskKind::FileChange, "Claude wants to write a file\nsrc/a.rs"));
    let named = serde_json::json!({"tool_name": "Read", "input": {"file_path": "/etc/hosts"}, "title": "Claude wants to read /etc/hosts"});
    let ask = ask_of("r", &named);
    assert_eq!((ask.kind, ask.detail.as_str()), (AskKind::FileRead, "Claude wants to read /etc/hosts"));
    // A tool without a command or a file shows its arguments.
    let other = serde_json::json!({"tool_name": "mcp__db__query", "input": {"sql": "select 1"}});
    let ask = ask_of("r", &other);
    assert_eq!((ask.kind, ask.detail.as_str()), (AskKind::Command, r#"mcp__db__query: {"sql":"select 1"}"#));
    let files = serde_json::json!({"tool_name": "mcp__files__drop", "input": {"path": "/srv", "deep": true}});
    assert_eq!(ask_of("r", &files).detail, r#"mcp__files__drop: {"deep":true,"path":"/srv"}"#);
    // Nothing of it is left out without a word.
    let script = format!("cat > run.sh <<'E'\n{}\nE\nsh run.sh", "echo tide\n".repeat(200));
    assert_eq!(ask_of("r", &serde_json::json!({"tool_name": "Bash", "input": {"command": script}})).detail, script);
    let long = serde_json::json!({"tool_name": "mcp__db__query", "input": {"sql": "x".repeat(30_000)}});
    assert!(ask_of("r", &long).detail.ends_with("[… and 10026 more characters that are not shown]"));
    // The turn's own lines are no control lines.
    assert_eq!(control(&serde_json::json!({"type": "assistant"})), None);
    assert_eq!(control(&serde_json::json!({"type": "control_cancel_request", "request_id": "req_1"})), Some(Control::Cancel { id: "req_1".into() }));
    assert_eq!(control(&serde_json::json!({"type": "control_request", "request_id": "req_2", "request": {"subtype": "hook_callback"}})), Some(Control::Other { id: "req_2".into(), subtype: "hook_callback".into() }));
}

#[test]
fn answers_are_worded_as_the_cli_expects() {
    let v: Value = serde_json::from_str(ASK).unwrap();
    let answer = |decision| -> Value {
        let line = permission_response("req_1", &v["request"], decision);
        assert!(line.ends_with('\n') && !line.trim_end().contains('\n'), "one line");
        let out: Value = serde_json::from_str(&line).unwrap();
        assert_eq!((out["type"].as_str(), out["response"]["subtype"].as_str(), out["response"]["request_id"].as_str()), (Some("control_response"), Some("success"), Some("req_1")));
        out["response"]["response"].clone()
    };
    let approve = answer(Decision::Approve);
    assert_eq!(approve, serde_json::json!({"behavior": "allow", "updatedInput": {"command": "npm test", "description": "Run the tests"}, "toolUseID": "toolu_1", "decisionClassification": "user_temporary"}));
    // For the session: what the CLI suggested, kept for the session only.
    let always = answer(Decision::ApproveForSession);
    assert_eq!(always["decisionClassification"], "user_permanent");
    assert_eq!(always["updatedPermissions"], serde_json::json!([{"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "npm test:*"}], "behavior": "allow", "destination": "session"}]));
    assert_eq!(allowed_rules(&v["request"]), ["Bash(npm test:*)"]);
    let decline = answer(Decision::Decline);
    assert_eq!(decline, serde_json::json!({"behavior": "deny", "message": "User declined tool execution.", "toolUseID": "toolu_1", "decisionClassification": "user_reject"}));
    let cancel = answer(Decision::Cancel);
    assert_eq!((cancel["behavior"].as_str(), cancel["interrupt"].as_bool(), cancel["message"].as_str()), (Some("deny"), Some(true), Some("User cancelled tool execution.")));
    // Without a suggestion the whole tool is allowed.
    let bare = serde_json::json!({"tool_name": "WebFetch", "input": {"url": "https://example.com"}, "tool_use_id": "t"});
    let line = permission_response("r", &bare, Decision::ApproveForSession);
    let out: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(out["response"]["response"]["updatedPermissions"], serde_json::json!([{"type": "addRules", "rules": [{"toolName": "WebFetch"}], "behavior": "allow", "destination": "session"}]));
    assert_eq!(allowed_rules(&bare), ["WebFetch"]);
    // A refusal of our own carries its reason to the agent.
    let out: Value = serde_json::from_str(&refusal("req_3", &bare, NO_QUESTIONS)).unwrap();
    assert_eq!(out["response"]["response"], serde_json::json!({"behavior": "deny", "message": NO_QUESTIONS, "toolUseID": "t"}));
    // A request we cannot serve is told so.
    let out: Value = serde_json::from_str(&error_response("req_9", "no")).unwrap();
    assert_eq!(out, serde_json::json!({"type": "control_response", "response": {"subtype": "error", "request_id": "req_9", "error": "no"}}));
}

const QUESTIONS: &str = r#"{"type":"control_request","request_id":"req_7","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":" Which library should format dates? ","header":"Library","options":[{"label":"date-fns","description":"Small, tree-shakeable."},{"label":" dayjs "},{"description":"no label"}],"multiSelect":false},{"question":"Which outputs do you want?","options":[{"label":"CSV","description":""},{"label":"JSON","description":"For scripts."}],"multiSelect":true},{"question":"  ","header":"Empty","options":[]}],"metadata":{"source":"x"}},"tool_use_id":"toolu_7"}}"#;

#[test]
fn an_agents_questions_are_put_to_the_user() {
    let v: Value = serde_json::from_str(QUESTIONS).unwrap();
    assert_eq!(control(&v), Some(Control::Ask { id: "req_7".into() }));
    let ask = ask_of("req_7", &v["request"]);
    assert_eq!((ask.kind, ask.tool.as_str(), ask.detail.as_str()), (AskKind::Questions, "AskUserQuestion", "Which library should format dates?"));
    let choice = |label: &str, description: &str| Choice { label: label.into(), description: description.into() };
    assert_eq!(
        ask.questions,
        vec![
            // Words are trimmed; an option without a label is left out.
            Question { header: "Library".into(), question: "Which library should format dates?".into(), options: vec![choice("date-fns", "Small, tree-shakeable."), choice("dayjs", "")], multi: false, choices_only: false },
            // A question without a header is numbered; one without words is left out.
            Question { header: "Question 2".into(), question: "Which outputs do you want?".into(), options: vec![choice("CSV", ""), choice("JSON", "For scripts.")], multi: true, choices_only: false },
        ]
    );
    // Input that is no list of questions holds none: such a call is refused, not shown.
    assert!(questions_of(&serde_json::json!({"questions": "?"})).is_empty());
    assert!(ask_of("r", &serde_json::json!({"tool_name": "AskUserQuestion", "input": {}})).questions.is_empty());
    // The step in the timeline is named by the first question.
    let call = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_7","name":"AskUserQuestion","input":{"questions":[{"question":"Which library should format dates?","header":"Library","options":[]}]}}]}}"#;
    assert_eq!(parse_line(call), vec![AgentEvent::ToolUse { id: "toolu_7".into(), name: "AskUserQuestion".into(), summary: "Which library should format dates?".into() }]);
}

#[test]
fn answers_to_questions_go_back_under_each_questions_text() {
    let v: Value = serde_json::from_str(QUESTIONS).unwrap();
    let answers = vec![("Which library should format dates?".to_owned(), "dayjs".to_owned()), ("Which outputs do you want?".to_owned(), "CSV, JSON".to_owned())];
    let line = answers_response("req_7", &v["request"], &answers);
    assert!(line.ends_with('\n') && !line.trim_end().contains('\n'), "one line");
    let out: Value = serde_json::from_str(&line).unwrap();
    assert_eq!((out["type"].as_str(), out["response"]["subtype"].as_str(), out["response"]["request_id"].as_str()), (Some("control_response"), Some("success"), Some("req_7")));
    let result = &out["response"]["response"];
    assert_eq!((result["behavior"].as_str(), result["toolUseID"].as_str()), (Some("allow"), Some("toolu_7")));
    // The questions go back as they came, with the answers beside them.
    assert_eq!(result["updatedInput"]["questions"], v["request"]["input"]["questions"]);
    assert_eq!(result["updatedInput"]["answers"], serde_json::json!({"Which library should format dates?": "dayjs", "Which outputs do you want?": "CSV, JSON"}));
    assert_eq!(result["updatedInput"].as_object().map(|o| o.len()), Some(2));
}

#[test]
fn a_plan_is_read_from_the_call_that_hands_it_in() {
    assert_eq!(plan_of(&serde_json::json!({"plan": "  # Sync\n\n1. Queue\n  "})).as_deref(), Some("# Sync\n\n1. Queue"));
    assert_eq!(plan_of(&serde_json::json!({"plan": "   "})), None);
    assert_eq!(plan_of(&serde_json::json!({"allowedPrompts": []})), None);
    // The agent is told to stop with the words the Electron app uses.
    let request = serde_json::json!({"subtype": "can_use_tool", "tool_name": "ExitPlanMode", "input": {"plan": "# P"}, "tool_use_id": "toolu_9"});
    let said: Value = serde_json::from_str(&refusal("req_9", &request, PLAN_CAPTURED)).unwrap();
    assert_eq!(said["response"]["response"], serde_json::json!({"behavior": "deny", "message": PLAN_CAPTURED, "toolUseID": "toolu_9"}));
    assert!(PLAN_CAPTURED.starts_with("The client captured your proposed plan."));
}

#[test]
fn a_mode_that_does_not_ask_lets_the_tool_go_on() {
    let v: Value = serde_json::from_str(ASK).unwrap();
    let out: Value = serde_json::from_str(&allow_response("req_1", &v["request"])).unwrap();
    assert_eq!(out["response"]["response"], serde_json::json!({"behavior": "allow", "updatedInput": {"command": "npm test", "description": "Run the tests"}, "toolUseID": "toolu_1"}));
    assert!(asks(Access::Supervised) && asks(Access::AutoEdits) && asks(Access::Auto) && !asks(Access::Full));
}

/// Frames as Claude Code 2.1 writes them for a subagent (shortened from a recorded run).
#[test]
fn a_subagents_frames_go_to_the_subagent() {
    let sub = |event: AgentEvent| AgentEvent::Sub { parent: "toolu_A".into(), event: Box::new(event) };
    // The call that starts it is a step of the main agent, and the start of a subagent.
    let call = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"tool_use","id":"toolu_A","name":"Agent","input":{"description":"Audit src/math.ts","prompt":"Read it and report.","subagent_type":"general-purpose","run_in_background":true}}]}}"#;
    assert_eq!(
        parse_line(call),
        vec![
            AgentEvent::ToolUse { id: "toolu_A".into(), name: "Agent".into(), summary: "Audit src/math.ts".into() },
            AgentEvent::SubState {
                id: "toolu_A".into(),
                state: SubState { title: Some("Audit src/math.ts".into()), kind: Some("general-purpose".into()), prompt: Some("Read it and report.".into()), status: Some(SubStatus::Running), background: true, ..Default::default() },
            },
        ]
    );
    let started = r#"{"type":"system","subtype":"task_started","task_id":"a44c","tool_use_id":"toolu_A","description":"Audit src/math.ts","subagent_type":"general-purpose","is_backgrounded":true,"task_type":"local_agent","prompt":"Read it and report."}"#;
    assert!(matches!(&parse_line(started)[..], [AgentEvent::SubState { id, state }] if id == "toolu_A" && state.task.as_deref() == Some("a44c") && state.background && state.status == Some(SubStatus::Running)));
    // Its own messages carry the call's id, and are whole: thinking, steps, results, words.
    let step = r#"{"type":"assistant","parent_tool_use_id":"toolu_A","message":{"content":[{"type":"thinking","thinking":"Look first."},{"type":"tool_use","id":"toolu_c1","name":"Bash","input":{"command":"ls src"}}],"usage":{"input_tokens":9}}}"#;
    assert_eq!(parse_line(step), vec![sub(AgentEvent::Thinking("Look first.".into())), sub(AgentEvent::ToolUse { id: "toolu_c1".into(), name: "Bash".into(), summary: "ls src".into() })]);
    let result = r#"{"type":"user","parent_tool_use_id":"toolu_A","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_c1","content":"math.ts"}]}}"#;
    assert_eq!(parse_line(result), vec![sub(AgentEvent::ToolResult { id: "toolu_c1".into(), output: "math.ts".into(), is_error: false })]);
    let said = r#"{"type":"assistant","parent_tool_use_id":"toolu_A","message":{"content":[{"type":"text","text":"One bug, fixed."}]}}"#;
    assert_eq!(parse_line(said), vec![sub(AgentEvent::Text("One bug, fixed.".into()))]);
    // Its words as they come are not the reply's.
    let delta = r#"{"type":"stream_event","parent_tool_use_id":"toolu_A","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"One"}}}"#;
    assert_eq!(parse_line(delta), vec![]);
    let progress = r#"{"type":"system","subtype":"task_progress","task_id":"a44c","tool_use_id":"toolu_A","description":"Reading src/math.ts","usage":{"total_tokens":58177,"tool_uses":3}}"#;
    assert_eq!(parse_line(progress), vec![AgentEvent::SubState { id: "toolu_A".into(), state: SubState { task: Some("a44c".into()), doing: Some("Reading src/math.ts".into()), tokens: Some(58177), ..Default::default() } }]);
    let done = r#"{"type":"system","subtype":"task_notification","task_id":"a44c","tool_use_id":"toolu_A","status":"completed"}"#;
    assert_eq!(parse_line(done), vec![AgentEvent::SubState { id: "toolu_A".into(), state: SubState { task: Some("a44c".into()), status: Some(SubStatus::Completed), ..Default::default() } }]);
    // The main agent's own text in a whole message is still left to the deltas.
    let own = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"text","text":"Both agents run."}]}}"#;
    assert_eq!(parse_line(own), vec![]);
    // A tool named Task that starts nothing (a to-do tool, say) is a plain step.
    let todo = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"tool_use","id":"t9","name":"Task","input":{"subject":"Write tests"}}]}}"#;
    assert_eq!(parse_line(todo).len(), 1);
}

/// The agent's own list of steps: written whole, or made task by task.
#[test]
fn the_agents_list_of_steps_is_read_from_its_tool_calls() {
    use crate::todo::{Change, Op, Status, Todo};
    let write = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"tool_use","id":"toolu_T","name":"TodoWrite","input":{"todos":[{"content":"Read the code","status":"completed","activeForm":"Reading the code"},{"content":"Fix the drain","status":"in_progress","activeForm":"Fixing the drain"}]}}]}}"#;
    assert_eq!(
        parse_line(write),
        vec![
            AgentEvent::ToolUse { id: "toolu_T".into(), name: "TodoWrite".into(), summary: "Fix the drain".into() },
            AgentEvent::Todo(Op::Write(vec![Todo { text: "Read the code".into(), status: Status::Completed }, Todo { text: "Fix the drain".into(), status: Status::Running }])),
        ]
    );
    // A subagent's list is its own: the call is one of its steps, and that is all.
    let inner = write.replace(r#""parent_tool_use_id":null"#, r#""parent_tool_use_id":"toolu_A""#);
    assert!(matches!(&parse_line(&inner)[..], [AgentEvent::Sub { parent, event }] if parent == "toolu_A" && matches!(&**event, AgentEvent::ToolUse { summary, .. } if summary == "Fix the drain")));
    // The task tools, which the CLI has beside it.
    let create = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"tool_use","id":"toolu_C","name":"TaskCreate","input":{"subject":"Write the test","description":"A test for the drain.","activeForm":"Writing the test"}}]}}"#;
    assert_eq!(
        parse_line(create),
        vec![AgentEvent::ToolUse { id: "toolu_C".into(), name: "TaskCreate".into(), summary: "Write the test".into() }, AgentEvent::Todo(Op::Create { call: "toolu_C".into(), text: "Write the test".into() })]
    );
    let update = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"tool_use","id":"toolu_U","name":"TaskUpdate","input":{"taskId":"1","status":"in_progress"}}]}}"#;
    assert_eq!(
        parse_line(update),
        vec![
            AgentEvent::ToolUse { id: "toolu_U".into(), name: "TaskUpdate".into(), summary: "#1 started".into() },
            AgentEvent::Todo(Op::Update { task: "1".into(), change: Change { status: Some(Status::Running), ..Default::default() } }),
        ]
    );
    // Any other tool keeps its most telling argument.
    let other = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"tool_use","id":"toolu_B","name":"Bash","input":{"command":"ls"}}]}}"#;
    assert_eq!(parse_line(other), vec![AgentEvent::ToolUse { id: "toolu_B".into(), name: "Bash".into(), summary: "ls".into() }]);
}

#[test]
fn a_command_is_the_last_text_of_its_message() {
    let content = |line: Value| line["message"]["content"].clone();
    let text = |words: &str| serde_json::json!({"type": "text", "text": words});
    assert_eq!(content(user_message("fix it", None, &[]).unwrap()), serde_json::json!([text("fix it")]));
    assert_eq!(content(user_message("", Some("/review the last commit"), &[]).unwrap()), serde_json::json!([text("/review the last commit")]));
    assert_eq!(content(user_message("before", Some("/review"), &[]).unwrap()), serde_json::json!([text("before"), text("/review")]));
    // An image stands between the two.
    let file = std::env::temp_dir().join(format!("polaris-command-{}.png", std::process::id()));
    std::fs::write(&file, b"png").unwrap();
    let image = crate::attachment::Attachment { name: "a.png".into(), mime: "image/png".into(), path: file.clone(), bytes: 3 };
    let parts = content(user_message("before", Some("/review"), &[image]).unwrap());
    let _ = std::fs::remove_file(file);
    assert_eq!((&parts[0], &parts[1]["type"], &parts[2]), (&text("before"), &serde_json::json!("image"), &text("/review")));
    // It takes a message with parts, whoever is there to answer.
    let mut req = request(Access::Supervised, false);
    assert!(!has(&args(&req), "--input-format", "stream-json"));
    req.command = Some("/review".into());
    assert!(has(&args(&req), "--input-format", "stream-json"));
}

#[test]
fn it_is_asked_for_its_commands_without_a_talk() {
    let (there, anywhere) = (ask_args(true), ask_args(false));
    assert!(there.contains(&"--no-session-persistence") && there.contains(&"--strict-mcp-config") && there.contains(&r#"{"disableAllHooks":true}"#));
    assert!(there.contains(&"--setting-sources=user,project,local") && anywhere.contains(&"--setting-sources=user"));
    let init = r#"{"type":"system","subtype":"init","session_id":"abc","slash_commands":["compact","review"]}"#;
    let named = |name: &str| crate::commands::Command { name: name.into(), ..Default::default() };
    assert_eq!(parse_line(init), [AgentEvent::Session("abc".into()), AgentEvent::Commands(vec![named("compact"), named("review")])]);
}

#[test]
fn words_that_were_not_streamed_are_told_whole() {
    let mut words = Words::default();
    let mut told = |line: &str| words.untold(&serde_json::from_str(line).unwrap());
    let delta = r#"{"type":"stream_event","parent_tool_use_id":null,"event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hi"}}}"#;
    let whole = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"text","text":"Hi"}]}}"#;
    let result = r#"{"type":"result","is_error":false,"result":"Hi"}"#;
    // As the model writes them: the message and the result only say them again.
    assert_eq!((told(delta), told(whole), told(result)), (None, None, None));
    // The next message could not be streamed.
    assert_eq!((told(whole), told(result)), (Some("Hi".into()), None));
    // What Claude Code answered itself, in either way.
    let own = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"model":"<synthetic>","content":[{"type":"text","text":"Context: 12%"}]}}"#;
    assert_eq!((told(own), told(r#"{"type":"result","is_error":false,"num_turns":0,"result":"Context: 12%"}"#)), (Some("Context: 12%".into()), None));
    assert_eq!(told(r#"{"type":"result","is_error":false,"num_turns":0,"result":"<local-command-stdout>Context: 12%</local-command-stdout>"}"#), Some("Context: 12%".into()));
    assert_eq!(told(r#"{"type":"result","is_error":false,"num_turns":0,"result":""}"#), None);
    // Thoughts and calls are no words, a subagent's are its own, and an error is told as one.
    assert_eq!(told(r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"hm"},{"type":"tool_use","id":"t","name":"Bash","input":{}}]}}"#), None);
    assert_eq!(told(r#"{"type":"assistant","parent_tool_use_id":"t","message":{"content":[{"type":"text","text":"from below"}]}}"#), None);
    assert_eq!(told(r#"{"type":"assistant","error":"authentication_failed","message":{"model":"<synthetic>","content":[{"type":"text","text":"Failed"}]}}"#), None);
    assert_eq!(told(r#"{"type":"result","is_error":true,"result":"Failed"}"#), None);
}

#[test]
fn reads_model_and_cost() {
    let init = r#"{"type":"system","subtype":"init","session_id":"abc","model":"claude-opus-5-5"}"#;
    assert_eq!(parse_line(init), vec![AgentEvent::Session("abc".into()), AgentEvent::Model("claude-opus-5-5".into())]);
    let res = r#"{"type":"result","is_error":false,"total_cost_usd":0.5,"modelUsage":{"claude-opus-5-5":{"inputTokens":10,"outputTokens":20,"costUSD":0.5}}}"#;
    assert_eq!(
        parse_line(res),
        vec![AgentEvent::Cost { model: "claude-opus-5-5".into(), cost_usd: 0.5, input_tokens: 10, output_tokens: 20 }]
    );
}

#[test]
fn reads_context_use() {
    let msg = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[],"usage":{"input_tokens":5,"cache_creation_input_tokens":100,"cache_read_input_tokens":1000,"output_tokens":20}}}"#;
    assert_eq!(parse_line(msg), vec![AgentEvent::Context { used: Some(1125), window: None }]);
    let sub = r#"{"type":"assistant","parent_tool_use_id":"t1","message":{"content":[],"usage":{"input_tokens":5}}}"#;
    assert_eq!(parse_line(sub), vec![]);
    let res = r#"{"type":"result","is_error":false,"modelUsage":{"m":{"inputTokens":1,"outputTokens":2,"costUSD":0.1,"contextWindow":200000}}}"#;
    assert_eq!(parse_line(res)[0], AgentEvent::Context { used: None, window: Some(200000) });
}

#[test]
fn a_compaction_is_told_as_it_goes() {
    let status = |rest: &str| parse_line(&format!(r#"{{"type":"system","subtype":"status",{rest},"session_id":"s","uuid":"u"}}"#));
    assert_eq!(status(r#""status":"compacting""#), [AgentEvent::Compaction(Compaction::Running)]);
    // Its boundary says that it went well, and how full the context is now.
    let boundary = r#"{"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"auto","pre_tokens":155000,"post_tokens":22400},"session_id":"s","uuid":"u"}"#;
    assert_eq!(parse_line(boundary), [AgentEvent::Context { used: Some(22400), window: None }, AgentEvent::Compaction(Compaction::Done { before: Some(155000), after: Some(22400) })]);
    assert!(status(r#""status":null,"compact_result":"success""#).is_empty());
    assert_eq!(status(r#""status":null,"compact_result":"failed","compact_error":"Not enough messages to compact.""#), [AgentEvent::Compaction(Compaction::Failed)]);
    // What else a status says is not about that.
    assert!(status(r#""status":"requesting""#).is_empty());
    // An older version does not count what is left.
    let old = r#"{"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"manual","pre_tokens":9000}}"#;
    assert_eq!(parse_line(old), [AgentEvent::Compaction(Compaction::Done { before: Some(9000), after: None })]);
}

#[test]
fn a_turn_goes_on_from_an_earlier_message_in_a_copy_of_the_session() {
    let mut req = request(Access::Full, false);
    (req.session_id, req.anew) = (Some("s1".into()), Some("The talk so far. hi".into()));
    let resumed = |req: &TurnRequest| args(req).iter().skip_while(|a| *a != "--resume").map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>();
    assert_eq!(resumed(&req), ["--resume", "s1"]);
    req.from = Some(Point { session: "s0".into(), last: "u7".into() });
    assert_eq!(resumed(&req), ["--resume", "s0", "--resume-session-at=u7", "--fork-session"]);
    // Every message of the talk can be the last of a copy: what the agent says and does, and
    // what came of it. A subagent's are in a talk of their own, and news are none.
    let line = |kind: &str, parent: &str| format!(r#"{{"type":"{kind}","message":{{"content":[]}},"parent_tool_use_id":{parent},"session_id":"s1","uuid":"u8"}}"#);
    let mark = [AgentEvent::Mark(Point { session: "s1".into(), last: "u8".into() })];
    assert_eq!((parse_line(&line("assistant", "null")), parse_line(&line("user", "null"))), (mark.to_vec(), mark.to_vec()));
    assert_eq!((parse_line(&line("assistant", r#""t1""#)), parse_line(&line("rate_limit_event", "null"))), (vec![], vec![]));
}

#[test]
fn a_turn_that_could_not_begin_is_tried_another_way() {
    // Hooks may speak before a session that is not there is found missing.
    let refused = |lines: &[&str]| {
        let mut start = Start::default();
        let on: Vec<bool> = lines.iter().map(|line| start.goes_on(&serde_json::from_str(line).unwrap())).collect();
        (on, start.refused)
    };
    let gone = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["[ede_diagnostic] x","No conversation found with session ID: s1"]}"#;
    let init = r#"{"type":"system","subtype":"init","session_id":"s1"}"#;
    let why = "No conversation found with session ID: s1";
    assert_eq!(refused(&[r#"{"type":"system","subtype":"hook_started"}"#, gone]), (vec![true, false], Some(why.to_owned())));
    assert_eq!(refused(&[init, gone]), (vec![true, true], None), "that is how the turn ended");
    assert_eq!(parse_line(gone), [AgentEvent::Error(why.into())]);

    let failed = |why: &str, silent: bool| Unheard { why: why.into(), silent };
    let req = TurnRequest { session_id: Some("s1".into()), anew: Some("The talk so far. hi".into()), ..request(Access::Full, true) };
    let then = |req: &TurnRequest, failed: Unheard| instead(req, &failed).map(|next| (next.prompt, next.session_id, next.answers.is_some()));
    let anew = || Some(("The talk so far. hi".to_owned(), None, true));
    assert_eq!(then(&req, failed(why, false)), anew());
    // One that knows nothing of a flag says so, and never began either.
    let plain = Some(("hi".to_owned(), Some("s1".to_owned()), false));
    assert_eq!(then(&req, failed("claude exited with 1: error: unknown option '--permission-prompt-tool'", true)), plain);
    assert_eq!(then(&req, failed("Not logged in", false)), None);
    // An earlier point can be out of reach in many ways.
    let from = Some(Point { session: "s1".into(), last: "u7".into() });
    assert_eq!(then(&TurnRequest { from: from.clone(), ..req.clone() }, failed("No message found with message.uuid of: u7", false)), anew());
    assert_eq!(then(&TurnRequest { from, anew: None, ..req.clone() }, failed(why, false)), None, "there is nothing to tell it");

    // Started the plain way it hears nothing more: who says something is told so, and what
    // was said by then goes along.
    let ((steers, steered), (next, prompts)) = (crate::provider::Prompts::channel(), crate::provider::Prompts::channel());
    steers.send(Prompt { text: "and the tests".into(), ..Default::default() }).unwrap();
    let req = TurnRequest { steers: Some(steered), next: Some(prompts), ..req };
    let plain = instead(&req, &failed("error: unknown option", true)).unwrap();
    assert_eq!((plain.prompt.as_str(), plain.steers.is_none(), plain.next.is_none()), ("hi\n\nand the tests", true, true));
    assert!(steers.is_closed() && next.is_closed());
}

/// `sh` in place of Claude Code, for a turn in `session`; what it hears and does is noted in
/// a file. Where there is no `sh` (Windows without Git's) such a test has nothing to run.
fn scripted(script: &str, session: &str) -> Option<(TurnRequest, tokio::process::Command, std::path::PathBuf)> {
    if cfg!(windows) && std::env::var_os("POLARIS_TEST_SH").is_none() {
        return None;
    }
    let log = std::env::temp_dir().join(format!("polaris-claude-{}-{session}", std::process::id()));
    let _ = std::fs::remove_file(&log);
    let mut cmd = tokio::process::Command::new("sh");
    cmd.args(["-c", script, "sh"]).arg(&log).kill_on_drop(true);
    cmd.env("INIT", serde_json::json!({"type": "system", "subtype": "init", "session_id": session}).to_string());
    cmd.env("OVER", r#"{"type":"result","subtype":"success","is_error":false,"result":""}"#);
    Some((TurnRequest { session_id: Some(session.into()), ..request(Access::Full, true) }, cmd, log))
}

/// A turn that is stopped is not cut off: its program hears of it, ends what it is at, and
/// is waited for before anything else begins in its session.
#[tokio::test]
async fn a_program_is_told_of_a_stop_and_leaves() {
    let script = r#"while read -r line; do
  case "$line" in
    *'"interrupt"'*) echo stop >> "$1"; sleep 0.3; printf '{"type":"control_response","response":{"subtype":"success","request_id":"polaris-stop"}}\n';;
    *) echo prompt >> "$1"; printf '%s\n' "$INIT";;
  esac
done
echo left >> "$1""#;
    let Some((req, cmd, log)) = scripted(script, "stop-told") else { return };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let begun = async {
        while let Some(event) = rx.recv().await {
            if matches!(event, AgentEvent::Session(_)) {
                return true;
            }
        }
        false
    };
    let stopped = tokio::time::timeout(Duration::from_secs(30), async {
        tokio::select! {
            _ = drive(&req, &tx, Held::new(), cmd) => false,
            begun = begun => begun,
        }
    });
    assert_eq!(stopped.await, Ok(true), "the turn began");
    let next = Held::new();
    assert!(!next.alone_in("stop-told", Duration::from_millis(20)).await, "it is still there");
    assert!(next.alone_in("stop-told", Duration::from_secs(30)).await);
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "prompt\nstop\nleft\n");
    let _ = std::fs::remove_file(log);
}

/// What a program started can hold its output open for hours: the turn is over all the same.
#[tokio::test]
async fn a_turn_ends_with_its_program() {
    let script = r#"read -r line; printf '%s\n' "$INIT" "$OVER"; (sleep 8; echo woke >> "$1") & read -r line; echo left >> "$1""#;
    let Some((req, cmd, log)) = scripted(script, "ends-alone") else { return };
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::time::timeout(Duration::from_secs(30), drive(&req, &tx, Held::new(), cmd)).await.unwrap().unwrap();
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "left\n");
    let _ = std::fs::remove_file(log);
}

#[test]
fn a_turn_costs_what_was_spent_since_the_last() {
    let result = |models: Value, all: f64| serde_json::json!({"type": "result", "is_error": false, "total_cost_usd": all, "modelUsage": models, "usage": {"input_tokens": 7, "output_tokens": 3}});
    let model = |cost: f64, input: u64, output: u64| serde_json::json!({"costUSD": cost, "inputTokens": input, "outputTokens": output});
    let mut costs = Costs::default();
    let mut spent = |v: Value| {
        let each = |event| if let AgentEvent::Cost { model, cost_usd, input_tokens, output_tokens } = event { (model, cost_usd, input_tokens, output_tokens) } else { panic!("{event:?}") };
        costs.since(&v).into_iter().map(each).collect::<Vec<_>>()
    };
    let cost = |model: &str, cost: f64, input: u64, output: u64| (model.to_owned(), cost, input, output);
    assert_eq!(spent(result(serde_json::json!({"a": model(0.5, 10, 2)}), 0.5)), [cost("a", 0.5, 10, 2)]);
    // Its results count on. What nothing was spent on is left out.
    assert_eq!(spent(result(serde_json::json!({"a": model(0.5, 10, 2), "b": model(0.25, 4, 1)}), 0.75)), [cost("b", 0.25, 4, 1)]);
    assert_eq!(spent(result(serde_json::json!({"a": model(1.5, 30, 6), "b": model(0.25, 4, 1)}), 1.75)), [cost("a", 1.0, 20, 4)]);
    // It began to count anew.
    assert_eq!(spent(result(serde_json::json!({"a": model(0.5, 5, 1)}), 0.5)), [cost("a", 0.5, 5, 1)]);
    // One that does not tell the models apart says what the turn took in, and what all cost.
    assert_eq!(spent(result(Value::Null, 0.75)), [cost("claude", 0.25, 7, 3)]);
    assert_eq!(spent(result(Value::Null, 1.0)), [cost("claude", 0.25, 7, 3)]);
    assert_eq!(spent(result(Value::Null, 0.5)), [cost("claude", 0.5, 7, 3)]);
}

#[test]
fn parses_stream() {
    let init = r#"{"type":"system","subtype":"init","session_id":"abc"}"#;
    assert_eq!(parse_line(init), vec![AgentEvent::Session("abc".into())]);
    let stop = r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#;
    assert_eq!(parse_line(stop), vec![AgentEvent::Said]);
    let other = r#"{"type":"stream_event","event":{"type":"message_delta","delta":{"stop_reason":"end_turn"}}}"#;
    assert_eq!(parse_line(other), vec![]);
    let d = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hi"}}}"#;
    assert_eq!(parse_line(d), vec![AgentEvent::Text("Hi".into())]);
    let tool = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"x"},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls -la"}}]}}"#;
    assert_eq!(
        parse_line(tool),
        vec![AgentEvent::ToolUse { id: "t1".into(), name: "Bash".into(), summary: "ls -la".into() }]
    );
    let res = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok","is_error":false}]}}"#;
    assert_eq!(
        parse_line(res),
        vec![AgentEvent::ToolResult { id: "t1".into(), output: "ok".into(), is_error: false }]
    );
    assert!(parse_line("not json").is_empty());
}
