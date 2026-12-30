//! A client for the Agent Client Protocol (ACP): JSON-RPC, one object per line, over an agent's
//! stdio. A process runs for a turn, or for as long as the agent has something going after it
//! (`acp/talk.rs`), and the session is continued with `session/resume` (or `session/load`).
//!
//! Antigravity, Cursor, Grok Build and the agents added in Settings use it, each with its own
//! [`AcpSpec`]. The flow follows the Electron app's `AcpSessionRuntime`/`AntigravityAcpSupport`:
//! `initialize` → `authenticate` → `session/new|resume` → model and mode → `session/prompt`,
//! turning `session/update` notifications into [`AgentEvent`]s.
//!
//! A permission request goes to the user where somebody is there and the access level asks
//! (`acp/asks.rs`, after the Electron app's `acpPermissionDisposition`); otherwise the
//! access level answers it: see [`pick_option`].
//!
//! An agent whose turn is stopped is told so, and may end its prompt before it goes ([`Stop`]).
//! Agents are counted while they run ([`super::leaving`]): a turn that goes on in a session waits
//! for the agent of the turn before, and an app that closes waits for them all.

mod asks;
mod conn;
mod follow;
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
mod talk;
mod tasks;
mod turn;
mod wakes;

pub(super) use self::asks::RULE;
pub use self::asks::pick_option;
pub use self::open::ask;
pub use self::options::{effort_config, level_name, option_values};
pub use self::plans::{PlanMode, Plans};
pub use self::steps::{Tools, map_update};

use self::conn::{Conn, GONE};
use self::link::Link;
use self::open::{TO_BUILD, hello, needs_auth, not_planning, session_resume_method, sign_in, switch};
use self::options::pick;
use self::subs::Subs;
use self::talk::Talk;
use self::turn::Turn;
use crate::background::{Report, Work};
use crate::catalog::Access;
use crate::provider::ended::gone;
use crate::provider::leaving::{Held, SESSION_LIMIT};
use crate::provider::{AgentEvent, TurnRequest, session_gone};
use anyhow::{Context, Result, anyhow, bail};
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
    /// What is said with `session/cancel` (`_meta`), where the agent takes something.
    pub cancel_meta: Value,
    /// The agent may put a form to the user (`elicitation/create`), which is how OpenCode asks
    /// its own questions: said to it only where somebody is there to answer.
    pub forms: bool,
    /// Its sub-agents work in sessions of their own that can outlast the prompt, and it keeps
    /// records of what goes on (OpenCode).
    pub family: Option<Family>,
    /// How it is told to plan first.
    pub plan: Plans,
}

/// An agent whose records say what the line does not. OpenCode's sub-agents and some of its
/// commands work in the background: the tool that starts one returns at once, the prompt is
/// answered while it still works, and when it is over the session goes on by itself, outside any
/// prompt, with nothing on the line that says why, or that it is done. So the agent's own records
/// are gone by (`acp/follow.rs`, `acp/talk.rs`), and a stop reaches each of the sub-agents: telling
/// only the prompt leaves them at work, and they wake the session again.
///
/// The same goes for a command of its own: OpenCode answers the prompt as soon as it has taken
/// the command, and the session works on it after that.
#[derive(Clone, Copy, Debug)]
pub struct Family {
    /// What goes on in `sessions` (the turn's own, then those of the sub-agents the agent told
    /// of), where `since` (ms since 1970) is when the agent was started. `None` when the records
    /// cannot be read.
    pub look: fn(sessions: &[String], since: u64) -> Option<Standing>,
    /// What the turn's own session has heard since then of work in the background that is over:
    /// that is what it goes on because of.
    pub reports: fn(session: &str, since: u64) -> Vec<Report>,
    /// What went wrong there, where the last that the session did since then ended that way.
    pub failed: fn(session: &str, since: u64) -> Option<String>,
}

/// What an agent's records say of a turn's sessions ([`Family::look`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Standing {
    /// Those that have work.
    pub busy: Vec<String>,
    /// What the turn's own has going in the background.
    pub work: Vec<Work>,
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

/// How an agent leaves whose turn is stopped. It is told (`session/cancel`), and may end its
/// prompt first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stop {
    /// Then its process is killed.
    #[default]
    Kill,
    /// Then its session is closed, which ends what it has going in the background (Grok).
    Close,
    /// Then it is left to go by itself. OpenCode records a turn that was told as interrupted. One
    /// whose process just died it takes for unfinished work: its background service takes the turn
    /// up again the next time it starts in that folder, and runs it to its end with nobody there
    /// (seen with 2.6.7).
    Leave,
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
    /// The model it ran with, where one was picked.
    pub model: Option<String>,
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
    let mut used = |ended: &Ended| {
        if let Some((input, output)) = ended.tokens {
            let model = ended.model.clone().unwrap_or_else(|| spec.name.to_ascii_lowercase());
            let _ = tx.send(AgentEvent::Cost { model, cost_usd: 0.0, input_tokens: input, output_tokens: output });
        }
    };
    drive(req, tx, spec, &mut used).await
}

/// A turn, from starting the agent to its leaving, and those that come after it where it stays.
/// What each of them took is the caller's to say, who is told of it with `used`.
pub async fn drive(req: &TurnRequest, tx: &UnboundedSender<AgentEvent>, spec: &AcpSpec, used: &mut (dyn FnMut(&Ended) + Send)) -> Result<()> {
    let mut unheard = once(req, tx, spec, used).await?;
    while let Some(req) = unheard {
        unheard = once(&req, tx, spec, used).await?;
    }
    Ok(())
}

/// The same with one process of the agent's. What it could not be told any more comes back, for
/// another one.
async fn once(req: &TurnRequest, tx: &UnboundedSender<AgentEvent>, spec: &AcpSpec, used: &mut (dyn FnMut(&Ended) + Send)) -> Result<Option<TurnRequest>> {
    let name = spec.command.as_deref().unwrap_or(req.provider.binary());
    let program = super::program_named(req, name)
        .with_context(|| format!("`{name}` was not found on PATH. Install {} first.", spec.name))?;
    let envs: Vec<(&str, String)> = spec.env.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    let mut cmd = super::spawn_command(req, &program, &spec.args, &envs)?;
    let child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("could not start {}", spec.name))?;
    let mut link = Link::new(child, spec.stop)?;
    let Link { conn: Some(conn), child: Some(child), held: Some(held), .. } = &mut link else { bail!(GONE) };
    let talked = tokio::select! {
        talked = converse(req, tx, spec, conn, held, used) => talked,
        // What it started can hold its output open for longer.
        () = gone(child) => Err(anyhow!(GONE)),
    };
    match talked.map_err(|e| format!("{e:#}")) {
        Ok(unheard) => {
            link.close().await;
            Ok(unheard)
        }
        Err(why) if why.contains(GONE) => bail!("{}", why.replace(GONE, &link.why().await)),
        Err(why) => bail!("{why}"),
    }
}

/// Opens the session of a turn, and talks with the agent for as long as it is needed.
async fn converse(req: &TurnRequest, tx: &UnboundedSender<AgentEvent>, spec: &AcpSpec, conn: &mut Conn, held: &Held, used: &mut (dyn FnMut(&Ended) + Send)) -> Result<Option<TurnRequest>> {
    let mut turn = Turn::of(tx, req, spec.asks);
    (turn.tools, turn.subs) = (Tools::new(spec.calls), Subs::new(spec.calls));
    turn.paragraphs = spec.family.is_some() || spec.asks == Asks::Grok;
    turn.plans = spec.plan;
    let began = millis();

    let init = hello(conn, &mut turn, spec).await?;
    sign_in(conn, &mut turn, spec, &init).await?;

    // The agent of a turn that was stopped may still be on its way out of the session: two of them
    // are never at it together.
    if let Some(session) = &req.session_id {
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
    turn.tell(AgentEvent::Session(session_id.clone()));
    held.enter(&session_id);
    (turn.session, conn.session) = (Some(session_id.clone()), Some(session_id.clone()));
    conn.closes = !caps["sessionCapabilities"]["close"].is_null();
    conn.steers = init["_meta"]["steering"]["supported"] == true;
    conn.cancel_meta = spec.cancel_meta.clone();
    conn.family = spec.family.map(|family| (family, began));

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
    pick(conn, &mut turn, spec, &mut started, req.model.as_deref(), req.effort.as_deref()).await?;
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
    Talk::new(req, spec, conn, turn, started, began, used).tells(told).run().await
}

/// The time, in ms since 1970.
pub(in crate::provider) fn millis() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64)
}

/// The text of a field, where there is any in it.
fn words(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::played::{family, marked, marks, no_sh, says, turn_request};
    use crate::model::Planning;
    use crate::provider::{Answer, Decision};
    use std::time::Duration;

    /// A turn that is over with its program.
    async fn whole(req: &TurnRequest, tx: &UnboundedSender<AgentEvent>, spec: &AcpSpec) -> Result<Ended> {
        let mut all = vec![];
        drive(req, tx, spec, &mut |ended| all.push(ended.clone())).await?;
        assert_eq!(all.len(), 1, "one turn is counted once");
        Ok(all.remove(0))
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
                family: Some(family(marked)),
                ..super::super::opencode::spec(Access::Full)
            };
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let ended = tokio::time::timeout(Duration::from_secs(30), whole(&req, &tx, &spec)).await.expect("the turn ends").unwrap();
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
            let turn = whole(&req, &tx, &spec);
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
            let ended = tokio::time::timeout(Duration::from_secs(30), whole(&req, &tx, &spec)).await.expect("the turn ends");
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
            let ended = tokio::time::timeout(Duration::from_secs(30), whole(&req, &tx, &spec)).await.expect("the turn ends");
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
