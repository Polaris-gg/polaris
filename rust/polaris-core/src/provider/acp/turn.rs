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
mod tests;
