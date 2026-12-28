//! Codex: `codex app-server`, JSON-RPC (one JSON object per line) over stdio.
//! One process per turn; the conversation continues with `thread/resume`.
//!
//! Where the user can be asked, Codex asks before it acts as the access mode says: the
//! app-server then sends requests of its own (`item/commandExecution/requestApproval` and the
//! like), which wait over the composer until they are answered (the Electron app's
//! `CodexAdapterV2`).

use super::codex_agents::Agents;
use super::{AgentEvent, Answer, Ask, AskKind, Choice, Decision, Question, TurnRequest, next_answer, short};
use crate::catalog::Access;
use crate::compaction::Compaction;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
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
/// hears of that and may have something to say.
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
            }
            // After each call of the model, and once for the turns before when a thread is resumed.
            "thread/tokenUsage/updated" => {
                let usage = &p["tokenUsage"];
                self.tally.told(usage, self.id.is_some() && p["turnId"].as_str() == self.id.as_deref());
                out.push(AgentEvent::Context { used: usage["last"]["totalTokens"].as_u64().filter(|n| *n > 0), window: usage["modelContextWindow"].as_u64() });
            }
            "item/agentMessage/delta" => {
                out.push(AgentEvent::Text(piece(&mut self.writing, p["itemId"].as_str().unwrap_or_default(), p["delta"].as_str().unwrap_or_default())));
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                self.writing = None;
                out.push(AgentEvent::Thinking(p["delta"].as_str().unwrap_or_default().into()));
            }
            // The agent's list of steps (its `update_plan` tool), whole each time.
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
                    out.push(AgentEvent::Said);
                } else if item["type"] == COMPACTION {
                    // Codex does not say how much room it made.
                    out.push(AgentEvent::Compaction(Compaction::Done { before: None, after: None }));
                } else {
                    out = self.agents.call(item, true).unwrap_or_else(|| tool_result(item).into_iter().collect());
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

pub async fn run(req: &TurnRequest, tx: &UnboundedSender<AgentEvent>) -> Result<()> {
    let program = super::program(req)
        .context("`codex` was not found on PATH. Install Codex first.")?;
    let mut cmd = super::spawn_command(req, &program, &["app-server".into()], &[])?;
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("could not start codex")?;
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();

    async fn send(stdin: &mut tokio::process::ChildStdin, v: Value) -> Result<()> {
        let mut s = v.to_string();
        s.push('\n');
        stdin.write_all(s.as_bytes()).await?;
        Ok(stdin.flush().await?)
    }

    send(&mut stdin, json!({"id":1,"method":"initialize","params":{
        "clientInfo":{"name":"polaris","title":"Polaris","version":env!("CARGO_PKG_VERSION")}}})).await?;

    // Codex's own sandbox cannot nest inside ours, so inside bubblewrap it runs
    // unrestricted; outside, it keeps its workspace-write sandbox.
    let sandbox_mode = req.access.codex_sandbox(req.sandbox);
    let (policy, reviewer) = approval(req);
    let cwd = req.project_dir.to_string_lossy().into_owned();
    // What Codex asked and still waits for, by the name the app knows the request under.
    let mut asked: HashMap<String, Pending> = HashMap::new();
    let mut answering = req.two_way();
    let mut turn = Turn::default();
    // The turn is over, and nothing comes any more after this.
    let mut leave: Option<Instant> = None;

    loop {
        let line = tokio::select! {
            line = lines.next_line() => line?,
            answer = next_answer(req), if answering => {
                // Nobody is left to answer: what is asked from now on stays open.
                let Some(answer) = answer else { answering = false; continue };
                let Some(pending) = asked.remove(&answer.id) else { continue };
                send(&mut stdin, json!({"id": pending.rpc, "result": reply(&pending.kind, &answer)})).await?;
                if answer.decision == Decision::ApproveForSession && !pending.rules.is_empty() {
                    let _ = tx.send(AgentEvent::Allowed(pending.rules));
                }
                let _ = tx.send(AgentEvent::AskGone(answer.id));
                continue;
            }
            () = sleep_until(leave.unwrap_or_else(Instant::now)), if leave.is_some() => break,
        };
        let Some(line) = line else { break };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };

        // A request from the server: for leave to act, or with questions. Anything else is
        // refused instead of left hanging.
        if let (Some(method), Some(rpc)) = (msg["method"].as_str(), msg.get("id")) {
            let Some((ask, kind, rules)) = ask_of(method, &msg["params"], &turn.files) else {
                send(&mut stdin, json!({"id": rpc, "error": {"code": -32601, "message": "not supported"}})).await?;
                continue;
            };
            match ours(req, ask.kind, &rules) {
                Some(decision) => {
                    let answer = Answer { id: ask.id, decision, answers: vec![] };
                    send(&mut stdin, json!({"id": rpc, "result": reply(&kind, &answer)})).await?;
                }
                None => {
                    asked.insert(ask.id.clone(), Pending { rpc: rpc.clone(), kind, rules });
                    let _ = tx.send(AgentEvent::Ask(ask));
                }
            }
            continue;
        }

        if let Some(err) = msg.get("error") {
            bail!("codex: {}", err["message"].as_str().unwrap_or("request failed"));
        }

        match msg["id"].as_u64() {
            Some(1) => {
                send(&mut stdin, json!({"method":"initialized"})).await?;
                let mut params = json!({
                    "cwd": cwd, "sandbox": sandbox_mode, "approvalPolicy": policy,
                });
                // Named only where it is not the user: an app-server from before the field
                // need not know it.
                if reviewer != "user" {
                    params["approvalsReviewer"] = json!(reviewer);
                }
                if let Some(m) = &req.model {
                    params["model"] = json!(m);
                }
                let (method, params) = match &req.session_id {
                    Some(id) => {
                        params["threadId"] = json!(id);
                        ("thread/resume", params)
                    }
                    None => ("thread/start", params),
                };
                send(&mut stdin, json!({"id":2,"method":method,"params":params})).await?;
            }
            Some(2) => {
                let id = msg["result"]["thread"]["id"].as_str().context("codex returned no thread id")?;
                let _ = tx.send(AgentEvent::Session(id.to_owned()));
                turn.own = id.to_owned();
                if req.compacts() {
                    // Not a prompt: a request of its own, which runs as a turn does.
                    req.ready().await;
                    send(&mut stdin, json!({"id":3,"method":"thread/compact/start","params":{"threadId":id}})).await?;
                    continue;
                }
                // Each attachment is named by path; images also go inline as data URLs.
                let prompt = crate::attachment::prompt_with_paths(&req.prompt, &req.attachments);
                let mut start = json!({
                    "threadId": id,
                    "input":[{"type":"text","text":prompt,"text_elements":[]}],
                });
                for a in req.attachments.iter().filter(|a| a.inline_image()) {
                    start["input"].as_array_mut().unwrap().push(json!({"type":"image","url":a.data_url()?}));
                }
                if let Some(tier) = &req.service_tier {
                    start["serviceTier"] = json!(tier);
                }
                let level = req.effort.as_deref().unwrap_or(crate::catalog::DEFAULT_LEVEL);
                if let (Some(e), _) = crate::catalog::effort_args(req.provider, level) {
                    start["effort"] = json!(e);
                }
                if let (_, Some(k)) = crate::catalog::effort_args(req.provider, level) {
                    start["input"][0]["text"] = json!(format!("{k}\n\n{prompt}"));
                }
                req.ready().await;
                send(&mut stdin, json!({"id":3,"method":"turn/start","params":start})).await?;
            }
            _ => {}
        }

        let (Some(method), p) = (msg["method"].as_str(), &msg["params"]) else { continue };
        // A request was settled without us: it timed out, or the turn was stopped.
        if method == "serverRequest/resolved" {
            let gone: Vec<String> = asked.iter().filter(|(_, pending)| pending.rpc == p["requestId"]).map(|(id, _)| id.clone()).collect();
            for id in gone {
                asked.remove(&id);
                let _ = tx.send(AgentEvent::AskGone(id));
            }
        }
        for event in turn.told(method, p) {
            let _ = tx.send(event);
        }
        match turn.left() {
            Some(Duration::ZERO) => break,
            Some(more) => leave = leave.or_else(|| Some(Instant::now() + more)),
            None => leave = None,
        }
    }
    if turn.over && !turn.failed {
        // Codex reports no price here; the turn is still counted under its model.
        for (model, input_tokens, output_tokens) in turn.spent(req.model.as_deref().unwrap_or("codex")) {
            let _ = tx.send(AgentEvent::Cost { model, cost_usd: 0.0, input_tokens, output_tokens });
        }
    }
    // With the turn over nothing waits for an answer any more.
    for (id, _) in asked.drain() {
        let _ = tx.send(AgentEvent::AskGone(id));
    }
    drop(stdin);
    let _ = child.kill().await;
    Ok(())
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

/// A request Codex waits on.
struct Pending {
    /// The JSON-RPC id the answer goes back under.
    rpc: Value,
    kind: Asked,
    /// What "always allow this session" allows (see [`RULE`]).
    rules: Vec<String>,
}

/// The rules that "always allow this session" leaves start with this. Codex forgets what it
/// was allowed with its process, which lasts one turn here: the app keeps the rules and hands
/// them to the thread's later turns ([`TurnRequest::allowed`]). A command is allowed by its
/// exact words and a change by its files; a request that names neither is asked each time.
pub(crate) const RULE: &str = "codex-";

fn command_rule(command: &str) -> String {
    format!("{RULE}command:{command}")
}

fn file_rule(path: &str) -> String {
    format!("{RULE}file:{path}")
}

/// The answer to a request that needs no user: what was allowed for the session in an earlier
/// turn, and what comes where the mode does not ask (allowed under full access, as the
/// Electron app does it; refused where nobody is there). Questions are put wherever somebody is.
fn ours(req: &TurnRequest, kind: AskKind, rules: &[String]) -> Option<Decision> {
    match kind {
        AskKind::Questions => (!req.two_way()).then_some(Decision::Decline),
        _ if !rules.is_empty() && rules.iter().all(|rule| req.allowed.contains(rule)) => Some(Decision::Approve),
        _ if req.can_ask() => None,
        _ => Some(if req.access == Access::Full { Decision::Approve } else { Decision::Decline }),
    }
}

/// How a request wants its answer.
#[derive(Clone, Debug, PartialEq)]
enum Asked {
    /// `item/commandExecution/requestApproval` and `item/fileChange/requestApproval`.
    Approval,
    /// `execCommandApproval` and `applyPatchApproval`: the app-server's earlier names.
    LegacyApproval,
    /// `item/tool/requestUserInput`: each question's text with the id its answer goes under.
    Questions(Vec<(String, String)>),
}

/// A request of the app-server that the user answers: what to show them, and how the answer
/// is to be worded, and the rules that allow the like of it (see [`RULE`]). `files`: the files
/// of the changes announced so far, by the item.
fn ask_of(method: &str, p: &Value, files: &HashMap<String, Vec<String>>) -> Option<(Ask, Asked, Vec<String>)> {
    let words = |v: &Value| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let leave = |id: String, kind: AskKind, tool: &str, detail: Option<String>| Ask { id, kind, tool: tool.to_owned(), detail: detail.unwrap_or_default(), questions: vec![], offers: vec![] };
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
            let detail = (!paths.is_empty()).then(|| short(&paths.join(", "), 160)).or_else(|| words(&p["reason"])).or_else(|| words(&p["grantRoot"]));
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
            let detail = (!paths.is_empty()).then(|| short(&paths.join(", "), 160)).or_else(|| words(&p["reason"]));
            (leave(id, AskKind::FileChange, "Edit", detail), Asked::LegacyApproval, paths.iter().map(|path| file_rule(path)).collect())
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
            (Ask { id, kind: AskKind::Questions, tool: "request_user_input".into(), detail: String::new(), questions, offers: vec![] }, Asked::Questions(ids), vec![])
        }
        _ => return None,
    })
}

/// The result an answered request is settled with.
fn reply(kind: &Asked, answer: &Answer) -> Value {
    match kind {
        Asked::Approval => json!({"decision": match answer.decision {
            Decision::Approve => "accept",
            Decision::ApproveForSession => "acceptForSession",
            Decision::Decline => "decline",
            Decision::Cancel => "cancel",
        }}),
        Asked::LegacyApproval => json!({"decision": match answer.decision {
            Decision::Approve => json!("approved"),
            Decision::ApproveForSession => json!("approved_for_session"),
            Decision::Decline => json!({"denied": {"rejection": "User declined the request."}}),
            Decision::Cancel => json!("abort"),
        }}),
        // Each answer under its question's id; a question that was not answered has none.
        Asked::Questions(ids) => {
            let answered = matches!(answer.decision, Decision::Approve | Decision::ApproveForSession);
            let given = ids.iter().filter(|_| answered).filter_map(|(question, id)| {
                let (_, said) = answer.answers.iter().find(|(asked, _)| asked == question)?;
                Some((id.clone(), json!({"answers": [said]})))
            });
            json!({"answers": given.collect::<serde_json::Map<String, Value>>()})
        }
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

    send(&mut stdin, json!({"id":1,"method":"initialize","params":{
        "clientInfo":{"name":"polaris","title":"Polaris","version":env!("CARGO_PKG_VERSION")}}})).await?;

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

/// The item that stands for summing the talk up.
const COMPACTION: &str = "contextCompaction";

/// Items that are tool calls rather than chat text: (id, name, summary).
pub(super) fn tool_item(item: &Value) -> Option<(String, String, String)> {
    let ty = item["type"].as_str()?;
    if matches!(ty, "userMessage" | "agentMessage" | "reasoning" | "plan" | "hookPrompt" | COMPACTION) {
        return None;
    }
    let id = item["id"].as_str()?.to_owned();
    let summary = match ty {
        "commandExecution" => short(item["command"].as_str().unwrap_or_default(), 160),
        "fileChange" => item["changes"]
            .as_array()
            .map(|c| c.iter().filter_map(|x| x["path"].as_str()).collect::<Vec<_>>().join(", "))
            .map(|s| short(&s, 160))
            .unwrap_or_default(),
        _ => short(&item.to_string(), 120),
    };
    let name = match ty {
        "commandExecution" => "Bash".to_owned(),
        "fileChange" => "Edit".to_owned(),
        other => other.to_owned(),
    };
    Some((id, name, summary))
}

/// How such a call ended.
pub(super) fn tool_result(item: &Value) -> Option<AgentEvent> {
    let (id, ..) = tool_item(item)?;
    let is_error = item["status"] == "failed" || item["exitCode"].as_i64().is_some_and(|c| c != 0);
    Some(AgentEvent::ToolResult { id, output: item["aggregatedOutput"].as_str().unwrap_or_default().to_owned(), is_error })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(access: Access, somebody_answers: bool) -> TurnRequest {
        super::super::test_request(crate::model::ProviderKind::Codex, access, somebody_answers)
    }

    fn answer(decision: Decision) -> Answer {
        Answer { id: "x".into(), decision, answers: vec![] }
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

    #[test]
    fn leave_for_a_command_is_put_to_the_user() {
        let none = HashMap::new();
        let p = json!({"threadId":"t","turnId":"u","itemId":"call_1","approvalId":null,"command":"npm test -- checkout","cwd":"/p","reason":"Run the tests outside the sandbox?","startedAtMs":1});
        let (ask, kind, rules) = ask_of("item/commandExecution/requestApproval", &p, &none).unwrap();
        assert_eq!(ask, Ask { id: "call_1".into(), kind: AskKind::Command, tool: "Bash".into(), detail: "npm test -- checkout".into(), questions: vec![], offers: vec![] });
        assert_eq!(kind, Asked::Approval);
        assert_eq!(rules, ["codex-command:npm test -- checkout"]);
        // A request of its own name is answered under that; without a command the reason says
        // it, and nothing is allowed for later: the same reason may stand for another command.
        let p = json!({"itemId":"call_1","approvalId":"appr_7","reason":"Needs the network"});
        let (ask, _, rules) = ask_of("item/commandExecution/requestApproval", &p, &none).unwrap();
        assert_eq!((ask.id.as_str(), ask.detail.as_str(), rules.len()), ("appr_7", "Needs the network", 0));
        // The earlier names of the same.
        let p = json!({"conversationId":"t","callId":"call_2","command":["git","push"],"cwd":"/p","parsedCmd":[]});
        let (ask, kind, rules) = ask_of("execCommandApproval", &p, &none).unwrap();
        assert_eq!((ask.id.as_str(), ask.kind, ask.detail.as_str(), kind), ("call_2", AskKind::Command, "git push", Asked::LegacyApproval));
        assert_eq!(rules, ["codex-command:git push"]);
        // What is not a request for the user.
        assert!(ask_of("item/commandExecution/requestApproval", &json!({}), &none).is_none());
        assert!(ask_of("mcpServer/elicitation/request", &json!({"itemId":"i"}), &none).is_none());
    }

    #[test]
    fn leave_for_a_file_change_names_the_files() {
        // The request names only the item: the files are those the item was announced with.
        let files = HashMap::from([("fc_1".to_owned(), vec!["src/a.rs".to_owned(), "src/b.rs".to_owned()])]);
        let p = json!({"threadId":"t","turnId":"u","itemId":"fc_1","reason":null,"startedAtMs":1});
        let (ask, kind, rules) = ask_of("item/fileChange/requestApproval", &p, &files).unwrap();
        assert_eq!(ask, Ask { id: "fc_1".into(), kind: AskKind::FileChange, tool: "Edit".into(), detail: "src/a.rs, src/b.rs".into(), questions: vec![], offers: vec![] });
        assert_eq!((kind, rules), (Asked::Approval, vec!["codex-file:src/a.rs".to_owned(), "codex-file:src/b.rs".to_owned()]));
        // A change whose files are not known says why it asks, and is asked each time.
        let unknown = json!({"itemId":"fc_9","reason":"Write outside the workspace","grantRoot":"/etc"});
        let (ask, _, rules) = ask_of("item/fileChange/requestApproval", &unknown, &files).unwrap();
        assert_eq!((ask.detail.as_str(), rules.len()), ("Write outside the workspace", 0));
        let patch = json!({"conversationId":"t","callId":"call_3","fileChanges":{"src/b.rs":{"type":"update","unified_diff":""},"src/a.rs":{"type":"add","content":""}}});
        let (ask, kind, rules) = ask_of("applyPatchApproval", &patch, &files).unwrap();
        assert_eq!((ask.id.as_str(), ask.kind, ask.detail.as_str(), kind), ("call_3", AskKind::FileChange, "src/a.rs, src/b.rs", Asked::LegacyApproval));
        assert_eq!(rules, ["codex-file:src/a.rs", "codex-file:src/b.rs"]);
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
        let (ask, kind, rules) = ask_of("item/tool/requestUserInput", &p, &HashMap::new()).unwrap();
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
        assert!(ask_of("item/tool/requestUserInput", &json!({"itemId":"q_2","questions":[]}), &HashMap::new()).is_none());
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

    #[test]
    fn classifies_items() {
        let cmd = json!({"type":"commandExecution","id":"i1","command":"ls"});
        assert_eq!(tool_item(&cmd), Some(("i1".into(), "Bash".into(), "ls".into())));
        assert!(tool_item(&json!({"type":"agentMessage","id":"i2"})).is_none());
        // Summing the talk up is told as such (`Compaction`), not as a step with raw JSON.
        assert!(tool_item(&json!({"type":"contextCompaction","id":"i3"})).is_none());
    }
}
