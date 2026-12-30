//! What a running turn keeps to answer an ACP agent, and to tell the app what it does.

use super::asks::{ask_of, changes_files, is_question, needs_user, outcome_of, permission_outcome, pick, question_of, rules_of, settled};
use super::conn::usage_of;
use super::forms::{form_of, form_refused};
use super::own::Whose;
use super::plans::Plans;
use super::steps::{Tools, map_update, proposed};
use super::subs::Subs;
use super::tasks::Tasks;
use super::wakes::{HELPER_OVER, News, Wakes};
use super::{Asks, Calls, own, plans, wakes};
use crate::background::Report;
use crate::catalog::Access;
use crate::provider::{AgentEvent, Answer, Ask, AskKind, Decision, SubState, TurnRequest, next_answer, short};
use serde_json::{Value, json};
use std::collections::HashMap;
use tokio::sync::mpsc::UnboundedSender;

/// A turn that did not end normally says why. `end_turn` is silent.
pub(super) fn stop_note(reason: Option<&str>) -> Option<&'static str> {
    match reason {
        Some("max_tokens") => Some("The agent stopped: it reached its output limit."),
        Some("max_turn_requests") => Some("The agent stopped: it reached its limit of steps for one turn."),
        Some("refusal") => Some("The agent declined to continue."),
        _ => None,
    }
}

/// What a running turn needs to answer the agent and report to the UI. Where the agent has
/// something going in the background it goes on after the turn's end, for the turns to come.
pub(super) struct Turn<'a> {
    tx: &'a UnboundedSender<AgentEvent>,
    access: Access,
    /// The agent took its last prompt in ([`AgentEvent::heard`]).
    pub(super) heard: bool,
    /// The steps that nothing has come of yet.
    steps: Vec<String>,
    /// The turn is over, and the agent's program stays ([`AgentEvent::Rests`]).
    pub(super) rests: bool,
    pub(super) tools: Tools,
    /// What the agent last said of the session's cost and of its context window (`usage_update`).
    pub(super) spent: Option<f64>,
    pub(super) context: (Option<u64>, Option<u64>),
    /// Updates are history being replayed, not output.
    pub(super) replaying: bool,
    /// The open session: updates of others (an agent's own sub-agents) are not this turn's output.
    pub(super) session: Option<String>,
    /// The turn's request, where there is one: the user's answers come through it.
    req: Option<&'a TurnRequest>,
    /// What the user has allowed for the session since then.
    allowed: Vec<String>,
    pub(super) asks: Asks,
    /// What the agent asked and still waits for, by the name the app knows the request under.
    asked: HashMap<String, Pending>,
    /// Somebody is still there to answer.
    pub(super) answering: bool,
    /// A message that follows another with nothing shown between them begins a paragraph
    /// (OpenCode, whose session goes on with a new message when a sub-agent reports), and
    /// the message that is being written.
    pub(super) paragraphs: bool,
    writing: Option<String>,
    /// So does the reply to a prompt that follows another in the same turn. Where messages have
    /// no names, this is what tells it from the words before.
    pub(super) apart: bool,
    /// What the agent's sub-agents do.
    pub(super) subs: Subs,
    /// What Grok has going in the background, what it goes on with by itself because of that, and
    /// the tokens of the prompts that it begins then.
    pub(super) tasks: Tasks,
    pub(super) wakes: Wakes,
    pub(super) more: Option<(u64, u64)>,
    /// The user ended the turn with their answer to a request.
    pub(super) cancelled: bool,
    /// The session whose prompt is to end now: the user said so, or the agent has handed its plan
    /// in.
    pub(super) cancels: Option<String>,
    /// How the agent is told to plan, for a turn that does.
    pub(super) plans: Plans,
    /// The plan that Grok wrote into its file and has not put to anybody yet.
    written: Option<own::Written>,
    /// Cursor's list of steps, by their ids.
    todos: Vec<(String, crate::todo::Todo)>,
}

/// A request the agent waits on.
pub(super) struct Pending {
    /// The JSON-RPC id the answer goes back under.
    rpc: Value,
    /// The request as it came: the answer picks one of its options.
    pub(super) params: Value,
    pub(super) ask: Ask,
    pub(super) how: How,
    /// What "always allow this session" allows (see [`RULE`]).
    rules: Vec<String>,
}

/// What the answer to a request is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum How {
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
    pub(super) fn new(tx: &'a UnboundedSender<AgentEvent>, access: Access) -> Turn<'a> {
        Turn {
            tx,
            access,
            heard: false,
            steps: vec![],
            rests: false,
            tools: Tools::default(),
            spent: None,
            context: (None, None),
            replaying: false,
            session: None,
            req: None,
            allowed: vec![],
            asks: Asks::Plain,
            asked: HashMap::new(),
            answering: false,
            paragraphs: false,
            writing: None,
            apart: false,
            subs: Subs::new(Calls::InputLater),
            tasks: Tasks::default(),
            wakes: Wakes::default(),
            more: None,
            cancelled: false,
            cancels: None,
            plans: Plans::Not,
            written: None,
            todos: vec![],
        }
    }

    /// A thread's turn: the user may be there to answer what the agent asks.
    pub(super) fn of(tx: &'a UnboundedSender<AgentEvent>, req: &'a TurnRequest, asks: Asks) -> Turn<'a> {
        Turn { req: Some(req), asks, answering: req.two_way(), ..Turn::new(tx, req.access) }
    }

    pub(super) fn tell(&mut self, event: AgentEvent) {
        self.heard |= speaks(&event);
        match &event {
            AgentEvent::ToolUse { id, .. } => self.steps.push(id.clone()),
            AgentEvent::ToolResult { id, .. } => self.steps.retain(|step| step != id),
            _ => {}
        }
        let _ = self.tx.send(event);
    }

    /// The prompt was cut short. What was written is whole as it is, and the steps that were on the
    /// way are over: not every agent says so.
    pub(super) fn cut(&mut self) {
        self.tell(AgentEvent::Said);
        for id in std::mem::take(&mut self.steps) {
            self.tell(AgentEvent::ToolResult { id, output: String::new(), is_error: true });
        }
    }

    /// What came of the turn's own session. After its turn the agent goes on with that.
    fn tells(&mut self, events: Vec<AgentEvent>) {
        if events.iter().any(speaks) {
            self.goes_on(true);
        }
        for event in events {
            self.tell(event);
        }
    }

    /// The turn is over, and the program stays for what it has going in the background.
    pub(super) fn rest(&mut self) {
        (self.rests, self.writing, self.apart) = (true, None, false);
        self.tell(AgentEvent::Rests);
        self.goes_on(false);
    }

    /// After its turn the agent is at a prompt of its own: that is the next turn, as soon as it has
    /// said why it goes on, or `speaks`.
    pub(super) fn goes_on(&mut self, speaks: bool) {
        let Some(prompt) = self.wakes.at().filter(|_| self.rests).map(str::to_owned) else { return };
        let mut why = self.tasks.reports(&prompt);
        if why.is_empty() && speaks {
            why = self.tasks.guess(&prompt);
        } else if why.is_empty() {
            return;
        }
        self.wake(why);
    }

    /// The next turn begins without a prompt of the user's.
    pub(super) fn wake(&mut self, why: Vec<Report>) {
        self.rests = false;
        self.tell(AgentEvent::Wakes(why));
    }

    /// The user's next answer, while a request waits for one.
    pub(super) async fn next_answer(&self) -> Option<Answer> {
        match self.req {
            Some(req) if self.answering && !self.asked.is_empty() => next_answer(req).await,
            _ => std::future::pending().await,
        }
    }

    /// Whether something the session itself asked waits for the user, or something of its `helpers`
    /// too.
    pub(super) fn asks(&self, helpers: bool) -> bool {
        self.asked.values().any(|pending| helpers || pending.ask.helper.is_none())
    }

    /// A permission request of the agent: its answer where no user is needed, or `None` once
    /// it was put to the user, whose answer comes later ([`Turn::answered`]).
    pub(super) fn permission(&mut self, params: &Value, rpc: &Value) -> Option<Value> {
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
            self.cancels.clone_from(&self.session);
            return Some(settled(pick(params, false)));
        }
        let Some(req) = req.filter(|req| req.can_ask() || early && req.two_way()) else {
            return Some(if early { settled(pick(params, false)) } else { permission_outcome(params, self.access) });
        };
        let rules = rules_of(params, self.asks);
        let allowed = !rules.is_empty() && rules.iter().all(|rule| req.allowed.contains(rule) || self.allowed.contains(rule));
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
    pub(super) fn form(&mut self, params: &Value, rpc: &Value) -> Option<Value> {
        let somebody = self.req.is_some_and(|req| self.answering && req.two_way());
        match form_of(params, rpc).filter(|_| somebody) {
            Some(ask) => self.wait(ask, params, rpc, How::Form, vec![]),
            None => Some(form_refused()),
        }
    }

    /// Questions that came in a request of the agent's own: as with a form.
    pub(super) fn questions(&mut self, whose: Whose, params: &Value, rpc: &Value) -> Option<Value> {
        let somebody = self.req.is_some_and(|req| self.answering && req.two_way());
        match own::ask_of(whose, params, rpc).filter(|_| somebody) {
            Some(ask) => self.wait(ask, params, rpc, How::Own(whose), vec![]),
            None => Some(own::unanswered(whose)),
        }
    }

    /// The agent ends its planning: the plan is kept for the user, and the agent is told so.
    pub(super) fn planned(&mut self, whose: Whose, params: &Value) -> Value {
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
        self.tells(proposed(id, markdown).into());
    }

    /// Puts a request to the user.
    fn wait(&mut self, mut ask: Ask, params: &Value, rpc: &Value, how: How, rules: Vec<String>) -> Option<Value> {
        ask.helper = self.helper_of(params);
        if ask.helper.is_none() {
            self.goes_on(true);
        }
        // Two requests for one tool call are two requests.
        if self.asked.contains_key(&ask.id) {
            ask.id = format!("{}#{rpc}", ask.id);
        }
        self.tell(AgentEvent::Ask(ask.clone()));
        self.asked.insert(ask.id.clone(), Pending { rpc: rpc.clone(), params: params.clone(), ask, how, rules });
        None
    }

    /// The user answered: the message that tells the agent so. A question answered with none
    /// of its options is put again, as the agent could not take the answer.
    pub(super) fn answered(&mut self, answer: Answer) -> Option<Value> {
        let pending = self.asked.remove(&answer.id)?;
        self.tell(AgentEvent::AskGone(answer.id.clone()));
        let Some(outcome) = outcome_of(&pending, &answer, self.asks) else {
            self.tell(AgentEvent::Ask(pending.ask.clone()));
            self.asked.insert(answer.id, pending);
            return None;
        };
        // Cancel declines and ends the turn, or where that is over, the sub-agent that asked.
        if answer.decision == Decision::Cancel && pending.ask.kind != AskKind::Questions {
            self.cancels = if self.rests { pending.ask.helper } else { self.session.clone() };
            self.cancelled = !self.rests;
        }
        if answer.decision == Decision::ApproveForSession && !pending.rules.is_empty() {
            self.allowed.extend(pending.rules.iter().cloned());
            self.tell(AgentEvent::Allowed(pending.rules));
        }
        Some(json!({"jsonrpc": "2.0", "id": pending.rpc, "result": outcome}))
    }

    /// What still waits for an answer is no longer asked, but for the requests of a sub-agent that
    /// works on (`goes_on`, by its session). The agent's names for the others come back.
    pub(super) fn forget(&mut self, goes_on: impl Fn(&Tasks, &str) -> bool) -> Vec<Value> {
        let tasks = &self.tasks;
        let gone: Vec<(String, Pending)> = self.asked.extract_if(|_, pending| pending.ask.helper.as_ref().is_none_or(|helper| !goes_on(tasks, helper))).collect();
        gone.into_iter()
            .map(|(id, pending)| {
                self.tell(AgentEvent::AskGone(id));
                pending.rpc
            })
            .collect()
    }

    /// The session of the sub-agent that asks for something, where one does. Grok's asks under the
    /// name of its own session. OpenCode's asks under that of the turn's, and is named beside the
    /// call. One that a sub-agent started goes by the name of that one, which has a row.
    pub(super) fn helper_of(&self, params: &Value) -> Option<String> {
        let child = [&params["toolCall"]["_meta"][CHILD_SESSION], &params["_meta"][CHILD_SESSION]].into_iter().find(|child| child.is_object());
        let named = match child {
            Some(child) if child["depth"].as_u64() > Some(1) => &child["parentID"],
            Some(child) => &child["id"],
            None if self.is_ours(params) => return None,
            None => &params["sessionId"],
        };
        named.as_str().map(str::to_owned)
    }

    pub(super) fn is_ours(&self, params: &Value) -> bool {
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
                self.wakes.afresh(&format!("{HELPER_OVER}{child}"));
                self.tasks.helper_began(child, title);
                self.subs.began(child, title, kind)
            }
            News::Used { child, tokens } => self.subs.fares(child, SubState { tokens, ..Default::default() }, None),
            News::Over { child, status, found, error, tokens, wakes } => {
                if let Some(prompt) = self.tasks.helper_over(child, status, wakes) {
                    self.wakes.promised(prompt);
                }
                let mut events = self.subs.last_words(child, found);
                events.extend(self.subs.fares(child, SubState { status: Some(status), tokens, ..Default::default() }, error));
                events
            }
            News::Task(told) => {
                let (prompt, last) = self.tasks.note(told);
                if let Some(prompt) = prompt {
                    self.wakes.promised(prompt);
                }
                last.into_iter().collect()
            }
            News::At(prompt) => {
                self.wakes.is_at(prompt);
                vec![]
            }
            News::Done(prompt, told) => {
                let note = match told["stop_reason"].as_str() {
                    Some("error") => told["agent_result"].as_str().map(|why| short(why, 400)),
                    reason => stop_note(reason).map(str::to_owned),
                };
                if note.is_some() && self.wakes.at() == Some(prompt) {
                    self.goes_on(true);
                }
                // The turn's own prompt is told of by its answer.
                let own = self.wakes.done(prompt);
                // One that Grok had nothing to say to is no news later on.
                self.tasks.reports(prompt);
                if own {
                    self.more = sum(self.more, usage_of(told));
                }
                note.filter(|_| own).map(AgentEvent::Error).into_iter().collect()
            }
        };
        for event in events {
            self.tell(event);
        }
    }
}

/// The agent says, thinks, does or asks something in its own session. What a sub-agent does in the
/// background is no such thing.
fn speaks(event: &AgentEvent) -> bool {
    event.heard() && !matches!(event, AgentEvent::Sub { .. } | AgentEvent::SubState { .. })
}

/// Tokens in and out, of two that may have some.
pub(super) fn sum(one: Option<(u64, u64)>, other: Option<(u64, u64)>) -> Option<(u64, u64)> {
    one.into_iter().chain(other).reduce(|all, one| (all.0 + one.0, all.1 + one.1))
}

/// OpenCode marks what a subagent did, where it tells it in the session that started it.
const CHILD_SESSION: &str = "opencode/child-session";

/// To a client that asked for it, it tells of a sub-agent's session apart: its state, and
/// what it does there.
pub(super) const CHILD_UPDATE: &str = "opencode/session/child_update";

pub(super) fn notification(msg: &Value, turn: &mut Turn<'_>) {
    if msg["method"] == CHILD_UPDATE && !turn.replaying && turn.session.as_deref().is_none_or(|ours| msg["params"]["rootSessionId"] == ours) {
        for event in turn.subs.news(&msg["params"]) {
            turn.tell(event);
        }
        return;
    }
    if msg["method"] == "cursor/update_todos" && !turn.replaying {
        let list = own::todos(&mut turn.todos, &msg["params"]);
        turn.tell(AgentEvent::Todo(list));
        return;
    }
    if msg["method"] == "cursor/task" && !turn.replaying {
        for event in Subs::reported(&msg["params"], &mut turn.tools) {
            turn.tell(event);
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
                turn.tell(event);
            }
        }
        return;
    }
    // The commands it has are told once, maybe while it plays back the talk so far.
    if update["sessionUpdate"] == "available_commands_update" {
        turn.tell(AgentEvent::Commands(crate::commands::listed(&update["availableCommands"])));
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
        turn.tasks.call(update);
    }
    if turn.subs.awaits(update) && let Some(call) = update["toolCallId"].as_str() {
        turn.tools.hushed.insert(call.to_owned());
    }
    let mut events = map_update(update, &mut turn.tools);
    if turn.asks == Asks::Grok && let Some(plan) = own::plan_written(update) {
        turn.written = Some(plan);
    }
    let mut another = false;
    match events.first_mut() {
        Some(AgentEvent::Text(text)) => {
            let named = update["messageId"].as_str().filter(|_| turn.paragraphs);
            let apart = match named.or(prompt).filter(|_| turn.paragraphs) {
                Some(message) => turn.writing.replace(message.to_owned()).is_some_and(|last| last != message),
                None => std::mem::take(&mut turn.apart),
            };
            if apart {
                text.insert_str(0, "\n\n");
            }
            another = apart && named.is_some();
        }
        // A step, a thought or a compaction stands between two messages.
        Some(AgentEvent::ToolUse { .. } | AgentEvent::ToolResult { .. } | AgentEvent::Thinking(_) | AgentEvent::Compaction(_)) => turn.writing = None,
        _ => {}
    }
    if turn.paragraphs {
        events.extend(turn.subs.call(update, &events));
    }
    // The message before that one is whole: what the user said meanwhile stands between the two.
    if another {
        events.insert(0, AgentEvent::Said);
    }
    turn.tells(events);
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::link::refusal;
    use super::super::plans::PlanMode;
    use super::super::played::{command_request, form_request, request, says, turn_request, way_out};
    use crate::model::SubStatus;
    use crate::provider::Offer;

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

        assert_eq!(said(&mut turn, Decision::Approve), Some(picked("a1")));
        let ask = match rx.try_recv() {
            Ok(AgentEvent::Ask(ask)) => ask,
            other => panic!("{other:?}"),
        };
        assert_eq!((ask.id.as_str(), ask.kind, ask.tool.as_str(), ask.detail.as_str()), ("t1", AskKind::Command, "Bash", "npm test"));
        assert_eq!(ask.offered(), [Decision::Cancel, Decision::Decline, Decision::ApproveForSession, Decision::Approve].map(Offer::of));
        assert_eq!(rx.try_recv(), Ok(AgentEvent::AskGone("t1".into())));

        assert_eq!((said(&mut turn, Decision::Decline), turn.cancelled), (Some(picked("r1")), false));
        // Cancel declines and ends the turn.
        assert_eq!(said(&mut turn, Decision::Cancel), Some(json!({"jsonrpc":"2.0","id":7,"result":{"outcome":{"outcome":"cancelled"}}})));
        assert_eq!((turn.cancels.take().as_deref(), turn.cancelled), (Some("s"), true));
        // What still waits goes with the turn, but for what a sub-agent asks that works on.
        let mut theirs = command_request();
        (theirs["sessionId"], theirs["toolCall"]["toolCallId"]) = (json!("k"), json!("k1"));
        assert_eq!((turn.permission(&command_request(), &json!(8)), turn.permission(&theirs, &json!(9))), (None, None));
        while rx.try_recv().is_ok() {}
        assert_eq!(turn.forget(|_, session| session == "k"), [json!(8)]);
        assert_eq!((rx.try_recv(), rx.try_recv().is_err()), (Ok(AgentEvent::AskGone("t1".into())), true));
        // Cancel ends that one once the turn is over.
        (turn.rests, turn.cancelled) = (true, false);
        assert!(turn.answered(Answer { id: "k1".into(), decision: Decision::Cancel, answers: vec![] }).is_some());
        assert_eq!((turn.cancels.take().as_deref(), turn.cancelled), (Some("k"), false));
        turn.rests = false;
        // "Always allow" takes the agent's own option, and the app keeps the command for later turns.
        while rx.try_recv().is_ok() {}
        assert_eq!(said(&mut turn, Decision::ApproveForSession), Some(picked("a2")));
        let events: Vec<AgentEvent> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(events.contains(&AgentEvent::Allowed(vec!["acp-command:npm test".into()])), "{events:?}");
        // The program does not ask again, and an answer to nothing says nothing.
        assert_eq!(turn.permission(&command_request(), &json!(10)), Some(picked("a1")["result"].clone()));
        assert_eq!(turn.answered(Answer { id: "t9".into(), decision: Decision::Approve, answers: vec![] }), None);
    }

    /// As OpenCode 2.6.7 asks for one that works in the background (from a run of the real one).
    #[test]
    fn a_request_says_which_sub_agent_asks() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let req = turn_request(crate::model::ProviderKind::OpenCode, Access::Supervised, true);
        let mut turn = Turn::of(&tx, &req, Asks::Plain);
        turn.session = Some("s".into());
        let mut asks = command_request();
        let mut whose = |child: Value| {
            asks["toolCall"]["_meta"] = json!({CHILD_SESSION: child});
            assert_eq!(turn.permission(&asks, &json!(0)), None);
            match rx.try_recv() {
                Ok(AgentEvent::Ask(ask)) => ask.helper,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(whose(json!({"id": "kid", "parentID": "s", "depth": 1, "title": "Ping check"})).as_deref(), Some("kid"));
        assert_eq!(whose(json!({"id": "grandkid", "parentID": "kid", "depth": 2, "title": "Ping again"})).as_deref(), Some("kid"));
        assert_eq!(whose(Value::Null), None);
        assert_eq!((turn.asks(false), turn.forget(|_, session| session == "kid").len(), turn.asks(false), turn.asks(true)), (true, 1, false, true));
    }

    #[test]
    fn a_turn_that_did_not_end_by_itself_says_why() {
        let told = [Some("end_turn"), Some("cancelled"), None, Some("refusal"), Some("max_tokens")].map(|reason| stop_note(reason).is_some());
        assert_eq!(told, [false, false, false, true, true]);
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
        assert_eq!(sent, Some(json!({"jsonrpc":"2.0","id":4,"result":{"action":"cancel"}})));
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
        assert_eq!(turn.answered(say("Postgres")), None);
        assert_eq!(rx.try_recv(), Ok(AgentEvent::AskGone("interaction_4".into())));
        assert_eq!(rx.try_recv(), Ok(AgentEvent::Ask(ask.clone())));
        assert_eq!(turn.answered(say("IndexedDB")), Some(json!({"jsonrpc":"2.0","id":3,"result":{"outcome":{"outcome":"selected","optionId":"o2"}}})));
        // Turned down, or nobody there, or options that cannot be told apart: cancelled.
        assert_eq!(turn.permission(&params, &json!(4)), None);
        assert_eq!(turn.answered(Answer { id: "interaction_4".into(), decision: Decision::Decline, answers: vec![] }), Some(json!({"jsonrpc":"2.0","id":4,"result":{"outcome":{"outcome":"cancelled"}}})));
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

    #[test]
    fn an_agent_does_not_leave_its_plan_mode_by_itself() {
        use crate::model::ProviderKind::{Acp, OpenCode};
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut req = turn_request(Acp, Access::Full, false);
        req.plan = true;
        fn of<'a>(tx: &'a UnboundedSender<AgentEvent>, req: &'a TurnRequest, plans: Plans) -> Turn<'a> {
            Turn { plans, session: Some("s".into()), ..Turn::of(tx, req, Asks::Plain) }
        }
        let refused = Some(json!({"outcome":{"outcome":"selected","optionId":"plan"}}));
        // Its plan is kept, and it is not let go, whatever the access level and with nobody there.
        let mut turn = of(&tx, &req, Plans::Found);
        assert_eq!((turn.permission(&way_out(Some("switch_mode")), &json!(1)), turn.cancels.as_deref()), (refused.clone(), Some("s")), "the prompt is to end there");
        assert_eq!([rx.try_recv().unwrap(), rx.try_recv().unwrap()], proposed("exit-1", "# Piers\n\nCount them.".into()));
        // The request may not say what it is: the call it is for did.
        let mut turn = of(&tx, &req, Plans::Found);
        notification(&json!({"method":"session/update","params":{"update":{"sessionUpdate":"tool_call","toolCallId":"exit-1","kind":"switch_mode","title":"Ready to code?","status":"pending"}}}), &mut turn);
        assert_eq!((turn.permission(&way_out(None), &json!(1)), turn.cancels.is_some()), (refused.clone(), true));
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
        assert_eq!(turn.answered(say("ask-1", "South")), Some(json!({"jsonrpc":"2.0","id":8,"result":{"outcome":"accepted","answers":{"Which pier?":["South"]}}})));
        let alone = turn_request(Grok, Access::Full, false);
        assert_eq!(Turn::of(&tx, &alone, Asks::Grok).questions(Whose::Grok, &params, &json!(9)), Some(json!({"outcome":"cancelled"})));
        // Cursor could not take other words than its options': the question is put again.
        let params = json!({"toolCallId":"ask-2","questions":[{"id":"q","prompt":"Which pier?","options":[{"id":"n","label":"North"},{"id":"s","label":"South"}]}]});
        let req = turn_request(Cursor, Access::Full, true);
        let mut turn = Turn::of(&tx, &req, Asks::Plain);
        assert_eq!(turn.questions(Whose::Cursor, &params, &json!(1)), None);
        assert_eq!(turn.answered(say("ask-2", "the old one")), None);
        assert_eq!(turn.answered(say("ask-2", "North")), Some(json!({"jsonrpc":"2.0","id":1,"result":{"outcome":{"outcome":"answered","answers":[{"questionId":"q","selectedOptionIds":["n"]}]}}})));
        // Asked once the turn is over: nothing is taken for an answer.
        assert_eq!(refusal(&json!({"id":3,"method":"cursor/ask_question","params":params})).unwrap()["result"], json!({"outcome":{"outcome":"cancelled"}}));
        assert_eq!(refusal(&json!({"id":4,"method":"_x.ai/exit_plan_mode","params":{}})).unwrap()["result"]["outcome"], "abandoned");
        assert_eq!(refusal(&json!({"id":5,"method":"fs/read_text_file","params":{}})).unwrap()["error"]["code"], -32601);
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
        assert_eq!(told, [text("I asked a sub-agent. "), text("I will say what it finds."), AgentEvent::Said, text("\n\nIt found the line."), AgentEvent::Thinking("One more look.".into()), text("Done.")]);
        // Any other agent's messages are left as they come.
        let mut plain = Turn::new(&tx, Access::Full);
        notification(&says("s", "agent_message_chunk", "m1", "a"), &mut plain);
        notification(&says("s", "agent_message_chunk", "m2", "b"), &mut plain);
        assert_eq!((rx.try_recv(), rx.try_recv()), (Ok(text("a")), Ok(text("b"))));
    }
}
