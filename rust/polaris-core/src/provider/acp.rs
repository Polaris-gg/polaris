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
//! while they are at a turn ([`super::leaving`]): a turn that goes on in a session waits for the agent of
//! the turn before, and an app that closes waits for them all.

mod asks;
mod conn;
mod forms;
mod link;
mod open;
mod options;
mod own;
mod plans;
#[cfg(test)]
mod played;
mod steps;
mod subs;
mod turn;
mod wakes;

pub(super) use self::asks::RULE;
pub use self::asks::pick_option;
pub use self::open::ask;
pub use self::options::{effort_config, level_name, option_values};
pub use self::plans::{PlanMode, Plans};
pub use self::steps::{Tools, map_update};

use self::conn::{only_taken, usage_of};
use self::link::{Link, settle};
use self::open::{TO_BUILD, hello, is_command, needs_auth, not_planning, prompt_blocks, session_resume_method, sign_in, switch};
use self::options::{effort_option, select_model};
use self::subs::Subs;
use self::turn::{Turn, stop_note};
use self::wakes::Wakes;
use crate::catalog::Access;
use crate::compaction::Compaction;
use crate::provider::leaving::SESSION_LIMIT;
use crate::provider::{AgentEvent, TurnRequest, session_gone};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::process::Stdio;
use tokio::sync::mpsc::UnboundedSender;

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

/// The text of a field, where there is any in it.
fn words(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::played::{marked, marks, no_sh, says, turn_request};
    use crate::model::Planning;
    use crate::provider::{Answer, Decision};
    use std::time::Duration;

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
}
