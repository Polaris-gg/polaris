//! The talk with an ACP agent once its session is open: it is given prompts and what is said while
//! it works, and asks for what it needs. It works for one turn, and leaves.
//!
//! The protocol has no word for something that is said into a prompt. That prompt is cancelled
//! then, and what was said is the next one, in the same program: what the agent has going apart
//! from its prompt goes on (the Electron app's `steerByInterrupt` in `AcpAdapterV2`). An agent that
//! has a word for it takes it into the open prompt ([`STEERING`]).
//!
//! While it has something going in the background the agent stays: the turn is over
//! ([`AgentEvent::Rests`]), and it takes the next prompt or goes on by itself
//! ([`AgentEvent::Wakes`]), as Grok does when some of that is over (`wakes.rs`, `tasks.rs`).
//! OpenCode does so without a word of that, but it is in its records ([`super::Family`]).

use super::conn::{Conn, GONE, completed, only_taken, outcome, usage_of};
use super::follow::{Follow, Left, settle};
use super::open::{is_command, needs_auth, prompt_blocks};
use super::options::pick;
use super::turn::{CHILD_UPDATE, Turn, stop_note, sum};
use super::wakes::{OURS, UNSAID};
use super::{AcpSpec, Asks, Ended, millis};
use crate::background::{Work, kept, lost};
use crate::compaction::Compaction;
use crate::provider::{AgentEvent, Inbox, Prompt, TurnRequest, next_prompt, next_steer, ready};
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::time::Duration;
use tokio::time::{Instant, sleep_until};

/// The request by which an agent takes in what is said while it works, where it says that it does
/// (`_meta.steering.supported`). OpenCode reads it when it is done with the words or the step that
/// it is at (2.6.7), and its answer to the prompt covers that too.
pub(super) const STEERING: &str = "_session/steering";

/// How long an agent may take to end a prompt that is cancelled. After that it is started again,
/// for what is to be said. (Tests do not wait that long.)
const CUT_LIMIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });

/// How long the answer to a prompt may still take once the agent has said the prompt is complete.
const COMPLETE_GRACE: Duration = Duration::from_secs(2);

/// How long nothing may come when nothing goes on any more, before the agent leaves.
const QUIET: Duration = Duration::from_millis(750);

/// The same where Grok has said that it will go on. It mostly says at once under which prompt,
/// however long it thinks then.
const DUE_LIMIT: Duration = Duration::from_millis(if cfg!(test) { 4_000 } else { 60_000 });

/// How often the records of an agent are looked at while it has only something going in the
/// background.
const LOOK: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 1000 });

/// When something is said once more to an agent that is at no turn by its own account, though its
/// prompt is open: that one has only just been given, or is over in a moment.
const AGAIN: Duration = Duration::from_millis(500);

/// A prompt that waits for its answer.
struct Open {
    /// Its request, and the name that Grok calls it by.
    request: u64,
    name: String,
    said: Prompt,
    /// By when it is to be over: something else is to be said.
    cut: Option<Instant>,
    /// What it has come to, as far as the agent has said that apart from its answer, and until
    /// when that one is waited for.
    complete: Option<(Instant, Value)>,
}

/// What was said into the open prompt ([`STEERING`]), until the agent says what came of that.
struct Put {
    request: u64,
    said: Prompt,
    until: Instant,
}

pub(super) struct Talk<'a, 'b> {
    spec: &'b AcpSpec,
    /// What it runs with. A prompt can bring another setting.
    req: TurnRequest,
    conn: &'b mut Conn,
    turn: Turn<'a>,
    /// Is told what each turn took.
    used: &'b mut (dyn FnMut(&Ended) + Send),
    session: String,
    /// What the agent said of the session when it was opened: its models and options.
    started: Value,
    /// What it has to hear with its prompts: that it is to plan, or no longer.
    told: Option<bool>,
    /// When it began (ms since 1970), and how many prompts it was given: their names.
    began: u64,
    given: u32,
    open: Option<Open>,
    /// What it is to hear next.
    said: VecDeque<Prompt>,
    /// The next prompt, for as long as it is not to be given yet ([`Prompt::hold`]).
    waits: Option<Prompt>,
    put: Option<Put>,
    /// When to say it again.
    again: Option<Instant>,
    /// It has taken something into the prompt that it was given last.
    steered: bool,
    /// The turn was given a prompt. Else it is one that the agent began by itself.
    ours: bool,
    failed: bool,
    /// The turn is over but for its sub-agents, and nobody can say anything after it.
    held: bool,
    /// Nothing came for long enough.
    quiet: bool,
    /// It works on after its answer, or by itself ([`super::Family`]).
    follow: Option<Follow>,
    followed: bool,
    /// What its records say from then on (ms since 1970) has not been told yet.
    since: u64,
    /// When to look at them next while it has only something going in the background, and whether
    /// nothing of that was left at the last look.
    look: Instant,
    bare: bool,
    tokens: Option<(u64, u64)>,
    /// The work that the user knows of.
    work: Vec<Work>,
    /// When something was last heard, of it or of the user.
    last: Instant,
    /// It has done what it was there for.
    over: bool,
}

impl<'a, 'b> Talk<'a, 'b> {
    /// The session is open, and `began` (ms since 1970) for the prompt of `req`.
    pub(super) fn new(req: &TurnRequest, spec: &'b AcpSpec, conn: &'b mut Conn, turn: Turn<'a>, started: Value, began: u64, used: &'b mut (dyn FnMut(&Ended) + Send)) -> Talk<'a, 'b> {
        let first = Prompt { text: req.prompt.clone(), attachments: req.attachments.clone(), hold: req.hold.clone(), ..Default::default() };
        Talk {
            spec,
            req: req.clone(),
            session: conn.session.clone().unwrap_or_default(),
            conn,
            turn,
            used,
            started,
            told: None,
            began,
            given: 0,
            open: None,
            said: VecDeque::new(),
            waits: Some(first),
            put: None,
            again: None,
            steered: false,
            ours: false,
            failed: false,
            held: false,
            quiet: false,
            follow: None,
            followed: false,
            since: began,
            look: Instant::now(),
            bare: false,
            tokens: None,
            work: vec![],
            last: Instant::now(),
            over: false,
        }
    }

    /// With each prompt the agent hears that it is to `plan`, or with the first that it is not to
    /// any longer.
    pub(super) fn tells(mut self, plan: Option<bool>) -> Self {
        self.told = plan;
        self
    }

    /// Goes on until the agent is not needed any more. What comes back is what it could not be told,
    /// for one that is started again.
    pub(super) async fn run(mut self) -> Result<Option<TurnRequest>> {
        let (mut steers, mut prompts) = (true, true);
        while !self.over {
            // What is said after a prompt that waits comes after it.
            let hears = self.waits.is_none();
            let until = self.until();
            tokio::select! {
                // What the user says goes ahead of what the agent tells in the same moment.
                biased;
                answer = self.turn.next_answer() => {
                    self.touched(true);
                    self.conn.pass(answer, &mut self.turn);
                }
                said = next_prompt(&self.req), if prompts && hears => match said {
                    Some(said) => self.waits = Some(said),
                    None => prompts = false,
                },
                said = next_steer(&self.req), if steers && hears => match said {
                    Some(said) => self.steer(said),
                    None => steers = false,
                },
                () = ready(self.waits.as_ref()), if self.waits.is_some() => {
                    self.turn.rests = false;
                    self.said.extend(self.waits.take());
                }
                line = self.conn.lines.next_line() => match line? {
                    Some(line) => if let Ok(msg) = serde_json::from_str::<Value>(&line) {
                        self.hear(&msg);
                    },
                    None => return self.gone(),
                },
                () = sleep_until(until.unwrap_or_else(Instant::now)), if until.is_some() => self.nothing_came().await,
            }
            if self.conn.deaf {
                return Ok(Some(self.anew()));
            }
            self.act().await;
        }
        Ok(None)
    }

    /// Something was heard. `turn`: it belongs to the turn.
    fn touched(&mut self, turn: bool) {
        self.last = Instant::now();
        if let Some(follow) = self.follow.as_mut().filter(|_| turn) {
            follow.heard();
        }
    }

    /// The agent may stay after its turn: somebody can say something to it then.
    fn stays(&self) -> bool {
        self.req.next.as_ref().is_some_and(Inbox::is_open)
    }

    /// Does what is due after something was heard or said.
    async fn act(&mut self) {
        loop {
            match (&self.open, self.said.is_empty()) {
                // What came of that is known in a moment.
                _ if self.put.is_some() => {}
                (Some(_), false) => self.goes_in(),
                (Some(_), true) => {}
                (None, false) => {
                    self.give_next().await;
                    if self.open.is_none() {
                        continue;
                    }
                }
                (None, true) if self.waits.is_none() => {
                    self.at_its_end().await;
                    if !self.said.is_empty() {
                        continue;
                    }
                }
                (None, true) => {}
            }
            break;
        }
        self.conn.busy = self.turn.wakes.at().is_some() || self.turn.tasks.any() || self.follow.is_some();
    }

    /// Something was said while the agent works: it goes into the open prompt, where the agent takes
    /// it there. Another setting and a command of the agent's need a prompt of their own.
    fn goes_in(&mut self) {
        let fits = |said: &Prompt| said.setting.is_none() && !crate::plan::bare(&said.text);
        let open = self.open.as_ref().is_some_and(|open| open.cut.is_none());
        if !(open && self.conn.steers && self.said.front().is_some_and(fits)) {
            return self.cut_short();
        }
        if self.again.is_some() {
            return;
        }
        let mut said = self.said.pop_front().unwrap_or_default();
        while let Some(next) = self.said.pop_front_if(|next| fits(next)) {
            said = said.and(next);
        }
        match prompt_blocks(&said, None) {
            Ok(prompt) => {
                let request = self.conn.request(STEERING, json!({"sessionId": self.session, "prompt": prompt}));
                self.put = Some(Put { request, said, until: Instant::now() + CUT_LIMIT });
            }
            Err(e) => self.fails(&format!("{e:#}")),
        }
    }

    /// What came of something that was said into the open prompt.
    fn went_in(&mut self, said: Prompt, answer: Result<Value>) {
        match answer {
            Ok(answer) if answer["outcome"] == "injected" => {
                self.steered = true;
                // The prompt was over in that moment. The session goes on for this.
                if self.open.is_none() && self.follow.is_none() && self.conn.family.is_some() {
                    self.follow = Some(Follow::new(true));
                    self.followed = true;
                }
            }
            Ok(_) => {
                self.said.push_front(said);
                self.again = Some(Instant::now() + AGAIN);
            }
            // It does not do that after all.
            Err(_) => {
                self.said.push_front(said);
                self.conn.steers = false;
            }
        }
    }

    /// Something was said while the agent works: its prompt is to end for that.
    fn cut_short(&mut self) {
        // It is at one of its own, and takes up the one that waits when that is over.
        if self.turn.wakes.at().is_some() {
            return;
        }
        let Some(open) = self.open.as_mut().filter(|open| open.cut.is_none()) else { return };
        open.cut = Some(Instant::now() + CUT_LIMIT);
        self.conn.cancel(&self.session);
        self.withdraw(true);
    }

    async fn give_next(&mut self) {
        let Some(mut said) = self.said.pop_front() else { return };
        // What was said one after the other goes in one, but a command stands alone.
        while !crate::plan::bare(&said.text)
            && let Some(next) = self.said.pop_front_if(|next| !crate::plan::bare(&next.text))
        {
            said = said.and(next);
        }
        // What it says next is a reply to this, and stands apart from one to another prompt.
        (self.turn.heard, self.turn.apart) = (false, self.ours);
        (self.ours, self.held, self.quiet, self.turn.cancelled) = (true, false, false, false);
        if let Err(e) = self.give(said).await {
            self.fails(&format!("{e:#}"));
        }
    }

    async fn give(&mut self, mut said: Prompt) -> Result<()> {
        if self.conn.family.is_some() {
            // What the session is at by itself, it is at for this from here on.
            self.turn.wakes.done(UNSAID);
            (self.follow, self.steered, self.conn.left, self.again, self.since) = (None, false, false, None, millis());
        }
        if let Some(to) = said.setting.take() {
            self.req.takes(to);
            // Without a model of its own the thread has the one that the session began with.
            let model = self.req.model.clone().or_else(|| self.started["models"]["currentModelId"].as_str().map(str::to_owned));
            pick(self.conn, &mut self.turn, self.spec, &mut self.started, model.as_deref(), self.req.effort.as_deref()).await?;
        }
        let prompt = prompt_blocks(&said, self.told)?;
        if self.told == Some(false) && !crate::plan::bare(&said.text) {
            self.told = None;
        }
        // Not every agent says so when it sums the talk up, even when that is what it was asked
        // for: the line begins here, and the end of the turn ends it (`compaction::settle`).
        if self.compacts(&said) {
            self.turn.tell(AgentEvent::Compaction(Compaction::Running));
        }
        // From here on: a stop that comes before the answer has to reach the command's work too.
        self.conn.commanded = is_command(&said);
        self.given += 1;
        // By this Grok says that the prompt is over ([`completed`]), and what belongs to it.
        let name = format!("{OURS}{}-{}", self.began, self.given);
        let mut params = json!({"sessionId": self.session, "prompt": prompt});
        if self.spec.asks == Asks::Grok {
            params["_meta"] = json!({"promptId": name, "requestId": name});
        }
        let request = self.conn.request("session/prompt", params);
        self.conn.prompt = Some(request);
        self.open = Some(Open { request, name, said, cut: None, complete: None });
        Ok(())
    }

    /// Only a talk that is under way can be summed up.
    fn compacts(&self, said: &Prompt) -> bool {
        let under_way = self.given > 0 || self.req.session_id.is_some() || self.req.from.is_some();
        under_way && crate::compaction::offered(self.req.provider) && crate::compaction::asked(&said.text, said.attachments.len())
    }

    fn fails(&mut self, why: &str) {
        self.failed = true;
        self.turn.tell(AgentEvent::Error(match needs_auth(why) {
            true => format!("{} is not signed in. {}", self.spec.name, self.spec.sign_in_hint),
            false => why.to_owned(),
        }));
    }

    /// One message of the agent's.
    fn hear(&mut self, msg: &Value) {
        // What its sub-agents do is not the turn's where that is over before them.
        self.touched(!self.stays() || msg["method"] != CHILD_UPDATE);
        if msg["method"].is_string() {
            if self.turn.rests && self.conn.family.is_some() && works(msg) && self.turn.helper_of(&msg["params"]).is_none() {
                self.looks(true);
            }
            if let Some(open) = self.open.as_mut().filter(|open| open.complete.is_none())
                && self.turn.is_ours(&msg["params"])
                && let Some(result) = completed(msg, &open.name)
            {
                open.complete = Some((self.last + COMPLETE_GRACE, result));
            }
            self.conn.hear(msg, &mut self.turn);
        } else if self.open.as_ref().is_some_and(|open| msg["id"] == open.request) {
            self.answered(outcome(msg, self.spec.asks));
        } else if let Some(put) = self.put.take_if(|put| msg["id"] == put.request) {
            self.went_in(put.said, outcome(msg, self.spec.asks));
        }
        self.tells_work();
    }

    fn tells_work(&mut self) {
        let work = self.turn.tasks.work();
        if work != self.work {
            self.work.clone_from(&work);
            self.turn.tell(AgentEvent::Work(work));
        }
    }

    /// The prompt that was open is over.
    fn answered(&mut self, answer: Result<Value>) {
        let Some(open) = self.open.take() else { return };
        self.conn.prompt = None;
        self.turn.wakes.done(&open.name);
        if let Ok(answer) = &answer {
            self.tokens = sum(self.tokens, usage_of(answer));
        }
        if open.cut.is_some() {
            self.conn.commanded = false;
            match self.turn.heard {
                true => self.turn.cut(),
                // It may not have looked at this one yet: it goes along with what was said after it.
                false if !is_command(&open.said) => self.said.push_front(open.said),
                false => {}
            }
            return;
        }
        match answer {
            Ok(answer) => {
                let reason = answer["stopReason"].as_str();
                self.turn.cancelled |= reason == Some("cancelled");
                if let Some(note) = stop_note(reason) {
                    self.turn.tell(AgentEvent::Error(note.to_owned()));
                }
                self.conn.commanded &= only_taken(&answer);
            }
            Err(e) => {
                self.conn.commanded = false;
                self.fails(&format!("{e:#}"));
            }
        }
        self.follows();
    }

    /// The prompt was answered. The session may be at something all the same: at a command that it
    /// only took, or at what was said into the prompt in its last moment. Sub-agents that it left at
    /// work go on, and the turn with them where nobody can say anything after it. Its records are
    /// gone by for that, and for what it has going in the background.
    fn follows(&mut self) {
        let now = self.conn.standing();
        let left = now.is_some_and(|now| self.steered || self.conn.left || !now.work.is_empty());
        if self.conn.family.is_none() || !(left || self.conn.commanded || !self.conn.kids.seen.is_empty()) {
            return;
        }
        self.follow = Some(Follow::new(self.conn.commanded));
        self.followed = !self.turn.cancelled;
        if self.followed {
            // What the session wrote is whole: it writes no more of that before a sub-agent
            // reports.
            self.turn.tell(AgentEvent::Said);
        }
    }

    /// After its turn: whether the session goes on by itself, because some of what it had going in
    /// the background is over, and what is left of that. The line has no word for either (OpenCode).
    /// `speaks`: it goes on, as it has just said something.
    fn looks(&mut self, speaks: bool) {
        let Some((family, _)) = self.conn.family else { return };
        let now = self.conn.standing();
        let goes_on = speaks || now.as_ref().is_some_and(|now| now.busy.contains(&self.session));
        let why = (family.reports)(&self.session, self.since);
        if let Some(now) = now {
            self.turn.tasks.are(now.work);
            self.tells_work();
        }
        if goes_on || !why.is_empty() {
            self.turn.wakes.is_at(Some(UNSAID));
            self.turn.wake(why);
            (self.follow, self.followed, self.bare) = (Some(Follow::new(true)), true, false);
            return;
        }
        let left = self.turn.tasks.any() || self.turn.asks(true);
        match std::mem::replace(&mut self.bare, !left) {
            true if !left => self.leave(),
            _ => self.look = Instant::now() + if left { LOOK } else { QUIET },
        }
    }

    /// The session is at nothing any more, by its records of the time `at`, and has `work` going in
    /// the background.
    fn followed_to_its_end(&mut self, at: u64, work: Vec<Work>) {
        // Where a prompt failed its answer has said so.
        let unsaid = self.conn.commanded || self.turn.wakes.at() == Some(UNSAID);
        if let Some((family, _)) = self.conn.family.filter(|_| unsaid)
            && let Some(why) = (family.failed)(&self.session, self.since)
        {
            self.fails(&why);
        }
        self.since = at;
        self.turn.tasks.are(work);
        self.tells_work();
    }

    /// Nothing is open, and nothing is to be said.
    async fn at_its_end(&mut self) {
        if self.turn.rests {
            return self.turn.goes_on(false);
        }
        if self.follow.is_some() {
            // Where the user ended the turn, what it waits for ends too.
            if !self.turn.cancelled || self.stays() {
                return;
            }
            settle(self.conn).await;
            self.follow = None;
        }
        // A turn that the agent began by itself is over with its prompt.
        if self.ours || self.turn.wakes.at().is_none() {
            self.turn_over();
        }
    }

    /// The turn is over, unless something was said to it in the last moment. The agent stays for
    /// what it has going, or leaves.
    fn turn_over(&mut self) {
        self.last_words(Inbox::left);
        if self.more() {
            return;
        }
        let stays = self.stays();
        let wakes = self.turn.wakes.at().is_some() || self.turn.wakes.due();
        // Where no other prompt can come, the turn waits for its sub-agents, and for what the agent
        // has to say when they are done.
        if !stays && !self.failed && !self.turn.cancelled && !self.quiet && (self.held || wakes || self.turn.tasks.helpers()) {
            if !std::mem::replace(&mut self.held, true) {
                self.turn.tell(AgentEvent::Said);
            }
            return;
        }
        self.costs();
        let goes_on = stays && (wakes || self.turn.tasks.any());
        self.withdraw(goes_on);
        (self.ours, self.failed, self.turn.cancelled) = (false, false, false);
        match goes_on {
            true => {
                self.turn.rest();
                (self.look, self.bare) = (Instant::now() + LOOK, false);
            }
            false => self.leave(),
        }
    }

    /// The agent is to leave. Who has something to say from here on is told that nobody listens;
    /// what was said just before that is heard.
    fn leave(&mut self) {
        self.last_words(Inbox::close);
        if self.more() {
            return;
        }
        if self.tokens.is_some() || self.turn.more.is_some() {
            self.costs();
        }
        self.withdraw(false);
        self.over = true;
    }

    fn last_words(&mut self, taken: fn(&Inbox<Prompt>) -> Vec<Prompt>) {
        let left = |inbox: &Option<Inbox<Prompt>>| inbox.as_ref().map(taken).unwrap_or_default();
        let (said, next) = (left(&self.req.steers), left(&self.req.next));
        for said in said {
            self.steer(said);
        }
        for said in next {
            self.said.extend(self.waits.replace(said));
        }
    }

    /// There is something that the agent is to hear.
    fn more(&self) -> bool {
        self.waits.is_some() || self.put.is_some() || !self.said.is_empty()
    }

    /// The user says something while it works.
    fn steer(&mut self, said: Prompt) {
        // The turn ended just as it was said: it goes on with that all the same.
        if self.turn.rests {
            self.turn.wake(vec![]);
        }
        self.said.push_back(said);
    }

    /// What it asked is not to be answered any more. `helpers`: but for what a sub-agent asks that
    /// works on, or one of its own.
    fn withdraw(&mut self, helpers: bool) {
        let kids = &self.conn.kids.open;
        let gone = self.turn.forget(|tasks, session| helpers && (tasks.has(session) || kids.contains(session)));
        self.conn.decline(|request| gone.contains(request));
    }

    /// What the turn took. Grok counts each prompt by itself, those it began of its own accord too.
    fn costs(&mut self) {
        let tokens = sum(self.tokens.take(), self.turn.more.take());
        let followed = std::mem::take(&mut self.followed);
        (self.used)(&Ended { session: self.session.clone(), model: self.req.model.clone(), tokens, spent: self.turn.spent, context: self.turn.context, followed });
    }

    /// When something is to be done though nothing comes.
    fn until(&self) -> Option<Instant> {
        let put = self.put.as_ref().map(|put| put.until);
        if let Some(open) = &self.open {
            let complete = open.complete.as_ref().map(|(until, _)| *until);
            return [open.cut, complete, put, self.again].into_iter().flatten().min();
        }
        if put.is_some() {
            return put;
        }
        if let Some(follow) = &self.follow {
            return Some(follow.next());
        }
        if self.turn.rests && self.conn.family.is_some() {
            return self.waits.is_none().then_some(self.look);
        }
        let works = self.turn.wakes.at().is_some() || if self.held { self.turn.tasks.helpers() } else { self.turn.tasks.any() };
        let idle = (self.held || self.turn.rests) && !works && self.waits.is_none() && self.conn.asked.is_empty();
        idle.then(|| self.last + if self.turn.wakes.due() { DUE_LIMIT } else { QUIET })
    }

    async fn nothing_came(&mut self) {
        let now = Instant::now();
        if self.put.as_ref().is_some_and(|put| put.until <= now) {
            self.conn.deaf = true;
            return;
        }
        if self.again.take_if(|again| *again <= now).is_some() {
            return;
        }
        if let Some(open) = &mut self.open {
            match open.complete.take() {
                // Some builds of Grok say that a prompt is over, and never answer it.
                Some((_, result)) => self.answered(Ok(result)),
                None => self.conn.deaf = true,
            }
            return;
        }
        let (at, helpers) = (millis(), !self.stays());
        if let Some(follow) = &mut self.follow {
            match follow.look(self.conn, helpers, self.turn.asks(helpers), !self.turn.tools.running.is_empty()) {
                Left::More => return,
                Left::Nothing(now) => self.followed_to_its_end(at, now.work),
                Left::Unsure => settle(self.conn).await,
            }
            self.follow = None;
            self.turn.wakes.done(UNSAID);
            return;
        }
        if self.turn.rests && self.conn.family.is_some() {
            return self.looks(false);
        }
        self.turn.wakes.gives_up();
        match self.turn.rests {
            true => self.leave(),
            false => self.quiet = true,
        }
    }

    /// The agent has closed the line.
    fn gone(mut self) -> Result<Option<TurnRequest>> {
        // Only for one that was talked to: any other would go again.
        if self.given > 0 && self.more() {
            return Ok(Some(self.anew()));
        }
        if let Some((_, result)) = self.open.as_mut().and_then(|open| open.complete.take()) {
            self.answered(Ok(result));
            self.costs();
        } else if !self.turn.rests || self.turn.tasks.any() || self.turn.wakes.at().is_some() {
            bail!(GONE);
        }
        self.withdraw(false);
        Ok(None)
    }

    /// The agent is started again, and goes on in its session with what it has not heard: the turn
    /// that is to be asked for.
    fn anew(mut self) -> TurnRequest {
        self.withdraw(false);
        self.turn.cut();
        // It may not have taken that in.
        if let Some(put) = self.put.take() {
            self.said.push_front(put.said);
        }
        if let Some(open) = self.open.take()
            && !self.turn.heard
            && !is_command(&open.said)
        {
            self.said.push_front(open.said);
        }
        let said = self.said.drain(..).chain(self.waits.take()).reduce(Prompt::and).unwrap_or_default();
        let mut prompt = said.text;
        if let Some(note) = lost(&kept(&self.work)) {
            self.turn.tell(AgentEvent::Work(vec![]));
            if !crate::plan::bare(&prompt) {
                prompt = format!("{note}\n\n{prompt}");
            }
        }
        let mut req = self.req;
        if let Some(to) = said.setting {
            req.takes(to);
        }
        // Should the session be gone, a new one is told the talk as this one would have been, and
        // then this.
        let before = req.anew.take().unwrap_or(std::mem::take(&mut req.prompt));
        TurnRequest { anew: Some(format!("{before}\n\n{prompt}")), prompt, attachments: said.attachments, hold: said.hold, session_id: Some(self.session), from: None, ..req }
    }
}

/// Whether a session does something with that: it writes, thinks, takes a step or asks.
fn works(msg: &Value) -> bool {
    match msg["method"].as_str() {
        Some("session/update") => matches!(msg["params"]["update"]["sessionUpdate"].as_str(), Some("agent_message_chunk" | "agent_thought_chunk" | "tool_call" | "tool_call_update" | "plan")),
        Some("session/request_permission" | "elicitation/create") => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests;
