use super::*;
use crate::background::{Kind, Outcome};
use crate::catalog::Access;
use crate::marks::Point;
use crate::provider::{Answers, Gate, Prompts, test_request};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio::sync::mpsc::UnboundedReceiver;

fn request(access: Access, somebody_answers: bool) -> TurnRequest {
    test_request(crate::model::ProviderKind::Codex, access, somebody_answers)
}

/// A turn with an app-server that `says` something to each message it gets: what that got, how
/// the turn ended, and what the app was told.
async fn talk(req: &TurnRequest, mut says: impl FnMut(&Value) -> Vec<Value>) -> (Vec<Value>, Result<bool>, Vec<AgentEvent>) {
    let (ours, theirs) = tokio::io::duplex(1 << 16);
    let ((out, stdin), (tx, mut rx)) = (tokio::io::split(ours), tokio::sync::mpsc::unbounded_channel());
    let server = async {
        let (read, mut write) = tokio::io::split(theirs);
        let (mut lines, mut got) = (BufReader::new(read).lines(), vec![]);
        while let Some(line) = lines.next_line().await.unwrap() {
            let msg = serde_json::from_str(&line).unwrap();
            for said in says(&msg) {
                write.write_all(format!("{said}\n").as_bytes()).await.unwrap();
            }
            got.push(msg);
        }
        got
    };
    let app = async {
        let (held, input, mut turn, mut lines) = (Held::new(), Input::new(stdin), Turn::default(), BufReader::new(out).lines());
        Talk::new(req, &tx, &held, &input, &mut turn).run(&mut lines).await
    };
    let both = async { tokio::join!(server, app) };
    let (got, ended) = tokio::time::timeout(Duration::from_secs(30), both).await.expect("the talk came to an end");
    drop(tx);
    let mut told = vec![];
    while let Some(event) = rx.recv().await {
        told.push(event);
    }
    (got, ended, told)
}

/// What the app-server says to the requests that every turn begins with, and to the end of
/// one. The turns are called "u1", "u2" and so on.
fn usual(msg: &Value, turns: &mut u32) -> Vec<Value> {
    let answer = |result: Value| json!({"id": msg["id"], "result": result});
    match msg["method"].as_str() {
        Some("initialize") => vec![answer(json!({}))],
        Some("thread/start" | "thread/resume" | "thread/fork") => vec![answer(json!({"thread": {"id": "t"}, "model": "m"}))],
        Some("turn/start") => {
            *turns += 1;
            let turn = json!({"id": format!("u{turns}"), "status": "inProgress"});
            vec![answer(json!({"turn": turn})), json!({"method": "turn/started", "params": {"threadId": "t", "turn": turn}})]
        }
        _ => vec![],
    }
}

fn over(turn: u32, status: &str) -> Value {
    json!({"method": "turn/completed", "params": {"threadId": "t", "turn": {"id": format!("u{turn}"), "status": status}}})
}

fn says(text: &str, item: &str) -> [Value; 2] {
    [
        json!({"method": "item/agentMessage/delta", "params": {"threadId": "t", "itemId": item, "delta": text}}),
        json!({"method": "item/completed", "params": {"threadId": "t", "item": {"type": "agentMessage", "id": item, "text": text}}}),
    ]
}

/// The requests of a talk after its first three messages, with the words that went along.
fn asked(got: &[Value]) -> Vec<(&str, String)> {
    let words = |msg: &Value| msg["params"]["input"].as_array().into_iter().flatten().filter_map(|part| part["text"].as_str()).collect::<Vec<_>>().join(" + ");
    got[3..].iter().map(|msg| (msg["method"].as_str().unwrap_or("answer"), words(msg))).collect()
}

/// A request of a thread that goes on, and the end the user speaks at.
fn spoken_to() -> (TurnRequest, UnboundedSender<Prompt>) {
    let (tx, steers) = Prompts::channel();
    (TurnRequest { session_id: Some("t".into()), effort: Some("high".into()), steers: Some(steers), ..request(Access::Full, true) }, tx)
}

fn steer(words: &str) -> Prompt {
    Prompt { text: words.into(), ..Default::default() }
}

#[tokio::test]
async fn a_turn_that_runs_hears_what_the_user_says() {
    let (req, tx) = spoken_to();
    let mut turns = 0;
    let (got, ended, told) = talk(&req, |msg| {
        let mut out = usual(msg, &mut turns);
        match msg["method"].as_str() {
            Some("turn/start") => {
                out.extend(says("On it.", "m1"));
                tx.send(steer("in main.rs")).unwrap();
            }
            Some("turn/steer") => {
                assert_eq!(msg["params"]["expectedTurnId"], "u1");
                out.push(json!({"id": msg["id"], "result": {"turnId": "u1"}}));
                out.extend(says("In main.rs, then.", "m2"));
                out.push(over(1, "completed"));
            }
            _ => {}
        }
        out
    })
    .await;
    ended.unwrap();
    assert_eq!(asked(&got), [("turn/start", "hi".to_owned()), ("turn/steer", "in main.rs".to_owned())]);
    // Whatever came first, nothing goes between the two that the app would show.
    let words: String = told.iter().filter_map(|e| if let AgentEvent::Text(text) = e { Some(text.trim()) } else { None }).collect();
    assert_eq!(words, "On it.In main.rs, then.");
    assert!(tx.send(steer("hello?")).is_err(), "nobody listens any more");
}

#[tokio::test]
async fn what_comes_too_late_for_a_turn_gets_the_next() {
    let (req, tx) = spoken_to();
    let mut turns = 0;
    let (got, ended, told) = talk(&req, |msg| {
        let mut out = usual(msg, &mut turns);
        match msg["method"].as_str() {
            Some("turn/start") => {
                out.push(over(turns, "completed"));
                if turns == 1 {
                    tx.send(steer("one more")).unwrap();
                }
            }
            Some("turn/steer") => out.push(json!({"id": msg["id"], "error": {"code": -32600, "message": "no active turn to steer"}})),
            _ => {}
        }
        out
    })
    .await;
    ended.unwrap();
    // It may have been on its way when the turn ended.
    let asked: Vec<_> = asked(&got).into_iter().filter(|(method, _)| *method == "turn/start").collect();
    assert_eq!(asked, [("turn/start", "hi".to_owned()), ("turn/start", "one more".to_owned())]);
    assert_eq!(got.last().unwrap()["params"]["effort"], "high", "it runs as the first one did");
    assert!(!told.iter().any(|e| matches!(e, AgentEvent::Error(_))));
}

#[tokio::test]
async fn a_turn_that_takes_nothing_in_is_stopped_and_the_next_does() {
    let (req, tx) = spoken_to();
    let mut turns = 0;
    let (got, ended, _) = talk(&req, |msg| {
        let mut out = usual(msg, &mut turns);
        match msg["method"].as_str() {
            Some("turn/start") if turns == 1 => tx.send(steer("not that")).unwrap(),
            Some("turn/start") => out.push(over(2, "completed")),
            Some("turn/steer") => out.push(json!({"id": msg["id"], "error": {"code": -32600, "message": "cannot steer a review turn"}})),
            Some("turn/interrupt") => {
                assert_eq!(msg["params"], json!({"threadId": "t", "turnId": "u1"}));
                out.extend([json!({"id": msg["id"], "result": {}}), over(1, "interrupted")]);
            }
            _ => {}
        }
        out
    })
    .await;
    ended.unwrap();
    let words = |s: &str| s.to_owned();
    assert_eq!(asked(&got), [("turn/start", words("hi")), ("turn/steer", words("not that")), ("turn/interrupt", words("")), ("turn/start", words("not that"))]);
}

#[tokio::test]
async fn a_turn_that_fails_is_the_last() {
    let (req, tx) = spoken_to();
    let mut turns = 0;
    let (got, ended, told) = talk(&req, |msg| {
        let mut out = usual(msg, &mut turns);
        if msg["method"] == "turn/start" {
            let mut end = over(1, "failed");
            end["params"]["turn"]["error"] = json!({"message": "You've hit your usage limit."});
            out.push(end);
            tx.send(steer("go on")).unwrap();
        }
        out
    })
    .await;
    ended.unwrap();
    assert_eq!(asked(&got).iter().filter(|(method, _)| *method == "turn/start").count(), 1);
    assert_eq!(told.iter().filter(|e| matches!(e, AgentEvent::Error(_))).count(), 1);
}

/// What a request opens its thread with, after the greeting, and what the turn is asked then.
/// `refused`: what the app-server says to the first, if it says no.
async fn opened(req: &TurnRequest, refused: Option<&str>) -> (Vec<(String, Value)>, Result<bool>, Vec<AgentEvent>) {
    let (mut turns, mut refused) = (0, refused);
    let (got, ended, told) = talk(req, |msg| {
        let method = msg["method"].as_str().unwrap_or_default();
        if let Some(why) = refused.take_if(|_| method.starts_with("thread/")) {
            return vec![json!({"id": msg["id"], "error": {"code": -32600, "message": why}})];
        }
        let mut out = usual(msg, &mut turns);
        match method {
            "turn/start" => out.push(over(1, "completed")),
            "thread/unarchive" => out.push(json!({"id": msg["id"], "result": {"thread": {"id": msg["params"]["threadId"]}}})),
            _ => {}
        }
        out
    })
    .await;
    let named = |p: &Value| json!([p["threadId"], p["lastTurnId"], p["input"][0]["text"]]);
    (got[2..].iter().map(|msg| (msg["method"].as_str().unwrap().to_owned(), named(&msg["params"]))).collect(), ended, told)
}

#[tokio::test]
async fn codex_keeps_nothing_of_a_question_on_the_side() {
    for (once, kept) in [(Once::No, true), (Once::Looks, false), (Once::Words, false)] {
        let mut turns = 0;
        let req = TurnRequest { once, ..request(Access::Supervised, false) };
        let (got, ended, _) = talk(&req, |msg| {
            let mut out = usual(msg, &mut turns);
            if msg["method"] == "turn/start" {
                out.push(over(1, "completed"));
            }
            out
        })
        .await;
        ended.unwrap();
        let start = got.iter().find(|msg| msg["method"] == "thread/start").unwrap();
        assert_eq!(start["params"]["ephemeral"] != true, kept, "{once:?}");
    }
}

#[tokio::test]
async fn a_turn_goes_on_from_an_earlier_one_in_a_copy_of_the_thread() {
    let from = Point { session: "s".into(), last: "s3".into() };
    let req = TurnRequest { from: Some(from), session_id: Some("s".into()), anew: Some("The talk so far. hi".into()), ..request(Access::Full, true) };
    let (asked, ended, told) = opened(&req, None).await;
    ended.unwrap();
    assert_eq!(asked, [("thread/fork".to_owned(), json!(["s", "s3", null])), ("turn/start".to_owned(), json!(["t", null, "hi"]))]);
    assert!(told.contains(&AgentEvent::Session("t".into())) && told.contains(&AgentEvent::Mark(Point { session: "t".into(), last: "u1".into() })));
    // Whatever is in the way, a new one can be told.
    let (asked, ended, _) = opened(&req, Some("turn s3 is not part of the thread")).await;
    ended.unwrap();
    assert_eq!(asked[1..], [("thread/start".to_owned(), json!([null, null, null])), ("turn/start".to_owned(), json!(["t", null, "The talk so far. hi"]))]);
}

#[tokio::test]
async fn a_thread_that_is_gone_or_put_away_is_no_end_of_the_talk() {
    let req = TurnRequest { session_id: Some("s".into()), anew: Some("The talk so far. hi".into()), ..request(Access::Full, true) };
    let resumed = || ("thread/resume".to_owned(), json!(["s", null, null]));
    let goes_on = || ("turn/start".to_owned(), json!(["t", null, "hi"]));
    assert_eq!(opened(&req, None).await.0, [resumed(), goes_on()]);
    let (asked, ended, told) = opened(&req, Some("no rollout found for thread id s")).await;
    ended.unwrap();
    assert_eq!(asked, [resumed(), ("thread/start".to_owned(), json!([null, null, null])), ("turn/start".to_owned(), json!(["t", null, "The talk so far. hi"]))]);
    assert!(!told.iter().any(|e| matches!(e, AgentEvent::Error(_))));
    // Put away in Codex, it is taken out again.
    let (asked, ended, _) = opened(&req, Some("session s is archived. Run `codex unarchive s` first.")).await;
    ended.unwrap();
    assert_eq!(asked, [resumed(), ("thread/unarchive".to_owned(), json!(["s", null, null])), resumed(), goes_on()]);
    // Anything else the user has to know, and so when there is no talk to tell.
    let (asked, ended, _) = opened(&req, Some("the model is not available")).await;
    assert_eq!((asked, ended.unwrap_err().to_string()), (vec![resumed()], "codex: the model is not available".to_owned()));
    assert!(opened(&TurnRequest { anew: None, ..req }, Some("no rollout found for thread id s")).await.1.is_err());
}

/// Both ends of a talk: a stand-in for Codex, and the app.
struct Scene {
    hears: Lines<BufReader<DuplexStream>>,
    says: DuplexStream,
    told: UnboundedReceiver<AgentEvent>,
    steers: UnboundedSender<Prompt>,
    next: UnboundedSender<Prompt>,
    /// So many turns were begun. They are called "u1", "u2" and so on.
    turns: u32,
}

impl Scene {
    /// The next message Codex is given. `None`: its input was closed.
    async fn hears(&mut self) -> Option<Value> {
        let line = tokio::time::timeout(Duration::from_secs(10), self.hears.next_line()).await.expect("nothing was said to it").unwrap()?;
        Some(serde_json::from_str(&line).unwrap())
    }

    /// The next request, which is `method`: what it is about.
    async fn asked(&mut self, method: &str) -> Value {
        let v = self.hears().await.expect("its input was closed");
        assert_eq!(v["method"], method, "{v}");
        self.says(json!({"id": v["id"], "result": {}})).await;
        v["params"].clone()
    }

    async fn says(&mut self, v: Value) {
        self.says.write_all(format!("{v}\n").as_bytes()).await.unwrap();
    }

    /// It tells something of `thread`.
    async fn news(&mut self, thread: &str, method: &str, mut p: Value) {
        p["threadId"] = thread.into();
        self.says(json!({"method": method, "params": p})).await;
    }

    /// A turn begins, asked for or not.
    async fn begins(&mut self) {
        self.turns += 1;
        self.news("t", "turn/started", json!({"turn": {"id": format!("u{}", self.turns)}})).await;
    }

    /// It is asked for a turn, which begins: the words for that, and all it was asked with.
    async fn turn(&mut self) -> (String, Value) {
        let mut p = self.asked("turn/start").await;
        self.begins().await;
        let words = p["input"].as_array().unwrap().iter().map(|part| part["text"].as_str().unwrap()).collect::<Vec<_>>().join(" + ");
        p.as_object_mut().unwrap().remove("input");
        (words, p)
    }

    async fn ends(&mut self, status: &str) {
        self.news("t", "turn/completed", json!({"turn": {"id": format!("u{}", self.turns), "status": status, "error": {"message": "out of room"}}})).await;
    }

    async fn runs(&mut self, id: &str, line: &str) {
        self.news("t", "item/started", json!({"item": {"type": "commandExecution", "id": id, "processId": format!("p-{id}"), "command": line}})).await;
    }

    /// The command `id` ends.
    async fn over(&mut self, id: &str, line: &str, code: i64) {
        self.news("t", "item/completed", json!({"item": {"type": "commandExecution", "id": id, "command": line, "exitCode": code, "aggregatedOutput": "done\n"}})).await;
    }

    /// What the app is told until `last` comes, that included, but for what every turn tells.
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
    !matches!(event, AgentEvent::Session(_) | AgentEvent::Mark(_) | AgentEvent::Cost { .. } | AgentEvent::Said)
}

fn running(id: &str, about: &str) -> Work {
    Work { id: format!("p-{id}"), kind: Kind::Command, about: about.into(), call: None }
}

fn ended(about: &str, outcome: Outcome, code: i64) -> Report {
    Report { kind: Kind::Command, about: about.into(), outcome, code: Some(code) }
}

/// Talks with the stand-in that `play` is, from the prompt "hi" until it is not needed any
/// more. Gives how that ended, and what the app was told after the last it asked for.
async fn scene(set: impl FnOnce(&mut TurnRequest), play: impl AsyncFnOnce(&mut Scene)) -> (Result<bool>, Vec<AgentEvent>) {
    let ((steers, steered), (next, prompts)) = (Prompts::channel(), Prompts::channel());
    let mut req = TurnRequest { steers: Some(steered), next: Some(prompts), ..request(Access::Full, true) };
    set(&mut req);
    let ((to, hears), (says, from)) = (tokio::io::duplex(1 << 16), tokio::io::duplex(1 << 16));
    let (tx, told) = tokio::sync::mpsc::unbounded_channel();
    let mut it = Scene { hears: BufReader::new(hears).lines(), says, told, steers, next, turns: 0 };
    let app = async {
        let (held, input, mut turn, mut lines) = (Held::new(), Input::new(to), Turn::default(), BufReader::new(from).lines());
        let mut talk = Talk::new(&req, &tx, &held, &input, &mut turn);
        talk.lull = Duration::from_millis(300);
        talk.run(&mut lines).await
    };
    let codex = async move {
        it.asked("initialize").await;
        it.hears().await.unwrap();
        it.hears().await.unwrap();
        it.says(json!({"id": 2, "result": {"thread": {"id": "t"}, "model": "gpt"}})).await;
        play(&mut it).await;
        it.told
    };
    let (ended, mut told) = tokio::join!(app, codex);
    (ended, std::iter::from_fn(|| told.try_recv().ok()).filter(telling).collect())
}

#[tokio::test]
async fn the_program_stays_for_a_command_and_codex_hears_how_it_ended() {
    let (left, rest) = scene(|_| {}, async |it: &mut Scene| {
        let first = it.turn().await;
        assert_eq!(first, ("hi".to_owned(), json!({"threadId": "t", "summary": "detailed", "effort": "medium"})));
        it.runs("c1", "npm run dev").await;
        it.runs("c2", "npm run build").await;
        it.ends("completed").await;
        let told = it.told(AgentEvent::Rests).await;
        assert!(told.ends_with(&[AgentEvent::Work(vec![running("c1", "npm run dev"), running("c2", "npm run build")]), AgentEvent::Rests]), "{told:?}");
        // One ends: Codex is told, in a turn like any other.
        it.over("c2", "npm run build", 0).await;
        let told = it.told(AgentEvent::Wakes(vec![ended("npm run build", Outcome::Completed, 0)])).await;
        assert!(matches!(&told[..], [AgentEvent::ToolResult { id, .. }, AgentEvent::Work(work), _] if id == "c2" && work.len() == 1), "{told:?}");
        assert_eq!(it.turn().await, ("Background command completed (exit 0): npm run build\n\nOutput tail:\ndone".to_owned(), first.1));
        it.ends("completed").await;
        assert_eq!(it.told(AgentEvent::Rests).await, [AgentEvent::Rests], "the other one goes on");
        // The next prompt goes to the same program. What ends while it is at that is told after it.
        it.next.send(steer("and now?")).unwrap();
        assert_eq!(it.turn().await.0, "and now?");
        it.over("c1", "npm run dev", 1).await;
        it.ends("completed").await;
        let told = it.told(AgentEvent::Wakes(vec![ended("npm run dev", Outcome::Failed, 1)])).await;
        assert!(matches!(&told[..], [AgentEvent::ToolResult { .. }, AgentEvent::Work(work), AgentEvent::Rests, _] if work.is_empty()), "{told:?}");
        assert!(it.turn().await.0.starts_with("Background command completed (exit 1): npm run dev"));
        it.ends("completed").await;
        // There is nothing left to stay for.
        assert_eq!(it.hears().await, None);
        assert!(it.next.send(steer("still there?")).is_err() && it.steers.send(steer("hello?")).is_err(), "nobody listens, and the app is told");
    })
    .await;
    assert!(left.unwrap() && rest.is_empty(), "{rest:?}");
}

#[tokio::test]
async fn a_turn_that_nobody_goes_on_with_ends_its_commands_with_it() {
    let (left, rest) = scene(|req| req.next = None, async |it: &mut Scene| {
        it.turn().await;
        it.runs("c1", "npm run dev").await;
        it.ends("completed").await;
        assert_eq!(it.hears().await, None);
    })
    .await;
    assert!(left.unwrap() && !rest.contains(&AgentEvent::Rests), "{rest:?}");
}

#[tokio::test]
async fn a_prompt_that_is_held_goes_ahead_of_everything() {
    let (key, gate) = Gate::closed();
    let (left, _) = scene(|_| {}, async |it: &mut Scene| {
        it.turn().await;
        it.runs("c1", "npm run build").await;
        it.ends("completed").await;
        it.told(AgentEvent::Rests).await;
        it.next.send(Prompt { hold: Some(gate), ..steer("fix the tests") }).unwrap();
        it.steers.send(steer("all of them")).unwrap();
        it.over("c1", "npm run build", 0).await;
        assert_eq!(it.told(AgentEvent::Work(vec![])).await.len(), 2);
        key.open();
        assert_eq!(it.turn().await.0, "fix the tests");
        assert_eq!(it.asked("turn/steer").await["input"][0]["text"], "all of them");
        // Its program does not rest between the two, as far as the app is concerned.
        it.ends("completed").await;
        let report = ended("npm run build", Outcome::Completed, 0);
        assert_eq!(it.told(AgentEvent::Wakes(vec![report.clone()])).await, [AgentEvent::Rests, AgentEvent::Wakes(vec![report])]);
        it.turn().await;
        it.ends("completed").await;
    })
    .await;
    assert!(left.unwrap());
}

#[tokio::test]
async fn what_was_said_just_as_the_turn_ended_is_heard() {
    let (left, _) = scene(|_| {}, async |it: &mut Scene| {
        it.turn().await;
        it.runs("c1", "npm run dev").await;
        it.ends("completed").await;
        it.told(AgentEvent::Rests).await;
        it.steers.send(steer("the door too")).unwrap();
        it.told(AgentEvent::Wakes(vec![])).await;
        assert_eq!(it.turn().await.0, "the door too");
        it.ends("completed").await;
        it.told(AgentEvent::Rests).await;
        // Making room is a request of its own.
        it.next.send(steer("/compact")).unwrap();
        assert_eq!(it.asked("thread/compact/start").await, json!({"threadId": "t"}));
        it.begins().await;
        it.ends("completed").await;
        it.told(AgentEvent::Rests).await;
    })
    .await;
    assert!(!left.unwrap(), "it ended while something went on");
}

#[tokio::test]
async fn a_prompt_can_bring_another_setting() {
    let plain = Setting { model: Some("mini".into()), effort: Some("default".into()), service_tier: Some("default".into()), access: Access::Full, plan: false };
    let mode = |mode: &str, effort: Value| json!({"mode": mode, "settings": {"model": "mini", "reasoning_effort": effort, "developer_instructions": null}});
    let (left, _) = scene(|req| req.effort = Some("high".into()), async |it: &mut Scene| {
        assert_eq!(it.turn().await.1["effort"], "high");
        it.runs("c1", "npm run dev").await;
        it.ends("completed").await;
        it.told(AgentEvent::Rests).await;
        // Another model, and its usual level. Of the access nothing is said.
        it.next.send(Prompt { setting: Some(plain.clone()), ..steer("go on") }).unwrap();
        let (words, asked) = it.turn().await;
        assert_eq!((words.as_str(), asked), ("go on", json!({"threadId": "t", "summary": "detailed", "serviceTier": "default", "model": "mini", "collaborationMode": mode("default", Value::Null)})));
        // The turn that runs is stopped for one that brings another, and that keeps it.
        it.steers.send(Prompt { setting: Some(Setting { access: Access::Supervised, effort: Some("low".into()), plan: true, ..plain.clone() }), ..steer("look first") }).unwrap();
        assert_eq!(it.asked("turn/interrupt").await, json!({"threadId": "t", "turnId": "u2"}));
        it.ends("interrupted").await;
        let (words, asked) = it.turn().await;
        assert_eq!(words, "look first");
        assert_eq!(asked["collaborationMode"], mode("plan", json!("low")));
        assert_eq!(json!([asked["effort"], asked["approvalPolicy"], asked["approvalsReviewer"], asked["sandboxPolicy"]]), json!(["low", "untrusted", "user", {"type": "readOnly"}]));
        it.ends("completed").await;
        it.told(AgentEvent::Rests).await;
        it.next.send(steer("and then?")).unwrap();
        assert_eq!(it.turn().await.1, asked);
    })
    .await;
    assert!(!left.unwrap());
}

#[tokio::test]
async fn what_a_failed_turn_ran_ends_and_what_ran_before_goes_on() {
    let (left, _) = scene(|_| {}, async |it: &mut Scene| {
        it.turn().await;
        it.runs("c1", "npm run dev").await;
        it.ends("completed").await;
        it.told(AgentEvent::Rests).await;
        it.next.send(steer("test it")).unwrap();
        it.turn().await;
        it.runs("c2", "npm test").await;
        it.steers.send(steer("quickly")).unwrap();
        it.asked("turn/steer").await;
        it.ends("failed").await;
        assert!(it.told(AgentEvent::Rests).await.ends_with(&[AgentEvent::Error("out of room".into()), AgentEvent::Rests]));
        assert_eq!(it.asked("thread/backgroundTerminals/terminate").await, json!({"threadId": "t", "processId": "p-c2"}));
        it.over("c2", "npm test", -1).await;
        it.next.send(steer("again")).unwrap();
        assert_eq!(it.turn().await.0, "again", "that c2 ended is no news");
        // A turn that Codex refuses is one that failed.
        it.ends("completed").await;
        it.told(AgentEvent::Rests).await;
        it.next.send(steer("and again")).unwrap();
        let asked = it.hears().await.unwrap();
        it.says(json!({"id": asked["id"], "error": {"code": -32600, "message": "the model is not available"}})).await;
        assert_eq!(it.told(AgentEvent::Rests).await, [AgentEvent::Error("codex: the model is not available".into()), AgentEvent::Rests]);
    })
    .await;
    assert!(!left.unwrap());
}

#[tokio::test]
async fn a_helper_that_outlives_the_turn_is_no_reason_for_another() {
    let starts = json!({"item": {"type": "subAgentActivity", "id": "a1", "kind": "started", "agentThreadId": "A", "agentPath": "/root/read_the_log"}});
    let helper = || Work { id: "A".into(), kind: Kind::Subagent, about: "Read the log".into(), call: Some("a1".into()) };
    let asks = json!({"id": 70, "method": "item/commandExecution/requestApproval", "params": {"threadId": "A", "turnId": "h", "itemId": "c", "command": "rm log"}});
    for (goes_on, alone) in [(true, false), (false, false), (true, true), (false, true)] {
        let play = async |it: &mut Scene| {
            it.turn().await;
            it.news("t", "item/started", starts.clone()).await;
            it.news("A", "turn/started", json!({"turn": {"id": "h"}})).await;
            it.says(asks.clone()).await;
            it.ends("completed").await;
            if !alone {
                let told = it.told(AgentEvent::Rests).await;
                assert!(told.contains(&AgentEvent::Work(vec![helper()])) && told.iter().any(|e| matches!(e, AgentEvent::Ask(_))), "{told:?}");
                assert!(!told.iter().any(|e| matches!(e, AgentEvent::AskGone(_))), "it still waits for the answer");
            }
            it.news("A", "turn/completed", json!({"turn": {"id": "h", "status": "completed"}})).await;
            let told = it.told(AgentEvent::Work(vec![])).await;
            assert!(told.iter().any(|e| matches!(e, AgentEvent::AskGone(_))), "{told:?}");
            if goes_on {
                // Codex heard of it, and has something to say.
                it.begins().await;
                it.runs("c1", "wc log").await;
                it.over("c1", "wc log", 0).await;
                it.ends("completed").await;
            }
            assert_eq!(it.hears().await, None);
        };
        let set = |req: &mut TurnRequest| {
            (req.access, req.answers) = (Access::Supervised, Some(Answers::channel().1));
            if alone {
                req.next = None;
            }
        };
        let (left, rest) = scene(set, play).await;
        assert!(left.unwrap(), "{goes_on} {alone}");
        let report = Report { kind: Kind::Subagent, about: "Read the log".into(), outcome: Outcome::Completed, code: None };
        let wakes: Vec<_> = rest.into_iter().filter(|e| matches!(e, AgentEvent::Wakes(_) | AgentEvent::Rests)).collect();
        assert_eq!(wakes, if goes_on && !alone { vec![AgentEvent::Wakes(vec![report])] } else { vec![] });
    }
}

#[tokio::test]
async fn a_program_that_ends_in_the_middle_of_a_turn_did_not_leave() {
    let (left, _) = scene(|_| {}, async |it: &mut Scene| {
        it.turn().await;
    })
    .await;
    assert!(!left.unwrap());
}
