//! A client for the Agent Client Protocol (ACP): JSON-RPC, one object per line, over an agent's
//! stdio. One process per turn, continued with `session/resume` (or `session/load`).
//!
//! Antigravity, Cursor, Grok Build and the agents added in Settings use it, each with its own
//! [`AcpSpec`]. The flow follows the Electron app's `AcpSessionRuntime`/`AntigravityAcpSupport`:
//! `initialize` → `authenticate` → `session/new|resume` → model and mode → `session/prompt`,
//! turning `session/update` notifications into [`AgentEvent`]s.
//!
//! A permission request goes to the user where somebody is there and the access level asks
//! (see [`needs_user`], after the Electron app's `acpPermissionDisposition`); otherwise the
//! access level answers it: see [`pick_option`].
//!
//! A turn that is stopped ends with its process, which is killed; an agent that keeps a record
//! of its sessions is told first and left to finish ([`Stop::Cancel`]). Such agents are counted
//! while they are at a turn ([`left`]): a turn that goes on in a session waits for the agent of
//! the turn before, and an app that closes waits for them all.

mod own;
mod plans;
mod subs;
mod wakes;

use self::own::{Own, Whose};
pub use self::plans::{PlanMode, Plans};
use self::subs::Subs;
use self::wakes::{News, Wakes};
use super::{ASKED, AgentEvent, Answer, Ask, AskKind, Choice, Decision, GIVEN, Offer, Question, SubState, TurnRequest, next_answer, session_gone, short, whole};
use crate::catalog::Access;
use crate::compaction::Compaction;
use crate::model::Planning;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{ChildStdin, ChildStdout};
use tokio::sync::mpsc::UnboundedSender;

/// How long the start-up calls may take. A sign-in that would open a browser never answers.
const SETUP_LIMIT: Duration = Duration::from_secs(45);

/// What differs between agents that speak ACP.
#[derive(Clone, Debug)]
pub struct AcpSpec {
    /// Shown in errors: "Antigravity".
    pub name: String,
    /// The program, when it is not the provider's own CLI.
    pub command: Option<String>,
    /// Arguments after the program: `["acp"]`.
    pub args: Vec<OsString>,
    /// Variables the agent is started with.
    pub env: Vec<(String, String)>,
    /// The `authenticate` methods to use, the first one the agent offers.
    pub auth_methods: &'static [&'static str],
    /// Said when the agent wants a sign-in it cannot do here.
    pub sign_in_hint: String,
    /// The agent's own mode for an access level (`session/set_mode`).
    pub mode_for: fn(Access) -> Option<&'static str>,
    /// `clientCapabilities._meta` and `_meta` of `initialize`, where an agent wants something said.
    pub client_meta: Value,
    pub init_meta: Value,
    pub effort: Effort,
    pub asks: Asks,
    pub calls: Calls,
    pub stop: Stop,
    /// The agent may put a form to the user (`elicitation/create`), which is how OpenCode asks
    /// its own questions: said to it only where somebody is there to answer.
    pub forms: bool,
    /// Its sub-agents work in sessions of their own that can outlast the prompt (OpenCode):
    /// how the turn keeps up with them.
    pub family: Option<Family>,
    /// How it is told to plan first.
    pub plan: Plans,
}

/// An agent whose sub-agents work in the background. OpenCode's tool that starts one returns
/// at once: the prompt is answered while they still work, and when one reports, the session
/// that started it goes on by itself, outside any prompt, with nothing on the line to mark
/// the end of that. So the turn stays until the agent's own records say that nothing is left
/// ([`Conn::follow`]), and a stop reaches each of them ([`settle`]): telling only the prompt
/// leaves them at work, and they wake the session again.
///
/// The same goes for a command of its own: OpenCode answers the prompt as soon as it has taken
/// the command, and the session works on it after that ([`only_taken`]).
#[derive(Clone, Copy, Debug)]
pub struct Family {
    /// Which of `sessions` (the turn's own, then those of the sub-agents the agent told of)
    /// still have work by its records, where `since` (ms since 1970) is when the turn began;
    /// `None` when the records cannot be read.
    pub busy: fn(sessions: &[String], since: u64) -> Option<Vec<String>>,
}

/// When an agent says what a tool call is about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Calls {
    /// With the call, as ACP has it.
    #[default]
    Plain,
    /// OpenCode announces a call while the model still writes its input (`pending`, under the
    /// tool's bare name), and says what it does when it starts: the step waits for that.
    InputLater,
}

/// How a turn that is stopped ends for the agent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stop {
    /// Its process is killed.
    #[default]
    Kill,
    /// It is told (`session/cancel`) and left to finish ([`wind_down`]). OpenCode records a
    /// turn that was told as interrupted. One whose process just died it takes for unfinished
    /// work: its background service takes the turn up again the next time it starts in that
    /// folder, and runs it to its end with nobody there (seen with 2.6.7).
    Cancel,
}

/// How an agent's permission requests differ from the plain protocol.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Asks {
    /// As ACP says.
    #[default]
    Plain,
    /// Antigravity names the answers its own way and warns of some of them.
    Antigravity,
    /// Grok Build: under Auto it asks only what its own check refused, and only one of its
    /// "always" answers ends with the session.
    Grok,
}

/// How an agent is told the reasoning level; ACP has no one way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effort {
    /// It has none, or takes it another way.
    None,
    /// `_meta.reasoningEffort` beside the model (`session/set_model`).
    WithModel,
    /// A session config option of its own.
    ConfigOption,
}

/// How a turn ended, for a driver that tells more of it than the protocol has words for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ended {
    pub session: String,
    /// Tokens in and out, as the prompt's answer counts them.
    pub tokens: Option<(u64, u64)>,
    /// What the session has cost so far, where the agent says so (`usage_update`).
    pub spent: Option<f64>,
    /// The context window: the tokens in it and its size, as far as the agent said.
    pub context: (Option<u64>, Option<u64>),
    /// The turn stayed for its sub-agents, or for a command ([`Family`]): what they and the
    /// session did after the prompt's answer is in none of the counts above.
    pub followed: bool,
}

pub async fn run(req: &TurnRequest, tx: &UnboundedSender<AgentEvent>, spec: &AcpSpec) -> Result<()> {
    let ended = drive(req, tx, spec).await?;
    if let Some((input, output)) = ended.tokens {
        let model = req.model.clone().unwrap_or_else(|| spec.name.to_ascii_lowercase());
        let _ = tx.send(AgentEvent::Cost { model, cost_usd: 0.0, input_tokens: input, output_tokens: output });
    }
    Ok(())
}

/// One turn, from starting the agent to its leaving. What the turn cost is the caller's to say.
pub async fn drive(req: &TurnRequest, tx: &UnboundedSender<AgentEvent>, spec: &AcpSpec) -> Result<Ended> {
    let name = spec.command.as_deref().unwrap_or(req.provider.binary());
    let program = super::program_named(req, name)
        .with_context(|| format!("`{name}` was not found on PATH. Install {} first.", spec.name))?;
    let envs: Vec<(&str, String)> = spec.env.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    let mut cmd = super::spawn_command(req, &program, &spec.args, &envs)?;
    let child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("could not start {}", spec.name))?;
    let mut link = Link::new(child, spec.stop)?;
    let conn = link.conn.as_mut().context("no connection")?;
    let mut turn = Turn::of(tx, req, spec.asks);
    (turn.tools, turn.subs) = (Tools::new(spec.calls), Subs::new(spec.calls));
    turn.paragraphs = spec.family.is_some() || spec.asks == Asks::Grok;
    turn.plans = spec.plan;
    let began = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64);

    let init = hello(conn, &mut turn, spec).await?;
    sign_in(conn, &mut turn, spec, &init).await?;

    // A message sent into a running turn stops that turn and goes on in its session at once:
    // the agent that is on its way out of the session leaves first, so two of them are never
    // at it together.
    if let (Some(held), Some(session)) = (&link.held, &req.session_id) {
        held.alone_in(session, SESSION_LIMIT).await;
    }
    let new = json!({"cwd": req.project_dir.to_string_lossy(), "mcpServers": []});
    let caps = &init["agentCapabilities"];
    let (method, mut params) = (session_resume_method(caps).filter(|_| req.session_id.is_some()).unwrap_or("session/new"), new.clone());
    if let Some(id) = req.session_id.as_ref().filter(|_| method != "session/new") {
        params["sessionId"] = json!(id);
    }
    // `session/load` replays the whole conversation as updates: those are not new output.
    turn.replaying = method == "session/load";
    let mut started = conn.call_within(method, params, &mut turn).await;
    turn.replaying = false;
    // It cannot go on with a session at all, or does not have this one any more: it is told the
    // talk in a new one.
    let gone = started.as_ref().is_err_and(|e| session_gone(&format!("{e:#}")));
    let anew = req.begun_anew().filter(|_| gone || method == "session/new");
    if gone && anew.is_some() {
        started = conn.call_within("session/new", new, &mut turn).await;
    }
    let req = anew.as_ref().unwrap_or(req);
    let mut started = match started.with_context(|| format!("{} would not open the session", spec.name)) {
        Err(e) if needs_auth(&format!("{e:#}")) => bail!("{} is not signed in. {}", spec.name, spec.sign_in_hint),
        other => other?,
    };

    let session_id = started["sessionId"].as_str().or(req.session_id.as_deref()).context("the agent returned no session id")?.to_owned();
    let _ = tx.send(AgentEvent::Session(session_id.clone()));
    turn.session = Some(session_id.clone());
    if let Some(held) = &link.held {
        held.enter(&session_id);
    }
    conn.family = spec.family.map(|family| (family, session_id.clone(), began));

    // Before the model: the session keeps its mode from the turn before, and a mode may bring
    // a model of its own.
    let mut told = None;
    match spec.plan {
        Plans::Option(mode) => match plans::plan_value(&started["configOptions"], mode, req.plan) {
            Ok(None) => {}
            Ok(Some(value)) => {
                let answer = conn.call_within("session/set_config_option", json!({"sessionId": session_id, "configId": mode.option, "value": value}), &mut turn).await?;
                if answer["configOptions"].is_array() {
                    started["configOptions"] = answer["configOptions"].clone();
                }
            }
            // Going on would build what was only to be planned.
            Err(()) => bail!("{} offers no plan mode here. {TO_BUILD}", spec.name),
        },
        Plans::Found => told = switch(conn, &mut turn, &session_id, &mut started, req).await.map_err(|e| not_planning(spec, &e))?,
        Plans::Not | Plans::Mode(_) => {}
    }
    if let Some(model) = req.model.as_deref().filter(|m| !matches!(*m, "default" | "Default")) {
        let meta = match (spec.effort, req.effort.as_deref()) {
            (Effort::WithModel, Some(level)) => json!({"reasoningEffort": level}),
            _ => Value::Null,
        };
        let answer = select_model(conn, &mut turn, &session_id, &started, model, meta).await?;
        // Another model has other options.
        if answer["configOptions"].is_array() {
            started["configOptions"] = answer["configOptions"].clone();
        }
    }
    if let (Effort::ConfigOption, Some(level)) = (spec.effort, req.effort.as_deref())
        && let Some((id, value)) = effort_option(&started["configOptions"], level)
    {
        conn.call_within("session/set_config_option", json!({"sessionId": session_id, "configId": id, "value": value}), &mut turn).await?;
    }
    let planning = match spec.plan {
        Plans::Mode(mode) if req.plan => Some(mode),
        _ => None,
    };
    if let Some(mode) = planning.or((spec.mode_for)(req.access)) {
        // A mode the agent lacks is not a failure: permission requests are answered anyway.
        // Only planning it could not do without: it would build.
        let set = conn.call_within("session/set_mode", json!({"sessionId": session_id, "modeId": mode}), &mut turn).await;
        if let (Err(e), Some(_)) = (set, planning) {
            return Err(not_planning(spec, &e));
        }
    }

    req.ready().await;
    // Not every agent says so when it sums the talk up, even when that is what it was asked for:
    // the line begins here, and the end of the turn ends it (`compaction::settle`).
    if req.compacts() {
        let _ = tx.send(AgentEvent::Compaction(Compaction::Running));
    }
    let prompt = prompt_blocks(req, told)?;
    // From here on: a stop that comes before the answer has to reach the command's work too.
    conn.commanded = is_command(req);
    let mut params = json!({"sessionId": session_id, "prompt": prompt});
    if spec.asks == Asks::Grok {
        // The name by which it says that the prompt is over ([`completed`]).
        let name = format!("polaris-{began}");
        params["_meta"] = json!({"promptId": name, "requestId": name});
        turn.wakes = Wakes::new(&name);
    }
    let result = conn.call("session/prompt", params, &mut turn).await;
    conn.commanded &= result.as_ref().is_ok_and(only_taken);
    turn.wakes.answered();
    // Sub-agents it left at work go on, and so does a command it only took, and the turn with
    // them ([`Family`]; Grok says itself what it is still at, [`wakes`]). Where the user ended
    // the turn, they end too.
    let followed = match (&result, spec.family) {
        (Ok(answer), Some(family)) if conn.commanded || !conn.kids.seen.is_empty() => match answer["stopReason"] == "cancelled" {
            true => {
                settle(conn).await;
                Ok(false)
            }
            false => conn.follow(&mut turn, family, &session_id, began).await.map(|()| true),
        },
        (Ok(answer), None) if answer["stopReason"] != "cancelled" && turn.wakes.any() => conn.stay(&mut turn).await.map(|()| false),
        _ => Ok(false),
    };
    // Over either way: what still waited for an answer is no longer asked.
    turn.forget();
    let result = match result {
        Err(e) if needs_auth(&format!("{e:#}")) => bail!("{} is not signed in. {}", spec.name, spec.sign_in_hint),
        other => other?,
    };
    let followed = followed?;
    if let Some(note) = stop_note(result["stopReason"].as_str()) {
        let _ = tx.send(AgentEvent::Error(note.to_owned()));
    }
    // Grok counts each prompt by itself, those it began of its own accord too.
    let tokens = usage_of(&result).into_iter().chain(turn.more).reduce(|all, one| (all.0 + one.0, all.1 + one.1));
    let ended = Ended { session: session_id, tokens, spent: turn.spent, context: turn.context, followed };
    link.close().await;
    Ok(ended)
}

const TO_BUILD: &str = "Switch the thread to Build to go on.";

fn not_planning(spec: &AcpSpec, why: &anyhow::Error) -> anyhow::Error {
    let why = format!("{why:#}");
    anyhow::anyhow!("{} would not go into its plan mode: {}. {TO_BUILD}", spec.name, why.trim_end_matches('.'))
}

/// Puts the session of an agent that is not known here into plan mode, or out of it again
/// ([`Plans::Found`]). What it was on before stays with the thread, for the way back. Where the
/// session has nothing for it, what the agent is to hear in words comes back: whether it plans.
async fn switch(conn: &mut Conn, turn: &mut Turn<'_>, session: &str, started: &mut Value, req: &TurnRequest) -> Result<Option<bool>> {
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
        let _ = turn.tx.send(AgentEvent::Planning(Some(Planning { session: session.to_owned(), before })));
    } else if !req.plan && known.is_some() && !kept {
        let _ = turn.tx.send(AgentEvent::Planning(None));
    }
    Ok((places.is_empty() && (req.plan || known.is_some())).then_some(req.plan))
}

async fn hello(conn: &mut Conn, turn: &mut Turn<'_>, spec: &AcpSpec) -> Result<Value> {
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

async fn sign_in(conn: &mut Conn, turn: &mut Turn<'_>, spec: &AcpSpec, init: &Value) -> Result<()> {
    if let Some(method) = spec.auth_methods.iter().find(|m| offers(init, m)) {
        conn.call_within("authenticate", json!({"methodId": method}), turn)
            .await
            .with_context(|| format!("{} is not signed in. {}", spec.name, spec.sign_in_hint))?;
    }
    Ok(())
}

/// The text of a field, where there is any in it.
fn words(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn needs_auth(error: &str) -> bool {
    error.to_ascii_lowercase().contains("authentication required")
}

/// Whether the prompt is a command of the agent's. Summing the talk up is no such one: OpenCode
/// answers that when it is done.
fn is_command(req: &TurnRequest) -> bool {
    req.prompt.trim_start().starts_with('/') && !req.compacts()
}

/// Whether an agent that answered a command has only taken it, and works on it now: it has no
/// tokens to count yet (OpenCode 2.6.7).
fn only_taken(answer: &Value) -> bool {
    matches!(answer["stopReason"].as_str(), Some("end_turn" | "cancelled")) && usage_of(answer).is_none()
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

/// The config option that holds the reasoning level.
pub fn effort_config(options: &Value) -> Option<&Value> {
    let is = |o: &Value, exact: bool| {
        let id = o["id"].as_str().unwrap_or_default().to_ascii_lowercase();
        let name = o["name"].as_str().unwrap_or_default().to_ascii_lowercase();
        if exact { id == "effort" || id == "reasoning" } else { name.contains("effort") || name.contains("reasoning") }
    };
    let selects = || options.as_array().into_iter().flatten().filter(|o| o["options"].is_array());
    selects().find(|o| is(o, true)).or_else(|| selects().find(|o| is(o, false)))
}

/// The values a select option takes, grouped or not.
pub fn option_values(option: &Value) -> Vec<&str> {
    option["options"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|e| match e["options"].as_array() {
            Some(group) => group.iter().filter_map(|g| g["value"].as_str()).collect(),
            None => e["value"].as_str().into_iter().collect::<Vec<_>>(),
        })
        .collect()
}

/// A level under the name Polaris uses for it: `extra-high` is `xhigh`.
pub fn level_name(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "extra-high" | "extra high" | "extra_high" => "xhigh".into(),
        v => v.to_owned(),
    }
}

/// `(config id, value)` that sets `level`, when the model has it.
fn effort_option(options: &Value, level: &str) -> Option<(String, String)> {
    let o = effort_config(options)?;
    let value = option_values(o).into_iter().find(|v| level_name(v) == level)?;
    Some((o["id"].as_str()?.to_owned(), value.to_owned()))
}

/// What an ACP prompt carries: the text (attachments named by path) and each inline image.
/// `told`: the agent has to hear with it that it is to plan, or no longer.
fn prompt_blocks(req: &TurnRequest, told: Option<bool>) -> Result<Value> {
    let text = crate::attachment::prompt_with_paths(&req.prompt, &req.attachments);
    let text = told.map_or(text.clone(), |plan| crate::plan::in_words(&text, plan));
    let mut blocks = vec![json!({"type": "text", "text": text})];
    for a in req.attachments.iter().filter(|a| a.inline_image()) {
        blocks.push(json!({"type": "image", "data": a.base64()?, "mimeType": a.mime}));
    }
    Ok(Value::Array(blocks))
}

fn offers(init: &Value, method: &str) -> bool {
    init["authMethods"].as_array().is_some_and(|m| m.iter().any(|x| x["id"] == method))
}

/// `session/resume` continues without replaying; `session/load` is the older way.
fn session_resume_method(caps: &Value) -> Option<&'static str> {
    if !caps["sessionCapabilities"]["resume"].is_null() {
        Some("session/resume")
    } else if caps["loadSession"] == true {
        Some("session/load")
    } else {
        None
    }
}

/// Picks the thread's model: through the agent's `model` config option when it has one, else
/// `session/set_model`. A model the account does not offer is an error, not a quiet fallback.
async fn select_model(conn: &mut Conn, turn: &mut Turn<'_>, session: &str, started: &Value, model: &str, meta: Value) -> Result<Value> {
    let options = model_values(started);
    if !options.is_empty() && !options.iter().any(|o| o == model) {
        bail!("The model `{model}` is not available for this account. Pick another one.");
    }
    if started["configOptions"].as_array().is_some_and(|o| o.iter().any(|x| x["id"] == "model")) {
        conn.call_within("session/set_config_option", json!({"sessionId": session, "configId": "model", "value": model}), turn).await
    } else {
        let mut params = json!({"sessionId": session, "modelId": model});
        if !meta.is_null() {
            params["_meta"] = meta;
        }
        conn.call_within("session/set_model", params, turn).await
    }
}

/// The model ids a new session offers, from its config option or its `models` list.
fn model_values(started: &Value) -> Vec<String> {
    let mut out = vec![];
    if let Some(opts) = started["configOptions"].as_array() {
        for o in opts.iter().filter(|o| o["id"] == "model") {
            out.extend(option_values(o).into_iter().map(str::to_owned));
        }
    }
    out.extend(started["models"]["availableModels"].as_array().into_iter().flatten().filter_map(|m| m["modelId"].as_str().map(str::to_owned)));
    out
}

fn usage_of(result: &Value) -> Option<(u64, u64)> {
    let u = [&result["usage"], &result["_meta"]["usage"]].into_iter().find(|u| u.is_object())?;
    let n = |keys: &[&str]| keys.iter().find_map(|k| u[*k].as_u64()).unwrap_or(0);
    let (input, output) = (n(&["inputTokens", "input_tokens"]), n(&["outputTokens", "output_tokens"]));
    (input + output > 0).then_some((input, output))
}

/// A turn that did not end normally says why. `end_turn` is silent.
fn stop_note(reason: Option<&str>) -> Option<&'static str> {
    match reason {
        Some("max_tokens") => Some("The agent stopped: it reached its output limit."),
        Some("max_turn_requests") => Some("The agent stopped: it reached its limit of steps for one turn."),
        Some("refusal") => Some("The agent declined to continue."),
        _ => None,
    }
}

struct Conn {
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    next_id: u64,
    /// The prompt that waits for its answer: its session and its request id.
    prompt: Option<(String, u64)>,
    /// The agent's requests that the user has not answered yet: the request's id, and the
    /// result that turns it down.
    asked: Vec<(Value, Value)>,
    /// The sub-agents the agent told of, where it has a [`Family`].
    kids: Kids,
    /// The prompt is a command, which the agent may work on after its answer ([`only_taken`]).
    commanded: bool,
    /// The family, the turn's session and when the turn began, once the session is open: what
    /// a stop needs to reach the sub-agents ([`settle`]).
    family: Option<(Family, String, u64)>,
}

/// The sessions of an agent's sub-agents, as it tells of them.
#[derive(Debug, Default)]
struct Kids {
    /// Each one it told of, in that order.
    seen: Vec<String>,
    /// Those it has not said to be over.
    open: HashSet<String>,
}

impl Kids {
    /// Takes in what the agent says of a sub-agent's state (OpenCode: `created`, `running`,
    /// then `completed`, `interrupted` or `failed`).
    fn note(&mut self, msg: &Value) {
        let told = &msg["params"];
        let (Some(id), true) = (told["childSessionId"].as_str(), msg["method"] == CHILD_UPDATE && told["type"] == "status") else { return };
        if !self.seen.iter().any(|seen| seen == id) {
            self.seen.push(id.to_owned());
        }
        match told["status"].as_str() {
            Some("created" | "running") => self.open.insert(id.to_owned()),
            _ => self.open.remove(id),
        };
    }
}

/// The agents that are told of a stop ([`Stop::Cancel`]) and are at a turn or on their way out
/// of one, each with the session its turn is in once that is known.
static TOLD: std::sync::LazyLock<std::sync::Mutex<HashMap<u64, Option<String>>>> = std::sync::LazyLock::new(Default::default);

fn told() -> std::sync::MutexGuard<'static, HashMap<u64, Option<String>>> {
    TOLD.lock().unwrap_or_else(|e| e.into_inner())
}

/// One of them, from the start of its turn until it has left.
struct Held(u64);

impl Held {
    fn new() -> Held {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        told().insert(id, None);
        Held(id)
    }

    /// Its turn is in `session`.
    fn enter(&self, session: &str) {
        told().insert(self.0, Some(session.to_owned()));
    }

    /// Waits until no other such agent is in `session`, `limit` at most.
    async fn alone_in(&self, session: &str, limit: Duration) -> bool {
        wait(limit, || !told().iter().any(|(id, s)| *id != self.0 && s.as_deref() == Some(session))).await
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        told().remove(&self.0);
    }
}

async fn wait(limit: Duration, done: impl Fn() -> bool) -> bool {
    let until = tokio::time::Instant::now() + limit;
    loop {
        if done() {
            return true;
        }
        if tokio::time::Instant::now() >= until {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Waits until every agent that is told of a stop has left, `limit` at most; `false` when one
/// was still there then. An app that closes while such a turn runs stops the turn and waits
/// here before it goes: the agent's process dies with the app, and OpenCode goes on with a
/// turn that just died the next time its service starts.
pub async fn left(limit: Duration) -> bool {
    wait(limit, || told().is_empty()).await
}

/// How long a turn waits for the agent of the turn before to leave its session.
const SESSION_LIMIT: Duration = Duration::from_secs(12);

/// The agent's process and the line to it, for as long as the turn runs. Dropped before the
/// turn is over (the user stopped it, or it failed), an agent that is to be told of a stop
/// ([`Stop::Cancel`]) is wound down on the side; any other dies with its process.
struct Link {
    conn: Option<Conn>,
    child: Option<tokio::process::Child>,
    stop: Stop,
    /// Counted among those that are told ([`left`]) until it has gone.
    held: Option<Held>,
}

impl Link {
    fn new(mut child: tokio::process::Child, stop: Stop) -> Result<Link> {
        Ok(Link { conn: Some(Conn::new(&mut child)?), child: Some(child), stop, held: (stop == Stop::Cancel).then(Held::new) })
    }

    /// The turn is over: the agent goes.
    async fn close(mut self) {
        let (Some(conn), Some(mut child)) = (self.conn.take(), self.child.take()) else { return };
        match self.stop {
            Stop::Kill => {
                drop(conn);
                let _ = child.kill().await;
            }
            Stop::Cancel => leave(conn, child).await,
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let (Some(conn), Some(child)) = (self.conn.take(), self.child.take()) else { return };
        // Somewhere that outlives the turn. Where there is no such place, or the agent is not
        // one to be told, `child` is killed as it drops here.
        if self.stop == Stop::Cancel && let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let held = self.held.take();
            runtime.spawn(async move {
                wind_down(conn, child).await;
                drop(held);
            });
        }
    }
}

/// How long a stopped agent may take to say that its prompt is over, and how long to leave
/// once its input is closed. OpenCode gives its own tools five seconds to stop.
const CANCEL_LIMIT: Duration = Duration::from_secs(8);
const LEAVE_LIMIT: Duration = Duration::from_secs(3);

/// Ends a turn the agent's own way: it is told that the prompt is cancelled, its answer to the
/// prompt is waited for (closing its input before that would cut the stop short), its
/// sub-agents are stopped where they work on by themselves ([`settle`]), and then it is left
/// to go.
async fn wind_down(mut conn: Conn, child: tokio::process::Child) {
    if let Some((session, prompt)) = conn.prompt.take() {
        let answered = async {
            conn.send(json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}})).await.ok()?;
            // What it had asked leave for is turned down with the prompt, as the protocol says.
            for (rpc, no) in std::mem::take(&mut conn.asked) {
                conn.send(json!({"jsonrpc": "2.0", "id": rpc, "result": no})).await.ok()?;
            }
            while let Ok(Some(line)) = conn.lines.next_line().await {
                let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
                if let Some(reply) = refusal(&msg) {
                    conn.send(reply).await.ok()?;
                } else if msg["method"].is_string() {
                    conn.kids.note(&msg);
                } else if msg["id"] == prompt {
                    return Some(());
                }
            }
            None
        };
        let _ = tokio::time::timeout(CANCEL_LIMIT, answered).await;
    } else {
        // The prompt was answered and the turn stayed for its sub-agents: what one of them
        // had asked leave for is turned down all the same.
        for (rpc, no) in std::mem::take(&mut conn.asked) {
            let _ = conn.send(json!({"jsonrpc": "2.0", "id": rpc, "result": no})).await;
        }
    }
    settle(&mut conn).await;
    leave(conn, child).await;
}

/// The answer to what an agent asks once its turn is over: leave is not given.
fn refusal(msg: &Value) -> Option<Value> {
    let id = msg.get("id").filter(|_| msg["method"].is_string())?;
    let method = msg["method"].as_str().unwrap_or_default();
    let result = match (method, own::request(method, &msg["params"])) {
        ("session/request_permission", _) => settled(None),
        ("elicitation/create", _) => form_refused(),
        (_, Some((Own::Questions(whose), _))) => own::stopped(whose),
        (_, Some((Own::Plan(whose), _))) => own::plan_kept(whose),
        _ => return Some(not_supported(id)),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn not_supported(id: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "not supported"}})
}

/// How long the sessions of a turn that is over may take to stop, how long each look at the
/// line takes meanwhile, and after how long a session that still works is told again.
const SETTLE_LIMIT: Duration = Duration::from_secs(5);
const SETTLE_TICK: Duration = Duration::from_millis(100);
const SETTLE_AGAIN: Duration = Duration::from_millis(600);

/// Stops what a turn's sub-agents still do, and what its own session does when they report, or
/// for a command ([`Family`]): each session that works is told to close, which interrupts it,
/// until the agent's records say that nothing is left. Telling the sub-agents is not enough: one that
/// is interrupted reports to the session that started it, which wakes that one (OpenCode
/// 2.6.7 then started another sub-agent). Where the records cannot be read, the sub-agents
/// the agent has not said to be over are told, and then, twice, the turn's own session.
async fn settle(conn: &mut Conn) {
    let Some((family, session, since)) = conn.family.clone().filter(|_| conn.commanded || !conn.kids.seen.is_empty()) else { return };
    let until = tokio::time::Instant::now() + SETTLE_LIMIT;
    // When each session was last told, and how often.
    let mut told: HashMap<String, (tokio::time::Instant, u32)> = HashMap::new();
    let mut quiet: Option<tokio::time::Instant> = None;
    while tokio::time::Instant::now() < until {
        let sessions: Vec<String> = std::iter::once(&session).chain(&conn.kids.seen).cloned().collect();
        let busy: Vec<String> = match (family.busy)(&sessions, since) {
            Some(busy) => busy,
            None if !conn.kids.open.is_empty() => conn.kids.open.iter().cloned().collect(),
            None => match told.get(&session) {
                Some((at, times)) if *times >= 2 && at.elapsed() >= SETTLE_AGAIN => return,
                _ => vec![session.clone()],
            },
        };
        if !busy.is_empty() {
            quiet = None;
        } else if quiet.get_or_insert_with(tokio::time::Instant::now).elapsed() >= FOLLOW_SETTLE {
            return;
        }
        for id in busy {
            let times = match told.get(&id) {
                Some((at, _)) if at.elapsed() < SETTLE_AGAIN => continue,
                Some((_, times)) => *times,
                None => 0,
            };
            conn.next_id += 1;
            let close = json!({"jsonrpc": "2.0", "id": conn.next_id, "method": "session/close", "params": {"sessionId": id}});
            if conn.send(close).await.is_err() {
                return;
            }
            told.insert(id, (tokio::time::Instant::now(), times + 1));
        }
        match tokio::time::timeout(SETTLE_TICK, conn.lines.next_line()).await {
            Ok(Ok(Some(line))) => {
                let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
                match refusal(&msg) {
                    Some(reply) => {
                        if conn.send(reply).await.is_err() {
                            return;
                        }
                    }
                    None => conn.kids.note(&msg),
                }
            }
            // It left, or its output broke.
            Ok(_) => return,
            Err(_) => {}
        }
    }
}

/// Closes the agent's input, which is how it is told to go, and kills it only if it stays.
async fn leave(conn: Conn, mut child: tokio::process::Child) {
    drop(conn);
    if tokio::time::timeout(LEAVE_LIMIT, child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
}

/// The tool calls of a turn.
#[derive(Debug, Default)]
pub struct Tools {
    /// Calls already announced.
    seen: HashSet<String>,
    /// Calls that wait for their input ([`Calls::InputLater`]), as they came.
    held: HashMap<String, Value>,
    /// Calls the agent has not said to be over.
    running: HashSet<String>,
    /// What kind each call is of, as the agent said: its request for leave may not say it again.
    kinds: HashMap<String, String>,
    /// Calls of which no more is shown, whatever is still said of them: one that handed in a
    /// plan is over with it, and to wait for a sub-agent is no step of its own.
    hushed: HashSet<String>,
    calls: Calls,
}

impl Tools {
    pub fn new(calls: Calls) -> Tools {
        Tools { calls, ..Tools::default() }
    }
}

/// What a running turn needs to answer the agent and report to the UI.
struct Turn<'a> {
    tx: &'a UnboundedSender<AgentEvent>,
    access: Access,
    tools: Tools,
    /// What the agent last said of the session's cost and of its context window (`usage_update`).
    spent: Option<f64>,
    context: (Option<u64>, Option<u64>),
    /// Updates are history being replayed, not output.
    replaying: bool,
    /// The open session: updates of others (an agent's own sub-agents) are not this turn's output.
    session: Option<String>,
    /// The turn's request, where there is one: the user's answers come through it.
    req: Option<&'a TurnRequest>,
    asks: Asks,
    /// What the agent asked and still waits for, by the name the app knows the request under.
    asked: HashMap<String, Pending>,
    /// Somebody is still there to answer.
    answering: bool,
    /// A message that follows another with nothing shown between them begins a paragraph
    /// (OpenCode, whose session goes on with a new message when a sub-agent reports), and
    /// the message that is being written.
    paragraphs: bool,
    writing: Option<String>,
    /// What the agent's sub-agents do.
    subs: Subs,
    /// What Grok goes on with once its prompt is answered, and the tokens of the prompts that it
    /// begins by itself then.
    wakes: Wakes,
    more: Option<(u64, u64)>,
    /// The user ended the turn with their answer to a request.
    cancelled: bool,
    /// How the agent is told to plan, for a turn that does.
    plans: Plans,
    /// It handed its plan in: the prompt is to end there.
    handed_in: bool,
    /// The plan that Grok wrote into its file and has not put to anybody yet.
    written: Option<own::Written>,
    /// Cursor's list of steps, by their ids.
    todos: Vec<(String, crate::todo::Todo)>,
}

/// A request the agent waits on.
struct Pending {
    /// The JSON-RPC id the answer goes back under.
    rpc: Value,
    /// The request as it came: the answer picks one of its options.
    params: Value,
    ask: Ask,
    how: How,
    /// What "always allow this session" allows (see [`RULE`]).
    rules: Vec<String>,
}

/// What the answer to a request is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum How {
    /// One of the options it came with.
    Option,
    /// The fields of a form.
    Form,
    /// What a request of the agent's own takes.
    Own(Whose),
}

/// All of the plan that Grok wrote: a call may have changed only a part of the file. On another
/// machine there is what the call said, and so for an isolated agent, for which no file is read
/// that it could not read itself.
fn whole_plan(req: &TurnRequest, written: &own::Written) -> String {
    let ours = req.remote.is_none() && !req.sandbox;
    let file = ours.then(|| std::fs::read_to_string(&written.path).ok()).flatten();
    file.filter(|plan| !plan.trim().is_empty()).unwrap_or_else(|| written.text.clone())
}

impl<'a> Turn<'a> {
    fn new(tx: &'a UnboundedSender<AgentEvent>, access: Access) -> Turn<'a> {
        Turn { tx, access, tools: Tools::default(), spent: None, context: (None, None), replaying: false, session: None, req: None, asks: Asks::Plain, asked: HashMap::new(), answering: false, paragraphs: false, writing: None, subs: Subs::new(Calls::InputLater), wakes: Wakes::default(), more: None, cancelled: false, plans: Plans::Not, handed_in: false, written: None, todos: vec![] }
    }

    /// A thread's turn: the user may be there to answer what the agent asks.
    fn of(tx: &'a UnboundedSender<AgentEvent>, req: &'a TurnRequest, asks: Asks) -> Turn<'a> {
        Turn { req: Some(req), asks, answering: req.two_way(), ..Turn::new(tx, req.access) }
    }

    /// The user's next answer, while a request waits for one.
    async fn next_answer(&self) -> Option<Answer> {
        match self.req {
            Some(req) if self.answering && !self.asked.is_empty() => next_answer(req).await,
            _ => std::future::pending().await,
        }
    }

    /// A permission request of the agent: its answer where no user is needed, or `None` once
    /// it was put to the user, whose answer comes later ([`Turn::answered`]).
    fn permission(&mut self, params: &Value, rpc: &Value) -> Option<Value> {
        let req = self.req.filter(|_| self.answering);
        // A question of the agent's own comes the same way.
        if is_question(params) {
            return match req.filter(|req| req.two_way()).and_then(|_| question_of(params)) {
                Some(ask) => self.wait(ask, params, rpc, How::Option, vec![]),
                None => Some(settled(None)),
            };
        }
        let call = params["toolCall"]["toolCallId"].as_str().unwrap_or_default();
        let known = self.tools.kinds.get(call).filter(|_| params["toolCall"]["kind"].is_null());
        let known = known.map(|kind| {
            let mut whole = params.clone();
            whole["toolCall"]["kind"] = json!(kind);
            whole
        });
        let params = known.as_ref().unwrap_or(params);
        let kind = params["toolCall"]["kind"].as_str();
        let early = self.beyond_planning(kind);
        // It wants to leave its plan mode and build: its plan is kept for the user, who has the
        // word on that, and the prompt ends.
        if early && kind == Some("switch_mode") && let Some(plan) = plans::handed_in(&params["toolCall"]) {
            self.propose(call, plan);
            self.handed_in = true;
            return Some(settled(pick(params, false)));
        }
        let Some(req) = req.filter(|req| req.can_ask() || early && req.two_way()) else {
            return Some(if early { settled(pick(params, false)) } else { permission_outcome(params, self.access) });
        };
        let rules = rules_of(params, self.asks);
        let allowed = !rules.is_empty() && rules.iter().all(|rule| req.allowed.contains(rule));
        match early || needs_user(kind, self.access, self.asks) && !allowed {
            true => self.wait(ask_of(params, rpc, self.asks), params, rpc, How::Option, rules),
            false => Some(settled(pick(params, true))),
        }
    }

    /// What a turn that only plans does not do unasked, whatever the access level: change files
    /// or leave the planning. Of an agent that is not known here neither may what it does not
    /// say the kind of, which can be its way out of the planning.
    fn beyond_planning(&self, kind: Option<&str>) -> bool {
        self.req.is_some_and(|req| req.plan)
            && match kind {
                Some("switch_mode") => true,
                Some("other") | None => self.plans == Plans::Found,
                kind => changes_files(kind),
            }
    }

    /// A form of the agent's (`elicitation/create`): its questions go to the user where somebody
    /// is there, and their answer comes later ([`Turn::answered`]); else it is turned down.
    fn form(&mut self, params: &Value, rpc: &Value) -> Option<Value> {
        let somebody = self.req.is_some_and(|req| self.answering && req.two_way());
        match form_of(params, rpc).filter(|_| somebody) {
            Some(ask) => self.wait(ask, params, rpc, How::Form, vec![]),
            None => Some(form_refused()),
        }
    }

    /// Questions that came in a request of the agent's own: as with a form.
    fn questions(&mut self, whose: Whose, params: &Value, rpc: &Value) -> Option<Value> {
        let somebody = self.req.is_some_and(|req| self.answering && req.two_way());
        match own::ask_of(whose, params, rpc).filter(|_| somebody) {
            Some(ask) => self.wait(ask, params, rpc, How::Own(whose), vec![]),
            None => Some(own::unanswered(whose)),
        }
    }

    /// The agent ends its planning: the plan is kept for the user, and the agent is told so.
    fn planned(&mut self, whose: Whose, params: &Value) -> Value {
        let written = self.written.take().zip(self.req).map(|(written, req)| whole_plan(req, &written));
        let plan = own::plan_of(whose, params, written.as_deref());
        self.propose(params["toolCallId"].as_str().unwrap_or_default(), plan);
        own::plan_kept(whose)
    }

    /// The plan stands in the thread where the call `id` stands, which is over with it.
    fn propose(&mut self, id: &str, markdown: String) {
        self.tools.seen.insert(id.to_owned());
        self.tools.running.remove(id);
        self.tools.hushed.insert(id.to_owned());
        for event in proposed(id, markdown) {
            let _ = self.tx.send(event);
        }
    }

    /// Puts a request to the user.
    fn wait(&mut self, mut ask: Ask, params: &Value, rpc: &Value, how: How, rules: Vec<String>) -> Option<Value> {
        // A sub-agent asks under the name of its own session.
        if !self.is_ours(params) {
            ask.helper = params["sessionId"].as_str().map(str::to_owned);
        }
        // Two requests for one tool call are two requests.
        if self.asked.contains_key(&ask.id) {
            ask.id = format!("{}#{rpc}", ask.id);
        }
        let _ = self.tx.send(AgentEvent::Ask(ask.clone()));
        self.asked.insert(ask.id.clone(), Pending { rpc: rpc.clone(), params: params.clone(), ask, how, rules });
        None
    }

    /// The user answered: the messages that tell the agent so. A question answered with none
    /// of its options is put again, as the agent could not take the answer.
    fn answered(&mut self, answer: Answer) -> Vec<Value> {
        let Some(pending) = self.asked.remove(&answer.id) else { return vec![] };
        let _ = self.tx.send(AgentEvent::AskGone(answer.id.clone()));
        let Some(outcome) = outcome_of(&pending, &answer, self.asks) else {
            let _ = self.tx.send(AgentEvent::Ask(pending.ask.clone()));
            self.asked.insert(answer.id, pending);
            return vec![];
        };
        let mut out = vec![json!({"jsonrpc": "2.0", "id": pending.rpc, "result": outcome})];
        // Cancel declines and ends the turn.
        if let (Decision::Cancel, Some(session)) = (answer.decision, &self.session)
            && pending.ask.kind != AskKind::Questions
        {
            out.push(json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}}));
            self.cancelled = true;
        }
        if answer.decision == Decision::ApproveForSession && !pending.rules.is_empty() {
            let _ = self.tx.send(AgentEvent::Allowed(pending.rules));
        }
        out
    }

    /// The turn is over: what still waited is no longer asked.
    fn forget(&mut self) {
        for (id, _) in self.asked.drain() {
            let _ = self.tx.send(AgentEvent::AskGone(id));
        }
    }

    fn is_ours(&self, params: &Value) -> bool {
        match (&self.session, params["sessionId"].as_str()) {
            (Some(ours), Some(theirs)) => ours == theirs,
            _ => true,
        }
    }

    /// What Grok says of a session in words of its own ([`wakes`]).
    fn grok_says(&mut self, session: &str, news: News<'_>) {
        if self.session.as_deref().is_some_and(|ours| ours != session) {
            // A sub-agent's: what it starts is a step of its own.
            if let News::Began { child, .. } = news {
                self.subs.nests(child);
            }
            return;
        }
        let events = match news {
            News::Began { child, title, kind } => {
                self.wakes.began(child);
                self.subs.began(child, title, kind)
            }
            News::Used { child, tokens } => self.subs.fares(child, SubState { tokens, ..Default::default() }, None),
            News::Over { child, status, found, error, tokens, wakes } => {
                self.wakes.ended(child, wakes);
                let mut events = self.subs.last_words(child, found);
                events.extend(self.subs.fares(child, SubState { status: Some(status), tokens, ..Default::default() }, error));
                events
            }
            News::At(prompt) => {
                self.wakes.is_at(prompt);
                vec![]
            }
            // The turn's own prompt is told of by its answer.
            News::Done(prompt, told) if self.wakes.done(prompt) => {
                self.more = self.more.into_iter().chain(usage_of(told)).reduce(|all, one| (all.0 + one.0, all.1 + one.1));
                let note = match told["stop_reason"].as_str() {
                    Some("error") => told["agent_result"].as_str().map(|why| short(why, 400)),
                    reason => stop_note(reason).map(str::to_owned),
                };
                note.map(AgentEvent::Error).into_iter().collect()
            }
            News::Done(..) => vec![],
        };
        for event in events {
            let _ = self.tx.send(event);
        }
    }
}

/// While a turn stays for its sub-agents ([`Conn::follow`]): how often the agent's records
/// are asked, how long they must say that nothing is left, with nothing arriving, before the
/// turn is over, and how many times in a row they may stay unread before the line alone is
/// gone by.
const FOLLOW_TICK: Duration = Duration::from_millis(250);
const FOLLOW_SETTLE: Duration = Duration::from_millis(750);
const FOLLOW_UNREAD: u32 = 8;
/// Going by the line alone: how long nothing may arrive, once the sub-agents are over, before
/// the turn is. The session goes on a while after the last of them has reported, and a model
/// may think that long before its first word. (Tests do not wait that long.)
const FOLLOW_BLIND: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 20 });

/// How long the answer to a prompt may still take once the agent has said the prompt is complete.
const COMPLETE_GRACE: Duration = Duration::from_secs(2);

/// What a look at the line brought, while a turn stays ([`Conn::look`]).
enum Look {
    /// The agent said something, or the user did.
    Heard,
    /// Nothing for a tick.
    Quiet,
    /// The agent left by itself: nothing more can come.
    Gone,
}

impl Conn {
    fn new(child: &mut tokio::process::Child) -> Result<Conn> {
        Ok(Conn {
            stdin: child.stdin.take().context("no stdin")?,
            lines: BufReader::new(child.stdout.take().context("no stdout")?).lines(),
            next_id: 0,
            prompt: None,
            asked: vec![],
            kids: Kids::default(),
            commanded: false,
            family: None,
        })
    }

    async fn send(&mut self, v: Value) -> Result<()> {
        let mut s = v.to_string();
        s.push('\n');
        self.stdin.write_all(s.as_bytes()).await?;
        Ok(self.stdin.flush().await?)
    }

    /// Sends a request and reads until its answer, handling whatever else arrives meanwhile.
    async fn call(&mut self, method: &str, params: Value, turn: &mut Turn<'_>) -> Result<Value> {
        self.next_id += 1;
        let id = self.next_id;
        // Still set when this is dropped half-way: the prompt was stopped ([`wind_down`]).
        if method == "session/prompt" {
            self.prompt = params["sessionId"].as_str().map(|session| (session.to_owned(), id));
        }
        let result = self.exchange(id, method, params, turn).await;
        self.prompt = None;
        result
    }

    async fn exchange(&mut self, id: u64, method: &str, params: Value, turn: &mut Turn<'_>) -> Result<Value> {
        let prompt = params["_meta"]["promptId"].clone();
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).await?;
        // Some Grok builds announce the end of a prompt and never answer the request itself.
        let mut complete: Option<(tokio::time::Instant, Value)> = None;
        loop {
            let read = async {
                match &complete {
                    None => self.lines.next_line().await.map(Some),
                    // The grace after the prompt was said to be complete: `None` when it ran out.
                    Some((until, _)) => tokio::time::timeout_at(*until, self.lines.next_line()).await.map_or(Ok(None), |line| line.map(Some)),
                }
            };
            let line = tokio::select! {
                line = read => match line? {
                    Some(line) => line,
                    None => return Ok(complete.map(|(_, result)| result).unwrap_or_default()),
                },
                answer = turn.next_answer() => {
                    self.pass(answer, turn).await?;
                    continue;
                }
            };
            let Some(line) = line else { break };
            let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
            if msg["method"].is_string() {
                if method == "session/prompt" && turn.is_ours(&msg["params"]) && let Some(result) = completed(&msg, &prompt) {
                    complete.get_or_insert((tokio::time::Instant::now() + COMPLETE_GRACE, result));
                }
                self.hear(&msg, turn).await?;
            } else if msg["id"] == id {
                if let Some(e) = msg.get("error").filter(|e| !e.is_null()) {
                    let why = short(why_of(e), 400);
                    // Its message does not always say so by itself.
                    match turn.asks == Asks::Grok && e["code"] == GROK_LIMIT {
                        true if !why.to_ascii_lowercase().contains("limit") => bail!("Usage limit reached: {why}"),
                        _ => bail!("{why}"),
                    }
                }
                return Ok(msg["result"].clone());
            }
        }
        bail!("the agent closed the connection")
    }

    /// The user's answer goes to the agent; `None`: nobody is left to answer.
    async fn pass(&mut self, answer: Option<Answer>, turn: &mut Turn<'_>) -> Result<()> {
        let Some(answer) = answer else {
            turn.answering = false;
            return Ok(());
        };
        for message in turn.answered(answer) {
            self.asked.retain(|(rpc, _)| *rpc != message["id"]);
            self.send(message).await?;
        }
        Ok(())
    }

    /// What the agent sends of its own accord: a request is answered, or put to the user and
    /// answered later, and a notification becomes events.
    async fn hear(&mut self, msg: &Value, turn: &mut Turn<'_>) -> Result<()> {
        let Some(req_id) = msg.get("id") else {
            self.kids.note(msg);
            notification(msg, turn);
            return Ok(());
        };
        let (method, params) = (msg["method"].as_str().unwrap_or_default(), &msg["params"]);
        // `Err`: the user answers it, and this is said when the turn is stopped before that.
        let answer = match (method, own::request(method, params)) {
            ("session/request_permission", _) => turn.permission(params, req_id).ok_or_else(|| settled(None)),
            ("elicitation/create", _) => turn.form(params, req_id).ok_or_else(form_refused),
            (_, Some((Own::Questions(whose), params))) => turn.questions(whose, params, req_id).ok_or_else(|| own::stopped(whose)),
            (_, Some((Own::Plan(whose), params))) => Ok(turn.planned(whose, params)),
            _ => return self.send(not_supported(req_id)).await,
        };
        match answer {
            Ok(result) => {
                self.send(json!({"jsonrpc": "2.0", "id": req_id, "result": result})).await?;
                if !std::mem::take(&mut turn.handed_in) {
                    return Ok(());
                }
                self.send(json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": turn.session}})).await
            }
            Err(stopped) => {
                self.asked.push((req_id.clone(), stopped));
                Ok(())
            }
        }
    }

    /// Stays with a prompt that was answered while sub-agents it started still work, or before
    /// the command it is was worked on ([`Family`]): what the session says goes on as the turn's
    /// output and what is asked is answered, until the agent's records say that nothing is left,
    /// with nothing arriving.
    /// Where the records stay unread the line alone is gone by: the sub-agents are over, no
    /// call is open, nothing came for a while; what the session may still be at is stopped
    /// then ([`settle`]), since the line cannot tell.
    async fn follow(&mut self, turn: &mut Turn<'_>, family: Family, session: &str, since: u64) -> Result<()> {
        // What the session wrote is whole: it writes no more of that before a sub-agent reports.
        let _ = turn.tx.send(AgentEvent::Said);
        let mut heard = tokio::time::Instant::now();
        let mut idle: Option<tokio::time::Instant> = None;
        let (mut unread, mut waited) = (0, self.commanded);
        loop {
            match self.look(turn).await? {
                Look::Heard if turn.cancelled => {
                    settle(self).await;
                    return Ok(());
                }
                Look::Heard => {
                    (heard, idle) = (tokio::time::Instant::now(), None);
                    continue;
                }
                Look::Gone => return Ok(()),
                Look::Quiet => {}
            }
            // Is anything left?
            waited |= !self.kids.open.is_empty();
            if !self.asked.is_empty() {
                idle = None;
                continue;
            }
            let sessions: Vec<String> = std::iter::once(session.to_owned()).chain(self.kids.seen.iter().cloned()).collect();
            match (family.busy)(&sessions, since) {
                Some(busy) if !busy.is_empty() => (unread, idle) = (0, None),
                Some(_) => {
                    unread = 0;
                    if idle.get_or_insert_with(tokio::time::Instant::now).elapsed() >= FOLLOW_SETTLE && heard.elapsed() >= FOLLOW_SETTLE {
                        return Ok(());
                    }
                }
                None => {
                    unread += 1;
                    let over = self.kids.open.is_empty() && turn.tools.running.is_empty();
                    if unread >= FOLLOW_UNREAD && over && (!waited || heard.elapsed() >= FOLLOW_BLIND) {
                        settle(self).await;
                        return Ok(());
                    }
                }
            }
        }
    }

    /// Stays with Grok's session while a sub-agent works or Grok goes on by itself ([`Wakes`]),
    /// as the line tells: what comes goes on as the turn's output, and what is asked is answered.
    async fn stay(&mut self, turn: &mut Turn<'_>) -> Result<()> {
        // What it wrote is whole.
        let _ = turn.tx.send(AgentEvent::Said);
        let mut heard = tokio::time::Instant::now();
        while !turn.cancelled && (!self.asked.is_empty() || turn.wakes.go_on(heard.elapsed())) {
            match self.look(turn).await? {
                Look::Heard => heard = tokio::time::Instant::now(),
                Look::Quiet => {}
                Look::Gone => break,
            }
        }
        Ok(())
    }

    /// While a turn stays: takes in the next thing that the agent sends or the user answers.
    async fn look(&mut self, turn: &mut Turn<'_>) -> Result<Look> {
        let line = tokio::select! {
            line = tokio::time::timeout(FOLLOW_TICK, self.lines.next_line()) => match line {
                Ok(line) => line?,
                Err(_) => return Ok(Look::Quiet),
            },
            answer = turn.next_answer() => {
                self.pass(answer, turn).await?;
                return Ok(Look::Heard);
            }
        };
        let Some(line) = line else { return Ok(Look::Gone) };
        if let Ok(msg) = serde_json::from_str::<Value>(&line)
            && msg["method"].is_string()
        {
            self.hear(&msg, turn).await?;
        }
        Ok(Look::Heard)
    }

    async fn call_within(&mut self, method: &str, params: Value, turn: &mut Turn<'_>) -> Result<Value> {
        match tokio::time::timeout(SETUP_LIMIT, self.call(method, params, turn)).await {
            Ok(r) => r,
            Err(_) => bail!("no answer to `{method}` in {} s", SETUP_LIMIT.as_secs()),
        }
    }
}

/// The code of Grok's error when the account has used up what it may use (the Electron app's
/// `xAiRateLimitedErrorCode`).
const GROK_LIMIT: i64 = -32003;

/// What went wrong, from the error an agent answers with. "Internal error" says nothing: the
/// agent has put the rest beside it then.
fn why_of(error: &Value) -> &str {
    let (said, data) = (words(&error["message"]), &error["data"]);
    if let Some(said) = said.filter(|said| !said.eq_ignore_ascii_case("internal error")) {
        return said;
    }
    words(&data["message"]).or(words(&data["details"])).or(words(data)).or(said).unwrap_or("the agent reported an error")
}

/// The answer to a prompt, from a message that says the prompt is over: some builds of Grok send
/// that and never answer. It is a message of its own, or news of the session that names the
/// prompt; Grok also ends turns that way which nobody asked for, when a command it left running
/// is done.
fn completed(msg: &Value, prompt: &Value) -> Option<Value> {
    let (method, params) = (msg["method"].as_str()?, &msg["params"]);
    let either = |one: &Value, other: &Value| if one.is_null() { other.clone() } else { one.clone() };
    match method.strip_prefix('_').unwrap_or(method) {
        _ if msg.get("id").is_some() => None,
        "x.ai/session/prompt_complete" => Some(json!({"stopReason": params["stopReason"]})),
        "x.ai/session_notification" | "x.ai/session/update" => {
            let news = &params["update"];
            let named = either(&news["prompt_id"], &news["promptId"]);
            (news["sessionUpdate"] == "turn_completed" && named.is_string() && named == *prompt).then(|| json!({"stopReason": either(&news["stop_reason"], &news["stopReason"])}))
        }
        _ => None,
    }
}

/// A permission request's answer: the option that was picked, or none of them.
fn settled(option: Option<String>) -> Value {
    match option {
        Some(id) => json!({"outcome": {"outcome": "selected", "optionId": id}}),
        None => json!({"outcome": {"outcome": "cancelled"}}),
    }
}

fn permission_outcome(params: &Value, access: Access) -> Value {
    settled(pick_option(params, access))
}

/// Which of a permission request's options to take where nobody is there to ask: the access
/// level decides (see [`allows`]). A question the agent asks (`interaction_…`) is cancelled.
pub fn pick_option(params: &Value, access: Access) -> Option<String> {
    if is_question(params) {
        return None;
    }
    pick(params, allows(params["toolCall"]["kind"].as_str(), access))
}

/// The option that allows, or the one that refuses: for this once where there is such a one.
fn pick(params: &Value, allow: bool) -> Option<String> {
    let kinds: &[&str] = if allow { &["allow_once", "allow_always"] } else { &["reject_once", "reject_always"] };
    let options = params["options"].as_array()?;
    kinds
        .iter()
        .find_map(|k| options.iter().find(|o| o["kind"] == *k && o["optionId"].as_str().is_some_and(|i| !i.trim().is_empty())))
        .and_then(|o| o["optionId"].as_str().map(str::to_owned))
}

/// ACP's tool kinds that only look.
fn looks(kind: Option<&str>) -> bool {
    matches!(kind, Some("read" | "search" | "think"))
}

/// ACP's tool kinds that change files.
fn changes_files(kind: Option<&str>) -> bool {
    matches!(kind, Some("edit" | "delete" | "move"))
}

/// What the access level allows where nobody is there to ask: Full and Auto everything,
/// Auto-accept edits changes to files, Supervised nothing (as OpenCode's `deny` does). Looking
/// is allowed throughout, as in the Electron app.
fn allows(kind: Option<&str>, access: Access) -> bool {
    looks(kind)
        || match access {
            Access::Full | Access::Auto => true,
            Access::AutoEdits => changes_files(kind),
            Access::Supervised => false,
        }
}

/// Whether a permission request is the user's to answer, where somebody is there: the Electron
/// app's `acpPermissionDisposition` for an agent that runs without a sandbox of ours. Looking
/// never asks; Supervised asks for the rest; Auto-accept edits asks for what is not a change
/// to files; Auto and Full access allow. Grok decides the ordinary itself under Auto and asks
/// only what its own check refused: that is the user's.
fn needs_user(kind: Option<&str>, access: Access, asks: Asks) -> bool {
    !looks(kind)
        && match access {
            Access::Supervised => true,
            Access::AutoEdits => !changes_files(kind),
            Access::Auto => asks == Asks::Grok,
            Access::Full => false,
        }
}

/// The rules that "always allow this session" leaves start with this. An agent's process lasts
/// one turn here, so the app keeps them for the thread's later turns, as it does for Codex
/// (`codex_asks::RULE`). A command is allowed by its exact words and a change by its files; for
/// Grok, whose one session-long answer is for all edits, changes are allowed as a kind.
pub(crate) const RULE: &str = "acp-";

/// Grok's only "always" answer that ends with the session ("Yes, allow all edits during this
/// session"); its others are kept for the whole project (the Electron app's `GrokAcpSupport`).
const GROK_EDITS_SESSION: &str = "allow-edits-session";

fn rules_of(params: &Value, asks: Asks) -> Vec<String> {
    let call = &params["toolCall"];
    match call["kind"].as_str() {
        kind if changes_files(kind) && asks == Asks::Grok => vec![format!("{RULE}edits")],
        kind if changes_files(kind) => {
            let paths = call["locations"].as_array().into_iter().flatten().filter_map(|l| l["path"].as_str());
            paths.filter(|path| !path.is_empty()).map(|path| format!("{RULE}file:{path}")).collect()
        }
        Some("execute") => command_of(call).map(|command| format!("{RULE}command:{command}")).into_iter().collect(),
        _ => vec![],
    }
}

/// The command of a tool call, where its input names one.
fn command_of(call: &Value) -> Option<String> {
    ["command", "CommandLine", "command_line", "commandLine"].iter().find_map(|key| match &call["rawInput"][*key] {
        Value::String(line) if !line.trim().is_empty() => Some(line.trim().to_owned()),
        Value::Array(parts) if !parts.is_empty() && parts.iter().all(Value::is_string) => Some(parts.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")),
        _ => None,
    })
}

/// The option of a request that an answer takes, if it has one for it.
fn option_of(params: &Value, decision: Decision, asks: Asks) -> Option<String> {
    let kind = match decision {
        Decision::Approve => "allow_once",
        Decision::ApproveForSession | Decision::AlwaysAllow => "allow_always",
        Decision::Decline => "reject_once",
        Decision::Cancel => return None,
    };
    let id = |o: &Value| o["optionId"].as_str().map(str::trim).filter(|id| !id.is_empty()).map(str::to_owned);
    let lasts = |o: &Value| asks != Asks::Grok || decision != Decision::ApproveForSession || o["optionId"].as_str().map(str::trim) == Some(GROK_EDITS_SESSION);
    params["options"].as_array()?.iter().filter(|o| o["kind"] == kind && lasts(o)).find_map(id)
}

/// The answers a request can take, under the names the Electron app gives them for the agent
/// (`antigravityApprovalOptions`, `grokApprovalOptions`): only what the request has an option for.
fn offers_of(params: &Value, asks: Asks) -> Vec<Offer> {
    use Decision::{Approve, ApproveForSession, Cancel, Decline};
    let named = |decision: Decision, label: &str| option_of(params, decision, asks).map(|_| Offer { decision, label: label.to_owned(), warning: String::new() });
    let cancel = Some(Offer::of(Cancel));
    let offers = match asks {
        Asks::Plain => [cancel, named(Decline, Decline.label()), named(ApproveForSession, ApproveForSession.label()), named(Approve, Approve.label())],
        Asks::Grok => [cancel, named(Decline, Decline.label()), named(ApproveForSession, "Allow all edits this session"), named(Approve, Approve.label())],
        Asks::Antigravity => {
            let always = named(ApproveForSession, "Allow for this thread").map(|offer| Offer { warning: warning_of(params), ..offer });
            [named(Approve, "Allow once"), always, named(Decline, "Deny"), cancel]
        }
    };
    offers.into_iter().flatten().collect()
}

/// Antigravity marks "allow always" on shell and web tools with a warning of prompt injection
/// (`_meta["agy.security.warning"]`).
fn warning_of(params: &Value) -> String {
    let always = params["options"].as_array().into_iter().flatten().find(|o| o["kind"] == "allow_always");
    let warning = always.map(|o| &o["_meta"]["agy.security.warning"]);
    let words = |key: &str| warning.and_then(|w| w[key].as_str()).map(str::trim).filter(|s| !s.is_empty());
    words("message").or_else(|| words("title")).map(|s| short(s, 512)).unwrap_or_default()
}

/// A permission request as the user sees it.
fn ask_of(params: &Value, rpc: &Value, asks: Asks) -> Ask {
    let call = &params["toolCall"];
    let kind = match call["kind"].as_str() {
        Some("read" | "search" | "fetch") => AskKind::FileRead,
        kind if changes_files(kind) => AskKind::FileChange,
        _ => AskKind::Command,
    };
    let id = call["toolCallId"].as_str().filter(|id| !id.is_empty()).map_or_else(|| format!("permission-{rpc}"), str::to_owned);
    Ask { id, kind, tool: tool_name(call), detail: whole(&asked_for(call), ASKED), offers: offers_of(params, asks), ..Default::default() }
}

/// What leave is asked for: a command; else what the agent calls it and, where that does not say
/// it already, the files, the address or the arguments as they are.
fn asked_for(call: &Value) -> String {
    let (kind, given) = (call["kind"].as_str(), &call["rawInput"]);
    if let Some(command) = command_of(call).filter(|_| kind == Some("execute")) {
        return command;
    }
    // A sub-agent does what it is told.
    if let Some(prompt) = given["prompt"].as_str().filter(|_| subs::starts(call)) {
        let title = given["description"].as_str().unwrap_or_default().trim();
        return [title, prompt.trim()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n");
    }
    let mut what: Vec<String> = vec![];
    if changes_files(kind) || kind == Some("fetch") {
        let paths = |list: &str| call[list].as_array().into_iter().flatten().filter_map(|part| part["path"].as_str());
        let named = ["path", "file_path", "filePath", "url"].iter().filter_map(|key| given[*key].as_str());
        for one in paths("locations").chain(paths("content")).chain(named).map(str::trim) {
            if !one.is_empty() && !what.iter().any(|known| known == one) {
                what.push(one.to_owned());
            }
        }
    }
    if what.is_empty() {
        what.push(match given.as_object() {
            // One argument needs no name: a query, a script.
            Some(all) if all.len() == 1 && let Some(only) = all.values().find_map(Value::as_str) => only.trim().to_owned(),
            Some(all) if !all.is_empty() => given.to_string(),
            _ => tool_output(call).trim().to_owned(),
        });
    }
    let title = match (call["title"].as_str().map(str::trim).unwrap_or_default(), kind) {
        ("", Some("delete")) => "Delete",
        ("", Some("move")) => "Move",
        // The bare name of a tool says no more than the request's heading.
        (title, Some("edit" | "fetch")) if !title.contains(char::is_whitespace) && !what[0].is_empty() => "",
        (title, _) => title,
    };
    let rest = what.iter().map(String::as_str).filter(|one| !title.contains(one));
    std::iter::once(title).filter(|title| !title.is_empty()).chain(rest).collect::<Vec<_>>().join("\n")
}

/// Antigravity's questions share the permission method: their choices are not approvals.
fn is_question(params: &Value) -> bool {
    params["toolCall"]["toolCallId"].as_str().is_some_and(|id| id.starts_with("interaction_"))
}

/// What an option of a question is called.
fn choice_label(option: &Value) -> String {
    let name = option["name"].as_str().map(str::trim).filter(|name| !name.is_empty());
    short(name.or(option["optionId"].as_str()).unwrap_or_default(), 512)
}

/// A question that came as a permission request, with the request's options to pick from
/// (the Electron app's `extractAntigravityUserInputQuestion`). None when the options cannot be
/// told apart.
fn question_of(params: &Value) -> Option<Ask> {
    let options = params["options"].as_array().filter(|options| !options.is_empty())?;
    let mut ids = HashSet::new();
    if !options.iter().all(|o| o["optionId"].as_str().is_some_and(|id| !id.trim().is_empty() && ids.insert(id))) {
        return None;
    }
    let id = params["toolCall"]["toolCallId"].as_str()?.to_owned();
    let asked = params["toolCall"]["title"].as_str().map(str::trim).filter(|title| !title.is_empty()).unwrap_or("Choose an option.");
    let question = Question {
        header: "Question".into(),
        question: asked.chars().take(8000).collect(),
        options: options.iter().map(|o| Choice { label: choice_label(o), description: String::new() }).collect(),
        multi: false,
        // The answer goes back as one of the request's options.
        choices_only: true,
    };
    Some(Ask { id, kind: AskKind::Questions, tool: "question".into(), questions: vec![question], ..Default::default() })
}

/// The fields of a form that are questions, in the order they were asked. OpenCode names them
/// `q0`, `q1`, …, and a field named `<key>_custom` beside one of them takes an answer in the
/// user's own words to it: that one is no question of its own.
fn form_keys(properties: &serde_json::Map<String, Value>) -> Vec<&str> {
    let mut keys: Vec<&str> = properties.keys().map(String::as_str).filter(|key| key.strip_suffix("_custom").is_none_or(|of| !properties.contains_key(of))).collect();
    // The fields come sorted by name: `q10` is to follow `q9`.
    keys.sort_by_key(|key| (key.len(), *key));
    keys
}

/// What a form's field offers to pick from: each option's value and what it is called.
fn form_options(field: &Value) -> Vec<(&Value, Choice)> {
    let listed = field["oneOf"].as_array().or(field["items"]["anyOf"].as_array()).or(field["items"]["oneOf"].as_array());
    let named = |o: &Value| o["title"].as_str().map(str::to_owned).or_else(|| o["const"].as_str().map(str::to_owned)).unwrap_or_else(|| o["const"].to_string());
    let mut options: Vec<(&Value, Choice)> = listed.into_iter().flatten().map(|o| (&o["const"], Choice { label: short(named(o).trim(), 512), description: o["description"].as_str().unwrap_or_default().trim().to_owned() })).collect();
    if options.is_empty() && field["type"] == "boolean" {
        static YES_NO: [(Value, &str); 2] = [(Value::Bool(true), "Yes"), (Value::Bool(false), "No")];
        options = YES_NO.iter().map(|(value, label)| (value, Choice { label: (*label).into(), description: String::new() })).collect();
    }
    options
}

/// A form the agent puts to the user (`elicitation/create` in form mode, which is how OpenCode's
/// question tool asks): a question for each of its fields. `None`: nothing in it can be asked.
fn form_of(params: &Value, rpc: &Value) -> Option<Ask> {
    let properties = params["requestedSchema"]["properties"].as_object().filter(|_| params["mode"].as_str().is_none_or(|mode| mode == "form"))?;
    let words = |v: &Value| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let questions: Vec<Question> = form_keys(properties)
        .into_iter()
        .map(|key| {
            let field = &properties[key];
            let options: Vec<Choice> = form_options(field).into_iter().map(|(_, choice)| choice).collect();
            let title = words(&field["title"]);
            Question {
                header: title.clone().unwrap_or_else(|| "Question".into()),
                question: words(&field["description"]).or(title).or_else(|| words(&params["message"])).unwrap_or_else(|| key.to_owned()).chars().take(8000).collect(),
                multi: field["type"] == "array",
                // Words of the user's own are an answer where the form has a field for them,
                // or where there is nothing to pick from.
                choices_only: !options.is_empty() && !properties.contains_key(&format!("{key}_custom")),
                options,
            }
        })
        .collect();
    if questions.is_empty() {
        return None;
    }
    let id = words(&params["toolCallId"]).unwrap_or_else(|| format!("form#{rpc}"));
    Some(Ask { id, kind: AskKind::Questions, tool: "question".into(), questions, ..Default::default() })
}

/// A form that nobody answers, or that the user turned down.
fn form_refused() -> Value {
    json!({"action": "cancel"})
}

/// The options that `said` names, where it is nothing but options: one of them, or several
/// with ", " between them, as the app joins what was picked.
fn picked_of<'a>(said: &str, options: &[(&'a Value, Choice)]) -> Option<Vec<&'a Value>> {
    if let Some((value, _)) = options.iter().find(|(_, choice)| choice.label == said) {
        return Some(vec![*value]);
    }
    options.iter().find_map(|(value, choice)| {
        let rest = said.strip_prefix(choice.label.as_str())?.strip_prefix(", ")?;
        let mut picked = vec![*value];
        picked.extend(picked_of(rest, options)?);
        Some(picked)
    })
}

/// The content a form is answered with: under each field's name what was said to its question.
/// `None`: an answer the form cannot take (words where only its options count, or no number
/// where one is asked for).
fn form_content(params: &Value, answers: &[(String, String)]) -> Option<Value> {
    let properties = params["requestedSchema"]["properties"].as_object()?;
    let mut content = serde_json::Map::new();
    for (key, (_, said)) in form_keys(properties).into_iter().zip(answers) {
        let (field, said) = (&properties[key], said.trim());
        let options = form_options(field);
        let custom = format!("{key}_custom");
        // One answer has one option: several are words of the user's own there.
        let picked = picked_of(said, &options).filter(|picked| field["type"] == "array" || picked.len() == 1);
        match (picked, field["type"].as_str()) {
            (Some(picked), Some("array")) => content.insert(key.to_owned(), json!(picked)),
            (Some(picked), _) => content.insert(key.to_owned(), picked[0].clone()),
            (None, _) if properties.contains_key(&custom) => content.insert(custom, json!(said)),
            (None, _) if !options.is_empty() => return None,
            (None, Some("number")) => content.insert(key.to_owned(), json!(said.parse::<f64>().ok()?)),
            (None, Some("integer")) => content.insert(key.to_owned(), json!(said.parse::<i64>().ok()?)),
            (None, _) => content.insert(key.to_owned(), json!(said)),
        };
    }
    Some(Value::Object(content))
}

/// The result an answered request is settled with. `None`: a question answered with words that
/// are none of its options, which the agent could not take.
fn outcome_of(pending: &Pending, answer: &Answer, asks: Asks) -> Option<Value> {
    if pending.ask.kind != AskKind::Questions {
        return Some(settled(option_of(&pending.params, answer.decision, asks)));
    }
    match pending.how {
        // No answer at all: the form was turned down.
        How::Form if answer.answers.is_empty() => return Some(form_refused()),
        How::Form => return Some(json!({"action": "accept", "content": form_content(&pending.params, &answer.answers)?})),
        How::Own(whose) => return own::answered(whose, &pending.params, &answer.answers),
        How::Option => {}
    }
    // No answer at all: the question was turned down.
    let Some((_, said)) = answer.answers.first() else { return Some(settled(None)) };
    let options: Vec<&Value> = pending.params["options"].as_array().into_iter().flatten().collect();
    let named: Vec<&Value> = options.iter().copied().filter(|o| choice_label(o) == said.trim()).collect();
    let picked = options.iter().copied().find(|o| o["optionId"].as_str() == Some(said.as_str())).or(match named.as_slice() {
        [one] => Some(*one),
        _ => None,
    })?;
    Some(settled(picked["optionId"].as_str().map(str::to_owned)))
}

/// OpenCode marks what a subagent did, where it tells it in the session that started it.
const CHILD_SESSION: &str = "opencode/child-session";
/// To a client that asked for it, it tells of a sub-agent's session apart: its state, and
/// what it does there.
const CHILD_UPDATE: &str = "opencode/session/child_update";

fn notification(msg: &Value, turn: &mut Turn<'_>) {
    if msg["method"] == CHILD_UPDATE && !turn.replaying && turn.session.as_deref().is_none_or(|ours| msg["params"]["rootSessionId"] == ours) {
        for e in turn.subs.news(&msg["params"]) {
            let _ = turn.tx.send(e);
        }
        return;
    }
    if msg["method"] == "cursor/update_todos" && !turn.replaying {
        let list = own::todos(&mut turn.todos, &msg["params"]);
        let _ = turn.tx.send(AgentEvent::Todo(list));
        return;
    }
    if msg["method"] == "cursor/task" && !turn.replaying {
        for event in Subs::reported(&msg["params"], &mut turn.tools) {
            let _ = turn.tx.send(event);
        }
        return;
    }
    let grok = turn.asks == Asks::Grok && !turn.replaying;
    if let Some((session, news)) = wakes::news(msg).filter(|_| grok) {
        turn.grok_says(session, news);
        return;
    }
    if msg["method"] != "session/update" {
        return;
    }
    let update = &msg["params"]["update"];
    if !turn.is_ours(&msg["params"]) {
        // Grok tells what a sub-agent does as it would tell of the turn's own session.
        if let Some(session) = msg["params"]["sessionId"].as_str().filter(|_| grok) {
            for event in turn.subs.did(session, update) {
                let _ = turn.tx.send(event);
            }
        }
        return;
    }
    // The commands it has are told once, maybe while it plays back the talk so far.
    if update["sessionUpdate"] == "available_commands_update" {
        let _ = turn.tx.send(AgentEvent::Commands(crate::commands::listed(&update["availableCommands"])));
        return;
    }
    if turn.replaying {
        return;
    }
    // A subagent's words are not the reply. (They come this way only to a client that did
    // not ask to be told of subagents apart, which this one does: `opencode::spec`.)
    if !update["_meta"][CHILD_SESSION].is_null() {
        return;
    }
    if update["sessionUpdate"] == "usage_update" {
        turn.spent = update["cost"]["amount"].as_f64().or(turn.spent);
        turn.context = (update["used"].as_u64().or(turn.context.0), update["size"].as_u64().or(turn.context.1));
    }
    // Grok names no message, but the prompt that it belongs to.
    let prompt = msg["params"]["_meta"]["promptId"].as_str().filter(|_| grok);
    if let Some(prompt) = prompt {
        turn.wakes.heard_of(prompt);
    }
    if turn.subs.awaits(update) && let Some(call) = update["toolCallId"].as_str() {
        turn.tools.hushed.insert(call.to_owned());
    }
    let mut events = map_update(update, &mut turn.tools);
    if turn.asks == Asks::Grok && let Some(plan) = own::plan_written(update) {
        turn.written = Some(plan);
    }
    if turn.paragraphs {
        match (events.first_mut(), update["messageId"].as_str().or(prompt)) {
            (Some(AgentEvent::Text(text)), Some(message)) => {
                if turn.writing.as_deref().is_some_and(|last| last != message) {
                    text.insert_str(0, "\n\n");
                }
                turn.writing = Some(message.to_owned());
            }
            // A step, a thought or a compaction stands between two messages.
            (Some(AgentEvent::ToolUse { .. } | AgentEvent::ToolResult { .. } | AgentEvent::Thinking(_) | AgentEvent::Compaction(_)), _) => turn.writing = None,
            _ => {}
        }
        events.extend(turn.subs.call(update, &events));
    }
    for e in events {
        let _ = turn.tx.send(e);
    }
}

/// One `session/update` as events. `tools` remembers which calls were announced.
pub fn map_update(u: &Value, tools: &mut Tools) -> Vec<AgentEvent> {
    let text = || u["content"]["text"].as_str().filter(|t| !t.is_empty()).map(str::to_owned);
    match u["sessionUpdate"].as_str() {
        Some("agent_message_chunk") => text().map(AgentEvent::Text).into_iter().collect(),
        Some("agent_thought_chunk") => text().map(AgentEvent::Thinking).into_iter().collect(),
        Some("tool_call") | Some("tool_call_update") => tool_events(u, tools),
        Some("usage_update") => {
            vec![AgentEvent::Context { used: u["used"].as_u64(), window: u["size"].as_u64() }]
        }
        // The agent's list of steps, whole each time. One without entries says nothing, as in
        // the Electron app (`parseSessionUpdateEvent`).
        Some("plan") if u["entries"].as_array().is_some_and(|e| !e.is_empty()) => vec![AgentEvent::Todo(crate::todo::written(&u["entries"], "content"))],
        // The same under the later names: a plan with an id, which can be taken back.
        Some("plan_update") => {
            let (plan, words) = (&u["plan"], |v: &Value| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned));
            let written = match plan["type"].as_str() {
                Some("items") => return vec![AgentEvent::Todo(crate::todo::written(&plan["entries"], "content"))],
                // Not steps but a text: a plan to decide on.
                Some("markdown") => words(&plan["content"]),
                Some("file") => words(&plan["uri"]).map(|file| format!("Plan file: {file}")),
                _ => None,
            };
            written.map_or_else(Vec::new, |markdown| proposed(plan["planId"].as_str().unwrap_or_default(), markdown).into())
        }
        Some("plan_removed") => vec![AgentEvent::Todo(crate::todo::Op::Write(vec![]))],
        // The agent sums the talk up. How much room that made it does not say.
        Some("compaction_update") => vec![AgentEvent::Compaction(match u["status"].as_str() {
            Some("completed") => Compaction::Done { before: None, after: None },
            Some("failed") => Compaction::Failed,
            Some("cancelled") => Compaction::Stopped,
            _ => Compaction::Running,
        })],
        _ => vec![],
    }
}

/// A plan is a step of the turn that is over with it.
fn proposed(id: &str, markdown: String) -> [AgentEvent; 2] {
    [AgentEvent::Plan { id: id.to_owned(), markdown }, AgentEvent::ToolResult { id: id.to_owned(), output: String::new(), is_error: false }]
}

fn tool_events(u: &Value, tools: &mut Tools) -> Vec<AgentEvent> {
    let Some(id) = u["toolCallId"].as_str().filter(|id| !tools.hushed.contains(*id)) else { return vec![] };
    if let Some(kind) = u["kind"].as_str() {
        tools.kinds.insert(id.to_owned(), kind.to_owned());
    }
    match u["status"].as_str() {
        Some("pending" | "in_progress") => tools.running.insert(id.to_owned()),
        Some("completed" | "failed") => tools.running.remove(id),
        _ => false,
    };
    let mut out = vec![];
    if !tools.seen.contains(id) {
        // The agent has not said yet what the call does: the step waits for its next update.
        // (Grok gives its tool's bare name first, and says at once after that of what kind it is.)
        let later = tools.calls == Calls::InputLater && u["status"] == "pending" || is_groks(u) && u["kind"].is_null();
        if later && u["sessionUpdate"] == "tool_call" {
            tools.held.insert(id.to_owned(), u.clone());
            return out;
        }
        let whole = tools.held.remove(id).map(|call| completed_by(call, u));
        let call = whole.as_ref().unwrap_or(u);
        tools.seen.insert(id.to_owned());
        out.push(AgentEvent::ToolUse { id: id.to_owned(), name: tool_name(call), summary: tool_summary(call) });
    }
    let failed = u["status"] == "failed";
    if failed || u["status"] == "completed" {
        out.push(AgentEvent::ToolResult { id: id.to_owned(), output: tool_output(u), is_error: failed });
    }
    out
}

/// A call that was announced without its input, as a later update completes it: what the
/// update says replaces what the call said.
fn completed_by(mut call: Value, update: &Value) -> Value {
    let says = |value: &Value| match value {
        Value::Null => false,
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
        _ => true,
    };
    for (key, value) in update.as_object().into_iter().flatten().filter(|(_, value)| says(value)) {
        call[key.as_str()] = value.clone();
    }
    call
}

/// Whether a call is of one of Grok's own tools, by what it says of itself.
fn is_groks(u: &Value) -> bool {
    u["_meta"]["x.ai/tool"].is_object()
}

/// The names the UI already knows from Claude Code, by ACP's tool kind.
fn tool_name(u: &Value) -> String {
    if subs::starts(u) {
        return "Task".into();
    }
    // OpenCode names its tool beside the kind: a search for files is not one for text.
    if u["name"] == "glob" {
        return "Glob".into();
    }
    match u["kind"].as_str() {
        Some("execute") => "Bash".into(),
        Some("edit" | "delete" | "move") => "Edit".into(),
        Some("read") => "Read".into(),
        Some("search") => "Grep".into(),
        Some("fetch") => "WebFetch".into(),
        Some("think") => "Think".into(),
        // Grok's own go by the names of Claude Code's: "Monitor", "TaskOutput".
        _ => short(u["rawInput"]["variant"].as_str().filter(|_| is_groks(u)).or(u["title"].as_str()).unwrap_or("tool"), 40),
    }
}

/// What a step was given (see [`AgentEvent::ToolUse`]).
fn tool_summary(u: &Value) -> String {
    let raw = &u["rawInput"];
    for key in ["command", "CommandLine", "command_line", "commandLine", "pattern", "path", "file_path", "filePath", "url", "query", "description", "code"] {
        if let Some(s) = raw[key].as_str().filter(|s| !s.is_empty()) {
            return whole(s, GIVEN);
        }
    }
    if let Some(path) = u["locations"][0]["path"].as_str() {
        return whole(path, GIVEN);
    }
    let (name, title) = (tool_name(u), u["title"].as_str().unwrap_or_default());
    // A step that has its name from the title, or from the input, says more with what it was given.
    let named = name == title || is_groks(u) && raw["variant"] == name.as_str();
    match raw.as_object() {
        Some(all) if named && !all.is_empty() => whole(&raw.to_string(), GIVEN),
        _ if named => String::new(),
        _ => whole(title, GIVEN),
    }
}

fn tool_output(u: &Value) -> String {
    let mut out = String::new();
    for c in u["content"].as_array().into_iter().flatten() {
        match c["type"].as_str() {
            Some("content") => out.push_str(c["content"]["text"].as_str().unwrap_or_default()),
            Some("diff") => {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(&format!("{}\n", c["path"].as_str().unwrap_or_default()));
            }
            Some("terminal") => {}
            _ => {}
        }
    }
    if out.is_empty() {
        let raw = &u["rawOutput"];
        // The last two are Grok's.
        for said in [&raw["combinedOutput"], &raw["combined_output"], &raw["output"], &raw["text"], &raw["Result"]["output"]] {
            if let Some(s) = said.as_str() {
                return s.to_owned();
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SubStatus;

    fn tools() -> Tools {
        Tools::default()
    }

    #[test]
    fn text_and_thoughts() {
        let m = json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Hi"}});
        assert_eq!(map_update(&m, &mut tools()), vec![AgentEvent::Text("Hi".into())]);
        let t = json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"hm"}});
        assert_eq!(map_update(&t, &mut tools()), vec![AgentEvent::Thinking("hm".into())]);
        assert!(map_update(&json!({"sessionUpdate":"agent_message_chunk","content":{"text":""}}), &mut tools()).is_empty());
        assert!(map_update(&json!({"sessionUpdate":"user_message_chunk","content":{"text":"x"}}), &mut tools()).is_empty());
    }

    #[test]
    fn a_tool_is_announced_once_and_finished() {
        let mut seen = tools();
        let start = json!({"sessionUpdate":"tool_call","toolCallId":"t1","kind":"execute","title":"Run ls","status":"pending","rawInput":{"command":"ls -la"}});
        assert_eq!(map_update(&start, &mut seen), vec![AgentEvent::ToolUse { id: "t1".into(), name: "Bash".into(), summary: "ls -la".into() }]);
        let running = json!({"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"in_progress"});
        assert!(map_update(&running, &mut seen).is_empty());
        let done = json!({"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"completed","content":[{"type":"content","content":{"type":"text","text":"a\nb"}}]});
        assert_eq!(map_update(&done, &mut seen), vec![AgentEvent::ToolResult { id: "t1".into(), output: "a\nb".into(), is_error: false }]);
    }

    #[test]
    fn an_agent_hears_what_this_client_follows() {
        let mut spec = crate::provider::opencode::spec(Access::Full);
        spec.forms = true;
        let told = |answering: bool| greeting(&spec, answering)["clientCapabilities"].clone();
        assert!(told(false)["session"]["compaction"].is_object(), "OpenCode reports a compaction only then");
        assert_eq!(told(false)["fs"], json!({"readTextFile": false, "writeTextFile": false}));
        assert!(told(false)["elicitation"].is_null() && told(true)["elicitation"]["form"].is_object(), "a form needs somebody to fill it in");
    }

    #[test]
    fn a_compaction_is_told_as_it_goes() {
        // As OpenCode 2 writes it.
        let on = |status: &str| map_update(&json!({"sessionUpdate":"compaction_update","compactionId":"m1","status":status,"summary":null}), &mut tools());
        assert_eq!(on("in_progress"), [AgentEvent::Compaction(Compaction::Running)]);
        assert_eq!(on("completed"), [AgentEvent::Compaction(Compaction::Done { before: None, after: None })]);
        assert_eq!(on("cancelled"), [AgentEvent::Compaction(Compaction::Stopped)]);
        assert_eq!(on("failed"), [AgentEvent::Compaction(Compaction::Failed)]);
        // The words of the summary as they come are for the agent itself.
        assert!(map_update(&json!({"sessionUpdate":"compaction_summary_chunk","compactionId":"m1","content":{"type":"text","text":"So far"}}), &mut tools()).is_empty());
    }

    #[test]
    fn the_agents_list_of_steps_is_read_from_its_plan() {
        use crate::todo::{Op, Status, Todo};
        let step = |text: &str, status: Status| Todo { text: text.into(), status };
        // As Grok writes it (from a recorded run).
        let plan = json!({"sessionUpdate":"plan","entries":[{"content":"inspect package.json","priority":"medium","status":"in_progress"},{"content":"inspect tsconfig.json","priority":"medium","status":"pending"},{"content":"report completion","priority":"medium","status":"completed"}]});
        let list = Op::Write(vec![step("inspect package.json", Status::Running), step("inspect tsconfig.json", Status::Pending), step("report completion", Status::Completed)]);
        assert_eq!(map_update(&plan, &mut tools()), vec![AgentEvent::Todo(list.clone())]);
        assert!(map_update(&json!({"sessionUpdate":"plan","entries":[]}), &mut tools()).is_empty());
        // The later names: a plan with an id, in one of several shapes, which can be taken back.
        let update = json!({"sessionUpdate":"plan_update","plan":{"planId":"p1","type":"items","entries":plan["entries"]}});
        assert_eq!(map_update(&update, &mut tools()), vec![AgentEvent::Todo(list)]);
        // A text is a plan to decide on, and no list.
        let written = |plan: Value| map_update(&json!({"sessionUpdate":"plan_update","plan":plan}), &mut tools());
        assert_eq!(written(json!({"planId":"p1","type":"markdown","content":"# Plan\n"})), proposed("p1", "# Plan".into()));
        assert_eq!(written(json!({"planId":"p1","type":"file","uri":"file:///p/plan.md"})), proposed("p1", "Plan file: file:///p/plan.md".into()));
        assert!(written(json!({"planId":"p1","type":"markdown","content":" "})).is_empty() && written(json!({"planId":"p1","type":"song"})).is_empty());
        assert_eq!(map_update(&json!({"sessionUpdate":"plan_removed","planId":"p1"}), &mut tools()), vec![AgentEvent::Todo(Op::Write(vec![]))]);
    }

    #[test]
    fn an_update_for_an_unseen_tool_announces_it_and_a_failure_is_an_error() {
        let failed = json!({"sessionUpdate":"tool_call_update","toolCallId":"t2","kind":"edit","title":"Edit a.rs","status":"failed","locations":[{"path":"/p/a.rs"}],"rawOutput":{"output":"no such file"}});
        let ev = map_update(&failed, &mut tools());
        assert_eq!(ev[0], AgentEvent::ToolUse { id: "t2".into(), name: "Edit".into(), summary: "/p/a.rs".into() });
        assert_eq!(ev[1], AgentEvent::ToolResult { id: "t2".into(), output: "no such file".into(), is_error: true });
    }

    fn request(kind: &str, id: &str) -> Value {
        json!({"toolCall":{"toolCallId":id,"kind":kind},"options":[
            {"optionId":"a1","kind":"allow_once"},{"optionId":"a2","kind":"allow_always"},{"optionId":"r1","kind":"reject_once"}]})
    }

    #[test]
    fn permissions_follow_the_access_level() {
        assert_eq!(pick_option(&request("execute", "t"), Access::Full).as_deref(), Some("a1"));
        assert_eq!(pick_option(&request("execute", "t"), Access::Auto).as_deref(), Some("a1"));
        assert_eq!(pick_option(&request("edit", "t"), Access::AutoEdits).as_deref(), Some("a1"));
        assert_eq!(pick_option(&request("execute", "t"), Access::AutoEdits).as_deref(), Some("r1"));
        assert_eq!(pick_option(&request("edit", "t"), Access::Supervised).as_deref(), Some("r1"));
        assert_eq!(pick_option(&request("delete", "t"), Access::AutoEdits).as_deref(), Some("a1"), "a deleted file is a changed file");
        // Supervised is "look, do not touch": looking is allowed.
        assert_eq!(pick_option(&request("read", "t"), Access::Supervised).as_deref(), Some("a1"));
        assert_eq!(pick_option(&request("search", "t"), Access::AutoEdits).as_deref(), Some("a1"));
        assert_eq!(pick_option(&request("execute", "interaction_1"), Access::Full), None, "a question is cancelled, not approved");
        let only_allow = json!({"toolCall":{"toolCallId":"t","kind":"edit"},"options":[{"optionId":"a1","kind":"allow_once"}]});
        assert_eq!(pick_option(&only_allow, Access::Supervised), None, "nothing to refuse with: cancel");
        assert_eq!(permission_outcome(&request("edit", "t"), Access::Full), json!({"outcome":{"outcome":"selected","optionId":"a1"}}));
        assert_eq!(permission_outcome(&request("edit", "interaction_x"), Access::Full), json!({"outcome":{"outcome":"cancelled"}}));
    }

    fn turn_request(provider: crate::model::ProviderKind, access: Access, somebody_answers: bool) -> TurnRequest {
        super::super::test_request(provider, access, somebody_answers)
    }

    /// A request for leave to run `npm test`, with ACP's three usual options.
    fn command_request() -> Value {
        json!({"sessionId":"s","toolCall":{"toolCallId":"t1","kind":"execute","title":"Run npm test","rawInput":{"command":"npm test"}},"options":[
            {"optionId":"a1","name":"Allow","kind":"allow_once"},{"optionId":"a2","name":"Always allow","kind":"allow_always"},{"optionId":"r1","name":"Reject","kind":"reject_once"}]})
    }

    #[test]
    fn somebody_there_is_asked_as_the_access_level_says() {
        use Access::{Auto, AutoEdits, Full, Supervised};
        // The Electron app's table (`acpPermissionDisposition`, no sandbox of ours).
        for kind in ["execute", "edit", "delete", "move", "fetch", "other", "switch_mode"] {
            assert!(needs_user(Some(kind), Supervised, Asks::Plain), "{kind}");
            assert!(!needs_user(Some(kind), Auto, Asks::Plain) && !needs_user(Some(kind), Full, Asks::Grok), "{kind}");
        }
        assert!(needs_user(None, Supervised, Asks::Plain), "a tool of no kind is not known to be harmless");
        for kind in ["read", "search", "think"] {
            assert!([Supervised, AutoEdits, Auto, Full].iter().all(|a| !needs_user(Some(kind), *a, Asks::Grok)), "looking never asks: {kind}");
        }
        // Auto-accept edits: changes to files go through, the rest asks.
        assert!(!needs_user(Some("edit"), AutoEdits, Asks::Plain) && !needs_user(Some("move"), AutoEdits, Asks::Plain));
        assert!(needs_user(Some("execute"), AutoEdits, Asks::Plain) && needs_user(Some("fetch"), AutoEdits, Asks::Plain));
        // Grok under Auto asks only what its own check refused: that is the user's.
        assert!(needs_user(Some("execute"), Auto, Asks::Grok) && needs_user(Some("edit"), Auto, Asks::Grok));
    }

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

        assert_eq!(said(&mut turn, Decision::Approve), [picked("a1")]);
        let ask = match rx.try_recv() {
            Ok(AgentEvent::Ask(ask)) => ask,
            other => panic!("{other:?}"),
        };
        assert_eq!((ask.id.as_str(), ask.kind, ask.tool.as_str(), ask.detail.as_str()), ("t1", AskKind::Command, "Bash", "npm test"));
        assert_eq!(ask.offered(), [Decision::Cancel, Decision::Decline, Decision::ApproveForSession, Decision::Approve].map(Offer::of));
        assert_eq!(rx.try_recv(), Ok(AgentEvent::AskGone("t1".into())));

        assert_eq!(said(&mut turn, Decision::Decline), [picked("r1")]);
        // Cancel declines and ends the turn.
        assert_eq!(said(&mut turn, Decision::Cancel), [
            json!({"jsonrpc":"2.0","id":7,"result":{"outcome":{"outcome":"cancelled"}}}),
            json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"s"}}),
        ]);
        // "Always allow" takes the agent's own option, and the app keeps the command for later turns.
        while rx.try_recv().is_ok() {}
        assert_eq!(said(&mut turn, Decision::ApproveForSession), [picked("a2")]);
        let events: Vec<AgentEvent> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(events.contains(&AgentEvent::Allowed(vec!["acp-command:npm test".into()])), "{events:?}");
        // An answer to nothing says nothing, and what still waits goes with the turn.
        assert!(turn.answered(Answer { id: "t9".into(), decision: Decision::Approve, answers: vec![] }).is_empty());
        assert_eq!(turn.permission(&command_request(), &json!(8)), None);
        turn.forget();
        let events: Vec<AgentEvent> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert_eq!(events.last(), Some(&AgentEvent::AskGone("t1".into())));
    }

    #[test]
    fn a_request_says_all_that_leave_is_asked_for() {
        let asked = |call: Value| ask_of(&json!({"toolCall": call}), &json!(1), Asks::Plain).detail;
        let script = format!("cat > run.sh <<'E'\n{}\nE\nsh run.sh", "echo tide\n".repeat(200));
        assert_eq!(asked(json!({"kind":"execute","title":"Execute a script","rawInput":{"command":script}})), script);
        assert_eq!(asked(json!({"kind":"execute","rawInput":{"command":["git","push"]}})), "git push");
        // A command that is told without its words.
        assert_eq!(asked(json!({"kind":"execute","title":"Write probe file","content":[{"type":"content","content":{"type":"text","text":"Write .probe.txt"}}]})), "Write probe file\nWrite .probe.txt");
        // Changes to files: how the agent calls them, and each file it did not name there.
        assert_eq!(asked(json!({"kind":"edit","title":"Write `/p/a.txt`","rawInput":{"variant":"Write","file_path":"/p/a.txt","content":"x"}})), "Write `/p/a.txt`");
        assert_eq!(asked(json!({"kind":"edit","title":"edit","locations":[{"path":"/p/a.rs"},{"path":"/p/b.rs"}],"rawInput":{"filePath":"/p/a.rs"}})), "/p/a.rs\n/p/b.rs");
        assert_eq!(asked(json!({"kind":"edit","title":"patch","content":[{"type":"diff","path":"/p/c.rs","newText":"x"}]})), "/p/c.rs");
        assert_eq!(asked(json!({"kind":"delete","locations":[{"path":"/p/a.rs"}]})), "Delete\n/p/a.rs", "it is not taken for an edit");
        assert_eq!(asked(json!({"kind":"move","title":"move","rawInput":{"from":"a","to":"b"}})), r#"move
{"from":"a","to":"b"}"#);
        assert_eq!(asked(json!({"kind":"fetch","title":"webfetch","rawInput":{"url":"https://example.com/a","format":"text"}})), "https://example.com/a");
        // Any other tool by its name, with all it is given.
        assert_eq!(asked(json!({"kind":"other","title":"Look at the tides","rawInput":{"prompt":"Run 'sleep 20'.","description":"Look at the tides"}})), r#"Look at the tides
{"description":"Look at the tides","prompt":"Run 'sleep 20'."}"#);
        // A sub-agent by what it is told to do.
        assert_eq!(asked(json!({"kind":"other","title":"Look at the tides","rawInput":{"variant":"Task","prompt":"Read tide.log.\nCount its lines.","description":"Look at the tides"}})), "Look at the tides\nRead tide.log.\nCount its lines.");
        assert_eq!(asked(json!({"kind":"other","title":"ssh_run","rawInput":{"command":"reboot","host":"prod"}})), r#"ssh_run
{"command":"reboot","host":"prod"}"#);
        assert_eq!(asked(json!({"kind":"other","title":"execute","rawInput":{"code":"print(1)\nprint(2)"}})), "execute\nprint(1)\nprint(2)");
        assert_eq!((asked(json!({"kind":"other","title":"todo"})), asked(json!({}))), ("todo".to_owned(), String::new()));
    }

    #[test]
    fn a_step_keeps_the_whole_command() {
        let command = format!("cd /p &&\n  npm test -- {}", "tide ".repeat(60).trim_end());
        let start = json!({"sessionUpdate":"tool_call","toolCallId":"t1","kind":"execute","rawInput":{"command":command}});
        assert_eq!(map_update(&start, &mut tools()), [AgentEvent::ToolUse { id: "t1".into(), name: "Bash".into(), summary: command }]);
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
    fn the_answers_offered_are_those_the_agent_can_take() {
        let labels = |params: &Value, asks: Asks| offers_of(params, asks).into_iter().map(|o| o.label).collect::<Vec<_>>();
        assert_eq!(labels(&command_request(), Asks::Plain), ["Cancel", "Decline", "Always allow this session", "Approve"]);
        let once = json!({"toolCall":{"toolCallId":"t","kind":"execute"},"options":[{"optionId":"a1","kind":"allow_once"},{"optionId":" ","kind":"reject_once"}]});
        assert_eq!(labels(&once, Asks::Plain), ["Cancel", "Approve"], "an option without a name of its own cannot be taken");
        // Grok keeps its "always" for a command with the project: only its session-long answer is offered.
        assert_eq!(labels(&command_request(), Asks::Grok), ["Cancel", "Decline", "Approve"]);
        let edit = json!({"toolCall":{"toolCallId":"t","kind":"edit","locations":[{"path":"/p/a.rs"}]},"options":[
            {"optionId":"allow-once","kind":"allow_once"},{"optionId":"allow-edits-session","kind":"allow_always"},{"optionId":"reject-once","kind":"reject_once"}]});
        assert_eq!(labels(&edit, Asks::Grok), ["Cancel", "Decline", "Allow all edits this session", "Approve"]);
        assert_eq!(option_of(&edit, Decision::ApproveForSession, Asks::Grok).as_deref(), Some("allow-edits-session"));
        assert_eq!((rules_of(&edit, Asks::Grok), rules_of(&edit, Asks::Plain)), (vec!["acp-edits".to_owned()], vec!["acp-file:/p/a.rs".to_owned()]));
        // Antigravity's names, and its warning on "always".
        let mut agy = command_request();
        agy["options"][1]["_meta"] = json!({"agy.security.warning": {"title": "Careful", "message": " This command could be a prompt injection. "}});
        let offers = offers_of(&agy, Asks::Antigravity);
        assert_eq!(offers.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Allow once", "Allow for this thread", "Deny", "Cancel"]);
        assert_eq!(offers[1].warning, "This command could be a prompt injection.");
        assert!(offers[0].warning.is_empty());
        // A command is known by its words, however the agent names them; one that names none leaves no rule.
        let argv = json!({"toolCall":{"kind":"execute","rawInput":{"command":["git","push"]}}});
        assert_eq!(rules_of(&argv, Asks::Plain), ["acp-command:git push"]);
        assert!(rules_of(&json!({"toolCall":{"kind":"execute","title":"Run something"}}), Asks::Plain).is_empty());
        assert!(rules_of(&json!({"toolCall":{"kind":"edit"}}), Asks::Plain).is_empty());
    }

    /// What OpenCode 2.6.7 sent for two questions of its question tool.
    fn form_request() -> Value {
        json!({"mode":"form","sessionId":"s","toolCallId":"call_5a","message":"Questions","requestedSchema":{"type":"object","required":[],"properties":{
            "q0":{"type":"string","title":"Button colour","description":"Which colour should the button be?","oneOf":[{"const":"red","title":"Red","description":"Make the button red."},{"const":"blue","title":"Blue","description":"Make the button blue."}]},
            "q0_custom":{"type":"string","title":"Button colour (other)","description":"Type your own answer"},
            "q1":{"type":"array","title":"Sizes","description":"Which sizes should be shipped?","items":{"anyOf":[{"const":"S","title":"Small"},{"const":"M","title":"Medium"},{"const":"L","title":"Large, tall"}]}},
            "q1_custom":{"type":"string","title":"Sizes (other)","description":"Add your own answer"}}}})
    }

    #[test]
    fn a_form_is_put_as_questions_and_answered_under_its_fields() {
        use crate::model::ProviderKind::OpenCode;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let req = turn_request(OpenCode, Access::Full, true);
        let mut turn = Turn::of(&tx, &req, Asks::Plain);
        assert_eq!(turn.form(&form_request(), &json!(0)), None);
        let ask = match rx.try_recv() {
            Ok(AgentEvent::Ask(ask)) => ask,
            other => panic!("{other:?}"),
        };
        assert_eq!((ask.id.as_str(), ask.kind, ask.questions.len()), ("call_5a", AskKind::Questions, 2));
        let (colour, sizes) = (&ask.questions[0], &ask.questions[1]);
        assert_eq!((colour.header.as_str(), colour.question.as_str(), colour.multi, colour.choices_only), ("Button colour", "Which colour should the button be?", false, false));
        assert_eq!(colour.options, [Choice { label: "Red".into(), description: "Make the button red.".into() }, Choice { label: "Blue".into(), description: "Make the button blue.".into() }]);
        assert_eq!((sizes.header.as_str(), sizes.multi, sizes.choices_only), ("Sizes", true, false));
        assert_eq!(sizes.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Small", "Medium", "Large, tall"]);
        // What was picked goes back as the options' values; several come joined, and a name
        // with a comma of its own is still one option.
        let say = |colour: &str, sizes: &str| Answer { id: "call_5a".into(), decision: Decision::Approve, answers: vec![("Which colour should the button be?".into(), colour.into()), ("Which sizes should be shipped?".into(), sizes.into())] };
        let sent = turn.answered(say("Blue", "Small, Large, tall"));
        assert_eq!(sent, [json!({"jsonrpc":"2.0","id":0,"result":{"action":"accept","content":{"q0":"blue","q1":["S","L"]}}})]);
        assert_eq!(rx.try_recv(), Ok(AgentEvent::AskGone("call_5a".into())));
        // Words of the user's own go in the field the form has for them.
        let content = |colour: &str, sizes: &str| form_content(&form_request(), &say(colour, sizes).answers);
        assert_eq!(content("Teal, like the logo", "Medium"), Some(json!({"q0_custom":"Teal, like the logo","q1":["M"]})));
        assert_eq!(content("Red", "whatever fits"), Some(json!({"q0":"red","q1_custom":"whatever fits"})));
    }

    #[test]
    fn a_form_takes_only_what_its_fields_can_hold() {
        let params = json!({"mode":"form","message":"Before I go on","requestedSchema":{"type":"object","properties":{
            "sure":{"type":"boolean","title":"Go on?"},
            "name":{"type":"string","description":"What should the script be called?"},
            "runs":{"type":"integer","title":"Runs"},
            "runner":{"type":"string","title":"Runner","oneOf":[{"const":"vitest"},{"const":"jest"}]}}}});
        // By name: the fields come sorted, and one without a name for itself is told by its key.
        let ask = form_of(&params, &json!(7)).unwrap();
        assert_eq!(ask.id, "form#7");
        assert_eq!(ask.questions.iter().map(|q| (q.header.as_str(), q.question.as_str(), q.options.len(), q.choices_only)).collect::<Vec<_>>(), [
            ("Question", "What should the script be called?", 0, false),
            ("Runs", "Runs", 0, false),
            ("Go on?", "Go on?", 2, true),
            ("Runner", "Runner", 2, true),
        ]);
        let said = |answers: [&str; 4]| form_content(&params, &answers.map(|a| (String::new(), a.to_owned())));
        assert_eq!(said(["check", "10", "Yes", "jest"]), Some(json!({"name":"check","runs":10,"sure":true,"runner":"jest"})));
        // No number, or none of the options where the form has no field for other words.
        assert_eq!(said(["check", "ten", "Yes", "jest"]), None);
        assert_eq!(said(["check", "10", "Yes", "mocha"]), None);
        // Another mode (a page to open) is no form, and neither is one without fields.
        assert!(form_of(&json!({"mode":"url","url":"https://example.com","requestedSchema":{"properties":{"a":{"type":"string"}}}}), &json!(1)).is_none());
        assert!(form_of(&json!({"mode":"form","requestedSchema":{"type":"object","properties":{}}}), &json!(1)).is_none());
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
        assert_eq!(sent, [json!({"jsonrpc":"2.0","id":4,"result":{"action":"cancel"}})]);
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
        assert!(turn.answered(say("Postgres")).is_empty());
        assert_eq!(rx.try_recv(), Ok(AgentEvent::AskGone("interaction_4".into())));
        assert_eq!(rx.try_recv(), Ok(AgentEvent::Ask(ask.clone())));
        assert_eq!(turn.answered(say("IndexedDB")), [json!({"jsonrpc":"2.0","id":3,"result":{"outcome":{"outcome":"selected","optionId":"o2"}}})]);
        // Turned down, or nobody there, or options that cannot be told apart: cancelled.
        assert_eq!(turn.permission(&params, &json!(4)), None);
        assert_eq!(turn.answered(Answer { id: "interaction_4".into(), decision: Decision::Decline, answers: vec![] }), [json!({"jsonrpc":"2.0","id":4,"result":{"outcome":{"outcome":"cancelled"}}})]);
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

    /// As the adapter for Claude Code asks it: "Ready to code?".
    fn way_out(kind: Option<&str>) -> Value {
        let options = json!([{"kind":"allow_always","name":"Yes, and auto-accept edits","optionId":"acceptEdits"}, {"kind":"allow_once","name":"Yes, and manually approve edits","optionId":"default"}, {"kind":"reject_once","name":"No, keep planning","optionId":"plan"}]);
        let mut params = json!({"sessionId":"s","options":options,"toolCall":{"toolCallId":"exit-1","title":"Ready to code?","rawInput":{"plan":"# Piers\n\nCount them.\n"}}});
        if let Some(kind) = kind {
            params["toolCall"]["kind"] = json!(kind);
        }
        params
    }

    #[test]
    fn an_agent_does_not_leave_its_plan_mode_by_itself() {
        use crate::model::ProviderKind::{Acp, OpenCode};
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut req = turn_request(Acp, Access::Full, false);
        req.plan = true;
        fn of<'a>(tx: &'a UnboundedSender<AgentEvent>, req: &'a TurnRequest, plans: Plans) -> Turn<'a> {
            Turn { plans, ..Turn::of(tx, req, Asks::Plain) }
        }
        let refused = Some(json!({"outcome":{"outcome":"selected","optionId":"plan"}}));
        // Its plan is kept, and it is not let go, whatever the access level and with nobody there.
        let mut turn = of(&tx, &req, Plans::Found);
        assert_eq!((turn.permission(&way_out(Some("switch_mode")), &json!(1)), turn.handed_in), (refused.clone(), true));
        assert_eq!([rx.try_recv().unwrap(), rx.try_recv().unwrap()], proposed("exit-1", "# Piers\n\nCount them.".into()));
        // The request may not say what it is: the call it is for did.
        let mut turn = of(&tx, &req, Plans::Found);
        notification(&json!({"method":"session/update","params":{"update":{"sessionUpdate":"tool_call","toolCallId":"exit-1","kind":"switch_mode","title":"Ready to code?","status":"pending"}}}), &mut turn);
        assert_eq!((turn.permission(&way_out(None), &json!(1)), turn.handed_in), (refused.clone(), true));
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

    /// The "agent" notes what it hears after it asked.
    #[tokio::test]
    async fn a_plan_that_is_handed_in_ends_the_prompt() {
        if no_sh() {
            return;
        }
        let log = std::env::temp_dir().join(format!("polaris-acp-way-out-{}", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let script = r#"read -r line
printf '%s\n' "$L1"
for i in 1 2; do read -r line; printf '%s\n' "$line" >> "$1"; done
printf '%s\n' "$L2" '{"jsonrpc":"2.0","id":1,"result":{"stopReason":"cancelled"}}'
while read -r line; do :; done"#;
        let lines = [json!({"jsonrpc":"2.0","id":70,"method":"session/request_permission","params":way_out(Some("switch_mode"))}), json!({"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"tool_call_update","toolCallId":"exit-1","status":"failed"}}})];
        let mut agent = scripted(script, lines).arg(&log).spawn().unwrap();
        let mut conn = Conn::new(&mut agent).unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut req = turn_request(crate::model::ProviderKind::Acp, Access::Full, true);
        req.plan = true;
        let mut turn = Turn { plans: Plans::Found, session: Some("s".into()), ..Turn::of(&tx, &req, Asks::Plain) };
        let ended = tokio::time::timeout(Duration::from_secs(30), conn.call("session/prompt", json!({"sessionId": "s"}), &mut turn)).await;
        assert_eq!(ended.expect("the prompt ends").unwrap()["stopReason"], "cancelled");
        let told = std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
        assert_eq!(told, proposed("exit-1", "# Piers\n\nCount them.".into()));
        let noted = std::fs::read_to_string(&log).unwrap_or_default();
        let noted: Vec<Value> = noted.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(noted, [json!({"jsonrpc":"2.0","id":70,"result":{"outcome":{"outcome":"selected","optionId":"plan"}}}), json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"s"}})]);
        let _ = std::fs::remove_file(&log);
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
        assert_eq!(turn.answered(say("ask-1", "South")), [json!({"jsonrpc":"2.0","id":8,"result":{"outcome":"accepted","answers":{"Which pier?":["South"]}}})]);
        let alone = turn_request(Grok, Access::Full, false);
        assert_eq!(Turn::of(&tx, &alone, Asks::Grok).questions(Whose::Grok, &params, &json!(9)), Some(json!({"outcome":"cancelled"})));
        // Cursor could not take other words than its options': the question is put again.
        let params = json!({"toolCallId":"ask-2","questions":[{"id":"q","prompt":"Which pier?","options":[{"id":"n","label":"North"},{"id":"s","label":"South"}]}]});
        let req = turn_request(Cursor, Access::Full, true);
        let mut turn = Turn::of(&tx, &req, Asks::Plain);
        assert_eq!(turn.questions(Whose::Cursor, &params, &json!(1)), None);
        assert!(turn.answered(say("ask-2", "the old one")).is_empty());
        assert_eq!(turn.answered(say("ask-2", "North")), [json!({"jsonrpc":"2.0","id":1,"result":{"outcome":{"outcome":"answered","answers":[{"questionId":"q","selectedOptionIds":["n"]}]}}})]);
        // Asked once the turn is over: nothing is taken for an answer.
        assert_eq!(refusal(&json!({"id":3,"method":"cursor/ask_question","params":params})).unwrap()["result"], json!({"outcome":{"outcome":"cancelled"}}));
        assert_eq!(refusal(&json!({"id":4,"method":"_x.ai/exit_plan_mode","params":{}})).unwrap()["result"]["outcome"], "abandoned");
        assert_eq!(refusal(&json!({"id":5,"method":"fs/read_text_file","params":{}})).unwrap()["error"]["code"], -32601);
    }

    #[test]
    fn groks_news_of_the_end_names_the_prompt() {
        let prompt = json!("polaris-1");
        let news = |update: Value| json!({"method":"_x.ai/session_notification","params":{"sessionId":"s","update":update}});
        assert_eq!(completed(&news(json!({"sessionUpdate":"turn_completed","prompt_id":"polaris-1","stop_reason":"end_turn"})), &prompt), Some(json!({"stopReason":"end_turn"})));
        // Grok's own turn once a command it left running is done, and one from before.
        for other in ["task-completed-7", "polaris-0"] {
            assert_eq!(completed(&news(json!({"sessionUpdate":"turn_completed","prompt_id":other,"stop_reason":"end_turn"})), &prompt), None);
        }
        assert_eq!(completed(&news(json!({"sessionUpdate":"turn_completed","stop_reason":"end_turn"})), &Value::Null), None);
        assert_eq!(completed(&news(json!({"sessionUpdate":"subagent_finished","prompt_id":"polaris-1"})), &prompt), None);
        assert_eq!(completed(&json!({"method":"x.ai/session/prompt_complete","params":{"stopReason":"cancelled"}}), &Value::Null), Some(json!({"stopReason":"cancelled"})));
    }

    #[test]
    fn resume_beats_load_and_models_come_from_either_list() {
        let both = json!({"loadSession":true,"sessionCapabilities":{"resume":{}}});
        assert_eq!(session_resume_method(&both), Some("session/resume"));
        assert_eq!(session_resume_method(&json!({"loadSession":true})), Some("session/load"));
        assert_eq!(session_resume_method(&json!({})), None);
        let started = json!({
            "configOptions":[{"id":"model","type":"select","options":[{"value":"m1"},{"name":"G","options":[{"value":"m2"}]}]}],
            "models":{"availableModels":[{"modelId":"m3"}]}});
        assert_eq!(model_values(&started), vec!["m1", "m2", "m3"]);
    }

    #[test]
    fn usage_and_stop_reasons() {
        assert_eq!(usage_of(&json!({"usage":{"inputTokens":10,"outputTokens":4}})), Some((10, 4)));
        assert_eq!(usage_of(&json!({"_meta":{"usage":{"input_tokens":3,"output_tokens":0}}})), Some((3, 0)));
        assert_eq!(usage_of(&json!({"stopReason":"end_turn"})), None);
        assert!(stop_note(Some("end_turn")).is_none() && stop_note(Some("refusal")).is_some());
    }

    /// The tests that play an agent with `sh` stay out on Windows unless they are asked for
    /// (`POLARIS_TEST_SH=1`, with Git's `sh` and its tools on `PATH`).
    fn no_sh() -> bool {
        cfg!(windows) && std::env::var_os("POLARIS_TEST_SH").is_none()
    }

    /// `sh` running `script`, which finds `lines` as `$L1`, `$L2`, …: a line of JSON handed
    /// over as an argument does not arrive whole under Git's `sh`.
    /// What reads on to the end of its input does so without `cat`: Git's `sh` cannot always start
    /// another program on a busy computer, and then neither goes on nor ends.
    fn scripted(script: &str, lines: impl IntoIterator<Item = Value>) -> tokio::process::Command {
        let mut agent = tokio::process::Command::new("sh");
        agent.args(["-c", script, "sh"]).stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true);
        for (at, line) in lines.into_iter().enumerate() {
            agent.env(format!("L{}", at + 1), line.to_string());
        }
        agent
    }

    /// `cat` echoes what it is sent, so the "agent" is a transcript written up front.
    #[tokio::test]
    async fn call_handles_notifications_while_waiting() {
        use tokio::io::AsyncWriteExt;
        if no_sh() {
            return;
        }
        let mut child = tokio::process::Command::new("cat").stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true).spawn().unwrap();
        let mut conn = Conn::new(&mut child).unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut turn = Turn::new(&tx, Access::Full);
        conn.stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"text\":\"hey\"}}}}\n").await.unwrap();
        conn.stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"stopReason\":\"end_turn\"}}\n").await.unwrap();
        let result = conn.call("session/prompt", json!({}), &mut turn).await.unwrap();
        assert_eq!(result["stopReason"], "end_turn");
        assert_eq!(rx.recv().await, Some(AgentEvent::Text("hey".into())));
    }

    #[tokio::test]
    async fn a_prompt_can_end_by_notice_and_other_sessions_stay_out() {
        if no_sh() {
            return;
        }
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut turn = Turn::new(&tx, Access::Full);
        turn.session = Some("s".into());
        let say = |session: &str, text: &str| json!({"method": "session/update", "params": {"sessionId": session, "update": {"sessionUpdate": "agent_message_chunk", "content": {"text": text}}}});
        let done = |session: &str, why: &str| json!({"method": "_x.ai/session/prompt_complete", "params": {"sessionId": session, "stopReason": why}});
        let lines = [say("child", "not mine"), done("child", "refusal"), say("s", "mine"), done("s", "end_turn"), say("s", " too")];
        // No answer to the request ever comes: the agent only stays for as long as it is listened to.
        let mut child = scripted("printf '%s\\n' \"$L1\" \"$L2\" \"$L3\" \"$L4\" \"$L5\"; while read -r line; do :; done", lines).spawn().unwrap();
        let mut conn = Conn::new(&mut child).unwrap();
        let result = conn.call("session/prompt", json!({}), &mut turn).await.unwrap();
        assert_eq!(result["stopReason"], "end_turn");
        drop(tx);
        assert_eq!((rx.recv().await, rx.recv().await), (Some(AgentEvent::Text("mine".into())), Some(AgentEvent::Text(" too".into()))));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn an_internal_error_says_what_stands_beside_it() {
        // As Grok answers when its model turns a request down (from a recorded run).
        assert_eq!(why_of(&json!({"code": -32603, "message": "Internal error", "data": {"message": "API error (status 400)", "http_status": 400}})), "API error (status 400)");
        assert_eq!(why_of(&json!({"message": "Internal error", "data": {"details": "No such model."}})), "No such model.");
        assert_eq!(why_of(&json!({"message": "Internal error", "data": "It broke."})), "It broke.");
        assert_eq!(why_of(&json!({"message": "Internal error", "data": {"code": 7}})), "Internal error");
        assert_eq!(why_of(&json!({"message": "Not found", "data": {"message": "No file."}})), "Not found");
        assert_eq!(why_of(&json!({"code": 1})), "the agent reported an error");
    }

    #[tokio::test]
    async fn groks_usage_limit_is_told_as_one() {
        if no_sh() {
            return;
        }
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let failure = async |asks: Asks, code: i64, message: &str| {
            let mut child = scripted("printf '%s\\n' \"$L1\"; while read -r line; do :; done", [json!({"jsonrpc": "2.0", "id": 1, "error": {"code": code, "message": message}})]).spawn().unwrap();
            let mut turn = Turn { asks, ..Turn::new(&tx, Access::Full) };
            format!("{:#}", Conn::new(&mut child).unwrap().call("session/prompt", json!({}), &mut turn).await.unwrap_err())
        };
        assert_eq!(failure(Asks::Grok, GROK_LIMIT, "Try again at 18:00.").await, "Usage limit reached: Try again at 18:00.");
        assert_eq!(failure(Asks::Grok, GROK_LIMIT, "Rate limit reached").await, "Rate limit reached");
        assert_eq!(failure(Asks::Grok, -32000, "It broke").await, "It broke");
        assert_eq!(failure(Asks::Plain, GROK_LIMIT, "Not found").await, "Not found", "the number is Grok's own");
    }

    /// The "agent" asks for leave, reads until its request is answered, and ends the prompt
    /// with the option it was given.
    #[tokio::test]
    async fn the_users_answer_reaches_the_agent_while_the_prompt_runs() {
        if no_sh() {
            return;
        }
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (answer_tx, answers) = super::super::Answers::channel();
        let mut req = turn_request(crate::model::ProviderKind::Acp, Access::Supervised, false);
        req.answers = Some(answers);
        let mut turn = Turn::of(&tx, &req, Asks::Plain);
        let script = r#"printf '%s\n' "$L1"
while read -r line; do
  case "$line" in *'"id":77'*)
    option=$(printf '%s' "$line" | sed 's/.*"optionId":"\([^"]*\)".*/\1/')
    printf '{"jsonrpc":"2.0","id":1,"result":{"stopReason":"%s"}}\n' "$option"
    exit 0;;
  esac
done"#;
        let asks = json!({"jsonrpc": "2.0", "id": 77, "method": "session/request_permission", "params": command_request()});
        let mut child = scripted(script, [asks]).spawn().unwrap();
        let mut conn = Conn::new(&mut child).unwrap();
        // The user declines as soon as the request shows.
        let user = async {
            while let Some(event) = rx.recv().await {
                if let AgentEvent::Ask(ask) = event {
                    answer_tx.send(Answer { id: ask.id, decision: Decision::Decline, answers: vec![] }).unwrap();
                    break;
                }
            }
        };
        let both = async { tokio::join!(conn.call("session/prompt", json!({}), &mut turn), user).0 };
        let result = tokio::time::timeout(Duration::from_secs(30), both).await.expect("the agent got its answer").unwrap();
        assert_eq!(result["stopReason"], "r1");
    }

    /// As OpenCode 2.6 sends them (from a recorded run): the call while the model still writes
    /// its input, then what it does.
    #[test]
    fn a_call_announced_without_its_input_waits_for_it() {
        let mut calls = Tools::new(Calls::InputLater);
        let cwd = "C:/work/repo";
        let first = json!({"sessionUpdate":"tool_call","toolCallId":"c1","name":"shell","title":"shell","kind":"execute","status":"pending","locations":[{"path":cwd}],"rawInput":{"cwd":cwd}});
        assert!(map_update(&first, &mut calls).is_empty(), "nothing to show yet");
        let starts = json!({"sessionUpdate":"tool_call_update","toolCallId":"c1","status":"in_progress","kind":"execute","title":"git status --short","locations":[{"path":cwd}],"rawInput":{"command":"git status --short","workdir":cwd}});
        assert_eq!(map_update(&starts, &mut calls), vec![AgentEvent::ToolUse { id: "c1".into(), name: "Bash".into(), summary: "git status --short".into() }]);
        assert!(map_update(&starts, &mut calls).is_empty(), "announced once");
        let done = json!({"sessionUpdate":"tool_call_update","toolCallId":"c1","status":"completed","locations":[{"path":cwd}],"content":[{"type":"content","content":{"type":"text","text":" M a.rs\n"}}],"rawOutput":{"metadata":{"exit":0}}});
        assert_eq!(map_update(&done, &mut calls), vec![AgentEvent::ToolResult { id: "c1".into(), output: " M a.rs\n".into(), is_error: false }]);

        // One that is over before it said more: it shows as what it was announced as.
        let read = json!({"sessionUpdate":"tool_call","toolCallId":"c2","name":"read","title":"read","kind":"read","status":"pending","locations":[],"rawInput":{}});
        assert!(map_update(&read, &mut calls).is_empty());
        let failed = json!({"sessionUpdate":"tool_call_update","toolCallId":"c2","status":"failed","locations":[],"content":[{"type":"content","content":{"type":"text","text":"No such file"}}]});
        assert_eq!(map_update(&failed, &mut calls), vec![
            AgentEvent::ToolUse { id: "c2".into(), name: "Read".into(), summary: "read".into() },
            AgentEvent::ToolResult { id: "c2".into(), output: "No such file".into(), is_error: true },
        ]);

        // Any other agent says what a call does with the call.
        let said = json!({"sessionUpdate":"tool_call","toolCallId":"t1","kind":"execute","title":"Run ls","status":"pending","rawInput":{"command":"ls"}});
        assert_eq!(map_update(&said, &mut tools()), vec![AgentEvent::ToolUse { id: "t1".into(), name: "Bash".into(), summary: "ls".into() }]);
    }

    #[test]
    fn opencodes_tools_go_by_the_names_the_ui_knows() {
        let call = |name: &str, kind: &str, input: Value| json!({"toolCallId":"c","name":name,"title":name,"kind":kind,"rawInput":input});
        let shown = |call: &Value| (tool_name(call), tool_summary(call));
        assert_eq!(shown(&call("glob", "search", json!({"pattern":"**/*.rs","path":"/repo"}))), ("Glob".into(), "**/*.rs".into()));
        assert_eq!(shown(&call("grep", "search", json!({"pattern":"fn main","path":"/repo"}))), ("Grep".into(), "fn main".into()));
        assert_eq!(shown(&call("subagent", "think", json!({"description":"check the tests","prompt":"Run them all."}))), ("Task".into(), "check the tests".into()));
        assert_eq!(tool_name(&call("task", "think", json!({}))), "Task");
        assert_eq!(tool_name(&call("ponder", "think", json!({}))), "Think", "another tool of that kind is no subagent");
        assert_eq!(shown(&call("edit", "edit", json!({"path":"/repo/a.rs","oldString":"a","newString":"b"}))), ("Edit".into(), "/repo/a.rs".into()));
        assert_eq!(shown(&call("execute", "other", json!({"code":"print(1)\nprint(2)"}))), ("execute".into(), "print(1)\nprint(2)".into()));
        // A tool of another kind has its name once, and what it was given beside it.
        assert_eq!(shown(&call("harbor_book", "other", json!({"boat":"Heron","days":3}))), ("harbor_book".into(), r#"{"boat":"Heron","days":3}"#.into()));
        assert_eq!(shown(&call("todo", "other", Value::Null)), ("todo".into(), String::new()));
        // An agent that names no tool keeps ACP's kinds.
        assert_eq!(tool_name(&json!({"kind":"think","title":"Thinking"})), "Think");

        // What an edit says, and the file it changed on a line of its own.
        let edited = json!({"content":[{"type":"content","content":{"type":"text","text":"Edited NOTES.md (1 replacement)"}},{"type":"diff","path":"/repo/NOTES.md","oldText":"a","newText":"b"}]});
        assert_eq!(tool_output(&edited), "Edited NOTES.md (1 replacement)\n/repo/NOTES.md\n");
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

    /// The "agent" notes what it is told and what happens to it: a stopped prompt is cancelled
    /// by message, its answer is waited for, and only then is its input closed.
    #[tokio::test]
    async fn a_stopped_turn_is_told_and_left_to_finish() {
        if no_sh() {
            return;
        }
        let script = r#"while read -r line; do
  case "$line" in
    *'"session/request_permission"'*) ;;
    *'"session/prompt"'*) printf '%s\n' "$L1";;
    *'"session/cancel"'*) echo cancel >> "$1"; sleep 0.3; printf '{"jsonrpc":"2.0","id":1,"result":{"stopReason":"cancelled"}}\n'; echo answered >> "$1";;
    *'"cancelled"'*) echo refused >> "$1";;
  esac
done
echo left >> "$1""#;
        let run = |stop: Stop, log: std::path::PathBuf| async move {
            let _ = std::fs::remove_file(&log);
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let (_answer_tx, answers) = super::super::Answers::channel();
            let mut req = turn_request(crate::model::ProviderKind::Acp, Access::Supervised, false);
            req.answers = Some(answers);
            let mut turn = Turn::of(&tx, &req, Asks::Plain);
            let asks = json!({"jsonrpc": "2.0", "id": 77, "method": "session/request_permission", "params": command_request()});
            let child = scripted(script, [asks]).arg(&log).spawn().unwrap();
            let mut link = Link::new(child, stop).unwrap();
            let conn = link.conn.as_mut().unwrap();
            // The prompt never answers: the user stops it once the agent's request for leave
            // has reached them.
            let asked = async {
                while let Some(event) = rx.recv().await {
                    if matches!(event, AgentEvent::Ask(_)) {
                        return true;
                    }
                }
                false
            };
            let stopped = tokio::time::timeout(Duration::from_secs(20), async {
                tokio::select! {
                    _ = conn.call("session/prompt", json!({"sessionId": "s"}), &mut turn) => false,
                    asked = asked => asked,
                }
            })
            .await;
            assert_eq!(stopped, Ok(true), "the request reached the user while the prompt waited");
            assert!(conn.prompt.is_some() && conn.asked == [(json!(77), settled(None))]);
            drop(link);
            // The agent goes on the side: until it has left, or for as long as a killed one
            // would have needed to note anything.
            let until = std::time::Instant::now() + if stop == Stop::Cancel { Duration::from_secs(20) } else { Duration::from_secs(1) };
            loop {
                let noted = std::fs::read_to_string(&log).unwrap_or_default();
                if noted.ends_with("left\n") || std::time::Instant::now() > until {
                    return noted;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let dir = std::env::temp_dir();
        let told = run(Stop::Cancel, dir.join(format!("polaris-acp-stop-{}-told", std::process::id()))).await;
        // In the order the agent got to them: the stop, its own answer to the prompt, the
        // refusal of what it had asked, and the end of its input.
        assert_eq!(told, "cancel\nanswered\nrefused\nleft\n");
        // An agent that is not told is gone before it could note anything.
        let killed = run(Stop::Kill, dir.join(format!("polaris-acp-stop-{}-killed", std::process::id()))).await;
        assert_eq!(killed, "");
    }

    /// What the app waits for before it closes, and a turn before it goes on in a session.
    #[tokio::test]
    async fn those_that_are_told_are_waited_for() {
        let brief = Duration::from_millis(60);
        let (before, next) = (Held::new(), Held::new());
        before.enter("held-test-1");
        assert!(!next.alone_in("held-test-1", brief).await, "the agent of the turn before is still in it");
        assert!(next.alone_in("held-test-2", brief).await, "another session is no reason to wait");
        assert!(before.alone_in("held-test-1", brief).await, "it does not wait for itself");
        assert!(!left(brief).await, "two are still there");
        drop(before);
        assert!(next.alone_in("held-test-1", Duration::from_secs(1)).await);
        drop(next);
        // Other tests' agents may be on their way out.
        assert!(left(Duration::from_secs(30)).await);
    }

    /// A turn that ended by itself: the agent that is told of stops goes when its input closes.
    #[tokio::test]
    async fn an_agent_that_is_told_of_stops_leaves_by_itself_at_the_end() {
        if no_sh() {
            return;
        }
        let log = std::env::temp_dir().join(format!("polaris-acp-leave-{}", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let child = scripted("while read -r line; do :; done; echo left >> \"$1\"", []).arg(&log).spawn().unwrap();
        Link::new(child, Stop::Cancel).unwrap().close().await;
        assert_eq!(std::fs::read_to_string(&log).unwrap_or_default(), "left\n");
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

    fn child(session: &str, status: &str) -> Value {
        json!({"jsonrpc": "2.0", "method": "opencode/session/child_update", "params": {"rootSessionId": "s", "childSessionId": session, "parentSessionId": "s", "depth": 1, "type": "status", "status": status}})
    }

    fn says(session: &str, kind: &str, message: &str, text: &str) -> Value {
        json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": {"sessionUpdate": kind, "messageId": message, "content": {"type": "text", "text": text}}}})
    }

    #[test]
    fn sub_agents_are_kept_track_of_as_the_agent_tells_of_them() {
        let mut kids = Kids::default();
        for (session, status) in [("a", "created"), ("a", "running"), ("b", "created"), ("a", "completed")] {
            kids.note(&child(session, status));
        }
        // What a sub-agent does is no word on its state, and neither is what the session says.
        kids.note(&json!({"method": "opencode/session/child_update", "params": {"childSessionId": "c", "type": "update", "update": {"sessionUpdate": "agent_message_chunk"}}}));
        kids.note(&says("s", "agent_message_chunk", "m", "hey"));
        assert_eq!((kids.seen.clone(), kids.open.iter().cloned().collect::<Vec<_>>()), (vec!["a".to_owned(), "b".to_owned()], vec!["b".to_owned()]));
        kids.note(&child("b", "interrupted"));
        kids.note(&child("d", "failed"));
        assert!(kids.open.is_empty() && kids.seen == ["a", "b", "d"]);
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
        assert_eq!(told, [text("I asked a sub-agent. "), text("I will say what it finds."), text("\n\nIt found the line."), AgentEvent::Thinking("One more look.".into()), text("Done.")]);
        // Any other agent's messages are left as they come.
        let mut plain = Turn::new(&tx, Access::Full);
        notification(&says("s", "agent_message_chunk", "m1", "a"), &mut plain);
        notification(&says("s", "agent_message_chunk", "m2", "b"), &mut plain);
        assert_eq!((rx.try_recv(), rx.try_recv()), (Ok(text("a")), Ok(text("b"))));
    }

    /// Stand-in records: a session has work for as long as a file of its name lies here.
    fn marks() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("polaris-acp-family-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn marked(sessions: &[String], _since: u64) -> Option<Vec<String>> {
        Some(sessions.iter().filter(|session| marks().join(session.as_str()).exists()).cloned().collect())
    }

    fn unread(_sessions: &[String], _since: u64) -> Option<Vec<String>> {
        None
    }

    /// The "agent" answers its prompt while its sub-agent still works; half a second later the
    /// sub-agent is over and the session writes on, and then nothing is left.
    #[tokio::test]
    async fn a_turn_stays_until_the_sub_agents_have_reported_and_the_session_has_said_so() {
        if no_sh() {
            return;
        }
        let script = r#"read -r line
touch "$1/follow-child"
printf '%s\n' "$L1" "$L2" '{"jsonrpc":"2.0","id":1,"result":{"stopReason":"end_turn"}}'
sleep 0.5
touch "$1/follow-session"; rm -f "$1/follow-child"
printf '%s\n' "$L3" "$L4"
sleep 0.4
rm -f "$1/follow-session"
while read -r line; do :; done"#;
        let lines = [child("follow-child", "running"), says("follow-session", "agent_message_chunk", "m1", "I will say what it finds."), child("follow-child", "completed"), says("follow-session", "agent_message_chunk", "m2", "It found the line.")];
        let mut agent = scripted(script, lines).arg(marks()).spawn().unwrap();
        let mut conn = Conn::new(&mut agent).unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut turn = Turn::new(&tx, Access::Full);
        (turn.session, turn.paragraphs) = (Some("follow-session".into()), true);
        let began = std::time::Instant::now();
        let turned = tokio::time::timeout(Duration::from_secs(30), async {
            let answer = conn.call("session/prompt", json!({"sessionId": "follow-session"}), &mut turn).await?;
            assert_eq!((answer["stopReason"].as_str(), conn.kids.open.len()), (Some("end_turn"), 1), "the prompt is answered while the sub-agent works");
            conn.follow(&mut turn, Family { busy: marked }, "follow-session", 0).await
        })
        .await;
        assert!(matches!(turned, Ok(Ok(()))), "{turned:?}");
        // Not before the session had written on and its records were clear for a while.
        assert!(began.elapsed() >= Duration::from_millis(900) + FOLLOW_SETTLE, "{:?}", began.elapsed());
        let told: Vec<AgentEvent> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert_eq!(told, [AgentEvent::Text("I will say what it finds.".into()), AgentEvent::Said, AgentEvent::Text("\n\nIt found the line.".into())]);
    }

    /// The "agent" takes a command and answers, as OpenCode does, and works on it then.
    #[tokio::test]
    async fn a_turn_stays_for_the_command_that_its_prompt_is() {
        if no_sh() {
            return;
        }
        let script = r#"say() { printf '%s\n' "$1"; }
read -r line; say '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{}}}'
read -r line; say '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"command-session"}}'
read -r line; [ -z "$WORKS" ] || touch "$1/command-session"
say "$ANSWER"
if [ -n "$WORKS" ]; then sleep 0.5; say "$SAYS"; rm -f "$1/command-session"; fi
while read -r line; do :; done"#;
        let turned = async |prompt: &str, works: &str, answer: &str| {
            let mut req = super::super::test_request(crate::model::ProviderKind::OpenCode, Access::Full, false);
            req.prompt = prompt.into();
            // Only a talk that is under way can be summed up.
            req.session_id = Some("command-session".into());
            let says = says("command-session", "agent_message_chunk", "m1", "Pier seven is free.").to_string();
            let spec = AcpSpec {
                command: Some("sh".into()),
                args: ["-c", script, "sh"].into_iter().map(OsString::from).chain([marks().into_os_string()]).collect(),
                env: vec![("WORKS".into(), works.into()), ("ANSWER".into(), format!(r#"{{"jsonrpc":"2.0","id":3,"result":{answer}}}"#)), ("SAYS".into(), says)],
                family: Some(Family { busy: marked }),
                ..super::super::opencode::spec(Access::Full)
            };
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let ended = tokio::time::timeout(Duration::from_secs(30), drive(&req, &tx, &spec)).await.expect("the turn ends").unwrap();
            let said = std::iter::from_fn(|| rx.try_recv().ok()).filter_map(|event| match event {
                AgentEvent::Text(text) => Some(text),
                _ => None,
            });
            (ended.followed, said.collect::<String>())
        };
        const TAKEN: &str = r#"{"stopReason":"end_turn","_meta":{}}"#;
        assert_eq!(turned("/harbor seven", "yes", TAKEN).await, (true, "Pier seven is free.".to_owned()));
        // One that was over with its answer, and one that counted its tokens then.
        assert_eq!(turned("/harbor seven", "", TAKEN).await, (true, String::new()));
        assert_eq!(turned("/harbor seven", "", r#"{"stopReason":"end_turn","usage":{"inputTokens":5398,"outputTokens":229}}"#).await, (false, String::new()));
        // Anything else is over when it is answered.
        assert_eq!(turned("Is a pier free?", "", TAKEN).await, (false, String::new()));
        assert_eq!(turned(crate::compaction::COMMAND, "", TAKEN).await, (false, String::new()));
    }

    /// The "agent" is Grok as its recorded runs have it: the call that starts a sub-agent returns
    /// at once and the prompt is answered; a second later that one is over, and after another
    /// Grok goes on by itself with what it reported.
    #[tokio::test]
    async fn groks_turn_stays_for_a_sub_agent_and_for_what_comes_of_its_report() {
        use crate::model::ProviderKind::Grok;
        if no_sh() {
            return;
        }
        let script = r#"read -r line; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{}}}'
read -r line; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s"}}'
read -r line; [ -z "$FIRST" ] || printf '%s\n' "$FIRST"
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn","usage":{"inputTokens":10,"outputTokens":2}}}'
[ -z "$THEN" ] || { sleep 1; printf '%s\n' "$THEN"; }
[ -z "$LAST" ] || { sleep 1; printf '%s\n' "$LAST"; }
while read -r line; do :; done"#;
        // What was asked by whom, what was said, the tokens, and how long it took.
        let turned = async |lines: [&[Value]; 3], decision: Decision| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let (answer_tx, answers) = super::super::Answers::channel();
            let mut req = turn_request(Grok, Access::Supervised, false);
            req.answers = Some(answers);
            let lines = lines.map(|lines| lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n"));
            let spec = AcpSpec {
                command: Some("sh".into()),
                args: ["-c", script].map(OsString::from).to_vec(),
                env: ["FIRST", "THEN", "LAST"].map(str::to_owned).into_iter().zip(lines).collect(),
                ..super::super::grok::spec(Access::Supervised, false)
            };
            let began = std::time::Instant::now();
            let (mut asked, mut told) = (vec![], vec![]);
            let turn = drive(&req, &tx, &spec);
            tokio::pin!(turn);
            let ended = loop {
                tokio::select! {
                    ended = tokio::time::timeout(Duration::from_secs(30), &mut turn) => break ended.expect("the turn ends").unwrap(),
                    Some(event) = rx.recv() => match event {
                        AgentEvent::Ask(ask) => {
                            let _ = answer_tx.send(Answer { id: ask.id, decision, answers: vec![] });
                            asked.extend(ask.helper);
                        }
                        other => told.push(other),
                    },
                }
            };
            told.extend(std::iter::from_fn(|| rx.try_recv().ok()));
            let said = told.iter().filter_map(|event| match event {
                AgentEvent::Text(text) => Some(text.as_str()),
                _ => None,
            });
            (asked, said.collect::<String>(), ended.tokens, began.elapsed())
        };
        let news = |update: Value| json!({"jsonrpc": "2.0", "method": "_x.ai/session_notification", "params": {"sessionId": "s", "update": update}});
        let says = |prompt: &str, text: &str| json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s", "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}, "_meta": {"promptId": prompt}}});
        let begun = news(json!({"sessionUpdate": "subagent_spawned", "child_session_id": "k", "description": "Read the log", "subagent_type": "explore"}));
        let over = news(json!({"sessionUpdate": "subagent_finished", "child_session_id": "k", "status": "completed", "output": "It is line 3.", "will_wake": true}));
        let first = [says("mine", "I asked a sub-agent."), begun.clone()];
        let last = [says("subagent-completed-k", "It found the line."), news(json!({"sessionUpdate": "turn_completed", "prompt_id": "subagent-completed-k", "stop_reason": "end_turn", "usage": {"inputTokens": 100, "outputTokens": 20}}))];

        let (_, said, tokens, took) = turned([&first, std::slice::from_ref(&over), &last], Decision::Approve).await;
        assert_eq!((said.as_str(), tokens), ("I asked a sub-agent.\n\nIt found the line.", Some((110, 22))));
        assert!(took >= Duration::from_secs(2), "{took:?}");
        // It said that it would go on with the report, and does not: the turn is not held for ever.
        let (_, said, tokens, _) = turned([&first, std::slice::from_ref(&over), &[]], Decision::Approve).await;
        assert_eq!((said.as_str(), tokens), ("I asked a sub-agent.", Some((10, 2))));
        // Where it started none, the turn is over with the answer, and nothing after that is heard.
        let (_, said, tokens, _) = turned([&first[..1], &[says("other", "Late.")], &[]], Decision::Approve).await;
        assert_eq!((said.as_str(), tokens), ("I asked a sub-agent.", Some((10, 2))));
        // What the sub-agent asks for goes to the user, who can end the turn with it.
        let leave = json!({"jsonrpc": "2.0", "id": 90, "method": "session/request_permission", "params": {"sessionId": "k", "toolCall": {"toolCallId": "t1", "kind": "execute", "title": "Run", "rawInput": {"command": "cat tide.log"}}, "options": [{"optionId": "a", "kind": "allow_once"}, {"optionId": "r", "kind": "reject_once"}]}});
        let (asked, said, ..) = turned([&[begun, leave], &[], &[]], Decision::Cancel).await;
        assert_eq!((asked, said.as_str()), (vec!["k".to_owned()], ""));
    }

    /// The "agent" answers each request and notes it. What comes of a turn: the modes the
    /// session was set to and then its prompt, and what the thread is to keep.
    #[tokio::test]
    async fn an_agent_is_told_to_plan_and_later_to_build_again() {
        if no_sh() {
            return;
        }
        let script = r#"n=0
while read -r line; do
  n=$((n + 1)); printf '%s\n' "$line" >> "$1"
  case "$line" in
    *'"initialize"'*) answer='"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}';;
    *'"session/new"'*|*'"session/load"'*) answer="\"result\":$OPENED";;
    *'"session/set_mode"'*) answer=$SET;;
    *) answer='"result":{"stopReason":"end_turn"}';;
  esac
  printf '{"jsonrpc":"2.0","id":%s,%s}\n' "$n" "$answer"
done"#;
        const DONE: &str = r#""result":{}"#;
        const NOT: &str = r#""error":{"code":-32602,"message":"no such mode"}"#;
        let log = std::env::temp_dir().join(format!("polaris-acp-plans-{}", std::process::id()));
        let turned = async |prompt: &str, plan: bool, known: Option<&Planning>, opened: Value, set: &str, spec: AcpSpec| {
            let _ = std::fs::remove_file(&log);
            let mut req = super::super::test_request(crate::model::ProviderKind::Acp, Access::Full, false);
            (req.prompt, req.plan, req.planning) = (prompt.into(), plan, known.cloned());
            req.session_id = known.map(|known| known.session.clone());
            let spec = AcpSpec {
                command: Some("sh".into()),
                args: ["-c", script, "sh"].into_iter().map(OsString::from).chain([log.clone().into_os_string()]).collect(),
                env: vec![("OPENED".into(), opened.to_string()), ("SET".into(), set.into())],
                ..spec
            };
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let ended = tokio::time::timeout(Duration::from_secs(30), drive(&req, &tx, &spec)).await.expect("the turn ends");
            let kept = std::iter::from_fn(|| rx.try_recv().ok()).find_map(|event| match event {
                AgentEvent::Planning(kept) => Some(kept),
                _ => None,
            });
            let noted = std::fs::read_to_string(&log).unwrap_or_default();
            let noted = noted.lines().map(|line| serde_json::from_str::<Value>(line).unwrap()).filter_map(|asked| match asked["method"].as_str() {
                Some("session/set_mode") => asked["params"]["modeId"].as_str().map(str::to_owned),
                Some("session/prompt") => asked["params"]["prompt"][0]["text"].as_str().map(str::to_owned),
                _ => None,
            });
            (ended.map(drop).map_err(|e| format!("{e:#}")), noted.collect::<Vec<_>>(), kept)
        };
        let harbor = crate::model::AcpAgent { id: "harbor".into(), name: "Harbor".into(), command: "harbor".into(), args: vec![], env: vec![], version: String::new(), source: "custom".into() };
        let added = || super::super::acp_agent::spec(&harbor);
        let opened = |now: &str| json!({"sessionId": "pier", "modes": {"currentModeId": now, "availableModes": [{"id": "auto"}, {"id": "plan"}]}});
        let known = Planning { session: "pier".into(), before: vec![(None, "auto".into())] };
        let said = |all: &[&str]| all.iter().map(|&one| one.to_owned()).collect::<Vec<_>>();

        // One with a mode for it is put into that, and back to what it was on.
        assert_eq!(turned("Look first.", true, None, opened("auto"), DONE, added()).await, (Ok(()), said(&["plan", "Look first."]), Some(Some(known.clone()))));
        assert_eq!(turned("Go on.", true, Some(&known), opened("plan"), DONE, added()).await, (Ok(()), said(&["Go on."]), None));
        assert_eq!(turned("Build it.", false, Some(&known), opened("plan"), DONE, added()).await, (Ok(()), said(&["auto", "Build it."]), Some(None)));
        assert_eq!(turned("Build more.", false, None, opened("auto"), DONE, added()).await, (Ok(()), said(&["Build more."]), None));
        // It does not build what was only to be planned. Where the way back fails, it plans on,
        // and the next turn tries again.
        let (ended, noted, kept) = turned("Look first.", true, None, opened("auto"), NOT, added()).await;
        let refused = |name: &str| Err(format!("{name} would not go into its plan mode: no such mode. Switch the thread to Build to go on."));
        assert_eq!((ended, noted, kept), (refused("Harbor"), said(&["plan"]), None));
        assert_eq!(turned("Build it.", false, Some(&known), opened("plan"), NOT, added()).await, (Ok(()), said(&["auto", "Build it."]), None));

        // One without is told in words, every time it plans and once when it builds again. A
        // command goes without them, and leaves them to the next prompt.
        let (without, in_words) = (json!({"sessionId": "pier"}), Planning { session: "pier".into(), before: vec![] });
        let told = |prompt: &str, plan: bool| vec![crate::plan::in_words(prompt, plan)];
        assert_eq!(turned("Look first.", true, None, without.clone(), DONE, added()).await, (Ok(()), told("Look first.", true), Some(Some(in_words.clone()))));
        assert_eq!(turned("Go on.", true, Some(&in_words), without.clone(), DONE, added()).await, (Ok(()), told("Go on.", true), None));
        assert_eq!(turned("/review", false, Some(&in_words), without.clone(), DONE, added()).await, (Ok(()), said(&["/review"]), None));
        assert_eq!(turned("Build it.", false, Some(&in_words), without.clone(), DONE, added()).await, (Ok(()), told("Build it.", false), Some(None)));
        assert_eq!(turned("Build more.", false, None, without.clone(), DONE, added()).await, (Ok(()), said(&["Build more."]), None));

        // Cursor's mode for it is known, and takes the place of the access level's.
        let cursor = || super::super::cursor::spec(Access::Full);
        assert_eq!(turned("Look first.", true, None, without.clone(), DONE, cursor()).await, (Ok(()), said(&["plan", "Look first."]), None));
        assert_eq!(turned("Build it.", false, None, without.clone(), NOT, cursor()).await, (Ok(()), said(&["agent", "Build it."]), None));
        let (ended, noted, _) = turned("Look first.", true, None, without, NOT, cursor()).await;
        assert_eq!((ended, noted), (refused("Cursor"), said(&["plan"])));
        let _ = std::fs::remove_file(&log);
    }

    /// The "agent" says to `session/load` what it is told to, and notes what it was asked.
    #[tokio::test]
    async fn a_session_that_is_gone_is_begun_anew() {
        if no_sh() {
            return;
        }
        let script = r#"n=0
while read -r line; do
  n=$((n + 1)); printf '%s\n' "$line" >> "$1"
  case "$line" in
    *'"initialize"'*) answer="\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{\"loadSession\":$LOADS}}";;
    *'"session/load"'*) answer=$LOADED;;
    *'"session/new"'*) answer='"result":{"sessionId":"new"}';;
    *) answer='"result":{"stopReason":"end_turn"}';;
  esac
  printf '{"jsonrpc":"2.0","id":%s,%s}\n' "$n" "$answer"
done"#;
        let log = std::env::temp_dir().join(format!("polaris-acp-anew-{}", std::process::id()));
        let turned = async |loads: bool, loaded: &str, anew: Option<&str>| {
            let _ = std::fs::remove_file(&log);
            let mut req = super::super::test_request(crate::model::ProviderKind::Acp, Access::Full, false);
            (req.session_id, req.anew) = (Some("pier".into()), anew.map(str::to_owned));
            let harbor = crate::model::AcpAgent { id: "harbor".into(), name: "Harbor".into(), command: "harbor".into(), args: vec![], env: vec![], version: String::new(), source: "custom".into() };
            let spec = AcpSpec {
                command: Some("sh".into()),
                args: ["-c", script, "sh"].into_iter().map(OsString::from).chain([log.clone().into_os_string()]).collect(),
                env: vec![("LOADS".into(), loads.to_string()), ("LOADED".into(), loaded.into())],
                ..super::super::acp_agent::spec(&harbor)
            };
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let ended = tokio::time::timeout(Duration::from_secs(30), drive(&req, &tx, &spec)).await.expect("the turn ends");
            let session = std::iter::from_fn(|| rx.try_recv().ok()).find_map(|event| if let AgentEvent::Session(id) = event { Some(id) } else { None });
            let asked = std::fs::read_to_string(&log).unwrap_or_default();
            let asked = asked.lines().map(|line| serde_json::from_str::<Value>(line).unwrap()).filter(|asked| asked["method"] != "initialize");
            let asked = asked.map(|asked| asked["params"]["prompt"][0]["text"].as_str().or(asked["method"].as_str()).unwrap().to_owned()).collect::<Vec<_>>();
            (ended.map(drop).map_err(|e| format!("{e:#}")), session, asked)
        };
        let said = |all: &[&str]| all.iter().map(|&one| one.to_owned()).collect::<Vec<_>>();
        const HERE: &str = r#""result":{}"#;
        const GONE: &str = r#""error":{"code":-32602,"message":"Session not found: pier"}"#;
        const TOLD: Option<&str> = Some("The talk so far.\n---\nhi");
        assert_eq!(turned(true, HERE, TOLD).await, (Ok(()), Some("pier".into()), said(&["session/load", "hi"])));
        assert_eq!(turned(true, GONE, TOLD).await, (Ok(()), Some("new".into()), said(&["session/load", "session/new", TOLD.unwrap()])));
        // One that cannot go on with a session begins one with every turn.
        assert_eq!(turned(false, HERE, TOLD).await, (Ok(()), Some("new".into()), said(&["session/new", TOLD.unwrap()])));
        // Without the talk, or when something else is wrong, the user has to know.
        assert_eq!(turned(true, GONE, None).await, (Err("Harbor would not open the session: Session not found: pier".into()), None, said(&["session/load"])));
        let full = r#""error":{"code":-32603,"message":"the disk is full"}"#;
        assert_eq!(turned(true, full, TOLD).await, (Err("Harbor would not open the session: the disk is full".into()), None, said(&["session/load"])));
        let _ = std::fs::remove_file(&log);
    }

    /// Without records to go by, the turn is over when the sub-agents are and nothing has come
    /// for a while, and the session is told to close in case it still writes.
    #[tokio::test]
    async fn without_records_a_turn_goes_by_what_arrives() {
        if no_sh() {
            return;
        }
        let log = std::env::temp_dir().join(format!("polaris-acp-blind-{}", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let script = r#"read -r line
printf '%s\n' "$L1" '{"jsonrpc":"2.0","id":1,"result":{"stopReason":"end_turn"}}'
sleep 0.7
printf '%s\n' "$L2" "$L3"
while read -r line; do
  case "$line" in *'"session/close"'*) echo close >> "$1";; esac
done
echo left >> "$1""#;
        let lines = [child("blind-child", "running"), child("blind-child", "completed"), says("blind-session", "agent_message_chunk", "m2", "It found the line.")];
        let agent = scripted(script, lines).arg(&log).spawn().unwrap();
        let mut link = Link::new(agent, Stop::Cancel).unwrap();
        let conn = link.conn.as_mut().unwrap();
        conn.family = Some((Family { busy: unread }, "blind-session".into(), 0));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut turn = Turn::new(&tx, Access::Full);
        let began = std::time::Instant::now();
        let turned = tokio::time::timeout(Duration::from_secs(40), async {
            conn.call("session/prompt", json!({"sessionId": "blind-session"}), &mut turn).await?;
            conn.follow(&mut turn, Family { busy: unread }, "blind-session", 0).await
        })
        .await;
        assert!(matches!(turned, Ok(Ok(()))), "{turned:?}");
        assert!(began.elapsed() >= Duration::from_millis(700) + FOLLOW_BLIND, "{:?}", began.elapsed());
        assert_eq!((rx.try_recv(), rx.try_recv()), (Ok(AgentEvent::Said), Ok(AgentEvent::Text("It found the line.".into()))));
        link.close().await;
        assert_eq!(std::fs::read_to_string(&log).unwrap_or_default(), "close\nclose\nleft\n");
    }

    /// The "agent" notes which sessions it is told to close. Its sub-agent, once closed,
    /// wakes the session that started it, as OpenCode's do. A slow machine may see one told
    /// twice, which does nothing where there is no work left.
    #[tokio::test]
    async fn a_stop_reaches_the_sub_agents_and_the_session_they_wake() {
        if no_sh() {
            return;
        }
        let log = std::env::temp_dir().join(format!("polaris-acp-settle-{}", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let script = r#"while read -r line; do
  case "$line" in
    *'"session/prompt"'*) touch "$1/stop-child"; printf '%s\n' "$L1" '{"jsonrpc":"2.0","id":1,"result":{"stopReason":"end_turn"}}';;
    *'"session/close"'*'"stop-child"'*) [ -e "$1/stop-child" ] || continue; echo "close child" >> "$2"; touch "$1/stop-session"; rm -f "$1/stop-child"; printf '%s\n' "$L2";;
    *'"session/close"'*'"stop-session"'*) [ -e "$1/stop-session" ] || continue; echo "close session" >> "$2"; rm -f "$1/stop-session";;
  esac
done
echo left >> "$2""#;
        let lines = [child("stop-child", "running"), child("stop-child", "interrupted")];
        let agent = scripted(script, lines).arg(marks()).arg(&log).spawn().unwrap();
        let mut link = Link::new(agent, Stop::Cancel).unwrap();
        let conn = link.conn.as_mut().unwrap();
        conn.family = Some((Family { busy: marked }, "stop-session".into(), 0));
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut turn = Turn::new(&tx, Access::Full);
        let stopped = tokio::time::timeout(Duration::from_secs(30), async {
            conn.call("session/prompt", json!({"sessionId": "stop-session"}), &mut turn).await.unwrap();
            // The user stops the turn while it stays for the sub-agent.
            tokio::select! {
                _ = conn.follow(&mut turn, Family { busy: marked }, "stop-session", 0) => false,
                _ = tokio::time::sleep(Duration::from_millis(600)) => true,
            }
        })
        .await;
        assert_eq!(stopped, Ok(true), "the sub-agent still worked");
        drop(link);
        let until = std::time::Instant::now() + Duration::from_secs(20);
        let noted = loop {
            let noted = std::fs::read_to_string(&log).unwrap_or_default();
            if noted.ends_with("left\n") || std::time::Instant::now() > until {
                break noted;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(noted, "close child\nclose session\nleft\n");
    }

    #[test]
    fn the_effort_option_is_found_by_id_or_name() {
        let options = json!([
            {"id":"model","name":"Model","type":"select","options":[{"value":"m"}]},
            {"id":"p1","name":"Reasoning Effort","type":"select","options":[{"value":"low"},{"value":"extra-high"}]}]);
        assert_eq!(effort_option(&options, "xhigh"), Some(("p1".into(), "extra-high".into())));
        assert_eq!(effort_option(&options, "max"), None, "a level the model lacks is not sent");
        assert_eq!(effort_option(&json!([]), "low"), None);
        assert!(needs_auth("Grok would not open the session: Authentication required"));
    }
}
