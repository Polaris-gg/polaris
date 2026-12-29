//! Codex: `codex app-server`, JSON-RPC (one JSON object per line) over stdio.
//! One process per turn; the conversation continues with `thread/resume`, or from an earlier turn
//! of it in a copy (`thread/fork`; see `marks.rs`).
//!
//! Where the user can be asked, Codex asks before it acts as the access mode says: the
//! app-server then sends requests of its own (`codex_asks.rs`), which wait over the composer until
//! they are answered (the Electron app's `CodexAdapterV2`). What the user says while the turn runs
//! goes to that turn (`codex_steer.rs`).

use super::codex_agents::Agents;
use super::codex_asks::{Pending, ask_of, at_once, later, ours, reply};
use super::codex_items::{COMPACTION, tool_item, tool_result};
use super::codex_steer::{Aside, Stage, input};
use super::{AgentEvent, Answer, Decision, TurnRequest, next_answer, next_steer, session_gone, short};
use crate::catalog::Access;
use crate::compaction::Compaction;
use crate::marks::Point;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc::UnboundedSender;
use tokio::time::{Instant, sleep_until};

/// What a turn took in and gave out, from what Codex tells after each call of the model
/// (`provider/CodexTurnTokenUsage.ts` in the Electron app).
#[derive(Default)]
pub(super) struct Tally {
    /// The whole thread's tokens, in and out, when they were told last.
    before: Option<(u64, u64)>,
    input: u64,
    output: u64,
}

impl Tally {
    /// `counts`: it was told for the turn that runs. Its totals are the thread's, so what they
    /// grew by is the turn's; the first ones, and ones that shrank, have nothing to be held
    /// against, and there the last call counts.
    pub(super) fn told(&mut self, usage: &Value, counts: bool) {
        let of = |v: &Value| (v["inputTokens"].as_u64().unwrap_or(0), v["outputTokens"].as_u64().unwrap_or(0));
        let now = of(&usage["total"]);
        let (input, output) = match self.before.replace(now) {
            Some(was) if was.0 <= now.0 && was.1 <= now.1 => (now.0 - was.0, now.1 - was.1),
            _ => of(&usage["last"]),
        };
        if counts {
            self.input += input;
            self.output += output;
        }
    }
}

/// How long Codex may still go on by itself when an agent that outlived the turn is done: it
/// hears of that and may have something to say. No longer is waited for its word on what the user
/// said to a turn that is over, either.
const GOES_ON: Duration = Duration::from_secs(2);

/// A turn as Codex tells of it, and what the app is told of that.
#[derive(Default)]
pub(super) struct Turn {
    /// Codex's names for this thread and for the turn that runs in it.
    pub(super) own: String,
    id: Option<String>,
    tally: Tally,
    pub(super) agents: Agents,
    /// The files of the changes that were announced, by the item: a request for leave names
    /// only the item.
    pub(super) files: HashMap<String, Vec<String>>,
    /// The message whose words went out last, while nothing else has since (see [`piece`]).
    writing: Option<String>,
    /// The messages that came as they were written.
    streamed: HashSet<String>,
    /// The plan it writes, as far as it is.
    plan: String,
    /// The error that was told last. A turn that fails of it names it again.
    error: Option<String>,
    over: bool,
    failed: bool,
    /// Agents it started were still at work when it was over.
    outlived: bool,
}

impl Turn {
    pub(super) fn told(&mut self, method: &str, p: &Value) -> Vec<AgentEvent> {
        let item = &p["item"];
        if method == "item/started"
            && item["type"] == "fileChange"
            && let Some(id) = item["id"].as_str()
        {
            let paths: Vec<String> = item["changes"].as_array().into_iter().flatten().filter_map(|c| c["path"].as_str()).map(str::to_owned).collect();
            if !paths.is_empty() {
                self.files.insert(id.to_owned(), paths);
            }
        }
        // An agent that this one started has a thread of its own.
        if let Some(thread) = p["threadId"].as_str().filter(|thread| !self.own.is_empty() && *thread != self.own) {
            return self.agents.news(thread, method, p);
        }
        let mut out = vec![];
        match method {
            "turn/started" => {
                self.id = p["turn"]["id"].as_str().map(str::to_owned);
                self.over = false;
                out.extend(self.id.clone().map(|last| AgentEvent::Mark(Point { session: self.own.clone(), last })));
            }
            // After each call of the model, and once for the turns before when a thread is resumed.
            "thread/tokenUsage/updated" => {
                let usage = &p["tokenUsage"];
                self.tally.told(usage, self.id.is_some() && p["turnId"].as_str() == self.id.as_deref());
                out.push(AgentEvent::Context { used: usage["last"]["totalTokens"].as_u64().filter(|n| *n > 0), window: usage["modelContextWindow"].as_u64() });
            }
            "item/agentMessage/delta" => {
                let id = p["itemId"].as_str().unwrap_or_default();
                if !self.streamed.contains(id) {
                    self.streamed.insert(id.to_owned());
                }
                out.push(AgentEvent::Text(piece(&mut self.writing, id, p["delta"].as_str().unwrap_or_default())));
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                self.writing = None;
                out.push(AgentEvent::Thinking(p["delta"].as_str().unwrap_or_default().into()));
            }
            // Line by line: with each one the plan is drawn anew.
            "item/plan/delta" => {
                let delta = p["delta"].as_str().unwrap_or_default();
                self.plan.push_str(delta);
                let lines = self.plan.rfind('\n').filter(|_| delta.contains('\n')).map_or("", |end| self.plan[..end].trim_end());
                if let Some(id) = p["itemId"].as_str().filter(|_| !lines.trim().is_empty()) {
                    out.push(AgentEvent::PlanSoFar { id: id.to_owned(), markdown: lines.to_owned() });
                }
            }
            // The agent's list of steps (its `update_plan` tool), whole each time. It is no plan
            // that waits for the user's word.
            "turn/plan/updated" => out.push(AgentEvent::Todo(crate::todo::written(&p["plan"], "step"))),
            "item/started" => {
                if item["type"] == COMPACTION {
                    out.push(AgentEvent::Compaction(Compaction::Running));
                } else if let Some(told) = self.agents.call(item, false) {
                    out = told;
                } else if let Some((id, name, summary)) = tool_item(item) {
                    out.push(AgentEvent::ToolUse { id, name, summary });
                }
                if !out.is_empty() {
                    self.writing = None;
                }
            }
            "item/completed" => {
                if item["type"] == "agentMessage" {
                    let (id, ask) = (item["id"].as_str().unwrap_or_default(), later(item));
                    // A short one may come whole. If a question is all there is to it, it shows
                    // as that alone.
                    let whole = !self.streamed.remove(id);
                    let text = item["text"].as_str().filter(|text| whole && !text.trim().is_empty());
                    if let Some(text) = text.filter(|text| !ask.as_ref().is_some_and(|ask| ask.questions[0].question == text.trim())) {
                        out.push(AgentEvent::Text(piece(&mut self.writing, id, text)));
                    }
                    out.push(AgentEvent::Said);
                    // It asks and goes on: the question is a step that is over, and waits for
                    // an answer as long as it takes.
                    if let Some(ask) = ask {
                        self.writing = None;
                        out.push(AgentEvent::ToolUse { id: ask.id.clone(), name: ask.tool.clone(), summary: ask.questions[0].question.clone() });
                        out.push(AgentEvent::ToolResult { id: ask.id.clone(), output: String::new(), is_error: false });
                        out.push(AgentEvent::Ask(ask));
                    }
                } else if item["type"] == "reasoning" {
                    out.push(AgentEvent::Said);
                } else if item["type"] == COMPACTION {
                    // Codex does not say how much room it made.
                    out.push(AgentEvent::Compaction(Compaction::Done { before: None, after: None }));
                } else if item["type"] == "plan" {
                    let written = std::mem::take(&mut self.plan);
                    let markdown = item["text"].as_str().filter(|text| !text.trim().is_empty()).unwrap_or(&written).to_owned();
                    // It is a step of the turn, which is over then.
                    if let Some(id) = item["id"].as_str().filter(|_| !markdown.trim().is_empty()) {
                        out.push(AgentEvent::Plan { id: id.to_owned(), markdown });
                        out.push(AgentEvent::ToolResult { id: id.to_owned(), output: String::new(), is_error: false });
                    }
                } else {
                    out = self.agents.call(item, true).unwrap_or_else(|| tool_result(item));
                }
            }
            "error" if p["willRetry"] != true => {
                let why = short(p["error"]["message"].as_str().unwrap_or("codex reported an error"), 400);
                self.error = Some(why.clone());
                out.push(AgentEvent::Error(why));
            }
            "turn/completed" => {
                (self.over, self.outlived, self.failed) = (true, self.agents.at_work(), p["turn"]["status"] == "failed");
                if self.failed {
                    let why = short(p["turn"]["error"]["message"].as_str().unwrap_or("the turn failed"), 400);
                    if self.error.as_ref() != Some(&why) {
                        out.push(AgentEvent::Error(why));
                    }
                }
            }
            _ => {}
        }
        out
    }

    /// The helper that a request comes from, by the thread it has of its own.
    fn helper(&self, p: &Value) -> Option<String> {
        let thread = p["threadId"].as_str().or(p["conversationId"].as_str())?;
        (!self.own.is_empty() && thread != self.own).then(|| thread.to_owned())
    }

    fn stage(&self) -> Stage<'_> {
        match &self.id {
            _ if self.over => Stage::Over,
            Some(id) => Stage::On(id),
            None => Stage::Ahead,
        }
    }

    /// Another turn was asked for.
    fn begins(&mut self) {
        (self.id, self.over, self.outlived) = (None, false, false);
    }

    /// How long to wait for more once the turn is over. `None`: until something comes, as it is
    /// not, or an agent it started is still at work, who would go with Codex's process.
    pub(super) fn left(&self) -> Option<Duration> {
        match self.over {
            true if self.failed => Some(Duration::ZERO),
            true if !self.agents.at_work() => Some(if self.outlived { GOES_ON } else { Duration::ZERO }),
            _ => None,
        }
    }

    /// What the turn and its agents took in and gave out, by the model. `model`: the turn's own.
    pub(super) fn spent(&self, model: &str) -> Vec<(String, u64, u64)> {
        let mut spent = vec![(model.to_owned(), self.tally.input, self.tally.output)];
        for (own, tally) in self.agents.spent() {
            let own = own.unwrap_or(model);
            match spent.iter_mut().find(|(name, ..)| name == own) {
                Some((_, input, output)) => (*input, *output) = (*input + tally.input, *output + tally.output),
                None => spent.push((own.to_owned(), tally.input, tally.output)),
            }
        }
        spent
    }
}

/// The first request to an app-server. `experimentalApi` is what makes it take and send what
/// Codex still calls an experiment; the diff of the whole turn, which it would tell anew with
/// every change, nobody here reads.
fn hello() -> Value {
    json!({"id": 1, "method": "initialize", "params": {
        "clientInfo": {"name": "polaris", "title": "Polaris", "version": env!("CARGO_PKG_VERSION")},
        "capabilities": {"experimentalApi": true, "optOutNotificationMethods": ["turn/diff/updated"]},
    }})
}

/// The mode a turn runs in: one in which Codex only plans, or its usual one. A thread keeps its
/// mode, so when one goes on, the usual one is named too. `model`: what the thread runs, which a
/// mode has to name. `None`: nothing has to be said, or without a model nothing can be.
fn mode(req: &TurnRequest, model: &Value, effort: &Value) -> Option<Value> {
    let model = model.as_str().or(req.model.as_deref()).filter(|_| req.plan || req.session_id.is_some() || req.from.is_some())?;
    // Codex has instructions of its own for either.
    let settings = json!({"model": model, "reasoning_effort": effort, "developer_instructions": null});
    Some(json!({"mode": if req.plan { "plan" } else { "default" }, "settings": settings}))
}

pub async fn run(req: &TurnRequest, tx: &UnboundedSender<AgentEvent>) -> Result<()> {
    let program = super::program(req)
        .context("`codex` was not found on PATH. Install Codex first.")?;
    let mut child = super::spawn_command(req, &program, &["app-server".into()], &[])?
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("could not start codex")?;
    let stdout = BufReader::new(child.stdout.take().unwrap());
    Talk::new(req, tx, child.stdin.take().unwrap()).run(stdout).await?;
    let _ = child.kill().await;
    Ok(())
}

/// The talk with the app-server that a turn takes.
struct Talk<'a, W> {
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
/// says to it is named from 10 on (`codex_steer.rs`).
const HELLO: u64 = 1;
const THREAD: u64 = 2;
const UNARCHIVE: u64 = 4;

impl<'a, W: AsyncWrite + Unpin> Talk<'a, W> {
    fn new(req: &'a TurnRequest, tx: &'a UnboundedSender<AgentEvent>, stdin: W) -> Self {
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
    async fn run(mut self, stdout: impl AsyncBufRead + Unpin) -> Result<()> {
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

/// What Codex is told about asking, by the access mode: its approval policy, and who looks at
/// what it asks (`codexRuntimeModeTurnDefaults` in the Electron app). Where nobody can be asked
/// it never asks, and its sandbox alone holds it.
fn approval(req: &TurnRequest) -> (&'static str, &'static str) {
    match req.access {
        _ if !req.can_ask() => ("never", "user"),
        Access::Supervised => ("untrusted", "user"),
        Access::AutoEdits => ("on-request", "user"),
        // Codex's own reviewer clears what it can, and the user is asked the rest.
        Access::Auto => ("on-request", "auto_review"),
        Access::Full => ("never", "user"),
    }
}

/// The signed-in account's models, asked from a short-lived app-server:
/// (`(id, display name)` pairs, the server's default id, per-model reasoning levels).
/// Hidden models are left out by [`crate::catalog::parse_codex_models`]. Pages are followed
/// via `nextCursor`.
pub async fn fetch_models(program: &std::path::Path) -> Result<crate::catalog::CodexModels> {
    let mut cmd = crate::platform::acmd(program);
    cmd.arg("app-server").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    let mut child = cmd.spawn().context("could not start codex")?;
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();

    async fn send(stdin: &mut tokio::process::ChildStdin, v: Value) -> Result<()> {
        let mut s = v.to_string();
        s.push('\n');
        stdin.write_all(s.as_bytes()).await?;
        Ok(stdin.flush().await?)
    }

    send(&mut stdin, hello()).await?;

    let mut data: Vec<Value> = vec![];
    let mut want = 2u64;
    while let Some(line) = lines.next_line().await? {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        if msg.get("method").is_some() && msg.get("id").is_some() {
            send(&mut stdin, json!({"id":msg["id"],"error":{"code":-32601,"message":"not supported"}})).await?;
            continue;
        }
        if let Some(err) = msg.get("error") {
            bail!("codex: {}", err["message"].as_str().unwrap_or("request failed"));
        }
        match msg["id"].as_u64() {
            Some(1) => {
                send(&mut stdin, json!({"method":"initialized"})).await?;
                send(&mut stdin, json!({"id":want,"method":"model/list","params":{}})).await?;
            }
            Some(id) if id == want => {
                if let Some(page) = msg["result"]["data"].as_array() {
                    data.extend(page.iter().cloned());
                }
                match msg["result"]["nextCursor"].as_str().filter(|c| !c.is_empty()) {
                    Some(next) if data.len() < 10_000 => {
                        want += 1;
                        send(&mut stdin, json!({"id":want,"method":"model/list","params":{"cursor":next}})).await?;
                    }
                    _ => break,
                }
            }
            _ => {}
        }
    }
    drop(stdin);
    let _ = child.kill().await;
    if data.is_empty() {
        bail!("codex returned no models");
    }
    Ok(crate::catalog::parse_codex_models(&json!({"data": data})))
}

/// What goes on for a piece of an agent message. Codex sends each of its messages as an item
/// of its own, and what an agent writes on end is one reply here: a message that follows
/// another begins a new paragraph, where its words used to be glued to the last of the one
/// before. After a thought or a step (`writing` is `None` then) the reply begins anew anyway.
fn piece(writing: &mut Option<String>, item: &str, delta: &str) -> String {
    let apart = writing.as_deref().is_some_and(|last| last != item);
    *writing = Some(item.to_owned());
    if apart { format!("\n\n{delta}") } else { delta.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(access: Access, somebody_answers: bool) -> TurnRequest {
        super::super::test_request(crate::model::ProviderKind::Codex, access, somebody_answers)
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
    fn spoken_to() -> (TurnRequest, UnboundedSender<super::super::Prompt>) {
        let (tx, steers) = super::super::Prompts::channel();
        (TurnRequest { session_id: Some("t".into()), effort: Some("high".into()), steers: Some(steers), ..request(Access::Full, true) }, tx)
    }

    fn steer(words: &str) -> super::super::Prompt {
        super::super::Prompt { text: words.into(), ..Default::default() }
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

    #[test]
    fn a_turns_tokens_are_what_the_threads_grew_by() {
        let usage = |total: (u64, u64), last: (u64, u64)| json!({"total": {"inputTokens": total.0, "outputTokens": total.1}, "last": {"inputTokens": last.0, "outputTokens": last.1}});
        // A new thread: the first call has nothing before it.
        let mut new = Tally::default();
        new.told(&usage((100, 10), (100, 10)), true);
        new.told(&usage((250, 15), (150, 5)), true);
        assert_eq!((new.input, new.output), (250, 15));
        // A thread that goes on: what the turns before took is told first, and is not this one's.
        let mut on = Tally::default();
        on.told(&usage((900, 90), (100, 10)), false);
        on.told(&usage((1000, 95), (100, 5)), true);
        // Told twice, and a total that starts anew.
        on.told(&usage((1000, 95), (100, 5)), true);
        on.told(&usage((40, 4), (40, 4)), true);
        assert_eq!((on.input, on.output), (140, 9));
    }

    #[test]
    fn codex_asks_as_the_access_mode_says_where_somebody_answers() {
        // The Electron app's table (`codexRuntimeModeTurnDefaults`).
        assert_eq!(approval(&request(Access::Supervised, true)), ("untrusted", "user"));
        assert_eq!(approval(&request(Access::AutoEdits, true)), ("on-request", "user"));
        assert_eq!(approval(&request(Access::Auto, true)), ("on-request", "auto_review"));
        assert_eq!(approval(&request(Access::Full, true)), ("never", "user"));
        // Nobody to ask (a scheduled turn, say): it never asks, and its sandbox holds it.
        for access in Access::ALL {
            assert_eq!(approval(&request(access, false)), ("never", "user"), "{access:?}");
        }
        assert!(request(Access::Supervised, false).read_only() && !request(Access::Supervised, true).read_only());
    }

    /// A notification as the app-server writes it (from a run the Electron app recorded).
    #[test]
    fn a_plan_update_is_the_agents_list_of_steps() {
        use crate::todo::{Op, Status, Todo};
        let frame = json!({"method":"turn/plan/updated","params":{"threadId":"01a0","turnId":"01a1","explanation":null,"plan":[{"step":"Inspect package.json","status":"inProgress"},{"step":"Inspect tsconfig.json","status":"pending"},{"step":"Report completion","status":"completed"}]}});
        let step = |text: &str, status: Status| Todo { text: text.into(), status };
        assert_eq!(
            crate::todo::written(&frame["params"]["plan"], "step"),
            Op::Write(vec![step("Inspect package.json", Status::Running), step("Inspect tsconfig.json", Status::Pending), step("Report completion", Status::Completed)])
        );
    }

    /// `proposed_plan` among the Electron app's recordings.
    #[test]
    fn a_plan_is_handed_in_and_ends_the_turn() {
        let mut turn = Turn::default();
        turn.own = "t".into();
        let mut hear = |method: &str, p: Value| turn.told(method, &p);
        assert!(hear("item/started", json!({"threadId": "t", "turnId": "u", "item": {"type": "plan", "id": "u-plan", "text": ""}})).is_empty());
        for delta in ["1. **Find", " the boundary.**"] {
            assert!(hear("item/plan/delta", json!({"threadId": "t", "turnId": "u", "itemId": "u-plan", "delta": delta})).is_empty());
        }
        let plan = |markdown: &str| [AgentEvent::Plan { id: "u-plan".into(), markdown: markdown.into() }, AgentEvent::ToolResult { id: "u-plan".into(), output: String::new(), is_error: false }];
        assert_eq!(hear("item/completed", json!({"threadId": "t", "turnId": "u", "item": {"type": "plan", "id": "u-plan", "text": "1. Find it."}})), plan("1. Find it."));
        // Should the end not have it, it is what was written.
        hear("item/plan/delta", json!({"threadId": "t", "turnId": "u", "itemId": "u-plan", "delta": "2. Then."}));
        assert_eq!(hear("item/completed", json!({"threadId": "t", "turnId": "u", "item": {"type": "plan", "id": "u-plan", "text": ""}})), plan("2. Then."));
        assert!(hear("item/completed", json!({"threadId": "t", "turnId": "u", "item": {"type": "plan", "id": "u-plan", "text": ""}})).is_empty(), "nothing was written");
    }

    #[test]
    fn a_plan_shows_while_it_is_written_line_by_line() {
        let mut turn = Turn::default();
        turn.own = "t".into();
        let mut write = |delta: &str| turn.told("item/plan/delta", &json!({"threadId": "t", "turnId": "u", "itemId": "u-plan", "delta": delta}));
        let so_far = |markdown: &str| [AgentEvent::PlanSoFar { id: "u-plan".into(), markdown: markdown.into() }];
        assert!(write("\n").is_empty() && write("# Mo").is_empty());
        assert_eq!(write("or\n\n1. Me"), so_far("\n# Moor"));
        assert!(write("asure the").is_empty(), "no line of it ended");
        assert_eq!(write(" pier.\n2. Tie up"), so_far("\n# Moor\n\n1. Measure the pier."));
    }

    #[test]
    fn a_question_it_does_not_wait_on_is_a_step_and_stays_open() {
        let mut turn = Turn::default();
        turn.own = "t".into();
        let item = json!({"type": "agentMessage", "id": "m_1", "text": "Which branch?", "delivery": "async", "questions": [{"title": "Which branch?", "options": ["main", "dev"]}]});
        let told = turn.told("item/completed", &json!({"threadId": "t", "turnId": "u", "item": item}));
        let step = |name: &str, summary: &str| AgentEvent::ToolUse { id: "m_1".into(), name: name.into(), summary: summary.into() };
        assert_eq!(told[..3], [AgentEvent::Said, step(crate::questions::TOOL, "Which branch?"), AgentEvent::ToolResult { id: "m_1".into(), output: String::new(), is_error: false }]);
        assert!(matches!(&told[3..], [AgentEvent::Ask(ask)] if ask.later && ask.id == "m_1"));
        // With words of its own around the question, these are a reply.
        let more = json!({"type": "agentMessage", "id": "m_4", "text": "Two ways lead there.", "delivery": "async", "questions": [{"title": "Which one?", "options": []}]});
        assert_eq!(turn.told("item/completed", &json!({"threadId": "t", "item": more}))[..2], [AgentEvent::Text("Two ways lead there.".into()), AgentEvent::Said]);
        // What it writes next is a reply of its own, and the turn's end is what it always was.
        assert_eq!(turn.told("item/agentMessage/delta", &json!({"threadId": "t", "itemId": "m_2", "delta": "Meanwhile"})), [AgentEvent::Text("Meanwhile".into())]);
        turn.told("turn/completed", &json!({"threadId": "t", "turn": {"id": "u", "status": "completed"}}));
        assert_eq!(turn.left(), Some(Duration::ZERO));
    }

    /// As in `thread_fork_native` among the Electron app's recordings of Codex.
    #[test]
    fn a_message_that_comes_whole_is_not_lost() {
        let mut turn = Turn::default();
        turn.own = "t".into();
        let mut hear = |method: &str, p: Value| turn.told(method, &p);
        let over = |id: &str, text: &str| json!({"threadId": "t", "turnId": "u", "item": {"type": "agentMessage", "id": id, "text": text, "phase": "final_answer", "delivery": null, "questions": null}});
        assert_eq!(hear("item/completed", over("m1", "fork native ok")), [AgentEvent::Text("fork native ok".into()), AgentEvent::Said]);
        // One that was streamed is there already, and the next is told apart from it.
        hear("item/agentMessage/delta", json!({"threadId": "t", "itemId": "m2", "delta": "Done."}));
        assert_eq!(hear("item/completed", over("m2", "Done.")), [AgentEvent::Said]);
        assert_eq!(hear("item/completed", over("m3", "And tested.")), [AgentEvent::Text("\n\nAnd tested.".into()), AgentEvent::Said]);
        assert_eq!(hear("item/completed", over("m4", "")), [AgentEvent::Said]);
    }

    #[test]
    fn a_request_of_a_helpers_is_told_apart_from_the_agents_own() {
        let mut turn = Turn::default();
        assert_eq!(turn.helper(&json!({"threadId": "x"})), None, "nobody knows its own name yet");
        turn.own = "t".into();
        assert_eq!(turn.helper(&json!({"threadId": "t"})), None);
        assert_eq!(turn.helper(&json!({})), None);
        assert_eq!(turn.helper(&json!({"threadId": "x"})).as_deref(), Some("x"));
        assert_eq!(turn.helper(&json!({"conversationId": "x"})).as_deref(), Some("x"), "as older versions name it");
    }

    #[test]
    fn a_turn_names_its_mode_where_the_thread_may_be_in_the_other() {
        let mut req = request(Access::Supervised, true);
        assert_eq!(mode(&req, &json!("gpt"), &json!("high")), None, "a new thread that builds");
        req.plan = true;
        assert_eq!(mode(&req, &json!("gpt"), &json!("high")), Some(json!({"mode": "plan", "settings": {"model": "gpt", "reasoning_effort": "high", "developer_instructions": null}})));
        assert_eq!(mode(&req, &Value::Null, &json!("high")), None, "nobody knows its model");
        (req.plan, req.session_id) = (false, Some("t".into()));
        assert_eq!(mode(&req, &json!("gpt"), &json!("high")).unwrap()["mode"], "default");
    }

    #[test]
    fn a_message_that_follows_another_begins_a_paragraph() {
        let mut writing = None;
        assert_eq!(piece(&mut writing, "m1", "Looking at it."), "Looking at it.");
        assert_eq!(piece(&mut writing, "m1", " One moment."), " One moment.");
        assert_eq!(piece(&mut writing, "m2", "Found it."), "\n\nFound it.");
        assert_eq!(piece(&mut writing, "m2", " Fixed."), " Fixed.");
        // After a thought or a step the app begins a new reply by itself.
        writing = None;
        assert_eq!(piece(&mut writing, "m3", "Done."), "Done.");
    }
}
