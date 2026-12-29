//! The line to an ACP agent: a request and its answer, and what the agent says and asks
//! meanwhile.

use super::asks::settled;
use super::forms::form_refused;
use super::link::{not_supported, settle};
use super::own::Own;
use super::turn::{CHILD_UPDATE, Turn, notification};
use super::{Asks, Family, own, words};
use crate::provider::{AgentEvent, Answer, short};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{ChildStdin, ChildStdout};

/// How long the start-up calls may take. A sign-in that would open a browser never answers.
const SETUP_LIMIT: Duration = Duration::from_secs(45);

/// Whether an agent that answered a command has only taken it, and works on it now: it has no
/// tokens to count yet (OpenCode 2.6.7).
pub(super) fn only_taken(answer: &Value) -> bool {
    matches!(answer["stopReason"].as_str(), Some("end_turn" | "cancelled")) && usage_of(answer).is_none()
}

pub(super) fn usage_of(result: &Value) -> Option<(u64, u64)> {
    let u = [&result["usage"], &result["_meta"]["usage"]].into_iter().find(|u| u.is_object())?;
    let n = |keys: &[&str]| keys.iter().find_map(|k| u[*k].as_u64()).unwrap_or(0);
    let (input, output) = (n(&["inputTokens", "input_tokens"]), n(&["outputTokens", "output_tokens"]));
    (input + output > 0).then_some((input, output))
}

pub(super) struct Conn {
    stdin: ChildStdin,
    pub(super) lines: Lines<BufReader<ChildStdout>>,
    pub(super) next_id: u64,
    /// The prompt that waits for its answer: its session and its request id.
    pub(super) prompt: Option<(String, u64)>,
    /// The agent's requests that the user has not answered yet: the request's id, and the
    /// result that turns it down.
    pub(super) asked: Vec<(Value, Value)>,
    /// The sub-agents the agent told of, where it has a [`Family`].
    pub(super) kids: Kids,
    /// The prompt is a command, which the agent may work on after its answer ([`only_taken`]).
    pub(super) commanded: bool,
    /// The family, the turn's session and when the turn began, once the session is open: what
    /// a stop needs to reach the sub-agents ([`settle`]).
    pub(super) family: Option<(Family, String, u64)>,
}

/// The sessions of an agent's sub-agents, as it tells of them.
#[derive(Debug, Default)]
pub(super) struct Kids {
    /// Each one it told of, in that order.
    pub(super) seen: Vec<String>,
    /// Those it has not said to be over.
    pub(super) open: HashSet<String>,
}

impl Kids {
    /// Takes in what the agent says of a sub-agent's state (OpenCode: `created`, `running`,
    /// then `completed`, `interrupted` or `failed`).
    pub(super) fn note(&mut self, msg: &Value) {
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

/// While a turn stays for its sub-agents ([`Conn::follow`]): how often the agent's records
/// are asked, how long they must say that nothing is left, with nothing arriving, before the
/// turn is over, and how many times in a row they may stay unread before the line alone is
/// gone by.
const FOLLOW_TICK: Duration = Duration::from_millis(250);
pub(super) const FOLLOW_SETTLE: Duration = Duration::from_millis(750);
const FOLLOW_UNREAD: u32 = 8;

/// Going by the line alone: how long nothing may arrive, once the sub-agents are over, before
/// the turn is. The session goes on a while after the last of them has reported, and a model
/// may think that long before its first word. (Tests do not wait that long.)
const FOLLOW_BLIND: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 20 });

/// How long the answer to a prompt may still take once the agent has said the prompt is complete.
const COMPLETE_GRACE: Duration = Duration::from_secs(2);

/// What a look at the line brought, while a turn stays ([`Conn::look`]).
pub(super) enum Look {
    /// The agent said something, or the user did.
    Heard,
    /// Nothing for a tick.
    Quiet,
    /// The agent left by itself: nothing more can come.
    Gone,
}

impl Conn {
    pub(super) fn new(child: &mut tokio::process::Child) -> Result<Conn> {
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

    pub(super) async fn send(&mut self, v: Value) -> Result<()> {
        let mut s = v.to_string();
        s.push('\n');
        self.stdin.write_all(s.as_bytes()).await?;
        Ok(self.stdin.flush().await?)
    }

    /// Sends a request and reads until its answer, handling whatever else arrives meanwhile.
    pub(super) async fn call(&mut self, method: &str, params: Value, turn: &mut Turn<'_>) -> Result<Value> {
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
    pub(super) async fn follow(&mut self, turn: &mut Turn<'_>, family: Family, session: &str, since: u64) -> Result<()> {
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
    pub(super) async fn stay(&mut self, turn: &mut Turn<'_>) -> Result<()> {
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

    pub(super) async fn call_within(&mut self, method: &str, params: Value, turn: &mut Turn<'_>) -> Result<Value> {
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
pub(super) fn completed(msg: &Value, prompt: &Value) -> Option<Value> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::Stop;
    use super::super::link::Link;
    use super::super::plans::Plans;
    use super::super::played::{child, command_request, marked, marks, no_sh, says, scripted, turn_request, unread, way_out};
    use super::super::steps::proposed;
    use super::super::turn::stop_note;
    use crate::catalog::Access;
    use crate::provider::Decision;
    use std::process::Stdio;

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
        let mut turn = Turn::of(&tx, &req, Asks::Plain);
        (turn.plans, turn.session) = (Plans::Found, Some("s".into()));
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
    fn usage_and_stop_reasons() {
        assert_eq!(usage_of(&json!({"usage":{"inputTokens":10,"outputTokens":4}})), Some((10, 4)));
        assert_eq!(usage_of(&json!({"_meta":{"usage":{"input_tokens":3,"output_tokens":0}}})), Some((3, 0)));
        assert_eq!(usage_of(&json!({"stopReason":"end_turn"})), None);
        assert!(stop_note(Some("end_turn")).is_none() && stop_note(Some("refusal")).is_some());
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
            let mut turn = Turn::new(&tx, Access::Full);
            turn.asks = asks;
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
        let (answer_tx, answers) = crate::provider::Answers::channel();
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
}
