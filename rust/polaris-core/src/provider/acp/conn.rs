//! The line to an ACP agent: what is said to it, and what comes of what it says and asks.

use super::asks::settled;
use super::follow::Kids;
use super::forms::form_refused;
use super::link::not_supported;
use super::own::Own;
use super::turn::{Turn, notification};
use super::{Asks, Family, Standing, own, words};
use crate::provider::input::Input;
use crate::provider::{Answer, short};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader, Lines};
use tokio::process::Child;

/// How long the start-up calls may take. A sign-in that would open a browser never answers.
const SETUP_LIMIT: Duration = Duration::from_secs(45);

/// What is said where the agent ended by itself, until it is known how ([`super::link`]).
pub(super) const GONE: &str = "the agent closed the connection";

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
    input: Input,
    pub(super) lines: Lines<Box<dyn AsyncBufRead + Send + Unpin>>,
    /// The name of the last request.
    last: u64,
    /// The open session, once there is one.
    pub(super) session: Option<String>,
    /// The agent takes `session/close`.
    pub(super) closes: bool,
    /// It takes something into its open prompt ([`super::talk::STEERING`]).
    pub(super) steers: bool,
    /// What goes with `session/cancel` ([`super::AcpSpec::cancel_meta`]).
    pub(super) cancel_meta: Value,
    /// The request of the prompt that waits for its answer.
    pub(super) prompt: Option<u64>,
    /// It has something going without a prompt of ours.
    pub(super) busy: bool,
    /// It did not end its prompt when it was told to.
    pub(super) deaf: bool,
    /// The agent's requests that the user has not answered yet: the request's id, and the
    /// result that turns it down.
    pub(super) asked: Vec<(Value, Value)>,
    /// The sub-agents the agent told of, where it has a [`Family`].
    pub(super) kids: Kids,
    /// The prompt is a command, which the agent may work on after its answer ([`only_taken`]).
    pub(super) commanded: bool,
    /// A call of the prompt's has returned, and what it started runs on.
    pub(super) left: bool,
    /// The family, and when the agent was started: what a stop needs to reach the sub-agents.
    pub(super) family: Option<(Family, u64)>,
}

/// Whether the call that is over with this has left something running (OpenCode: a command, a
/// script).
fn leaves_running(update: &Value) -> bool {
    let of = &update["rawOutput"]["metadata"];
    update["status"] == "completed" && (of["status"] == "running" || of["jobID"].is_string())
}

impl Conn {
    pub(super) fn new(child: &mut Child) -> Result<Conn> {
        Ok(Conn::over(child.stdin.take().context("no stdin")?, child.stdout.take().context("no stdout")?))
    }

    pub(super) fn over(to: impl AsyncWrite + Unpin + Send + 'static, from: impl AsyncRead + Unpin + Send + 'static) -> Conn {
        let from: Box<dyn AsyncBufRead + Send + Unpin> = Box::new(BufReader::new(from));
        Conn {
            input: Input::new(to),
            lines: from.lines(),
            last: 0,
            session: None,
            closes: false,
            steers: false,
            cancel_meta: Value::Null,
            prompt: None,
            busy: false,
            deaf: false,
            asked: vec![],
            kids: Kids::default(),
            commanded: false,
            left: false,
            family: None,
        }
    }

    pub(super) fn say(&self, msg: &Value) {
        self.input.say(format!("{msg}\n"));
    }

    /// Asks for something, and gives the name under which the answer comes.
    pub(super) fn request(&mut self, method: &str, params: Value) -> u64 {
        self.last += 1;
        self.say(&json!({"jsonrpc": "2.0", "id": self.last, "method": method, "params": params}));
        self.last
    }

    /// The prompt of a session is to end.
    pub(super) fn cancel(&self, session: &str) {
        let mut params = json!({"sessionId": session});
        if !self.cancel_meta.is_null() {
            params["_meta"] = self.cancel_meta.clone();
        }
        self.say(&json!({"jsonrpc": "2.0", "method": "session/cancel", "params": params}));
    }

    /// Turns down those of the agent's requests that nobody has answered, `which` by their names.
    pub(super) fn decline(&mut self, which: impl Fn(&Value) -> bool) {
        for (rpc, no) in self.asked.extract_if(.., |(rpc, _)| which(rpc)).collect::<Vec<_>>() {
            self.say(&json!({"jsonrpc": "2.0", "id": rpc, "result": no}));
        }
    }

    /// How it stands with its family by the agent's records: with the turn's own session, and with
    /// those of the sub-agents.
    pub(super) fn standing(&self) -> Option<Standing> {
        let (family, since) = self.family?;
        let sessions: Vec<String> = self.session.iter().chain(&self.kids.seen).cloned().collect();
        (family.look)(&sessions, since)
    }

    /// A request on the way to the first prompt: reads until its answer, handling whatever else
    /// arrives meanwhile.
    pub(super) async fn call_within(&mut self, method: &str, params: Value, turn: &mut Turn<'_>) -> Result<Value> {
        let name = self.request(method, params);
        match tokio::time::timeout(SETUP_LIMIT, self.answer_to(name, turn)).await {
            Ok(answer) => answer,
            Err(_) => bail!("no answer to `{method}` in {} s", SETUP_LIMIT.as_secs()),
        }
    }

    async fn answer_to(&mut self, name: u64, turn: &mut Turn<'_>) -> Result<Value> {
        loop {
            let line = tokio::select! {
                line = self.lines.next_line() => line?,
                answer = turn.next_answer() => {
                    self.pass(answer, turn);
                    continue;
                }
            };
            let Some(line) = line else { bail!(GONE) };
            let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
            if msg["method"].is_string() {
                self.hear(&msg, turn);
            } else if msg["id"] == name {
                return outcome(&msg, turn.asks);
            }
        }
    }

    /// The user's answer goes to the agent; `None`: nobody is left to answer.
    pub(super) fn pass(&mut self, answer: Option<Answer>, turn: &mut Turn<'_>) {
        let Some(answer) = answer else {
            turn.answering = false;
            return;
        };
        if let Some(reply) = turn.answered(answer) {
            self.asked.retain(|(rpc, _)| *rpc != reply["id"]);
            self.say(&reply);
        }
        self.cancel_for(turn);
    }

    /// What the agent sends of its own accord: a request is answered, or put to the user and
    /// answered later, and a notification becomes events.
    pub(super) fn hear(&mut self, msg: &Value, turn: &mut Turn<'_>) {
        let Some(req_id) = msg.get("id") else {
            self.kids.note(msg);
            self.left |= leaves_running(&msg["params"]["update"]);
            return notification(msg, turn);
        };
        let (method, params) = (msg["method"].as_str().unwrap_or_default(), &msg["params"]);
        // `Err`: the user answers it, and this is said when the turn is stopped before that.
        let answer = match (method, own::request(method, params)) {
            ("session/request_permission", _) => turn.permission(params, req_id).ok_or_else(|| settled(None)),
            ("elicitation/create", _) => turn.form(params, req_id).ok_or_else(form_refused),
            (_, Some((Own::Questions(whose), params))) => turn.questions(whose, params, req_id).ok_or_else(|| own::stopped(whose)),
            (_, Some((Own::Plan(whose), params))) => Ok(turn.planned(whose, params)),
            _ => return self.say(&not_supported(req_id)),
        };
        match answer {
            Ok(result) => self.say(&json!({"jsonrpc": "2.0", "id": req_id, "result": result})),
            Err(stopped) => self.asked.push((req_id.clone(), stopped)),
        }
        self.cancel_for(turn);
    }

    fn cancel_for(&mut self, turn: &mut Turn<'_>) {
        match turn.cancels.take() {
            // A sub-agent in a session of its own has no prompt that could end (`follow::settle`).
            Some(session) if self.family.is_some() && self.session.as_ref() != Some(&session) => {
                self.request("session/close", json!({"sessionId": session}));
            }
            Some(session) => self.cancel(&session),
            None => {}
        }
    }
}

/// The code of Grok's error when the account has used up what it may use (the Electron app's
/// `xAiRateLimitedErrorCode`).
const GROK_LIMIT: i64 = -32003;

/// What a request of ours came to.
pub(super) fn outcome(msg: &Value, asks: Asks) -> Result<Value> {
    let Some(error) = msg.get("error").filter(|error| !error.is_null()) else { return Ok(msg["result"].clone()) };
    let why = short(why_of(error), 400);
    // Its message does not always say so by itself.
    if asks == Asks::Grok && error["code"] == GROK_LIMIT && !why.to_ascii_lowercase().contains("limit") {
        bail!("Usage limit reached: {why}");
    }
    bail!("{why}")
}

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
/// `prompt`; Grok also ends turns that way which nobody asked for, when a command it left running
/// is done.
pub(super) fn completed(msg: &Value, prompt: &str) -> Option<Value> {
    let (method, params) = (msg["method"].as_str()?, &msg["params"]);
    let either = |one: &Value, other: &Value| if one.is_null() { other.clone() } else { one.clone() };
    match method.strip_prefix('_').unwrap_or(method) {
        _ if msg.get("id").is_some() => None,
        "x.ai/session/prompt_complete" => {
            let named = either(&params["promptId"], &params["prompt_id"]);
            (named.is_null() || named == prompt).then(|| json!({"stopReason": either(&params["stopReason"], &params["stop_reason"])}))
        }
        "x.ai/session_notification" | "x.ai/session/update" => {
            let news = &params["update"];
            let named = either(&news["prompt_id"], &news["promptId"]);
            (news["sessionUpdate"] == "turn_completed" && named == prompt).then(|| json!({"stopReason": either(&news["stop_reason"], &news["stopReason"])}))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groks_news_of_the_end_names_the_prompt() {
        let news = |update: Value| json!({"method":"_x.ai/session_notification","params":{"sessionId":"s","update":update}});
        let ends = |msg: Value| completed(&msg, "polaris-1");
        assert_eq!(ends(news(json!({"sessionUpdate":"turn_completed","prompt_id":"polaris-1","stop_reason":"end_turn"}))), Some(json!({"stopReason":"end_turn"})));
        // Grok's own turn once a command it left running is done, and one from before.
        for other in ["task-completed-7", "polaris-0"] {
            assert_eq!(ends(news(json!({"sessionUpdate":"turn_completed","prompt_id":other,"stop_reason":"end_turn"}))), None);
        }
        assert_eq!(ends(news(json!({"sessionUpdate":"turn_completed","stop_reason":"end_turn"}))), None);
        assert_eq!(ends(news(json!({"sessionUpdate":"subagent_finished","prompt_id":"polaris-1"}))), None);
        let complete = |named: Value| json!({"method":"x.ai/session/prompt_complete","params":{"promptId":named,"stopReason":"cancelled"}});
        assert_eq!([Value::Null, json!("polaris-1"), json!("polaris-0")].map(|named| ends(complete(named)).is_some()), [true, true, false]);
    }

    #[test]
    fn tokens_are_read_from_either_place() {
        assert_eq!(usage_of(&json!({"usage":{"inputTokens":10,"outputTokens":4}})), Some((10, 4)));
        assert_eq!(usage_of(&json!({"_meta":{"usage":{"input_tokens":3,"output_tokens":0}}})), Some((3, 0)));
        assert_eq!(usage_of(&json!({"stopReason":"end_turn"})), None);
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

    #[test]
    fn groks_usage_limit_is_told_as_one() {
        let failure = |asks: Asks, code: i64, message: &str| format!("{:#}", outcome(&json!({"jsonrpc": "2.0", "id": 1, "error": {"code": code, "message": message}}), asks).unwrap_err());
        assert_eq!(failure(Asks::Grok, GROK_LIMIT, "Try again at 18:00."), "Usage limit reached: Try again at 18:00.");
        assert_eq!(failure(Asks::Grok, GROK_LIMIT, "Rate limit reached"), "Rate limit reached");
        assert_eq!(failure(Asks::Grok, -32000, "It broke"), "It broke");
        assert_eq!(failure(Asks::Plain, GROK_LIMIT, "Not found"), "Not found", "the number is Grok's own");
        assert_eq!(outcome(&json!({"id": 1, "result": {"stopReason": "end_turn"}, "error": null}), Asks::Plain).unwrap()["stopReason"], "end_turn");
    }
}
