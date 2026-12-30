use super::*;
use super::super::link::refusal;
use super::super::plans::PlanMode;
use super::super::played::{command_request, form_request, request, says, turn_request, way_out};
use crate::model::SubStatus;
use crate::provider::Offer;

#[test]
fn a_permission_request_is_put_to_the_user_and_answered_with_its_option() {
    use crate::model::ProviderKind::Acp;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let req = turn_request(Acp, Access::Supervised, true);
    let mut turn = Turn::of(&tx, &req, Asks::Plain);
    turn.session = Some("s".into());
    let said = |turn: &mut Turn<'_>, decision: Decision| {
        assert_eq!(turn.permission(&command_request(), &json!(7)), None, "it waits for the user");
        turn.answered(Answer { id: "t1".into(), decision, answers: vec![] })
    };
    let picked = |id: &str| json!({"jsonrpc":"2.0","id":7,"result":{"outcome":{"outcome":"selected","optionId":id}}});

    assert_eq!(said(&mut turn, Decision::Approve), Some(picked("a1")));
    let ask = match rx.try_recv() {
        Ok(AgentEvent::Ask(ask)) => ask,
        other => panic!("{other:?}"),
    };
    assert_eq!((ask.id.as_str(), ask.kind, ask.tool.as_str(), ask.detail.as_str()), ("t1", AskKind::Command, "Bash", "npm test"));
    assert_eq!(ask.offered(), [Decision::Cancel, Decision::Decline, Decision::ApproveForSession, Decision::Approve].map(Offer::of));
    assert_eq!(rx.try_recv(), Ok(AgentEvent::AskGone("t1".into())));

    assert_eq!((said(&mut turn, Decision::Decline), turn.cancelled), (Some(picked("r1")), false));
    // Cancel declines and ends the turn.
    assert_eq!(said(&mut turn, Decision::Cancel), Some(json!({"jsonrpc":"2.0","id":7,"result":{"outcome":{"outcome":"cancelled"}}})));
    assert_eq!((turn.cancels.take().as_deref(), turn.cancelled), (Some("s"), true));
    // What still waits goes with the turn, but for what a sub-agent asks that works on.
    let mut theirs = command_request();
    (theirs["sessionId"], theirs["toolCall"]["toolCallId"]) = (json!("k"), json!("k1"));
    assert_eq!((turn.permission(&command_request(), &json!(8)), turn.permission(&theirs, &json!(9))), (None, None));
    while rx.try_recv().is_ok() {}
    assert_eq!(turn.forget(|_, session| session == "k"), [json!(8)]);
    assert_eq!((rx.try_recv(), rx.try_recv().is_err()), (Ok(AgentEvent::AskGone("t1".into())), true));
    // Cancel ends that one once the turn is over.
    (turn.rests, turn.cancelled) = (true, false);
    assert!(turn.answered(Answer { id: "k1".into(), decision: Decision::Cancel, answers: vec![] }).is_some());
    assert_eq!((turn.cancels.take().as_deref(), turn.cancelled), (Some("k"), false));
    turn.rests = false;
    // "Always allow" takes the agent's own option, and the app keeps the command for later turns.
    while rx.try_recv().is_ok() {}
    assert_eq!(said(&mut turn, Decision::ApproveForSession), Some(picked("a2")));
    let events: Vec<AgentEvent> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert!(events.contains(&AgentEvent::Allowed(vec!["acp-command:npm test".into()])), "{events:?}");
    // The program does not ask again, and an answer to nothing says nothing.
    assert_eq!(turn.permission(&command_request(), &json!(10)), Some(picked("a1")["result"].clone()));
    assert_eq!(turn.answered(Answer { id: "t9".into(), decision: Decision::Approve, answers: vec![] }), None);
}

/// As OpenCode 2.6.7 asks for one that works in the background (from a run of the real one).
#[test]
fn a_request_says_which_sub_agent_asks() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let req = turn_request(crate::model::ProviderKind::OpenCode, Access::Supervised, true);
    let mut turn = Turn::of(&tx, &req, Asks::Plain);
    turn.session = Some("s".into());
    let mut asks = command_request();
    let mut whose = |child: Value| {
        asks["toolCall"]["_meta"] = json!({CHILD_SESSION: child});
        assert_eq!(turn.permission(&asks, &json!(0)), None);
        match rx.try_recv() {
            Ok(AgentEvent::Ask(ask)) => ask.helper,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(whose(json!({"id": "kid", "parentID": "s", "depth": 1, "title": "Ping check"})).as_deref(), Some("kid"));
    assert_eq!(whose(json!({"id": "grandkid", "parentID": "kid", "depth": 2, "title": "Ping again"})).as_deref(), Some("kid"));
    assert_eq!(whose(Value::Null), None);
    assert_eq!((turn.asks(false), turn.forget(|_, session| session == "kid").len(), turn.asks(false), turn.asks(true)), (true, 1, false, true));
}

#[test]
fn a_turn_that_did_not_end_by_itself_says_why() {
    let told = [Some("end_turn"), Some("cancelled"), None, Some("refusal"), Some("max_tokens")].map(|reason| stop_note(reason).is_some());
    assert_eq!(told, [false, false, false, true, true]);
}

#[test]
fn what_needs_no_user_is_answered_at_once() {
    use crate::model::ProviderKind::{Acp, Cursor, Grok};
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let allow = Some(json!({"outcome":{"outcome":"selected","optionId":"a1"}}));
    let refuse = Some(json!({"outcome":{"outcome":"selected","optionId":"r1"}}));
    let answer = |req: &TurnRequest, asks: Asks, params: &Value| Turn::of(&tx, req, asks).permission(params, &json!(1));
    // What was allowed for the session in an earlier turn.
    let mut req = turn_request(Acp, Access::Supervised, true);
    req.allowed = vec!["acp-command:npm test".into()];
    assert_eq!(answer(&req, Asks::Plain, &command_request()), allow);
    // Looking, and what the access level allows.
    assert_eq!(answer(&turn_request(Acp, Access::Supervised, true), Asks::Plain, &request("read", "t")), allow);
    assert_eq!(answer(&turn_request(Acp, Access::AutoEdits, true), Asks::Plain, &request("edit", "t")), allow);
    assert_eq!(answer(&turn_request(Acp, Access::Auto, true), Asks::Plain, &command_request()), allow);
    assert_eq!(answer(&turn_request(Acp, Access::Full, true), Asks::Plain, &command_request()), allow);
    // Nobody there: the access level answers, as before.
    assert_eq!(answer(&turn_request(Acp, Access::Supervised, false), Asks::Plain, &command_request()), refuse);
    assert_eq!(answer(&turn_request(Acp, Access::AutoEdits, false), Asks::Plain, &command_request()), refuse);
    // Cursor's mode for Supervised only looks: what it still asks is refused.
    assert_eq!(answer(&turn_request(Cursor, Access::Supervised, true), Asks::Plain, &command_request()), refuse);
    assert!(rx.try_recv().is_err(), "none of these went to the user");
    // And what does go to the user: Grok's requests under Auto, a command under Auto-accept edits.
    assert_eq!(answer(&turn_request(Grok, Access::Auto, true), Asks::Grok, &command_request()), None);
    assert_eq!(answer(&turn_request(Acp, Access::AutoEdits, true), Asks::Plain, &command_request()), None);
    assert!(matches!(rx.try_recv(), Ok(AgentEvent::Ask(_))));
}

#[test]
fn a_form_nobody_can_answer_is_turned_down() {
    use crate::model::ProviderKind::OpenCode;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let req = turn_request(OpenCode, Access::Full, false);
    let mut turn = Turn::of(&tx, &req, Asks::Plain);
    assert_eq!(turn.form(&form_request(), &json!(0)), Some(json!({"action":"cancel"})));
    assert!(rx.try_recv().is_err());
    // Somebody is there and turns it down: no answers at all.
    let req = turn_request(OpenCode, Access::Full, true);
    let mut turn = Turn::of(&tx, &req, Asks::Plain);
    assert_eq!(turn.form(&form_request(), &json!(4)), None);
    let sent = turn.answered(Answer { id: "call_5a".into(), decision: Decision::Decline, answers: vec![] });
    assert_eq!(sent, Some(json!({"jsonrpc":"2.0","id":4,"result":{"action":"cancel"}})));
}

#[test]
fn an_agents_own_question_is_asked_and_answered_with_its_option() {
    use crate::model::ProviderKind::Antigravity;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let params = json!({"sessionId":"s","toolCall":{"toolCallId":"interaction_4","title":" Which database should the notes use? "},"options":[
        {"optionId":"o1","name":"SQLite","kind":"allow_once"},{"optionId":"o2","name":" IndexedDB ","kind":"allow_once"},{"optionId":"o3","name":"","kind":"reject_once"}]});
    // Under every access level, as long as somebody is there.
    let req = turn_request(Antigravity, Access::Full, true);
    let mut turn = Turn::of(&tx, &req, Asks::Antigravity);
    assert_eq!(turn.permission(&params, &json!(3)), None);
    let ask = match rx.try_recv() {
        Ok(AgentEvent::Ask(ask)) => ask,
        other => panic!("{other:?}"),
    };
    assert_eq!((ask.id.as_str(), ask.kind, ask.questions.len()), ("interaction_4", AskKind::Questions, 1));
    let q = &ask.questions[0];
    assert_eq!((q.header.as_str(), q.question.as_str(), q.multi, q.choices_only), ("Question", "Which database should the notes use?", false, true));
    assert_eq!(q.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["SQLite", "IndexedDB", "o3"]);
    // Words that are none of the options: the question is put again.
    let say = |words: &str| Answer { id: "interaction_4".into(), decision: Decision::Approve, answers: vec![(q.question.clone(), words.into())] };
    assert_eq!(turn.answered(say("Postgres")), None);
    assert_eq!(rx.try_recv(), Ok(AgentEvent::AskGone("interaction_4".into())));
    assert_eq!(rx.try_recv(), Ok(AgentEvent::Ask(ask.clone())));
    assert_eq!(turn.answered(say("IndexedDB")), Some(json!({"jsonrpc":"2.0","id":3,"result":{"outcome":{"outcome":"selected","optionId":"o2"}}})));
    // Turned down, or nobody there, or options that cannot be told apart: cancelled.
    assert_eq!(turn.permission(&params, &json!(4)), None);
    assert_eq!(turn.answered(Answer { id: "interaction_4".into(), decision: Decision::Decline, answers: vec![] }), Some(json!({"jsonrpc":"2.0","id":4,"result":{"outcome":{"outcome":"cancelled"}}})));
    let alone = turn_request(Antigravity, Access::Full, false);
    assert_eq!(Turn::of(&tx, &alone, Asks::Antigravity).permission(&params, &json!(5)), Some(json!({"outcome":{"outcome":"cancelled"}})));
    let twins = json!({"toolCall":{"toolCallId":"interaction_5"},"options":[{"optionId":"o1"},{"optionId":"o1"}]});
    assert_eq!(turn.permission(&twins, &json!(6)), Some(json!({"outcome":{"outcome":"cancelled"}})));
}

#[test]
fn a_plan_of_groks_becomes_the_card_and_it_is_told_to_stop() {
    use crate::model::ProviderKind::Grok;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let req = turn_request(Grok, Access::Full, false);
    let mut turn = Turn::of(&tx, &req, Asks::Grok);
    // It writes its plan into the file of its session first, which is a step like any other.
    let path = "/home/ann/.grok/sessions/harbor/0190/plan.md";
    let write = |id: &str, text: &str| json!({"method":"session/update","params":{"update":{"sessionUpdate":"tool_call","toolCallId":id,"kind":"edit","status":"completed","rawInput":{"file_path":path,"content":text}}}});
    notification(&write("w1", "# Piers"), &mut turn);
    notification(&write("w2", "# Piers\n\n1. Count them."), &mut turn);
    let mut events = vec![];
    while let Ok(event) = rx.try_recv() {
        events.push(event);
    }
    assert!(!events.iter().any(|e| matches!(e, AgentEvent::Plan { .. })), "it is no plan to decide on yet: {events:?}");
    // The request may leave the plan out: it is what the file says.
    let answer = turn.planned(Whose::Grok, &json!({"sessionId":"s","toolCallId":"exit-1","planContent":null}));
    assert_eq!(answer["outcome"], "abandoned");
    assert_eq!([rx.try_recv().unwrap(), rx.try_recv().unwrap()], proposed("exit-1", "# Piers\n\n1. Count them.".into()));
    assert_eq!(turn.written, None, "it is not proposed a second time at the end of the turn");
    // The call that asked is the card, and is over with it.
    notification(&json!({"method":"session/update","params":{"update":{"sessionUpdate":"tool_call_update","toolCallId":"exit-1","title":"exit_plan_mode","status":"failed"}}}), &mut turn);
    assert!(rx.try_recv().is_err());
    // A call may have written a part of the file: all of it counts, but for an agent that is
    // kept from files of this computer.
    let file = std::env::temp_dir().join(format!("polaris-groks-plan-{}.md", std::process::id()));
    std::fs::write(&file, "# All of it").unwrap();
    let part = own::Written { path: file.to_string_lossy().into_owned(), text: "part".into() };
    let isolated = TurnRequest { sandbox: true, ..req.clone() };
    assert_eq!((whole_plan(&req, &part), whole_plan(&isolated, &part)), ("# All of it".to_owned(), "part".to_owned()));
    std::fs::remove_file(&file).unwrap();
    assert_eq!(whole_plan(&req, &part), "part");
    // Another agent's file of that name is none of Grok's.
    let mut other = Turn::of(&tx, &req, Asks::Plain);
    notification(&write("w3", "# Mine"), &mut other);
    assert_eq!(other.written, None);
}

#[test]
fn an_agent_does_not_leave_its_plan_mode_by_itself() {
    use crate::model::ProviderKind::{Acp, OpenCode};
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut req = turn_request(Acp, Access::Full, false);
    req.plan = true;
    fn of<'a>(tx: &'a UnboundedSender<AgentEvent>, req: &'a TurnRequest, plans: Plans) -> Turn<'a> {
        Turn { plans, session: Some("s".into()), ..Turn::of(tx, req, Asks::Plain) }
    }
    let refused = Some(json!({"outcome":{"outcome":"selected","optionId":"plan"}}));
    // Its plan is kept, and it is not let go, whatever the access level and with nobody there.
    let mut turn = of(&tx, &req, Plans::Found);
    assert_eq!((turn.permission(&way_out(Some("switch_mode")), &json!(1)), turn.cancels.as_deref()), (refused.clone(), Some("s")), "the prompt is to end there");
    assert_eq!([rx.try_recv().unwrap(), rx.try_recv().unwrap()], proposed("exit-1", "# Piers\n\nCount them.".into()));
    // The request may not say what it is: the call it is for did.
    let mut turn = of(&tx, &req, Plans::Found);
    notification(&json!({"method":"session/update","params":{"update":{"sessionUpdate":"tool_call","toolCallId":"exit-1","kind":"switch_mode","title":"Ready to code?","status":"pending"}}}), &mut turn);
    assert_eq!((turn.permission(&way_out(None), &json!(1)), turn.cancels.is_some()), (refused.clone(), true));
    assert!(matches!(rx.try_recv(), Ok(AgentEvent::ToolUse { .. })) && matches!(rx.try_recv(), Ok(AgentEvent::Plan { .. })) && rx.try_recv().is_ok());
    // One that says of nothing what it is, or changes a file, needs the user's leave.
    assert_eq!(of(&tx, &req, Plans::Found).permission(&way_out(Some("other")), &json!(1)), refused);
    assert_eq!(of(&tx, &req, Plans::Mode("plan")).permission(&way_out(Some("delete")), &json!(1)), refused);
    let there = TurnRequest { answers: Some(crate::provider::Answers::channel().1), ..req.clone() };
    assert_eq!(of(&tx, &there, Plans::Found).permission(&way_out(None), &json!(1)), None);
    assert!(matches!(rx.try_recv(), Ok(AgentEvent::Ask(ask)) if ask.detail.starts_with("Ready to code?\n# Piers")));
    // It may still run commands as the access level says, and an agent that is known here
    // may do what it does not say the kind of.
    let allowed = Some(json!({"outcome":{"outcome":"selected","optionId":"default"}}));
    assert_eq!(of(&tx, &req, Plans::Found).permission(&way_out(Some("execute")), &json!(1)), allowed);
    let known = TurnRequest { provider: OpenCode, ..req.clone() };
    assert_eq!(of(&tx, &known, Plans::Option(PlanMode { option: "mode", plan: "plan", build: "build" })).permission(&way_out(Some("other")), &json!(1)), allowed);
    // A turn that builds is as before.
    let builds = TurnRequest { plan: false, ..req };
    assert_eq!(of(&tx, &builds, Plans::Found).permission(&way_out(Some("switch_mode")), &json!(1)), allowed);
    assert!(rx.try_recv().is_err());
}

#[test]
fn questions_in_an_agents_own_words_wait_for_the_user() {
    use crate::model::ProviderKind::{Cursor, Grok};
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let params = json!({"sessionId":"s","toolCallId":"ask-1","questions":[{"question":"Which pier?","options":[{"label":"North"},{"label":"South"}]}]});
    let req = turn_request(Grok, Access::Full, true);
    let mut turn = Turn::of(&tx, &req, Asks::Grok);
    assert_eq!(turn.questions(Whose::Grok, &params, &json!(8)), None);
    assert!(matches!(rx.try_recv(), Ok(AgentEvent::Ask(ask)) if ask.id == "ask-1" && ask.kind == AskKind::Questions));
    let say = |id: &str, words: &str| Answer { id: id.into(), decision: Decision::Approve, answers: vec![("Which pier?".into(), words.into())] };
    assert_eq!(turn.answered(say("ask-1", "South")), Some(json!({"jsonrpc":"2.0","id":8,"result":{"outcome":"accepted","answers":{"Which pier?":["South"]}}})));
    let alone = turn_request(Grok, Access::Full, false);
    assert_eq!(Turn::of(&tx, &alone, Asks::Grok).questions(Whose::Grok, &params, &json!(9)), Some(json!({"outcome":"cancelled"})));
    // Cursor could not take other words than its options': the question is put again.
    let params = json!({"toolCallId":"ask-2","questions":[{"id":"q","prompt":"Which pier?","options":[{"id":"n","label":"North"},{"id":"s","label":"South"}]}]});
    let req = turn_request(Cursor, Access::Full, true);
    let mut turn = Turn::of(&tx, &req, Asks::Plain);
    assert_eq!(turn.questions(Whose::Cursor, &params, &json!(1)), None);
    assert_eq!(turn.answered(say("ask-2", "the old one")), None);
    assert_eq!(turn.answered(say("ask-2", "North")), Some(json!({"jsonrpc":"2.0","id":1,"result":{"outcome":{"outcome":"answered","answers":[{"questionId":"q","selectedOptionIds":["n"]}]}}})));
    // Asked once the turn is over: nothing is taken for an answer.
    assert_eq!(refusal(&json!({"id":3,"method":"cursor/ask_question","params":params})).unwrap()["result"], json!({"outcome":{"outcome":"cancelled"}}));
    assert_eq!(refusal(&json!({"id":4,"method":"_x.ai/exit_plan_mode","params":{}})).unwrap()["result"]["outcome"], "abandoned");
    assert_eq!(refusal(&json!({"id":5,"method":"fs/read_text_file","params":{}})).unwrap()["error"]["code"], -32601);
}

#[test]
fn an_agent_tells_its_commands_even_while_it_plays_back() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut turn = Turn::new(&tx, Access::Full);
    (turn.session, turn.replaying) = (Some("s".into()), true);
    let update = |session: &str, update: Value| json!({"method": "session/update", "params": {"sessionId": session, "update": update}});
    let commands = json!({"sessionUpdate":"available_commands_update","availableCommands":[{"name":"init","description":"Write AGENTS.md"},{"name":"review","description":"Review changes","input":{"hint":"[commit|branch|pr]"}}]});
    notification(&update("s", json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"said before"}})), &mut turn);
    notification(&update("another", commands.clone()), &mut turn);
    notification(&update("s", commands), &mut turn);
    let Ok(AgentEvent::Commands(list)) = rx.try_recv() else { panic!("no commands") };
    assert_eq!(list.iter().map(|c| (c.name.as_str(), c.about.as_str(), c.hint.as_str())).collect::<Vec<_>>(), [("init", "Write AGENTS.md", ""), ("review", "Review changes", "[commit|branch|pr]")]);
    assert!(rx.try_recv().is_err());
}

#[test]
fn a_subagents_words_stay_out_and_the_sessions_cost_is_kept() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut turn = Turn::new(&tx, Access::Full);
    let update = |update: Value| json!({"method": "session/update", "params": {"sessionId": "s", "update": update}});
    notification(&update(json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"from below"},"_meta":{"opencode/child-session":{"id":"c","parentID":"s","depth":1}}})), &mut turn);
    notification(&update(json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"mine"}})), &mut turn);
    notification(&update(json!({"sessionUpdate":"usage_update","used":6406,"size":200000,"cost":{"amount":0.25,"currency":"USD"}})), &mut turn);
    // A later one that says less takes nothing back.
    notification(&update(json!({"sessionUpdate":"usage_update","used":7000})), &mut turn);
    assert_eq!((turn.spent, turn.context), (Some(0.25), (Some(7000), Some(200000))));
    assert_eq!(rx.try_recv(), Ok(AgentEvent::Text("mine".into())));
    assert_eq!(rx.try_recv(), Ok(AgentEvent::Context { used: Some(6406), window: Some(200000) }));
}

/// As OpenCode 2.6.7 tells it (from a recorded run): the call returns at once and names the
/// session, and the sub-agent's news comes apart.
#[test]
fn a_background_sub_agent_has_a_row_and_its_own_steps() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut turn = Turn::new(&tx, Access::Full);
    (turn.session, turn.paragraphs, turn.tools) = (Some("s".into()), true, Tools::new(Calls::InputLater));
    let own = |update: Value| json!({"method": "session/update", "params": {"sessionId": "s", "update": update}});
    let kid = |fields: Value| {
        let mut params = json!({"rootSessionId": "s", "childSessionId": "k", "parentSessionId": "s", "depth": 1, "title": "Read the notes"});
        params.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        json!({"method": CHILD_UPDATE, "params": params})
    };
    let does = |update: Value| kid(json!({"type": "update", "update": update}));
    let is = |status: &str| kid(json!({"type": "status", "status": status}));
    let words = |kind: &str, id: &str, text: &str| does(json!({"sessionUpdate": kind, "messageId": id, "content": {"type": "text", "text": text}}));
    let input = json!({"agent": "general", "description": "Read the notes", "prompt": "Read NOTES.md."});
    let mut thread = crate::model::Thread::new("t".into(), "p".into(), crate::model::ProviderKind::OpenCode, "x".into(), 0);
    let mut told = |messages: Vec<Value>, turn: &mut Turn<'_>| {
        messages.iter().for_each(|message| notification(message, turn));
        while let Ok(event) = rx.try_recv() {
            match event {
                AgentEvent::SubState { id, state } => thread.sub_state(&id, state, 5),
                AgentEvent::Sub { parent, event } => assert!(thread.sub_event(&parent, *event), "news of an agent without a row"),
                AgentEvent::ToolUse { .. } | AgentEvent::ToolResult { .. } => {}
                other => panic!("not of the turn's own reply: {other:?}"),
            }
        }
        thread.subagents.clone()
    };
    let subs = told(vec![
        own(json!({"sessionUpdate": "tool_call", "toolCallId": "c", "name": "subagent", "title": "subagent", "kind": "think", "status": "pending", "rawInput": {}})),
        own(json!({"sessionUpdate": "tool_call_update", "toolCallId": "c", "status": "in_progress", "kind": "think", "title": "subagent", "rawInput": input})),
        is("created"),
        own(json!({"sessionUpdate": "tool_call_update", "toolCallId": "c", "status": "completed", "rawOutput": {"metadata": {"sessionID": "k", "status": "running"}}})),
        is("running"),
        does(json!({"sessionUpdate": "tool_call", "toolCallId": "k:r", "name": "read", "title": "Read the notes: read", "kind": "read", "status": "pending", "rawInput": {}})),
        does(json!({"sessionUpdate": "tool_call_update", "toolCallId": "k:r", "status": "in_progress", "kind": "read", "title": "Read the notes: read", "rawInput": {"path": "C:\\repo\\NOTES.md"}})),
    ], &mut turn);
    assert_eq!(subs.len(), 1);
    assert_eq!((subs[0].id.as_str(), subs[0].title.as_str(), subs[0].kind.as_deref(), subs[0].prompt.as_str()), ("c", "Read the notes", Some("general"), "Read NOTES.md."));
    assert_eq!((subs[0].status, subs[0].doing.as_deref()), (SubStatus::Running, Some("Reading NOTES.md")));
    // It is over when it says so, not when the call that started it returned.
    let subs = told(vec![
        does(json!({"sessionUpdate": "tool_call_update", "toolCallId": "k:r", "status": "completed", "content": [{"type": "content", "content": {"type": "text", "text": "two lines"}}]})),
        words("agent_thought_chunk", "m:reasoning:0", "Two "),
        words("agent_thought_chunk", "m:reasoning:0", "lines."),
        words("agent_message_chunk", "m", "High tide "),
        words("agent_message_chunk", "m", "twice a day."),
        // What a sub-agent of the sub-agent does stays out.
        json!({"method": CHILD_UPDATE, "params": {"rootSessionId": "s", "childSessionId": "kk", "parentSessionId": "k", "depth": 2, "type": "status", "status": "running"}}),
        is("completed"),
    ], &mut turn);
    use crate::model::Message;
    assert!(matches!(&subs[0].steps[..], [Message::Tool { name, output: Some(out), .. }, Message::Thinking { text: thought }, Message::Assistant { text: said, .. }]
        if name == "Read" && out == "two lines" && thought == "Two lines." && said == "High tide twice a day."), "{:?}", subs[0].steps);
    assert_eq!((subs.len(), subs[0].status, crate::subagent::detail(&subs[0]).as_deref()), (1, SubStatus::Completed, Some("High tide twice a day.")));
    // Given more to do it works again, in the same row.
    let more = json!({"agent": "general", "description": "Read on", "prompt": "And the rest.", "sessionID": "k"});
    let subs = told(vec![own(json!({"sessionUpdate": "tool_call_update", "toolCallId": "c2", "name": "subagent", "status": "in_progress", "kind": "think", "title": "subagent", "rawInput": more})), is("failed")], &mut turn);
    assert_eq!((subs.len(), subs[0].title.as_str(), subs[0].status), (1, "Read on", SubStatus::Failed));
}

#[test]
fn a_message_that_follows_another_begins_a_paragraph_where_the_session_goes_on_by_itself() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut turn = Turn::new(&tx, Access::Full);
    turn.paragraphs = true;
    for (kind, message, text) in [("agent_message_chunk", "m1", "I asked a sub-agent. "), ("agent_message_chunk", "m1", "I will say what it finds."), ("agent_message_chunk", "m2", "It found the line."), ("agent_thought_chunk", "m3:reasoning:0", "One more look."), ("agent_message_chunk", "m3", "Done.")] {
        notification(&says("s", kind, message, text), &mut turn);
    }
    let told: Vec<AgentEvent> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    let text = |text: &str| AgentEvent::Text(text.into());
    // A thought between two messages shows as a row of its own: nothing to set apart.
    assert_eq!(told, [text("I asked a sub-agent. "), text("I will say what it finds."), AgentEvent::Said, text("\n\nIt found the line."), AgentEvent::Thinking("One more look.".into()), text("Done.")]);
    // Any other agent's messages are left as they come.
    let mut plain = Turn::new(&tx, Access::Full);
    notification(&says("s", "agent_message_chunk", "m1", "a"), &mut plain);
    notification(&says("s", "agent_message_chunk", "m2", "b"), &mut plain);
    assert_eq!((rx.try_recv(), rx.try_recv()), (Ok(text("a")), Ok(text("b"))));
}
