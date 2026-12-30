use super::*;
use super::super::played::{child, command_request, family, marked, marks, says, way_out};
use super::super::steps::proposed;
use super::super::{Effort, Family, Plans, Standing, converse};
use crate::background::{Kind, Outcome, Report};
use crate::catalog::Access;
use crate::model::{ProviderKind, SubStatus};
use crate::provider::leaving::Held;
use crate::provider::{Answer, Answers, Decision, Gate, Prompts, Setting, SubState, test_request};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

/// Both ends of a talk: a stand-in for the agent, and the app.
struct Scene {
    hears: Lines<BufReader<DuplexStream>>,
    says: DuplexStream,
    told: UnboundedReceiver<AgentEvent>,
    answers: UnboundedSender<Answer>,
    steers: UnboundedSender<Prompt>,
    next: UnboundedSender<Prompt>,
    /// The prompt it was given last: the request, and what Grok calls it.
    prompt: (Value, String),
}

impl Scene {
    /// The next message the agent gets. `None`: it is not needed any more.
    async fn hears(&mut self) -> Option<Value> {
        let line = tokio::time::timeout(Duration::from_secs(10), self.hears.next_line()).await.expect("nothing was said to it").unwrap()?;
        Some(serde_json::from_str(&line).unwrap())
    }

    /// The next request, which is `method` and is answered with `result`: what it is about.
    async fn asked(&mut self, method: &str, result: Value) -> Value {
        let v = self.hears().await.expect("it is not needed any more");
        assert_eq!(v["method"], method, "{v}");
        self.says(json!({"jsonrpc": "2.0", "id": v["id"], "result": result})).await;
        v["params"].clone()
    }

    /// It is given a prompt: the words of that.
    async fn given(&mut self) -> String {
        let v = self.hears().await.expect("it is not needed any more");
        assert_eq!(v["method"], "session/prompt", "{v}");
        self.prompt = (v["id"].clone(), v["params"]["_meta"]["promptId"].as_str().unwrap_or_default().to_owned());
        v["params"]["prompt"][0]["text"].as_str().unwrap().to_owned()
    }

    /// It is told that its prompt is to end: what comes with that.
    async fn cancelled(&mut self) -> Value {
        let v = self.hears().await.expect("it is not needed any more");
        assert_eq!((&v["method"], &v["params"]["sessionId"], v.get("id")), (&json!("session/cancel"), &json!("s"), None), "{v}");
        v["params"]["_meta"].clone()
    }

    async fn says(&mut self, v: Value) {
        self.says.write_all(format!("{v}\n").as_bytes()).await.unwrap();
    }

    /// Its prompt is answered.
    async fn ends(&mut self, why: &str) {
        let request = self.prompt.0.clone();
        self.says(json!({"jsonrpc": "2.0", "id": request, "result": {"stopReason": why, "_meta": {"usage": {"inputTokens": 10, "outputTokens": 1}}}})).await;
    }

    /// Grok does something in the session, for the prompt of that name.
    async fn does(&mut self, prompt: &str, update: Value) {
        self.says(json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s", "update": update, "_meta": {"promptId": prompt}}})).await;
    }

    async fn writes(&mut self, prompt: &str, text: &str) {
        self.does(prompt, json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})).await;
    }

    /// Grok says something of the session in words of its own.
    async fn tells(&mut self, update: Value) {
        self.says(json!({"jsonrpc": "2.0", "method": "_x.ai/session_notification", "params": {"sessionId": "s", "update": update}})).await;
    }

    /// Grok is at a prompt now, or at none.
    async fn at(&mut self, prompt: Option<&str>) {
        self.says(json!({"jsonrpc": "2.0", "method": "_x.ai/queue/changed", "params": {"sessionId": "s", "runningPromptId": prompt}})).await;
    }

    /// A prompt of Grok's own is over.
    async fn done(&mut self, prompt: &str) {
        self.tells(json!({"sessionUpdate": "turn_completed", "prompt_id": prompt, "stop_reason": "end_turn", "usage": {"inputTokens": 5, "outputTokens": 2}})).await;
    }

    /// A command goes to the background.
    async fn runs(&mut self, id: &str, about: &str) {
        self.tells(json!({"sessionUpdate": "task_backgrounded", "tool_call_id": format!("call-{id}"), "task_id": id, "command": "sleep 60", "description": about})).await;
    }

    /// It ends, and Grok will go on with that.
    async fn over(&mut self, id: &str, code: i64) {
        self.tells(json!({"sessionUpdate": "task_completed", "task_snapshot": {"task_id": id, "exit_code": code, "output": "done\n", "kind": "bash"}, "will_wake": true})).await;
    }

    /// What the app is told until `last` comes, that included.
    async fn told(&mut self, last: AgentEvent) -> Vec<AgentEvent> {
        let mut all = vec![];
        loop {
            let next = tokio::time::timeout(Duration::from_secs(10), self.told.recv()).await;
            let next = next.unwrap_or_else(|_| panic!("{last:?} did not come, but {all:?}")).unwrap();
            let end = next == last;
            all.extend(Some(next).filter(telling));
            if end {
                return all;
            }
        }
    }
}

fn telling(event: &AgentEvent) -> bool {
    !matches!(event, AgentEvent::Session(_))
}

fn text(text: &str) -> AgentEvent {
    AgentEvent::Text(text.into())
}

fn say(text: &str) -> Prompt {
    Prompt { text: text.into(), ..Default::default() }
}

fn work(id: &str, about: &str) -> Work {
    Work { id: id.into(), kind: Kind::Command, about: about.into(), call: None }
}

fn report(kind: Kind, about: &str, outcome: Outcome, code: Option<i64>) -> Report {
    Report { kind, about: about.into(), outcome, code }
}

fn last_words(id: &str) -> AgentEvent {
    AgentEvent::ToolResult { id: format!("call-{id}"), output: "done\n".into(), is_error: false }
}

fn grok() -> AcpSpec {
    crate::provider::grok::spec(Access::Full, false)
}

fn plain() -> AcpSpec {
    AcpSpec { name: "Harbor".into(), init_meta: Value::Null, effort: Effort::None, asks: Asks::Plain, cancel_meta: Value::Null, ..grok() }
}

/// How a talk ended, what the app was told after the last it was asked for, and the tokens of
/// each turn.
struct Over {
    unheard: Result<Option<TurnRequest>>,
    rest: Vec<AgentEvent>,
    tokens: Vec<Option<(u64, u64)>>,
}

/// Talks with the stand-in that `play` is, from the prompt "hi" until it is not needed any
/// more.
async fn scene(spec: AcpSpec, set: impl FnOnce(&mut TurnRequest), play: impl AsyncFnOnce(&mut Scene)) -> Over {
    let ((answers, answered), (steers, steered), (next, prompts)) = (Answers::channel(), Prompts::channel(), Prompts::channel());
    let provider = match spec.name.as_str() {
        "Grok Build" => ProviderKind::Grok,
        "OpenCode" => ProviderKind::OpenCode,
        _ => ProviderKind::Acp,
    };
    let mut req = TurnRequest { answers: Some(answered), steers: Some(steered), next: Some(prompts), ..test_request(provider, Access::Full, false) };
    set(&mut req);
    let ((to, hears), (says, from)) = (tokio::io::duplex(1 << 16), tokio::io::duplex(1 << 16));
    let (tx, told) = tokio::sync::mpsc::unbounded_channel();
    let mut it = Scene { hears: BufReader::new(hears).lines(), says, told, answers, steers, next, prompt: Default::default() };
    let mut tokens = vec![];
    let steers = provider == ProviderKind::OpenCode;
    let app = async {
        let mut conn = Conn::over(to, from);
        converse(&req, &tx, &spec, &mut conn, &Held::new(), &mut |ended| tokens.push(ended.tokens)).await
    };
    let agent = async move {
        it.asked("initialize", json!({"agentCapabilities": {"sessionCapabilities": {"close": {}}}, "_meta": {"steering": {"supported": steers}}})).await;
        it.asked("session/new", json!({"sessionId": "s", "models": {"currentModelId": "grok-5", "availableModels": [{"modelId": "grok-5"}, {"modelId": "grok-5-fast"}]}})).await;
        play(&mut it).await;
        it.told
    };
    let (unheard, mut told) = tokio::join!(app, agent);
    Over { unheard, rest: std::iter::from_fn(|| told.try_recv().ok()).filter(telling).collect(), tokens }
}

/// In the order in which Grok 1.0.44 tells it (from a recorded run).
#[tokio::test]
async fn grok_stays_for_a_command_and_goes_on_when_it_is_over() {
    let over = scene(grok(), |_| {}, async |it: &mut Scene| {
        assert_eq!(it.given().await, "hi");
        let ours = it.prompt.1.clone();
        it.at(None).await;
        it.at(Some(&ours)).await;
        it.runs("t1", "Build the site").await;
        it.writes(&ours, "It builds.").await;
        it.at(None).await;
        it.done(&ours).await;
        it.ends("end_turn").await;
        assert_eq!(it.told(AgentEvent::Rests).await, [AgentEvent::Work(vec![work("t1", "Build the site")]), text("It builds."), AgentEvent::Rests]);
        it.at(None).await;
        it.at(Some("task-completed-t1")).await;
        it.over("t1", 0).await;
        let wakes = AgentEvent::Wakes(vec![report(Kind::Command, "Build the site", Outcome::Completed, Some(0))]);
        assert_eq!(it.told(wakes.clone()).await, [last_words("t1"), AgentEvent::Work(vec![]), wakes]);
        it.writes("task-completed-t1", "It is built.").await;
        it.done("task-completed-t1").await;
        // There is nothing left to stay for.
        assert_eq!(it.hears().await, None);
        assert!(it.next.send(say("still there?")).is_err() && it.steers.send(say("hello?")).is_err(), "nobody listens, and the app is told");
    })
    .await;
    assert!(matches!(over.unheard, Ok(None)), "{:?}", over.unheard);
    assert_eq!((over.rest, over.tokens), (vec![text("It is built.")], vec![Some((10, 1)), Some((5, 2))]));
}

#[tokio::test]
async fn groks_monitor_wakes_it_with_news_and_with_its_end() {
    let over = scene(grok(), |_| {}, async |it: &mut Scene| {
        it.given().await;
        let ours = it.prompt.1.clone();
        it.at(Some(&ours)).await;
        it.tells(json!({"sessionUpdate": "task_backgrounded", "tool_call_id": "call-m1", "task_id": "m1", "command": "tail -f tide.log", "monitor_description": "Watch the tide"})).await;
        it.ends("end_turn").await;
        it.told(AgentEvent::Rests).await;
        it.tells(json!({"sessionUpdate": "monitor_event", "task_id": "m1", "event_text": "rising"})).await;
        it.at(Some("notifications-1")).await;
        let news = AgentEvent::Wakes(vec![report(Kind::Monitor, "Watch the tide", Outcome::Updated, None)]);
        assert_eq!(it.told(news.clone()).await, [news]);
        it.writes("notifications-1", "It rises.").await;
        // It is over while Grok is still at its news: that is another turn.
        it.tells(json!({"sessionUpdate": "task_completed", "task_snapshot": {"task_id": "m1", "exit_code": 0, "kind": "monitor"}, "will_wake": true})).await;
        it.writes("notifications-1", " And now it is over.").await;
        it.done("notifications-1").await;
        assert_eq!(it.told(AgentEvent::Rests).await, [text("It rises."), AgentEvent::Work(vec![]), text(" And now it is over."), AgentEvent::Rests]);
        it.at(Some("task-completed-m1")).await;
        let ended = AgentEvent::Wakes(vec![report(Kind::Monitor, "Watch the tide", Outcome::Completed, None)]);
        assert_eq!(it.told(ended.clone()).await, [ended]);
        it.done("task-completed-m1").await;
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert!(matches!(over.unheard, Ok(None)) && over.rest.is_empty(), "{:?}", over.rest);
}

#[tokio::test]
async fn a_sub_agent_of_groks_works_on_and_asks_after_the_turn() {
    let over = scene(grok(), |_| {}, async |it: &mut Scene| {
        it.given().await;
        let ours = it.prompt.1.clone();
        it.at(Some(&ours)).await;
        it.tells(json!({"sessionUpdate": "subagent_spawned", "child_session_id": "k", "description": "Read the log", "subagent_type": "explore"})).await;
        it.ends("end_turn").await;
        let told = it.told(AgentEvent::Rests).await;
        assert!(told.contains(&AgentEvent::Work(vec![Work { id: "k".into(), kind: Kind::Subagent, about: "Read the log".into(), call: Some("k".into()) }])), "{told:?}");
        // It says something, which is no word of Grok's, and asks for leave.
        it.says(says("k", "agent_message_chunk", "m", "Reading.")).await;
        let mut asks = command_request();
        asks["sessionId"] = json!("k");
        it.says(json!({"jsonrpc": "2.0", "id": 9, "method": "elicitation/create", "params": {}})).await;
        assert_eq!(it.hears().await.unwrap()["id"], 9, "an ask that nobody knows is answered at rest as well");
        it.says(json!({"jsonrpc": "2.0", "id": 10, "method": "session/request_permission", "params": asks})).await;
        assert_eq!(it.hears().await.unwrap()["result"]["outcome"]["optionId"], "a1", "under Full access it has leave");
        it.tells(json!({"sessionUpdate": "subagent_finished", "child_session_id": "k", "status": "completed", "output": "Two lines.", "will_wake": true})).await;
        it.at(Some("subagent-completed-k")).await;
        let wakes = AgentEvent::Wakes(vec![report(Kind::Subagent, "Read the log", Outcome::Completed, None)]);
        let told = it.told(wakes).await;
        assert!(told.iter().any(|event| matches!(event, AgentEvent::SubState { state: SubState { status: Some(SubStatus::Completed), .. }, .. })) && !told.iter().any(|event| matches!(event, AgentEvent::Text(_))), "{told:?}");
        it.done("subagent-completed-k").await;
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert!(matches!(over.unheard, Ok(None)), "{:?}", over.unheard);
}

#[tokio::test]
async fn the_next_prompt_goes_to_the_program_that_stayed_with_its_setting() {
    let (key, gate) = Gate::closed();
    let over = scene(grok(), |_| {}, async move |it: &mut Scene| {
        it.given().await;
        it.runs("t1", "Serve the site").await;
        it.ends("end_turn").await;
        it.told(AgentEvent::Rests).await;
        // Not before the files are noted down, and with another model.
        let setting = Setting { model: Some("grok:grok-5-fast".into()), effort: Some("high".into()), service_tier: None, access: Access::Full, plan: false };
        it.next.send(Prompt { hold: Some(gate), setting: Some(setting), ..say("and now?") }).unwrap();
        assert!(tokio::time::timeout(Duration::from_millis(300), it.hears()).await.is_err(), "it was given at once");
        drop(key);
        let set = it.asked("session/set_model", json!({})).await;
        assert_eq!((&set["modelId"], &set["_meta"]["reasoningEffort"]), (&json!("grok-5-fast"), &json!("high")));
        assert_eq!(it.given().await, "and now?");
        let ours = it.prompt.1.clone();
        it.at(Some(&ours)).await;
        it.writes(&ours, "It serves.").await;
        it.ends("end_turn").await;
        assert_eq!(it.told(AgentEvent::Rests).await, [text("It serves."), AgentEvent::Rests], "no turn of its own, and the command goes on");
        // The program ends, and with it the command.
    })
    .await;
    assert_eq!(over.unheard.unwrap_err().to_string(), GONE);
    assert_eq!(over.tokens, [Some((10, 1)), Some((10, 1))]);
}

#[tokio::test]
async fn a_level_goes_with_the_model_that_the_session_has() {
    let over = scene(grok(), |req| req.effort = Some("high".into()), async |it: &mut Scene| {
        let set = it.asked("session/set_model", json!({})).await;
        assert_eq!((&set["modelId"], &set["_meta"]["reasoningEffort"]), (&json!("grok-5"), &json!("high")));
        it.given().await;
        it.ends("end_turn").await;
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert!(matches!(over.unheard, Ok(None)), "{:?}", over.unheard);
}

#[tokio::test]
async fn what_is_said_meanwhile_ends_the_prompt_and_is_the_next_one() {
    let over = scene(grok(), |_| {}, async |it: &mut Scene| {
        it.given().await;
        let first = it.prompt.1.clone();
        it.at(Some(&first)).await;
        // Nothing came of the first one yet: it goes along again.
        it.steers.send(say("the tests too")).unwrap();
        assert_eq!(it.cancelled().await, json!({"cancelTrigger": "ctrl_c"}));
        it.ends("cancelled").await;
        assert_eq!(it.given().await, "hi\n\nthe tests too");
        let second = it.prompt.1.clone();
        assert_ne!(first, second);
        // Late words of the first prompt change nothing.
        it.done(&first).await;
        it.at(Some(&second)).await;
        it.runs("t1", "Serve the site").await;
        it.does(&second, json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "kind": "execute", "title": "npm test"})).await;
        it.writes(&second, "Both are").await;
        it.told(text("Both are")).await;
        // The step it was at is over with its prompt. What runs in the background runs on.
        it.steers.send(say("only the tests")).unwrap();
        it.steers.send(say("and quickly")).unwrap();
        it.cancelled().await;
        it.ends("cancelled").await;
        assert_eq!(it.given().await, "only the tests\n\nand quickly");
        let third = it.prompt.1.clone();
        it.writes(&third, "Right.").await;
        it.ends("end_turn").await;
        let cut = AgentEvent::ToolResult { id: "c1".into(), output: String::new(), is_error: true };
        assert_eq!(it.told(AgentEvent::Rests).await, [AgentEvent::Said, cut, text("\n\nRight."), AgentEvent::Rests]);
        it.next.send(say("/compact")).unwrap();
        it.given().await;
        it.ends("end_turn").await;
        assert_eq!(it.told(AgentEvent::Rests).await, [AgentEvent::Compaction(Compaction::Running), AgentEvent::Rests]);
    })
    .await;
    assert_eq!(over.tokens, [Some((30, 3)), Some((10, 1))], "one turn, however many prompts it took");
}

/// Most agents name neither their messages nor the prompt that those belong to.
#[tokio::test]
async fn the_reply_to_what_was_said_meanwhile_stands_apart() {
    let over = scene(plain(), |_| {}, async |it: &mut Scene| {
        it.given().await;
        it.writes("", "The north").await;
        it.told(text("The north")).await;
        it.steers.send(say("only the south")).unwrap();
        it.cancelled().await;
        // It takes a moment to end.
        it.writes("", " pier").await;
        it.ends("cancelled").await;
        it.given().await;
        it.writes("", "Right").await;
        it.writes("", " away.").await;
        it.ends("end_turn").await;
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert_eq!(over.rest, [text(" pier"), AgentEvent::Said, text("\n\nRight"), text(" away.")]);
}

#[tokio::test]
async fn what_is_said_while_grok_is_at_a_prompt_of_its_own_waits_for_its_end() {
    let over = scene(grok(), |_| {}, async |it: &mut Scene| {
        it.given().await;
        let ours = it.prompt.1.clone();
        it.at(Some(&ours)).await;
        it.runs("t1", "Build the site").await;
        it.ends("end_turn").await;
        it.at(Some("task-completed-t1")).await;
        it.over("t1", 0).await;
        it.told(AgentEvent::Wakes(vec![report(Kind::Command, "Build the site", Outcome::Completed, Some(0))])).await;
        it.writes("task-completed-t1", "It is").await;
        it.told(text("It is")).await;
        it.steers.send(say("deploy it")).unwrap();
        assert_eq!(it.given().await, "deploy it", "nothing is cancelled: Grok takes it up by itself");
        it.writes("task-completed-t1", " built.").await;
        it.done("task-completed-t1").await;
        let ours = it.prompt.1.clone();
        it.at(Some(&ours)).await;
        it.writes(&ours, "Deployed.").await;
        it.at(None).await;
        it.ends("end_turn").await;
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert!(matches!(over.unheard, Ok(None)), "{:?}", over.unheard);
    assert_eq!((over.rest, over.tokens), (vec![text(" built."), text("\n\nDeployed.")], vec![Some((10, 1)), Some((15, 3))]));
}

/// What it was told in the moment in which its turn ended begins a turn of its own.
#[tokio::test]
async fn what_is_said_too_late_is_heard_all_the_same() {
    let over = scene(grok(), |_| {}, async |it: &mut Scene| {
        it.given().await;
        it.runs("t1", "Serve the site").await;
        it.ends("end_turn").await;
        it.told(AgentEvent::Rests).await;
        it.steers.send(say("the tests too")).unwrap();
        assert_eq!(it.told(AgentEvent::Wakes(vec![])).await, [AgentEvent::Wakes(vec![])]);
        assert_eq!(it.given().await, "the tests too");
        it.ends("end_turn").await;
        it.told(AgentEvent::Rests).await;
        // It ends the command by itself, and nobody has to hear of that.
        it.next.send(say("stop it")).unwrap();
        it.given().await;
        let ours = it.prompt.1.clone();
        it.does(&ours, json!({"sessionUpdate": "tool_call", "toolCallId": "k1", "title": "kill_command_or_subagent", "rawInput": {"task_ids": ["t1"]}})).await;
        it.does(&ours, json!({"sessionUpdate": "tool_call_update", "toolCallId": "k1", "status": "completed"})).await;
        it.ends("end_turn").await;
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert!(over.rest.contains(&AgentEvent::Work(vec![])) && !over.rest.contains(&AgentEvent::Rests), "{:?}", over.rest);
}

#[tokio::test]
async fn an_agent_that_does_not_end_its_prompt_is_started_again() {
    let set = |req: &mut TurnRequest| req.anew = Some("The talk so far. hi".into());
    let over = scene(grok(), set, async |it: &mut Scene| {
        it.given().await;
        let ours = it.prompt.1.clone();
        it.runs("t1", "Serve the site").await;
        it.does(&ours, json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "kind": "execute", "title": "npm test"})).await;
        it.writes(&ours, "Looking.").await;
        it.told(text("Looking.")).await;
        it.steers.send(say("the tests too")).unwrap();
        it.cancelled().await;
        assert_eq!(it.hears().await, None);
    })
    .await;
    let again = over.unheard.unwrap().expect("it has not heard everything");
    let note = "Note: this background work was stopped before it finished. It will not report back:\n- shell: Serve the site (id t1)\n\nthe tests too";
    assert_eq!((again.prompt.as_str(), again.session_id.as_deref()), (note, Some("s")));
    assert_eq!(again.anew, Some(format!("The talk so far. hi\n\n{note}")), "should the session be gone as well");
    let cut = AgentEvent::ToolResult { id: "c1".into(), output: String::new(), is_error: true };
    assert_eq!(over.rest, [AgentEvent::Said, cut, AgentEvent::Work(vec![])]);
    // So is one that ends while something is to be said to it, with a prompt that nothing came of.
    let over = scene(plain(), |_| {}, async |it: &mut Scene| {
        it.given().await;
        it.steers.send(say("the tests too")).unwrap();
        it.cancelled().await;
    })
    .await;
    assert_eq!(over.unheard.unwrap().map(|req| req.prompt).as_deref(), Some("hi\n\nthe tests too"));
    // But not one that ends before it was given anything: it would do so again.
    let over = scene(plain(), |req| req.hold = Some(Gate::closed().1), async |_: &mut Scene| {}).await;
    assert_eq!(over.unheard.unwrap_err().to_string(), GONE);
}

#[tokio::test]
async fn an_error_ends_the_turn_and_not_what_runs_on() {
    let over = scene(grok(), |_| {}, async |it: &mut Scene| {
        it.given().await;
        it.runs("t1", "Serve the site").await;
        let request = it.prompt.0.clone();
        it.says(json!({"jsonrpc": "2.0", "id": request, "error": {"code": -32603, "message": "Internal error", "data": {"message": "API error (status 400)"}}})).await;
        let told = it.told(AgentEvent::Rests).await;
        assert_eq!(told[1..], [AgentEvent::Error("API error (status 400)".into()), AgentEvent::Rests]);
        // It is over because the agent ended it: nothing is left to stay for.
        it.tells(json!({"sessionUpdate": "task_completed", "task_snapshot": {"task_id": "t1", "explicitly_killed": true}, "will_wake": false})).await;
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert!(matches!(over.unheard, Ok(None)), "{:?}", over.unheard);
    // Without anything in the background the turn is over with it.
    let over = scene(plain(), |_| {}, async |it: &mut Scene| {
        it.given().await;
        let request = it.prompt.0.clone();
        it.says(json!({"jsonrpc": "2.0", "id": request, "error": {"code": -32000, "message": "Authentication required"}})).await;
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert_eq!(over.rest, [AgentEvent::Error(format!("Harbor is not signed in. {}", grok().sign_in_hint))]);
}

/// Nobody can say anything after the turn: it waits for the sub-agent and for what Grok says to
/// what that found, but not for a command.
#[tokio::test]
async fn a_turn_that_nobody_goes_on_with_waits_for_sub_agents_alone() {
    let over = scene(grok(), |req| req.next = None, async |it: &mut Scene| {
        it.given().await;
        it.runs("t1", "Serve the site").await;
        it.tells(json!({"sessionUpdate": "subagent_spawned", "child_session_id": "k", "description": "Read the log"})).await;
        it.ends("end_turn").await;
        it.told(AgentEvent::Said).await;
        it.tells(json!({"sessionUpdate": "subagent_finished", "child_session_id": "k", "status": "completed", "will_wake": true})).await;
        it.at(Some("subagent-completed-k")).await;
        it.writes("subagent-completed-k", "Two lines.").await;
        it.done("subagent-completed-k").await;
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert!(over.rest.contains(&text("Two lines.")) && !over.rest.iter().any(|event| matches!(event, AgentEvent::Rests | AgentEvent::Wakes(_))), "{:?}", over.rest);
    assert_eq!(over.tokens, [Some((15, 3))], "one turn is counted once");
}

#[tokio::test]
async fn a_plan_that_is_handed_in_ends_the_prompt() {
    let spec = AcpSpec { plan: Plans::Found, ..plain() };
    let over = scene(spec, |req| req.plan = true, async |it: &mut Scene| {
        it.given().await;
        it.says(json!({"jsonrpc": "2.0", "id": 70, "method": "session/request_permission", "params": way_out(Some("switch_mode"))})).await;
        assert_eq!(it.hears().await.unwrap()["result"]["outcome"], json!({"outcome": "selected", "optionId": "plan"}));
        assert_eq!(it.cancelled().await, Value::Null);
        it.says(json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {"sessionUpdate": "tool_call_update", "toolCallId": "exit-1", "status": "failed"}}})).await;
        it.ends("cancelled").await;
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert!(over.rest.ends_with(&proposed("exit-1", "# Piers\n\nCount them.".into())), "{:?}", over.rest);
}

/// Some builds of Grok say that a prompt is over, and never answer it.
#[tokio::test]
async fn a_prompt_can_end_by_notice_and_other_sessions_stay_out() {
    let over = scene(grok(), |_| {}, async |it: &mut Scene| {
        it.given().await;
        let says = |session: &str, text: &str| json!({"method": "session/update", "params": {"sessionId": session, "update": {"sessionUpdate": "agent_message_chunk", "content": {"text": text}}}});
        let done = |session: &str, why: &str| json!({"method": "_x.ai/session/prompt_complete", "params": {"sessionId": session, "stopReason": why}});
        for line in [says("child", "not mine"), done("child", "refusal"), says("s", "mine"), done("s", "max_tokens"), says("s", " too")] {
            it.says(line).await;
        }
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert_eq!(over.rest, [text("mine"), text(" too"), AgentEvent::Error(stop_note(Some("max_tokens")).unwrap().into())]);
    assert_eq!(over.tokens, [None]);
}

#[tokio::test]
async fn the_users_answer_reaches_the_agent_while_the_prompt_runs() {
    let set = |req: &mut TurnRequest| req.access = Access::Supervised;
    let asks = json!({"jsonrpc": "2.0", "id": 77, "method": "session/request_permission", "params": command_request()});
    let asked = async |it: &mut Scene| {
        it.given().await;
        it.says(asks.clone()).await;
        loop {
            if let AgentEvent::Ask(ask) = tokio::time::timeout(Duration::from_secs(10), it.told.recv()).await.unwrap().unwrap() {
                return ask.id;
            }
        }
    };
    let over = scene(plain(), set, async |it: &mut Scene| {
        let id = asked(it).await;
        it.answers.send(Answer { id, decision: Decision::Decline, answers: vec![] }).unwrap();
        assert_eq!(it.hears().await.unwrap(), json!({"jsonrpc": "2.0", "id": 77, "result": {"outcome": {"outcome": "selected", "optionId": "r1"}}}));
        it.ends("end_turn").await;
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert_eq!(over.rest, [AgentEvent::AskGone("t1".into())]);
    // Something is said instead of an answer: the request goes with its prompt.
    let over = scene(plain(), set, async |it: &mut Scene| {
        asked(it).await;
        it.steers.send(say("not the tests")).unwrap();
        it.cancelled().await;
        assert_eq!(it.hears().await.unwrap(), json!({"jsonrpc": "2.0", "id": 77, "result": {"outcome": {"outcome": "cancelled"}}}));
        it.ends("cancelled").await;
        assert_eq!(it.given().await, "not the tests");
        it.ends("end_turn").await;
    })
    .await;
    assert_eq!(over.rest, [AgentEvent::AskGone("t1".into()), AgentEvent::Said]);
}

/// The agent answers its prompt while its sub-agent still works; half a second later that one
/// is over and the session writes on, and then nothing is left.
#[tokio::test]
async fn a_turn_stays_until_the_sub_agents_have_reported_and_the_session_has_said_so() {
    let mark = |name: &str| marks().join(name);
    let spec = AcpSpec { family: Some(family(marked)), ..plain() };
    let began = std::time::Instant::now();
    let over = scene(spec, |req| req.next = None, async |it: &mut Scene| {
        it.given().await;
        std::fs::write(mark("follow-child"), "").unwrap();
        it.says(child("follow-child", "running")).await;
        it.says(says("s", "agent_message_chunk", "m1", "I will say what it finds.")).await;
        it.ends("end_turn").await;
        tokio::time::sleep(Duration::from_millis(1200)).await;
        std::fs::remove_file(mark("follow-child")).unwrap();
        it.says(child("follow-child", "completed")).await;
        it.says(says("s", "agent_message_chunk", "m2", "It found the line.")).await;
        assert_eq!(it.hears().await, None);
    })
    .await;
    // Not before the session had written on and its records were clear for a while.
    assert!(matches!(over.unheard, Ok(None)) && began.elapsed() >= Duration::from_millis(1200) + QUIET, "{:?}", began.elapsed());
    let words: Vec<_> = over.rest.into_iter().filter(|event| matches!(event, AgentEvent::Text(_) | AgentEvent::Said)).collect();
    assert_eq!(words, [text("I will say what it finds."), AgentEvent::Said, AgentEvent::Said, text("\n\nIt found the line.")]);
}

/// Without records to go by, the turn is over when the sub-agents are and nothing has come for a
/// while, and the session is told to close in case it still writes.
#[tokio::test]
async fn without_records_a_turn_goes_by_what_arrives() {
    let spec = AcpSpec { family: Some(family(|_, _| None)), ..plain() };
    let began = std::time::Instant::now();
    let over = scene(spec, |req| req.next = None, async |it: &mut Scene| {
        it.given().await;
        it.says(child("blind-child", "running")).await;
        it.ends("end_turn").await;
        tokio::time::sleep(Duration::from_millis(700)).await;
        it.says(child("blind-child", "completed")).await;
        it.says(says("s", "agent_message_chunk", "m2", "It found the line.")).await;
        for _ in 0..2 {
            assert_eq!(it.asked("session/close", json!({})).await, json!({"sessionId": "s"}));
        }
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert!(matches!(over.unheard, Ok(None)) && began.elapsed() >= Duration::from_millis(2700), "{:?}", began.elapsed());
    assert!(over.rest.ends_with(&[text("It found the line.")]), "{:?}", over.rest);
}

/// What the records of the stand-in for OpenCode say. Each test has a thread of its own.
#[derive(Default)]
struct Book {
    now: Standing,
    reports: Vec<(u64, Report)>,
    failed: Vec<(u64, String)>,
}

thread_local! {
    static BOOK: std::cell::RefCell<Book> = std::cell::RefCell::default();
}

fn book<T>(does: impl FnOnce(&mut Book) -> T) -> T {
    BOOK.with_borrow_mut(does)
}

fn opencode() -> AcpSpec {
    let family = Family {
        look: |_, _| Some(book(|book| book.now.clone())),
        reports: |_, since| book(|book| book.reports.iter().filter(|(at, _)| *at >= since).map(|(_, report)| report.clone()).collect()),
        failed: |_, since| book(|book| book.failed.iter().rfind(|(at, _)| *at >= since).map(|(_, why)| why.clone())),
    };
    AcpSpec { family: Some(family), ..crate::provider::opencode::spec(Access::Full) }
}

/// Its records say that these sessions work, and that this goes on in the background.
fn stands(busy: &[&str], work: Vec<Work>) {
    book(|book| book.now = Standing { busy: busy.iter().map(|one| one.to_string()).collect(), work });
}

/// Something that ran in the background is over, and its session goes on because of that.
fn wakes(report: Report) {
    book(|book| book.reports.push((millis(), report)));
    stands(&["s"], vec![]);
}

impl Scene {
    /// The session writes into the message of that name.
    async fn message(&mut self, name: &str, text: &str) {
        self.says(says("s", "agent_message_chunk", name, text)).await;
    }

    /// Something is said into the open prompt: its request and its words.
    async fn told_more(&mut self) -> (Value, String) {
        let v = self.hears().await.expect("it is not needed any more");
        assert_eq!((&v["method"], &v["params"]["sessionId"]), (&json!("_session/steering"), &json!("s")), "{v}");
        (v["id"].clone(), v["params"]["prompt"][0]["text"].as_str().unwrap().to_owned())
    }

    async fn answers(&mut self, request: Value, outcome: &str) {
        self.says(json!({"jsonrpc": "2.0", "id": request, "result": {"outcome": outcome}})).await;
    }
}

/// As OpenCode 2.6.7 tells it (from runs of the real one): that the command runs on is in what
/// came of its call, and that the session goes on by itself is in its records only.
#[tokio::test]
async fn opencode_stays_for_a_command_and_goes_on_when_it_is_over() {
    let over = scene(opencode(), |_| {}, async |it: &mut Scene| {
        it.given().await;
        stands(&["s"], vec![work("sh_1", "npm run build")]);
        it.says(json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s", "update": {"sessionUpdate": "tool_call", "toolCallId": "c1", "kind": "execute", "title": "shell", "status": "completed",
            "content": [{"type": "content", "content": {"type": "text", "text": "Command moved to the background (shell ID: sh_1)."}}], "rawOutput": {"metadata": {"status": "running", "shellID": "sh_1"}}}}})).await;
        it.message("m1", "It builds.").await;
        it.ends("end_turn").await;
        // The prompt is answered a moment before the session is at nothing.
        tokio::time::sleep(Duration::from_millis(400)).await;
        stands(&[], vec![work("sh_1", "npm run build")]);
        let told = it.told(AgentEvent::Rests).await;
        assert_eq!(told[2..], [text("It builds."), AgentEvent::Said, AgentEvent::Work(vec![work("sh_1", "npm run build")]), AgentEvent::Rests], "{told:?}");
        // The session gets a name meanwhile: that is no turn.
        it.says(json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s", "update": {"sessionUpdate": "session_info_update", "title": "The build"}}})).await;
        assert!(tokio::time::timeout(LOOK * 3, it.told.recv()).await.is_err(), "nothing happened");
        let ends = report(Kind::Command, "npm run build", Outcome::Failed, Some(2));
        wakes(ends.clone());
        let wake = AgentEvent::Wakes(vec![ends]);
        assert_eq!(it.told(wake.clone()).await, [AgentEvent::Work(vec![]), wake]);
        it.message("m2", "It does not build.").await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        it.message("m2", " Shall I look?").await;
        stands(&[], vec![]);
        assert_eq!(it.hears().await, None);
        assert!(it.next.send(say("still there?")).is_err(), "nobody listens, and the app is told");
    })
    .await;
    assert!(matches!(over.unheard, Ok(None)), "{:?}", over.unheard);
    assert_eq!((over.rest, over.tokens), (vec![text("It does not build."), text(" Shall I look?")], vec![Some((10, 1)), None]));
}

/// The session writes before its records were looked at, or its turn is over by then.
#[tokio::test]
async fn a_turn_of_opencodes_own_is_never_missed() {
    let over = scene(opencode(), |_| {}, async |it: &mut Scene| {
        it.given().await;
        stands(&[], vec![work("sh_1", "Serve"), work("sh_2", "Build")]);
        it.ends("end_turn").await;
        it.told(AgentEvent::Rests).await;
        stands(&["s"], vec![work("sh_1", "Serve")]);
        it.message("m2", "Built.").await;
        let left = AgentEvent::Work(vec![work("sh_1", "Serve")]);
        assert_eq!(it.told(text("Built.")).await, [left, AgentEvent::Wakes(vec![]), text("Built.")]);
        stands(&[], vec![work("sh_1", "Serve")]);
        assert_eq!(it.told(AgentEvent::Rests).await, [AgentEvent::Rests]);
        // It fails before it has a word for that, and is over at once.
        let ends = report(Kind::Command, "Serve", Outcome::Completed, Some(0));
        book(|book| {
            book.reports.push((millis(), ends.clone()));
            book.failed.push((millis(), "No credit left".into()));
        });
        stands(&[], vec![]);
        let failed = AgentEvent::Error("No credit left".into());
        assert_eq!(it.told(failed.clone()).await, [AgentEvent::Work(vec![]), AgentEvent::Wakes(vec![ends]), failed]);
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert!(matches!(over.unheard, Ok(None)) && over.rest.is_empty(), "{:?} {:?}", over.unheard, over.rest);
}

/// The agent has ended the command itself: it says nothing of that later on.
#[tokio::test]
async fn opencode_leaves_when_nothing_is_left_to_stay_for() {
    let over = scene(opencode(), |_| {}, async |it: &mut Scene| {
        it.given().await;
        stands(&[], vec![work("sh_1", "Serve")]);
        it.ends("end_turn").await;
        it.told(AgentEvent::Rests).await;
        stands(&[], vec![]);
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert!(matches!(over.unheard, Ok(None)), "{:?}", over.unheard);
    assert_eq!(over.rest, [AgentEvent::Work(vec![])]);
}

/// Its sub-agents work on when the turn is over, and ask for what they need.
#[tokio::test]
async fn opencodes_sub_agents_outlive_the_turn_and_hear_that_they_are_to_stop() {
    let helper = || Work { id: "k".into(), kind: Kind::Subagent, about: "Read the log".into(), call: Some("k".into()) };
    let over = scene(opencode(), |req| req.access = Access::Supervised, async |it: &mut Scene| {
        it.given().await;
        it.says(child("k", "running")).await;
        stands(&["k"], vec![helper()]);
        it.ends("end_turn").await;
        it.told(AgentEvent::Rests).await;
        // It asks in the name of the turn's session, which is no turn of that one.
        let mut asks = command_request();
        asks["toolCall"]["_meta"] = json!({"opencode/child-session": {"id": "k", "parentID": "s", "depth": 1, "title": "Read the log"}});
        it.says(json!({"jsonrpc": "2.0", "id": 77, "method": "session/request_permission", "params": asks})).await;
        assert!(matches!(it.told.recv().await, Some(AgentEvent::Ask(ask)) if ask.helper.as_deref() == Some("k")));
        // The user says something else meanwhile. It is asked on beside that.
        it.next.send(say("and the README?")).unwrap();
        assert_eq!(it.given().await, "and the README?");
        it.says(child("k", "running")).await;
        it.ends("end_turn").await;
        it.told(AgentEvent::Rests).await;
        it.answers.send(Answer { id: "t1".into(), decision: Decision::Cancel, answers: vec![] }).unwrap();
        assert_eq!(it.hears().await.unwrap()["result"], json!({"outcome": {"outcome": "cancelled"}}));
        let close = it.hears().await.unwrap();
        assert_eq!((&close["method"], &close["params"]["sessionId"]), (&json!("session/close"), &json!("k")));
        stands(&[], vec![]);
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert!(matches!(over.unheard, Ok(None)), "{:?}", over.unheard);
    assert_eq!(over.tokens, [Some((10, 1)), Some((10, 1)), None][..2]);
}

/// It reads that when it is done with the words that it writes, and answers in another message.
#[tokio::test]
async fn what_is_said_meanwhile_goes_into_opencodes_prompt() {
    let over = scene(opencode(), |_| {}, async |it: &mut Scene| {
        it.given().await;
        stands(&["s"], vec![]);
        it.message("m1", "The harbor").await;
        it.told(text("The harbor")).await;
        it.steers.send(say("shorter")).unwrap();
        let (request, said) = it.told_more().await;
        assert_eq!(said, "shorter");
        // One at a time, so that they keep their order.
        it.steers.send(say("and in French")).unwrap();
        it.message("m1", " is wide.").await;
        it.answers(request, "injected").await;
        let (request, said) = it.told_more().await;
        assert_eq!(said, "and in French");
        it.answers(request, "injected").await;
        it.message("m2", "Un port.").await;
        assert_eq!(it.told(text("\n\nUn port.")).await, [text(" is wide."), AgentEvent::Said, text("\n\nUn port.")]);
        // This one comes in the last moment: it goes on for that, though its prompt is answered.
        it.steers.send(say("thanks")).unwrap();
        let (request, _) = it.told_more().await;
        it.ends("end_turn").await;
        it.answers(request, "injected").await;
        it.message("m3", "De rien.").await;
        stands(&[], vec![]);
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert!(matches!(over.unheard, Ok(None)), "{:?}", over.unheard);
    assert_eq!((over.rest, over.tokens), (vec![AgentEvent::Said, AgentEvent::Said, text("\n\nDe rien.")], vec![Some((10, 1))]));
}

#[tokio::test]
async fn what_opencode_does_not_take_into_its_prompt_is_not_lost() {
    let over = scene(opencode(), |_| {}, async |it: &mut Scene| {
        it.given().await;
        // It has not begun yet. A moment later it has.
        it.steers.send(say("shorter")).unwrap();
        let (request, _) = it.told_more().await;
        it.answers(request, "promptRequired").await;
        let (request, said) = it.told_more().await;
        assert_eq!(said, "shorter");
        it.answers(request, "injected").await;
        // The prompt is over by its own account: this is the next one.
        it.steers.send(say("thanks")).unwrap();
        let (request, _) = it.told_more().await;
        it.answers(request, "promptRequired").await;
        it.ends("end_turn").await;
        assert_eq!(it.given().await, "thanks");
        it.message("m2", "Any time.").await;
        it.told(text("Any time.")).await;
        // A command stands alone, and so does what comes with another setting.
        it.steers.send(say("/review")).unwrap();
        it.cancelled().await;
        it.ends("cancelled").await;
        assert_eq!(it.given().await, "/review");
        it.message("m3", "Reviewed.").await;
        it.told(text("\n\nReviewed.")).await;
        let setting = Setting { model: Some("grok-5-fast".into()), effort: None, service_tier: None, access: Access::Full, plan: false };
        it.steers.send(Prompt { setting: Some(setting), ..say("again") }).unwrap();
        it.cancelled().await;
        it.ends("cancelled").await;
        assert_eq!(it.asked("session/set_model", json!({})).await["modelId"], "grok-5-fast", "its models go by their own names");
        assert_eq!(it.given().await, "again");
        it.message("m4", "And again.").await;
        it.told(text("\n\nAnd again.")).await;
        // It does not do that after all.
        it.steers.send(say("enough")).unwrap();
        let (request, _) = it.told_more().await;
        it.says(json!({"jsonrpc": "2.0", "id": request, "error": {"code": -32601, "message": "Method not found"}})).await;
        it.cancelled().await;
        it.ends("cancelled").await;
        assert_eq!(it.given().await, "enough");
        it.steers.send(say("really")).unwrap();
        it.cancelled().await;
        it.ends("cancelled").await;
        assert_eq!(it.given().await, "enough\n\nreally", "nothing had come of the one before");
        it.ends("end_turn").await;
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert!(matches!(over.unheard, Ok(None)), "{:?}", over.unheard);
}

/// It takes a prompt while it goes on by itself, and answers it when it is done with both.
#[tokio::test]
async fn opencode_hears_a_prompt_while_it_goes_on_by_itself() {
    let over = scene(opencode(), |_| {}, async |it: &mut Scene| {
        it.given().await;
        stands(&[], vec![work("sh_1", "Build")]);
        it.ends("end_turn").await;
        it.told(AgentEvent::Rests).await;
        let ends = report(Kind::Command, "Build", Outcome::Completed, Some(0));
        wakes(ends.clone());
        it.told(AgentEvent::Wakes(vec![ends])).await;
        it.message("m2", "It is").await;
        it.told(text("It is")).await;
        it.steers.send(say("what is 2+3?")).unwrap();
        assert_eq!(it.given().await, "what is 2+3?");
        it.message("m2", " built.").await;
        it.message("m3", "5").await;
        stands(&[], vec![]);
        it.ends("end_turn").await;
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert!(matches!(over.unheard, Ok(None)), "{:?}", over.unheard);
    assert_eq!((over.rest, over.tokens), (vec![text(" built."), AgentEvent::Said, text("\n\n5")], vec![Some((10, 1)), Some((10, 1))]));
}
