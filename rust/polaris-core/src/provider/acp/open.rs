//! How a session of an ACP agent is opened: the greeting, the sign-in, and the mode it is put into.

use super::conn::Conn;
use super::turn::Turn;
use super::{AcpSpec, plans};
use crate::catalog::Access;
use crate::model::Planning;
use crate::provider::{AgentEvent, Prompt, TurnRequest};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::process::Stdio;

pub(super) const TO_BUILD: &str = "Switch the thread to Build to go on.";

pub(super) fn not_planning(spec: &AcpSpec, why: &anyhow::Error) -> anyhow::Error {
    let why = format!("{why:#}");
    anyhow::anyhow!("{} would not go into its plan mode: {}. {TO_BUILD}", spec.name, why.trim_end_matches('.'))
}

/// Puts the session of an agent that is not known here into plan mode, or out of it again
/// ([`Plans::Found`]). What it was on before stays with the thread, for the way back. Where the
/// session has nothing for it, what the agent is to hear in words comes back: whether it plans.
pub(super) async fn switch(conn: &mut Conn, turn: &mut Turn<'_>, session: &str, started: &mut Value, req: &TurnRequest) -> Result<Option<bool>> {
    let places = plans::places(started);
    let known = req.planning.as_ref().filter(|known| known.session == session);
    let (set, before) = match req.plan {
        true => plans::into_plan(&places),
        false => (plans::out_of_plan(&places, known.map_or(&[], |known| &known.before)), vec![]),
    };
    // A command of the agent's own goes without words: the next prompt brings them.
    let mut kept = !req.plan && places.is_empty() && crate::plan::bare(&req.prompt);
    for (option, value) in set {
        let (method, params) = match option {
            Some(id) => ("session/set_config_option", json!({"sessionId": session, "configId": id, "value": value})),
            None => ("session/set_mode", json!({"sessionId": session, "modeId": value})),
        };
        match conn.call_within(method, params, turn).await {
            Ok(answer) if answer["configOptions"].is_array() => started["configOptions"] = answer["configOptions"].clone(),
            Ok(_) => {}
            // Going on would build what was only to be planned.
            Err(e) if req.plan => return Err(e),
            // It plans on, and changes nothing. The next turn tries again.
            Err(_) => kept = true,
        }
    }
    // It may plan for several turns: what it was on before the first of them counts.
    if req.plan && (known.is_none() || !before.is_empty()) {
        turn.tell(AgentEvent::Planning(Some(Planning { session: session.to_owned(), before })));
    } else if !req.plan && known.is_some() && !kept {
        turn.tell(AgentEvent::Planning(None));
    }
    Ok((places.is_empty() && (req.plan || known.is_some())).then_some(req.plan))
}

pub(super) async fn hello(conn: &mut Conn, turn: &mut Turn<'_>, spec: &AcpSpec) -> Result<Value> {
    conn.call_within("initialize", greeting(spec, turn.answering), turn).await.with_context(|| format!("{} did not start", spec.name))
}

/// What the agent is told of this client. `answering`: somebody is there to answer.
fn greeting(spec: &AcpSpec, answering: bool) -> Value {
    let mut params = json!({
        "protocolVersion": 1,
        "clientCapabilities": {
            // No file-system or terminal methods: the agent uses its own tools in the folder.
            "fs": {"readTextFile": false, "writeTextFile": false},
            "terminal": false,
            // An agent reports how it sums the talk up only to a client that says it follows.
            "session": {"compaction": {}},
        },
        "clientInfo": {"name": "polaris", "title": "Polaris", "version": env!("CARGO_PKG_VERSION")},
    });
    if !spec.client_meta.is_null() {
        params["clientCapabilities"]["_meta"] = spec.client_meta.clone();
    }
    if spec.forms && answering {
        params["clientCapabilities"]["elicitation"] = json!({"form": {}});
    }
    if !spec.init_meta.is_null() {
        params["_meta"] = spec.init_meta.clone();
    }
    params
}

pub(super) async fn sign_in(conn: &mut Conn, turn: &mut Turn<'_>, spec: &AcpSpec, init: &Value) -> Result<()> {
    if let Some(method) = spec.auth_methods.iter().find(|m| offers(init, m)) {
        conn.call_within("authenticate", json!({"methodId": method}), turn)
            .await
            .with_context(|| format!("{} is not signed in. {}", spec.name, spec.sign_in_hint))?;
    }
    Ok(())
}

pub(super) fn needs_auth(error: &str) -> bool {
    error.to_ascii_lowercase().contains("authentication required")
}

/// Whether it is a command of the agent's, and not one that sums the talk up: OpenCode answers
/// that when it is done.
pub(super) fn is_command(said: &Prompt) -> bool {
    crate::plan::bare(&said.text) && !crate::compaction::asked(&said.text, said.attachments.len())
}

/// Starts the agent only to ask it something, with no session: what it says of itself
/// (`initialize`), or with `method` the answer to that request after signing in.
pub async fn ask(program: &std::path::Path, spec: &AcpSpec, method: Option<&str>) -> Result<Value> {
    let mut child = crate::platform::acmd(program)
        .args(&spec.args)
        .env("PATH", crate::sandbox::path_for(program))
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut conn = Conn::new(&mut child)?;
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut turn = Turn::new(&tx, Access::Supervised);
    let init = hello(&mut conn, &mut turn, spec).await?;
    let answer = match method {
        Some(m) => {
            sign_in(&mut conn, &mut turn, spec, &init).await?;
            conn.call_within(m, json!({}), &mut turn).await?
        }
        None => init,
    };
    drop(conn);
    let _ = child.kill().await;
    Ok(answer)
}

/// What an ACP prompt carries: the text (attachments named by path) and each inline image.
/// `told`: the agent has to hear with it that it is to plan, or no longer.
pub(super) fn prompt_blocks(said: &Prompt, told: Option<bool>) -> Result<Value> {
    let text = crate::attachment::prompt_with_paths(&said.text, &said.attachments);
    let text = told.map_or(text.clone(), |plan| crate::plan::in_words(&text, plan));
    let mut blocks = vec![json!({"type": "text", "text": text})];
    for a in said.attachments.iter().filter(|a| a.inline_image()) {
        blocks.push(json!({"type": "image", "data": a.base64()?, "mimeType": a.mime}));
    }
    Ok(Value::Array(blocks))
}

pub(super) fn offers(init: &Value, method: &str) -> bool {
    init["authMethods"].as_array().is_some_and(|m| m.iter().any(|x| x["id"] == method))
}

/// `session/resume` continues without replaying; `session/load` is the older way.
pub(super) fn session_resume_method(caps: &Value) -> Option<&'static str> {
    if !caps["sessionCapabilities"]["resume"].is_null() {
        Some("session/resume")
    } else if caps["loadSession"] == true {
        Some("session/load")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_hears_what_this_client_follows() {
        let mut spec = crate::provider::opencode::spec(Access::Full);
        spec.forms = true;
        let told = |answering: bool| greeting(&spec, answering)["clientCapabilities"].clone();
        assert!(told(false)["session"]["compaction"].is_object(), "OpenCode reports a compaction only then");
        assert_eq!(told(false)["fs"], json!({"readTextFile": false, "writeTextFile": false}));
        assert!(told(false)["elicitation"].is_null() && told(true)["elicitation"]["form"].is_object(), "a form needs somebody to fill it in");
    }
}
