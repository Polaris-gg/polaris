//! Codex: `codex app-server`, JSON-RPC (one JSON object per line) over stdio.
//! A process stays for as long as something goes on in it: a turn, or what one left running in
//! the background (`codex/talk.rs`). After that the conversation continues in another one with
//! `thread/resume`, or from an earlier turn of it in a copy (`thread/fork`; see `marks.rs`).
//!
//! Where the user can be asked, Codex asks before it acts as the access mode says: the
//! app-server then sends requests of its own (`codex/asks.rs`), which wait over the composer until
//! they are answered (the Electron app's `CodexAdapterV2`). What the user says while the turn runs
//! goes to that turn (`codex/steer.rs`).

mod agents;
mod asks;
mod items;
mod program;
mod steer;
mod talk;
mod turn;
mod work;

pub(super) use asks::RULE;

use super::ended::gone;
use super::leaving::{Held, SESSION_LIMIT};
use super::{AgentEvent, TurnRequest};
use crate::catalog::Access;
use anyhow::{Context, Result, bail};
use program::Program;
use serde_json::{Value, json};
use std::process::Stdio;
use talk::Talk;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc::UnboundedSender;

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
/// mode, so when one `goes_on`, the usual one is named too. `model`: what the thread runs, which a
/// mode has to name. `None`: nothing has to be said, or without a model nothing can be.
fn mode(req: &TurnRequest, model: &Value, effort: &Value, goes_on: bool) -> Option<Value> {
    let model = model.as_str().or(req.model.as_deref()).filter(|_| req.plan || goes_on)?;
    // Codex has instructions of its own for either.
    let settings = json!({"model": model, "reasoning_effort": effort, "developer_instructions": null});
    Some(json!({"mode": if req.plan { "plan" } else { "default" }, "settings": settings}))
}

pub async fn run(req: &TurnRequest, tx: &UnboundedSender<AgentEvent>) -> Result<()> {
    let program = super::program(req)
        .context("`codex` was not found on PATH. Install Codex first.")?;
    let held = Held::new();
    if let Some(session) = req.from.as_ref().map(|from| &from.session).or(req.session_id.as_ref()) {
        // The program of a turn that was stopped may be on its way out of it.
        held.alone_in(session, SESSION_LIMIT).await;
    }
    let child = super::spawn_command(req, &program, &["app-server".into()], &[])?
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("could not start codex")?;
    let mut program = Program::new(child, held)?;
    if talk(req, tx, &mut program).await? {
        program.leave().await;
        return Ok(());
    }
    Err(program.why().await)
}

/// `false`: the program ended in the middle of something.
async fn talk(req: &TurnRequest, tx: &UnboundedSender<AgentEvent>, program: &mut Program) -> Result<bool> {
    let Program { child: Some(child), lines: Some(lines), input: Some(input), held: Some(held), turn, .. } = program else { return Ok(false) };
    tokio::select! {
        left = Talk::new(req, tx, held, input, turn).run(lines) => left,
        () = gone(child) => Ok(false),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn request(access: Access, somebody_answers: bool) -> TurnRequest {
        super::super::test_request(crate::model::ProviderKind::Codex, access, somebody_answers)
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
    fn a_turn_names_its_mode_where_the_thread_may_be_in_the_other() {
        let mut req = request(Access::Supervised, true);
        assert_eq!(mode(&req, &json!("gpt"), &json!("high"), false), None, "a new thread that builds");
        assert_eq!(mode(&req, &json!("gpt"), &json!("high"), true).unwrap()["mode"], "default");
        req.plan = true;
        assert_eq!(mode(&req, &json!("gpt"), &json!("high"), false), Some(json!({"mode": "plan", "settings": {"model": "gpt", "reasoning_effort": "high", "developer_instructions": null}})));
        assert_eq!(mode(&req, &Value::Null, &json!("high"), true), None, "nobody knows its model");
    }
}
