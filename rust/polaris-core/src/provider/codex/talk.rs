//! The talk with the app-server that a turn takes.

use super::asks::{Pending, ask_of, at_once, ours, reply};
use super::steer::{Aside, input};
use super::turn::{GOES_ON, Turn};
use super::{approval, hello, mode};
use crate::provider::{AgentEvent, Answer, Decision, TurnRequest, next_answer, next_steer, session_gone};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::HashMap;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc::UnboundedSender;
use tokio::time::{Instant, sleep_until};

pub(super) struct Talk<'a, W> {
    req: &'a TurnRequest,
    tx: &'a UnboundedSender<AgentEvent>,
    stdin: W,
    turn: Turn,
    /// What Codex asked and still waits for, by the name the app knows the request under.
    asked: HashMap<String, Pending>,
    /// What the user said to the turn.
    aside: Aside,
    /// What the turn was asked for with. What comes too late for it gets one of the same kind.
    start: Value,
    /// The thread that it was to go on with is gone: it goes to a new one.
    anew: bool,
    /// That thread was put away, and was asked for again.
    unarchived: bool,
}

/// The requests of ours that something hangs on, by name. The turn itself is 3, and what the user
/// says to it is named from 10 on (`steer.rs`).
const HELLO: u64 = 1;
const THREAD: u64 = 2;
const UNARCHIVE: u64 = 4;

impl<'a, W: AsyncWrite + Unpin> Talk<'a, W> {
    pub(super) fn new(req: &'a TurnRequest, tx: &'a UnboundedSender<AgentEvent>, stdin: W) -> Self {
        Talk { req, tx, stdin, turn: Turn::default(), asked: HashMap::new(), aside: Aside::default(), start: json!({}), anew: false, unarchived: false }
    }

    async fn send(&mut self, v: Value) -> Result<()> {
        let mut s = v.to_string();
        s.push('\n');
        self.stdin.write_all(s.as_bytes()).await?;
        Ok(self.stdin.flush().await?)
    }

    fn tell(&self, event: AgentEvent) {
        let _ = self.tx.send(event);
    }

    /// Goes on until the turn is over, and all that was said to it is heard.
    pub(super) async fn run(mut self, stdout: impl AsyncBufRead + Unpin) -> Result<()> {
        let req = self.req;
        let mut lines = stdout.lines();
        self.send(hello()).await?;
        let (mut answering, mut hearing) = (req.two_way(), true);
        // The turn is over, and nothing comes any more after this.
        let mut leave: Option<Instant> = None;
        loop {
            tokio::select! {
                line = lines.next_line() => {
                    let Some(line) = line? else { break };
                    if let Ok(msg) = serde_json::from_str::<Value>(&line) {
                        self.hear(&msg).await?;
                    }
                }
                answer = next_answer(req), if answering => match answer {
                    Some(answer) => self.answer(answer).await?,
                    // Nobody is left to answer: what is asked from now on stays open.
                    None => answering = false,
                },
                said = next_steer(req), if hearing => match said {
                    Some(said) => {
                        // What Codex says next is a reply to it, and stands apart.
                        self.turn.writing = None;
                        self.aside.say(said);
                    }
                    None => hearing = false,
                },
                () = sleep_until(leave.unwrap_or_else(Instant::now)), if leave.is_some() => {
                    if self.turn.failed || !self.aside.last_words(req.steers.as_ref()) {
                        break;
                    }
                }
            }
            // One that failed would fail again.
            if !self.turn.failed {
                for request in self.aside.requests(&self.turn.own, self.turn.stage(), &self.start) {
                    if request["method"] == "turn/start" {
                        self.turn.begins();
                    }
                    self.send(request).await?;
                }
            }
            leave = self.turn.left().map(|wait| {
                let wait = if self.aside.unsure() && !self.turn.failed { wait.max(GOES_ON) } else { wait };
                let at = Instant::now() + wait;
                leave.map_or(at, |was| was.min(at))
            });
        }
        if self.turn.over && !self.turn.failed {
            // Codex reports no price here; the turn is still counted under its model.
            for (model, input_tokens, output_tokens) in self.turn.spent(req.model.as_deref().unwrap_or("codex")) {
                self.tell(AgentEvent::Cost { model, cost_usd: 0.0, input_tokens, output_tokens });
            }
        }
        // With the turn over nothing waits for an answer any more.
        for id in std::mem::take(&mut self.asked).into_keys() {
            self.tell(AgentEvent::AskGone(id));
        }
        Ok(())
    }

    /// The user answered something that Codex asked.
    async fn answer(&mut self, answer: Answer) -> Result<()> {
        let Some(pending) = self.asked.remove(&answer.id) else { return Ok(()) };
        self.send(json!({"id": pending.rpc, "result": reply(&pending.kind, &answer)})).await?;
        if answer.decision == Decision::ApproveForSession && !pending.rules.is_empty() {
            self.tell(AgentEvent::Allowed(pending.rules));
        }
        self.tell(AgentEvent::AskGone(answer.id));
        Ok(())
    }

    /// One message of the app-server's.
    async fn hear(&mut self, msg: &Value) -> Result<()> {
        if let (Some(method), Some(rpc)) = (msg["method"].as_str(), msg.get("id")) {
            return self.requested(method, rpc, &msg["params"]).await;
        }
        let (name, error) = (msg["id"].as_u64(), msg.get("error"));
        if name.is_some_and(|name| self.aside.answered(name, error.is_some())) {
            return Ok(());
        }
        if let Some(err) = error {
            let why = err["message"].as_str().unwrap_or("request failed");
            if name == Some(THREAD) && self.other_way(why).await? {
                return Ok(());
            }
            bail!("codex: {why}");
        }
        match name {
            Some(HELLO) => {
                self.send(json!({"method":"initialized"})).await?;
                return self.open().await;
            }
            Some(UNARCHIVE) => return self.open().await,
            Some(THREAD) => return self.begin(&msg["result"]).await,
            _ => {}
        }
        let (Some(method), p) = (msg["method"].as_str(), &msg["params"]) else { return Ok(()) };
        // A request was settled without us: it timed out, or the turn was stopped.
        if method == "serverRequest/resolved" {
            let gone: Vec<String> = self.asked.iter().filter(|(_, pending)| pending.rpc == p["requestId"]).map(|(id, _)| id.clone()).collect();
            for id in gone {
                self.asked.remove(&id);
                self.tell(AgentEvent::AskGone(id));
            }
        }
        for event in self.turn.told(method, p) {
            self.tell(event);
        }
        Ok(())
    }

    /// A request from the server: for leave to act, or with questions. Anything else is refused
    /// instead of left hanging.
    async fn requested(&mut self, method: &str, rpc: &Value, p: &Value) -> Result<()> {
        if let Some(answer) = at_once(method, p) {
            return self.send(json!({"id": rpc, "result": answer})).await;
        }
        let Some((mut ask, kind, rules)) = ask_of(method, rpc, p, &self.turn.files) else {
            return self.send(json!({"id": rpc, "error": {"code": -32601, "message": "not supported"}})).await;
        };
        ask.helper = self.turn.helper(p);
        if let Some(decision) = ours(self.req, ask.kind, &rules) {
            let answer = Answer { id: ask.id, decision, answers: vec![] };
            return self.send(json!({"id": rpc, "result": reply(&kind, &answer)})).await;
        }
        self.asked.insert(ask.id.clone(), Pending { rpc: rpc.clone(), kind, rules });
        self.tell(AgentEvent::Ask(ask));
        Ok(())
    }

    /// The thread could not be had. `true`: it is tried another way.
    async fn other_way(&mut self, why: &str) -> Result<bool> {
        let req = self.req;
        // Put away in Codex itself: it is taken out again, as the Electron app does it.
        let thread = req.from.as_ref().map(|from| &from.session).or(req.session_id.as_ref());
        if let Some(thread) = thread.filter(|_| !self.unarchived && (why.contains("is archived") || why.contains("codex unarchive"))) {
            self.unarchived = true;
            self.send(json!({"id":UNARCHIVE,"method":"thread/unarchive","params":{"threadId":thread}})).await?;
            return Ok(true);
        }
        // It is gone, or has no such turn: a new one is told the talk.
        self.anew = !self.anew && req.anew.is_some() && (req.from.is_some() || session_gone(why));
        if self.anew {
            self.open().await?;
        }
        Ok(self.anew)
    }

    /// The server is there: a thread of Codex's begins, or goes on.
    async fn open(&mut self) -> Result<()> {
        let req = self.req;
        // Codex's own sandbox cannot nest inside ours, so inside bubblewrap it runs
        // unrestricted; outside, it keeps its workspace-write sandbox.
        let sandbox_mode = req.access.codex_sandbox(req.sandbox);
        let (policy, reviewer) = approval(req);
        // The reviewer is named even where it is the user: a thread that is taken up
        // again would keep the one it had. The list of steps is a tool that Codex has
        // had to be asked for since 0.152.
        let mut params = json!({
            "cwd": req.project_dir.to_string_lossy(), "sandbox": sandbox_mode, "approvalPolicy": policy, "approvalsReviewer": reviewer,
            "config": {"tools.update_plan.enabled": true},
        });
        if let Some(m) = &req.model {
            params["model"] = json!(m);
        }
        let method = match (&req.from, &req.session_id) {
            _ if self.anew => "thread/start",
            (Some(from), _) => {
                (params["threadId"], params["lastTurnId"]) = (json!(from.session), json!(from.last));
                "thread/fork"
            }
            (None, Some(id)) => {
                params["threadId"] = json!(id);
                "thread/resume"
            }
            (None, None) => "thread/start",
        };
        // Its turns are here already.
        if params.get("threadId").is_some() {
            params["excludeTurns"] = json!(true);
        }
        self.send(json!({"id":THREAD,"method":method,"params":params})).await
    }

    /// The thread is there: its turn begins.
    async fn begin(&mut self, thread: &Value) -> Result<()> {
        let req = self.req;
        let id = thread["thread"]["id"].as_str().context("codex returned no thread id")?;
        self.tell(AgentEvent::Session(id.to_owned()));
        self.turn.own = id.to_owned();
        if req.compacts() {
            // Not a prompt: a request of its own, which runs as a turn does.
            req.ready().await;
            return self.send(json!({"id":3,"method":"thread/compact/start","params":{"threadId":id}})).await;
        }
        // Every model tells what it thinks only when it is asked to.
        let mut start = json!({"threadId": id, "summary": "detailed"});
        if let Some(tier) = &req.service_tier {
            start["serviceTier"] = json!(tier);
        }
        let (effort, keyword) = crate::catalog::effort_args(req.provider, req.effort.as_deref().unwrap_or(crate::catalog::DEFAULT_LEVEL));
        if let Some(e) = effort {
            start["effort"] = json!(e);
        }
        match mode(req, &thread["model"], &start["effort"]) {
            Some(mode) => start["collaborationMode"] = mode,
            None if req.plan => bail!("this version of Codex has no plan mode"),
            None => {}
        }
        self.start = start.clone();
        let prompt = req.anew.as_ref().filter(|_| self.anew).unwrap_or(&req.prompt);
        start["input"] = json!(input(prompt, &req.attachments));
        if let Some(k) = keyword {
            start["input"][0]["text"] = json!(format!("{k}\n\n{}", start["input"][0]["text"].as_str().unwrap_or_default()));
        }
        req.ready().await;
        self.send(json!({"id":3,"method":"turn/start","params":start})).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Access;
    use crate::marks::Point;
    use crate::provider::{Prompt, Prompts, test_request};
    use std::time::Duration;
    use tokio::io::BufReader;

    fn request(access: Access, somebody_answers: bool) -> TurnRequest {
        test_request(crate::model::ProviderKind::Codex, access, somebody_answers)
    }

    /// A turn with an app-server that `says` something to each message it gets: what that got, how
    /// the turn ended, and what the app was told.
    async fn talk(req: &TurnRequest, mut says: impl FnMut(&Value) -> Vec<Value>) -> (Vec<Value>, Result<()>, Vec<AgentEvent>) {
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
        let both = async { tokio::join!(server, Talk::new(req, &tx, stdin).run(BufReader::new(out))) };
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
    async fn opened(req: &TurnRequest, refused: Option<&str>) -> (Vec<(String, Value)>, Result<()>, Vec<AgentEvent>) {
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
}
