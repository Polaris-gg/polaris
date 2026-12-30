//! The talk with a Codex program: it is given prompts and what is said while it works, and asks
//! for what it needs. It works for one turn, and leaves. While it has something going in the
//! background it stays: the turn is over ([`AgentEvent::Rests`]), and the program takes the next
//! prompt. When one of its commands ends, Codex does not go on by itself as Claude Code does: it
//! is told, in a turn that no prompt of the user's began ([`AgentEvent::Wakes`]).

use super::asks::{Pending, ask_of, at_once, ours, reply};
use super::steer::{Aside, Stage};
use super::turn::Turn;
use super::{approval, hello, mode};
use crate::background::{Report, Work};
use crate::provider::input::Input;
use crate::provider::leaving::Held;
use crate::provider::{AgentEvent, Answer, Decision, Inbox, Once, Prompt, Setting, TurnRequest, next_answer, next_prompt, next_steer, ready, session_gone};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;
use tokio::io::{AsyncBufRead, Lines};
use tokio::sync::mpsc::UnboundedSender;
use tokio::time::{Instant, sleep_until};

/// How long Codex may still go on by itself when an agent that outlived the turn is done: it
/// hears of that and may have something to say. No longer is waited for its word on what was said
/// to a turn that is over, either.
const LULL: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// It has no thread yet.
    Opens,
    Works,
    /// The turn is over, and the program stays.
    Rests,
}

pub(super) struct Talk<'a> {
    /// What it runs with. A prompt can bring another setting.
    req: TurnRequest,
    tx: &'a UnboundedSender<AgentEvent>,
    held: &'a Held,
    input: &'a Input,
    turn: &'a mut Turn,
    phase: Phase,
    /// What Codex asked and still waits for, by the name the app knows the request under.
    asked: HashMap<String, Pending>,
    /// What it is told and may not have heard yet.
    aside: Aside,
    /// The next prompt, for as long as it is not to be given yet ([`Prompt::hold`]).
    waits: Option<Prompt>,
    /// It is to make room in its context.
    compacts: bool,
    /// What a turn is asked for with, but for its words.
    start: Value,
    /// The model that the thread runs.
    model: Value,
    /// It has another access than the one that the thread was opened with.
    other_access: bool,
    /// The thread that it was to go on with is gone: it goes to a new one.
    anew: bool,
    /// That thread was put away, and was asked for again.
    unarchived: bool,
    /// The work that the user knows of.
    told: Vec<Work>,
    lull: Duration,
    /// It has done what it was there for.
    over: bool,
}

/// The requests of ours that come before the first turn, by name. All others are named in
/// `steer.rs`, from 10 on.
const HELLO: u64 = 1;
const THREAD: u64 = 2;
const UNARCHIVE: u64 = 4;

impl<'a> Talk<'a> {
    pub(super) fn new(req: &TurnRequest, tx: &'a UnboundedSender<AgentEvent>, held: &'a Held, input: &'a Input, turn: &'a mut Turn) -> Talk<'a> {
        Talk {
            req: req.clone(),
            tx,
            held,
            input,
            turn,
            phase: Phase::Opens,
            asked: HashMap::new(),
            aside: Aside::default(),
            waits: None,
            compacts: false,
            start: Value::Null,
            model: Value::Null,
            other_access: false,
            anew: false,
            unarchived: false,
            told: vec![],
            lull: LULL,
            over: false,
        }
    }

    /// Goes on until the program is not needed any more. `false`: it ended before that.
    pub(super) async fn run(mut self, lines: &mut Lines<impl AsyncBufRead + Unpin>) -> Result<bool> {
        self.say(&hello());
        // Whether somebody is there to answer, and to say something.
        let (mut answers, mut steers, mut prompts) = (self.req.two_way(), true, true);
        let mut lull: Option<Instant> = None;
        while !self.over {
            lull = self.expects().then(|| lull.unwrap_or_else(|| Instant::now() + self.lull));
            // What is said after a prompt that waits comes after it.
            let hears = self.phase != Phase::Opens && self.waits.is_none();
            tokio::select! {
                // What the user says goes ahead of what Codex tells in the same moment.
                biased;
                answer = next_answer(&self.req), if answers => match answer {
                    Some(answer) => self.answer(answer),
                    // What is asked from now on stays open.
                    None => answers = false,
                },
                said = next_prompt(&self.req), if prompts && hears => match said {
                    Some(said) => self.waits = Some(said),
                    None => prompts = false,
                },
                said = next_steer(&self.req), if steers && hears => match said {
                    Some(said) => self.steer(said)?,
                    None => steers = false,
                },
                () = ready(self.waits.as_ref()), if self.waits.is_some() => {
                    if let Some(said) = self.waits.take() {
                        self.phase = Phase::Works;
                        self.give(said)?;
                    }
                }
                line = lines.next_line() => {
                    let Some(line) = line? else {
                        return Ok(self.phase == Phase::Rests && self.waits.is_none() && !self.turn.goes_on());
                    };
                    if let Ok(msg) = serde_json::from_str::<Value>(&line) {
                        self.hear(&msg)?;
                    }
                }
                () = sleep_until(lull.unwrap_or_else(Instant::now)), if lull.is_some() => self.nothing_came()?,
            }
            self.act()?;
        }
        Ok(true)
    }

    fn tell(&self, event: AgentEvent) {
        let _ = self.tx.send(event);
    }

    fn say(&self, msg: &Value) {
        self.input.say(format!("{msg}\n"));
    }

    /// Does what is due after something was heard or said.
    fn act(&mut self) -> Result<()> {
        if self.phase == Phase::Opens {
            return Ok(());
        }
        if self.phase == Phase::Works && self.turn.stage() == Stage::Over {
            self.turn_over()?;
        }
        if self.phase == Phase::Rests && self.waits.is_none() && self.turn.commands.any_ended() {
            let (reports, text) = self.turn.commands.ended();
            self.wakes(reports);
            self.aside.say(Prompt { text, ..Default::default() });
        }
        for request in self.aside.requests(&self.turn.own, self.turn.stage(), &self.start) {
            if request["method"] == "turn/start" {
                self.turn.begins();
            }
            self.say(&request);
        }
        if self.compacts && self.aside.is_empty() && self.turn.stage() == Stage::Over {
            // Not a prompt: a request of its own, which runs as a turn does.
            self.compacts = false;
            self.turn.begins();
            let name = self.aside.begins();
            self.say(&json!({"id": name, "method": "thread/compact/start", "params": {"threadId": self.turn.own}}));
        }
        for which in self.turn.commands.unwanted() {
            let name = self.aside.name();
            self.say(&json!({"id": name, "method": "thread/backgroundTerminals/terminate", "params": which}));
        }
        Ok(())
    }

    /// The turn is over, unless something was said to it in the last moment. The program stays for
    /// what it has going, or leaves.
    fn turn_over(&mut self) -> Result<()> {
        let failed = std::mem::take(&mut self.turn.failed);
        if failed {
            // With what was said to it, another one would fail again.
            self.aside.forget();
            self.compacts = false;
        }
        if !self.more() {
            self.last_words(Inbox::left, !failed)?;
        }
        if self.more() {
            return Ok(());
        }
        let stays = self.req.next.as_ref().is_some_and(Inbox::is_open);
        // Where no other prompt can come, the turn waits for its helpers, and for what Codex has to
        // say when they are done.
        if !stays && !failed && (self.turn.agents.at_work() || self.turn.outlived) {
            return Ok(());
        }
        self.costs(!failed);
        // Only a helper that goes on still waits for an answer.
        let agents = &self.turn.agents;
        withdraw(&mut self.asked, self.tx, |pending| pending.helper.as_ref().is_none_or(|helper| !agents.works(helper)));
        // Those that ended in the turn are no news after it.
        self.turn.agents.ended();
        if stays && (self.turn.goes_on() || self.turn.commands.any_ended()) {
            self.phase = Phase::Rests;
            self.tell(AgentEvent::Rests);
            return Ok(());
        }
        self.leave()
    }

    /// The program is to leave. Who has something to say from here on is told that nobody
    /// listens; what was said just before that is heard.
    fn leave(&mut self) -> Result<()> {
        self.last_words(Inbox::close, true)?;
        if !self.more() {
            self.costs(false);
            withdraw(&mut self.asked, self.tx, |_| true);
            self.over = true;
        }
        Ok(())
    }

    /// `steers`: what was said to the turn still counts.
    fn last_words(&mut self, taken: fn(&Inbox<Prompt>) -> Vec<Prompt>, steers: bool) -> Result<()> {
        let left = |inbox: &Option<Inbox<Prompt>>| inbox.as_ref().map(taken).unwrap_or_default();
        let (said, next) = (left(&self.req.steers), left(&self.req.next));
        for said in said.into_iter().filter(|_| steers) {
            self.steer(said)?;
        }
        for said in next {
            if let Some(before) = self.waits.replace(said) {
                self.give(before)?;
            }
        }
        Ok(())
    }

    /// There is something that Codex is to hear, or may not have heard.
    fn more(&self) -> bool {
        self.waits.is_some() || self.compacts || !self.aside.is_empty()
    }

    /// What the turn took, and its helpers. Codex reports no price here. A `turn` counts under its
    /// model, whatever it took.
    fn costs(&mut self, turn: bool) {
        for (model, input_tokens, output_tokens) in self.turn.spent(self.req.model.as_deref().unwrap_or("codex")) {
            if turn || input_tokens + output_tokens > 0 {
                self.tell(AgentEvent::Cost { model, cost_usd: 0.0, input_tokens, output_tokens });
            }
        }
    }

    /// Something is expected of it that may never come.
    fn expects(&self) -> bool {
        self.waits.is_none()
            && match self.phase {
                Phase::Opens => false,
                Phase::Works => self.turn.stage() == Stage::Over && (self.aside.unsure() || !self.turn.agents.at_work()),
                Phase::Rests => !self.turn.goes_on(),
            }
    }

    fn nothing_came(&mut self) -> Result<()> {
        if self.phase == Phase::Rests {
            return self.leave();
        }
        self.aside.unheard();
        self.turn.outlived = false;
        Ok(())
    }

    /// After its turn it goes on, because of these.
    fn wakes(&mut self, reports: Vec<Report>) {
        self.phase = Phase::Works;
        self.tell(AgentEvent::Wakes(reports));
    }

    /// The user says something while it works.
    fn steer(&mut self, said: Prompt) -> Result<()> {
        // The turn ended just as it was said: it goes on with that all the same.
        if self.phase == Phase::Rests {
            self.wakes(vec![]);
        }
        self.give(said)
    }

    /// Something for the turn that runs, or for one of its own.
    fn give(&mut self, mut said: Prompt) -> Result<()> {
        if let Some(to) = said.setting.take() {
            self.set(to)?;
            self.aside.apart();
        }
        if crate::compaction::asked(&said.text, said.attachments.len()) {
            self.compacts = true;
        } else {
            // What Codex says next is a reply to it, and stands apart.
            self.turn.writing = None;
            self.aside.say(said);
        }
        Ok(())
    }

    /// The turns from here on run with another setting.
    fn set(&mut self, to: Setting) -> Result<()> {
        self.other_access |= to.access != self.req.access;
        if let Some(model) = &to.model {
            self.model = json!(model);
        }
        (self.req.model, self.req.effort, self.req.service_tier) = (to.model, to.effort, to.service_tier);
        (self.req.access, self.req.plan) = (to.access, to.plan);
        self.start = self.starts(true)?;
        self.start["model"] = self.model.clone();
        Ok(())
    }

    /// What a turn is asked for with, but for its words. Codex keeps that for the turns after it.
    /// `other`: the thread had another setting here before.
    fn starts(&self, other: bool) -> Result<Value> {
        let req = &self.req;
        // Every model tells what it thinks only when it is asked to.
        let mut start = json!({"threadId": self.turn.own, "summary": "detailed"});
        if let Some(tier) = &req.service_tier {
            start["serviceTier"] = json!(tier);
        }
        if let (Some(effort), _) = crate::catalog::effort_args(req.provider, req.effort.as_deref().unwrap_or(crate::catalog::DEFAULT_LEVEL)) {
            start["effort"] = json!(effort);
        }
        match mode(req, &self.model, &start["effort"], other || req.session_id.is_some() || req.from.is_some()) {
            Some(mode) => start["collaborationMode"] = mode,
            None if req.plan => bail!("this version of Codex has no plan mode"),
            None => {}
        }
        // Said again without need, it would stand over what the user's own settings of Codex say.
        if self.other_access {
            let (policy, reviewer) = approval(req);
            let sandbox = match req.access.codex_sandbox(req.sandbox) {
                "read-only" => "readOnly",
                "workspace-write" => "workspaceWrite",
                _ => "dangerFullAccess",
            };
            (start["approvalPolicy"], start["approvalsReviewer"]) = (json!(policy), json!(reviewer));
            start["sandboxPolicy"] = json!({"type": sandbox});
        }
        Ok(start)
    }

    /// The user answered something that Codex asked.
    fn answer(&mut self, answer: Answer) {
        let Some(pending) = self.asked.remove(&answer.id) else { return };
        self.say(&json!({"id": pending.rpc, "result": reply(&pending.kind, &answer)}));
        if answer.decision == Decision::ApproveForSession && !pending.rules.is_empty() {
            self.req.allowed.extend(pending.rules.iter().cloned());
            self.tell(AgentEvent::Allowed(pending.rules));
        }
        self.tell(AgentEvent::AskGone(answer.id));
    }

    /// One message of the app-server's.
    fn hear(&mut self, msg: &Value) -> Result<()> {
        if let (Some(method), Some(rpc)) = (msg["method"].as_str(), msg.get("id")) {
            self.requested(method, rpc, &msg["params"]);
            return Ok(());
        }
        let (name, error) = (msg["id"].as_u64(), msg.get("error"));
        if name.is_some_and(|name| self.aside.answered(name, error.is_some())) {
            return Ok(());
        }
        if let Some(err) = error {
            let why = err["message"].as_str().unwrap_or("request failed");
            if name == Some(THREAD) && self.other_way(why) {
                return Ok(());
            }
            if !name.is_some_and(|name| self.aside.began(name)) {
                bail!("codex: {why}");
            }
            self.turn.fails();
            self.tell(AgentEvent::Error(format!("codex: {why}")));
            return Ok(());
        }
        match name {
            Some(HELLO) => {
                self.say(&json!({"method":"initialized"}));
                self.open();
            }
            Some(UNARCHIVE) => self.open(),
            Some(THREAD) => return self.begin(&msg["result"]),
            _ => {}
        }
        let (Some(method), p) = (msg["method"].as_str(), &msg["params"]) else { return Ok(()) };
        let helper = self.turn.helper(p);
        // Nobody asked for it: it goes on by itself.
        if method == "turn/started" && helper.is_none() && self.turn.stage() == Stage::Over {
            self.turn.begins();
            if self.phase == Phase::Rests {
                let ended = self.turn.agents.ended();
                self.wakes(ended);
            }
        }
        for event in self.turn.told(method, p) {
            self.tell(event);
        }
        match method {
            // A request was settled without us: it timed out, or the turn was stopped.
            "serverRequest/resolved" => withdraw(&mut self.asked, self.tx, |pending| pending.rpc == p["requestId"]),
            "turn/completed" if helper.is_some() => withdraw(&mut self.asked, self.tx, |pending| pending.helper == helper),
            _ => {}
        }
        let work = self.turn.work();
        if work != self.told {
            self.told.clone_from(&work);
            self.tell(AgentEvent::Work(work));
        }
        Ok(())
    }

    /// A request from the server: for leave to act, or with questions. Anything else is refused
    /// instead of left hanging.
    fn requested(&mut self, method: &str, rpc: &Value, p: &Value) {
        if let Some(answer) = at_once(method, p) {
            return self.say(&json!({"id": rpc, "result": answer}));
        }
        let Some((mut ask, kind, rules)) = ask_of(method, rpc, p, &self.turn.files) else {
            return self.say(&json!({"id": rpc, "error": {"code": -32601, "message": "not supported"}}));
        };
        ask.helper = self.turn.helper(p);
        if let Some(decision) = ours(&self.req, ask.kind, &rules) {
            let answer = Answer { id: ask.id, decision, answers: vec![] };
            return self.say(&json!({"id": rpc, "result": reply(&kind, &answer)}));
        }
        self.asked.insert(ask.id.clone(), Pending { rpc: rpc.clone(), helper: ask.helper.clone(), kind, rules });
        self.tell(AgentEvent::Ask(ask));
    }

    /// The thread could not be had. `true`: it is tried another way.
    fn other_way(&mut self, why: &str) -> bool {
        let req = &self.req;
        // Put away in Codex itself: it is taken out again, as the Electron app does it.
        let thread = req.from.as_ref().map(|from| &from.session).or(req.session_id.as_ref());
        if let Some(thread) = thread.filter(|_| !self.unarchived && (why.contains("is archived") || why.contains("codex unarchive"))) {
            self.unarchived = true;
            self.say(&json!({"id":UNARCHIVE,"method":"thread/unarchive","params":{"threadId":thread}}));
            return true;
        }
        // It is gone, or has no such turn: a new one is told the talk.
        self.anew = !self.anew && req.anew.is_some() && (req.from.is_some() || session_gone(why));
        if self.anew {
            self.open();
        }
        self.anew
    }

    /// The server is there: a thread of Codex's begins, or goes on.
    fn open(&self) {
        let req = &self.req;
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
        if req.once != Once::No {
            // Codex keeps nothing of it.
            params["ephemeral"] = json!(true);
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
        self.say(&json!({"id":THREAD,"method":method,"params":params}));
    }

    /// The thread is there, and is given its first prompt.
    fn begin(&mut self, thread: &Value) -> Result<()> {
        let id = thread["thread"]["id"].as_str().context("codex returned no thread id")?;
        self.tell(AgentEvent::Session(id.to_owned()));
        self.held.enter(id);
        self.turn.own = id.to_owned();
        self.model = thread["model"].clone();
        self.start = self.starts(false)?;
        let req = &self.req;
        let text = req.anew.as_ref().filter(|_| self.anew).unwrap_or(&req.prompt).clone();
        self.waits = Some(Prompt { text, attachments: req.attachments.clone(), hold: req.hold.clone(), ..Default::default() });
        self.phase = Phase::Works;
        Ok(())
    }
}

/// Codex does not wait for the answers to these requests any more.
fn withdraw(asked: &mut HashMap<String, Pending>, tx: &UnboundedSender<AgentEvent>, which: impl Fn(&Pending) -> bool) {
    for (id, _) in asked.extract_if(|_, pending| which(pending)) {
        let _ = tx.send(AgentEvent::AskGone(id));
    }
}

#[cfg(test)]
mod tests;
