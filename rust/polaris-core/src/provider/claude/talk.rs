//! The talk with a Claude Code program: it is given prompts and what is said while it works, and
//! asks for what it needs. It works for one turn, and leaves when its input closes. While it has
//! something going in the background its input stays open: the turn is over
//! ([`AgentEvent::Rests`]), and the program takes the next prompt, or goes on by itself when some
//! of that ends ([`AgentEvent::Wakes`]).

use super::owed::{Owed, Whose};
use super::program::Input;
use super::tasks::Tasks;
use super::{Control, Costs, NO_PLAN, NO_QUESTIONS, PLAN_TOOL, QUESTION_TOOL, Start, Words, allow_response, allowed_rules, answers_response, ask_of, asks, control, error_response, message, parse, permission_response, plan_of, refusal, str_of};
use crate::background::Work;
use crate::provider::leaving::Held;
use crate::provider::{AgentEvent, Answer, AskKind, Decision, Inbox, PLAN_CAPTURED, Prompt, TurnRequest, next_answer, next_prompt, next_steer};
use anyhow::Result;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;
use tokio::io::{AsyncBufRead, Lines};
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinHandle;
use tokio::time::Instant;

/// How long it may take to begin something that is expected of it: to go on after its work has
/// ended, or with what was said to it. It takes a fraction of a second.
const LULL: Duration = Duration::from_secs(10);

pub(super) struct Talk<'a> {
    req: &'a TurnRequest,
    tx: &'a UnboundedSender<AgentEvent>,
    held: &'a Held,
    /// `None`: closed. It ends what it is at, and leaves.
    input: &'a mut Option<Input>,
    /// How the writing went, once the input is closed.
    pub(super) written: Option<JoinHandle<std::io::Result<()>>>,
    pub(super) start: Start,
    /// It wrote something.
    pub(super) heard: bool,
    /// The user knows of an error: how the program ends says no more.
    pub(super) failed: bool,
    /// The turn is over, and the program stays.
    rests: bool,
    /// A turn of its ended, and it has not begun another one.
    settled: bool,
    words: Words,
    costs: Costs,
    owed: Owed,
    /// The next prompt, for as long as it is not to be given yet ([`Prompt::hold`]).
    waits: Option<Prompt>,
    tasks: Tasks,
    /// The work that the user knows of.
    told: Vec<Work>,
    /// What it asked and still waits for, by the request's id.
    asked: HashMap<String, Value>,
    /// The permission mode it works in, as far as it said, and the one it began in.
    mode: Option<String>,
    first_mode: Option<String>,
    lull: Duration,
}

impl<'a> Talk<'a> {
    pub(super) fn new(req: &'a TurnRequest, tx: &'a UnboundedSender<AgentEvent>, held: &'a Held, input: &'a mut Option<Input>) -> Talk<'a> {
        Talk {
            req,
            tx,
            held,
            input,
            written: None,
            start: Start::default(),
            heard: false,
            failed: false,
            rests: false,
            settled: false,
            words: Words::default(),
            costs: Costs::default(),
            owed: Owed::default(),
            waits: None,
            tasks: Tasks::default(),
            told: vec![],
            asked: HashMap::new(),
            mode: None,
            first_mode: None,
            lull: LULL,
        }
    }

    /// Goes on until the program has said its last.
    pub(super) async fn run<R: AsyncBufRead + Unpin>(&mut self, lines: &mut Lines<R>) -> Result<()> {
        let req = self.req;
        // Whether somebody is there to answer, and to say something.
        let (mut answers, mut steers, mut prompts) = (req.two_way(), true, true);
        let mut lull: Option<Instant> = None;
        loop {
            lull = self.expects().then(|| lull.unwrap_or_else(|| Instant::now() + self.lull));
            let open = self.input.is_some();
            tokio::select! {
                line = lines.next_line() => {
                    let Some(line) = line? else { return Ok(()) };
                    if let Ok(v) = serde_json::from_str::<Value>(&line) {
                        self.hear(&v);
                    }
                }
                answer = next_answer(req), if answers && open => match answer {
                    Some(answer) => self.answer(answer),
                    // What is asked from now on stays open.
                    None => answers = false,
                },
                said = next_steer(req), if steers && open => match said {
                    Some(said) => self.steer(&said),
                    None => steers = false,
                },
                said = next_prompt(req), if prompts && open => match said {
                    Some(said) => self.comes(said),
                    None => prompts = false,
                },
                () = ready(self.waits.as_ref()), if self.waits.is_some() && open => {
                    // One that cannot be said is not waited for any more.
                    if let Some(said) = self.waits.take() && !self.prompt(&said) && self.settled {
                        self.turn_over();
                    }
                }
                () = tokio::time::sleep_until(lull.unwrap_or_else(Instant::now)), if lull.is_some() => self.nothing_came(),
            }
        }
    }

    fn tell(&self, event: AgentEvent) {
        let _ = self.tx.send(event);
    }

    fn say(&self, line: String) {
        if let Some(input) = self.input.as_ref() {
            input.say(line);
        }
    }

    /// Closes the input: what was said is all it gets.
    pub(super) fn close(&mut self) {
        if let Some(input) = self.input.take() {
            self.written = Some(input.close());
        }
        self.withdraw(|_| true);
    }

    /// It does not wait for the answers to these requests any more.
    fn withdraw(&mut self, which: impl Fn(&Value) -> bool) {
        for (id, _) in self.asked.extract_if(|_, request| which(request)) {
            let _ = self.tx.send(AgentEvent::AskGone(id));
        }
    }

    fn hear(&mut self, v: &Value) {
        self.heard = true;
        match control(v) {
            Some(Control::Ask { id }) => return self.asks(id, &v["request"]),
            Some(Control::Cancel { id }) => {
                if self.asked.remove(&id).is_some() {
                    self.tell(AgentEvent::AskGone(id));
                }
                return;
            }
            Some(Control::Other { id, subtype }) => return self.say(error_response(&id, &format!("Polaris does not answer {subtype} requests."))),
            None => {}
        }
        let begins = v["type"] == "system" && v["subtype"] == "init";
        // A subagent in the background is at work while the agent itself rests.
        let speaks = matches!(v["type"].as_str(), Some("assistant" | "stream_event")) && v["parent_tool_use_id"].is_null();
        if begins || speaks {
            self.settled = false;
            if std::mem::take(&mut self.rests) {
                let reports = self.tasks.reports();
                self.tell(AgentEvent::Wakes(reports));
            }
        }
        if let Some(session) = v["session_id"].as_str().filter(|_| begins) {
            self.held.enter(session);
        }
        if let Some(mode) = v["permissionMode"].as_str() {
            self.mode = Some(mode.to_owned());
            self.first_mode.get_or_insert_with(|| mode.to_owned());
        }
        self.owed.note(v);
        self.tasks.note(v);
        if !self.start.goes_on(v) {
            return self.close();
        }
        let whose = (v["type"] == "result").then(|| self.owed.result(v));
        if let Some(whole) = self.words.untold(v) {
            self.tell(AgentEvent::Text(whole));
        }
        for event in parse(v, &mut self.costs) {
            if matches!(event, AgentEvent::Error(_)) {
                // How another turn ended, or that this one was cut short, is no error of this one.
                if whose != Some(Whose::Ours) {
                    continue;
                }
                self.failed = true;
            }
            self.tell(event);
        }
        let work = self.tasks.work();
        if work != self.told {
            self.told.clone_from(&work);
            self.tell(AgentEvent::Work(work));
        }
        if let Some(whose) = whose {
            // Cut short for what the user said, it does not end its last words itself.
            self.tell(AgentEvent::Said);
            self.settled = true;
            if whose == Whose::Another {
                // It went on with that inside this turn.
                self.tasks.reports();
            }
        }
        if self.settled && self.owed.is_empty() && !self.rests {
            self.turn_over();
        }
    }

    /// The turn is over, unless something was said to it in the last moment. The program stays for
    /// what it has going, or leaves.
    fn turn_over(&mut self) {
        // It leaves: that is told by its end.
        if self.input.is_none() {
            return;
        }
        self.last_words(Inbox::left);
        if !self.owed.is_empty() || self.waits.is_some() {
            return;
        }
        self.withdraw(|request| request["agent_id"].as_str().is_none_or(str::is_empty));
        // Once it was to leave, nobody can say anything to it any more: it does not stay then.
        if self.req.next.as_ref().is_some_and(Inbox::is_open) && (self.tasks.go_on() || self.tasks.news()) {
            self.settled = false;
            self.rests = true;
            self.tell(AgentEvent::Rests);
        } else {
            self.leave();
        }
    }

    /// The program is to leave. Who has something to say from here on is told that nobody
    /// listens; with what was said just before that, it leaves after the answer.
    fn leave(&mut self) {
        self.last_words(Inbox::close);
        if self.owed.is_empty() && self.waits.is_none() {
            self.close();
        }
    }

    fn last_words(&mut self, taken: fn(&Inbox<Prompt>) -> Vec<Prompt>) {
        let req = self.req;
        for said in req.steers.as_ref().map(taken).into_iter().flatten() {
            self.steer(&said);
        }
        for said in req.next.as_ref().map(taken).into_iter().flatten() {
            self.comes(said);
        }
    }

    /// The next prompt has come. It is given as soon as it may be; until then the program can go
    /// on by itself, and does not leave.
    fn comes(&mut self, said: Prompt) {
        if let Some(before) = self.waits.replace(said) {
            self.prompt(&before);
        }
    }

    /// Something is expected of it that it may never begin.
    fn expects(&self) -> bool {
        self.input.is_some() && self.waits.is_none() && if self.rests { !self.tasks.go_on() } else { self.settled && !self.owed.is_empty() }
    }

    fn nothing_came(&mut self) {
        if self.rests {
            return self.leave();
        }
        // What was said went into the turn that ended, and it did not tell.
        self.owed.forget();
        self.turn_over();
    }

    /// The user says something while it works.
    fn steer(&mut self, said: &Prompt) {
        // The turn ended just as it was said: it goes on with that all the same.
        if self.rests {
            self.tell(AgentEvent::Wakes(vec![]));
            self.prompt(said);
        } else {
            self.give(said, true);
        }
    }

    /// The prompt of a turn. False: it cannot be said, which the user knows.
    pub(super) fn prompt(&mut self, said: &Prompt) -> bool {
        // It can change its mode by itself: to make a plan, say.
        if self.mode != self.first_mode {
            let id = crate::model::new_uuid();
            self.say(format!("{}\n", json!({"type": "control_request", "request_id": id, "request": {"subtype": "set_permission_mode", "mode": self.first_mode}})));
            self.mode.clone_from(&self.first_mode);
        }
        self.tasks.prompted();
        let given = self.give(said, false);
        if given {
            self.rests = false;
        } else if self.rests {
            self.tell(AgentEvent::Rests);
        }
        given
    }

    /// `now`: it is not to end its turn first.
    fn give(&mut self, said: &Prompt, now: bool) -> bool {
        let name = crate::model::new_uuid();
        match message(self.req, said) {
            Ok(mut line) => {
                line["uuid"] = name.as_str().into();
                if now {
                    line["priority"] = "now".into();
                }
                self.say(format!("{line}\n"));
                self.owed.add(name);
                self.settled = false;
                true
            }
            Err(e) => {
                self.failed = true;
                self.tell(AgentEvent::Error(format!("{e:#}")));
                false
            }
        }
    }

    /// The one prompt it gets, where nobody can say anything to it later.
    pub(super) fn only(&mut self, prompt: String) {
        self.say(prompt);
        self.close();
    }

    /// It asks for something. The user answers, unless no user is needed for it: a plan, which is
    /// kept for them while the agent is told to stop; questions nobody could read; and, where the
    /// mode does not ask, leave to use a tool.
    fn asks(&mut self, id: String, request: &Value) {
        let ask = ask_of(&id, request);
        let ours = match ask.kind {
            _ if ask.tool == PLAN_TOOL => Some(match plan_of(&request["input"]) {
                Some(markdown) => {
                    self.tell(AgentEvent::Plan { id: str_of(&request["tool_use_id"]), markdown });
                    refusal(&id, request, PLAN_CAPTURED)
                }
                None => refusal(&id, request, NO_PLAN),
            }),
            AskKind::Questions => ask.questions.is_empty().then(|| refusal(&id, request, NO_QUESTIONS)),
            _ => (!asks(self.req.access)).then(|| allow_response(&id, request)),
        };
        match ours {
            Some(line) => self.say(line),
            None => {
                self.tell(AgentEvent::Ask(ask));
                self.asked.insert(id, request.clone());
            }
        }
    }

    fn answer(&mut self, answer: Answer) {
        let Some(request) = self.asked.remove(&answer.id) else { return };
        let question = request["tool_name"] == QUESTION_TOOL;
        self.say(match answer.decision {
            Decision::Approve | Decision::ApproveForSession if question => answers_response(&answer.id, &request, &answer.answers),
            decision => permission_response(&answer.id, &request, decision),
        });
        if answer.decision == Decision::ApproveForSession && !question {
            self.tell(AgentEvent::Allowed(allowed_rules(&request)));
        }
        self.tell(AgentEvent::AskGone(answer.id));
    }
}

async fn ready(said: Option<&Prompt>) {
    if let Some(said) = said {
        said.ready().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::background::{Kind, Outcome, Report};
    use crate::catalog::Access;
    use crate::model::ProviderKind;
    use crate::provider::{Answers, Gate, Prompts, test_request};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};
    use tokio::sync::mpsc::UnboundedReceiver;

    /// Both ends of a talk: a stand-in for the program, and the app.
    struct Scene {
        hears: Lines<BufReader<DuplexStream>>,
        says: DuplexStream,
        told: UnboundedReceiver<AgentEvent>,
        steers: UnboundedSender<Prompt>,
        next: UnboundedSender<Prompt>,
        answers: UnboundedSender<Answer>,
    }

    impl Scene {
        /// The next line the program is given. `None`: its input was closed.
        async fn hears(&mut self) -> Option<Value> {
            let line = tokio::time::timeout(Duration::from_secs(10), self.hears.next_line()).await.expect("nothing was said to it").unwrap()?;
            Some(serde_json::from_str(&line).unwrap())
        }

        /// The next prompt it is given, and the name of that.
        async fn prompt(&mut self) -> (String, String, Value) {
            let v = self.hears().await.expect("its input was closed");
            assert_eq!(v["type"], "user", "{v}");
            (str_of(&v["message"]["content"][0]["text"]), str_of(&v["uuid"]), v["priority"].clone())
        }

        async fn says(&mut self, v: Value) {
            self.says.write_all(format!("{v}\n").as_bytes()).await.unwrap();
        }

        /// What the app is told until `last` comes, that included.
        async fn told(&mut self, last: AgentEvent) -> Vec<AgentEvent> {
            let mut all = vec![];
            loop {
                let next = tokio::time::timeout(Duration::from_secs(10), self.told.recv()).await;
                let next = next.unwrap_or_else(|_| panic!("{last:?} did not come, but {all:?}")).unwrap();
                all.push(next);
                if all.last() == Some(&last) {
                    return all;
                }
            }
        }

        /// A turn of its begins, and says `text`.
        async fn begins(&mut self, text: &str) {
            self.says(json!({"type": "system", "subtype": "init", "session_id": "s", "permissionMode": "default"})).await;
            self.says(json!({"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}, "parent_tool_use_id": null})).await;
        }

        /// The turn that answers the prompt `name`, or one of its own, ends.
        async fn ends(&mut self, name: Option<&str>) {
            let mut v = json!({"type": "result", "subtype": "success", "is_error": false, "result": "", "terminal_reason": "completed"});
            match name {
                Some(name) => v["user_message_uuids"] = json!([name]),
                None => v["origin"] = json!({"kind": "task-notification"}),
            }
            self.says(v).await;
        }

        async fn lists(&mut self, tasks: &[(&str, &str, &str)]) {
            let tasks: Vec<Value> = tasks.iter().map(|(id, kind, about)| json!({"task_id": id, "task_type": kind, "description": about})).collect();
            self.says(json!({"type": "system", "subtype": "background_tasks_changed", "tasks": tasks})).await;
        }

        /// The command `id` ended.
        async fn over(&mut self, id: &str, about: &str) {
            self.says(json!({"type": "system", "subtype": "task_notification", "task_id": id, "status": "completed", "summary": format!("Background command \"{about}\" completed (exit code 0)")})).await;
        }
    }

    fn said(text: &str) -> Prompt {
        Prompt { text: text.into(), ..Default::default() }
    }

    fn text(words: &str) -> AgentEvent {
        AgentEvent::Text(words.into())
    }

    fn server() -> Work {
        Work { id: "b1".into(), kind: Kind::Command, about: "Dev server".into(), call: None }
    }

    /// Talks with the stand-in that `play` is, from the prompt "hi" until it has left. Gives what
    /// the app was told after that.
    async fn talk(set: impl FnOnce(&mut TurnRequest), play: impl AsyncFnOnce(&mut Scene)) -> Vec<AgentEvent> {
        let ((answers, from_user), (steers, steered), (next, prompts)) = (Answers::channel(), Prompts::channel(), Prompts::channel());
        let mut req = test_request(ProviderKind::Claude, Access::Supervised, false);
        (req.answers, req.steers, req.next) = (Some(from_user), Some(steered), Some(prompts));
        set(&mut req);
        let ((to, hears), (says, from)) = (tokio::io::duplex(1 << 16), tokio::io::duplex(1 << 16));
        let (tx, told) = tokio::sync::mpsc::unbounded_channel();
        let mut scene = Scene { hears: BufReader::new(hears).lines(), says, told, steers, next, answers };
        let (held, mut input) = (Held::new(), Some(Input::new(to)));
        let mut talk = Talk::new(&req, &tx, &held, &mut input);
        talk.lull = Duration::from_millis(300);
        assert!(talk.prompt(&said("hi")));
        let mut lines = BufReader::new(from).lines();
        let (ended, scene) = tokio::join!(talk.run(&mut lines), async move {
            play(&mut scene).await;
            let Scene { says, told, .. } = scene;
            drop(says);
            told
        });
        ended.unwrap();
        let mut told = scene;
        std::iter::from_fn(|| told.try_recv().ok()).collect()
    }

    #[tokio::test]
    async fn the_program_stays_for_its_work_and_goes_on_by_itself() {
        let rest = talk(|_| {}, async |it: &mut Scene| {
            let (words, name, priority) = it.prompt().await;
            assert_eq!((words.as_str(), name.len(), priority), ("hi", 36, Value::Null));
            it.begins("Started.").await;
            it.lists(&[("b1", "local_bash", "Dev server")]).await;
            it.ends(Some(&name)).await;
            let told = it.told(AgentEvent::Rests).await;
            assert!(told.contains(&text("Started.")), "{told:?}");
            assert!(told.ends_with(&[AgentEvent::Work(vec![server()]), AgentEvent::Said, AgentEvent::Rests]), "{told:?}");
            // The next prompt goes to the same program, as one of a turn of its own.
            it.next.send(said("and now?")).unwrap();
            let (words, name, priority) = it.prompt().await;
            assert_eq!((words.as_str(), priority), ("and now?", Value::Null));
            it.begins("It runs.").await;
            it.ends(Some(&name)).await;
            let told = it.told(AgentEvent::Rests).await;
            assert!(told.contains(&text("It runs.")) && !told.iter().any(|e| matches!(e, AgentEvent::Work(_) | AgentEvent::Wakes(_))), "{told:?}");
            // Its work ends, and a moment later it goes on with that.
            it.lists(&[]).await;
            it.over("b1", "Dev server").await;
            it.begins("The server has ended.").await;
            let report = Report { kind: Kind::Command, about: "Dev server".into(), outcome: Outcome::Completed, code: Some(0) };
            let told = it.told(text("The server has ended.")).await;
            assert_eq!(told[..2], [AgentEvent::Work(vec![]), AgentEvent::Wakes(vec![report])], "{told:?}");
            // With nothing left to stay for, it leaves with that turn.
            it.ends(None).await;
            assert_eq!(it.hears().await, None);
            assert!(it.next.send(said("still there?")).is_err(), "nobody listens, and the app is told");
        })
        .await;
        assert_eq!(rest, [AgentEvent::Said]);
    }

    #[tokio::test]
    async fn without_work_the_program_leaves_with_its_turn() {
        // A turn that nobody goes on with has its work end with it.
        for alone in [false, true] {
            let play = async |it: &mut Scene| {
                let (_, name, _) = it.prompt().await;
                it.begins("Done.").await;
                if alone {
                    it.lists(&[("b1", "local_bash", "Dev server")]).await;
                }
                it.ends(Some(&name)).await;
                assert_eq!(it.hears().await, None);
                assert!(it.steers.send(said("one more thing")).is_err());
            };
            let rest = talk(|req| if alone { req.next = None }, play).await;
            assert!(!rest.contains(&AgentEvent::Rests), "{rest:?}");
        }
    }

    #[tokio::test]
    async fn what_is_said_meanwhile_goes_into_the_turn() {
        let rest = talk(|_| {}, async |it: &mut Scene| {
            let (_, first, _) = it.prompt().await;
            it.begins("Let me see").await;
            it.told(text("Let me see")).await;
            it.steers.send(said("look at the tests first")).unwrap();
            let (words, second, priority) = it.prompt().await;
            assert_eq!((words.as_str(), priority), ("look at the tests first", json!("now")));
            it.says(json!({"type": "result", "subtype": "error_during_execution", "is_error": true, "terminal_reason": "aborted_streaming", "errors": ["Error: Request was aborted."], "user_message_uuids": [first]})).await;
            it.begins("The tests.").await;
            // The answer is no part of the words that were cut short for it.
            assert_eq!(it.told(text("The tests.")).await[0], AgentEvent::Said);
            // Something said as the turn ends is part of it as well.
            it.steers.send(said("thanks")).unwrap();
            it.ends(Some(&second)).await;
            let (words, third, _) = it.prompt().await;
            assert_eq!(words, "thanks");
            it.begins("Welcome.").await;
            it.ends(Some(&third)).await;
            assert_eq!(it.hears().await, None);
        })
        .await;
        assert!(rest.contains(&text("Welcome.")) && !rest.iter().any(|e| matches!(e, AgentEvent::Error(_) | AgentEvent::Rests)), "{rest:?}");
    }

    #[tokio::test]
    async fn a_prompt_can_come_as_it_goes_on_by_itself() {
        talk(|_| {}, async |it: &mut Scene| {
            let (_, first, _) = it.prompt().await;
            it.says(json!({"type": "command_lifecycle", "command_uuid": first, "state": "queued"})).await;
            it.begins("Started.").await;
            it.lists(&[("b1", "local_bash", "Dev server")]).await;
            it.ends(Some(&first)).await;
            it.told(AgentEvent::Rests).await;
            // It has gone on already as the prompt comes, and fails with that: no matter of ours.
            it.next.send(said("and now?")).unwrap();
            let (_, second, _) = it.prompt().await;
            it.begins("The server").await;
            it.says(json!({"type": "result", "subtype": "error_during_execution", "is_error": true, "errors": ["no"], "origin": {"kind": "task-notification"}})).await;
            it.begins("It runs.").await;
            it.ends(Some(&second)).await;
            let told = it.told(AgentEvent::Rests).await;
            assert!(!told.iter().any(|e| matches!(e, AgentEvent::Wakes(_) | AgentEvent::Error(_))), "{told:?}");
            // What it says to a turn that had ended as it was said begins another one.
            it.steers.send(said("stop it")).unwrap();
            let (words, third, priority) = it.prompt().await;
            assert_eq!((words.as_str(), priority), ("stop it", Value::Null));
            assert_eq!(it.told(AgentEvent::Wakes(vec![])).await.len(), 1);
            it.begins("Stopped.").await;
            it.lists(&[]).await;
            it.ends(Some(&third)).await;
            assert_eq!(it.hears().await, None);
        })
        .await;
    }

    #[tokio::test]
    async fn a_prompt_waits_until_it_may_be_given() {
        let rest = talk(|_| {}, async |it: &mut Scene| {
            let (_, first, _) = it.prompt().await;
            it.says(json!({"type": "command_lifecycle", "command_uuid": first, "state": "queued"})).await;
            it.begins("Started.").await;
            it.lists(&[("b1", "local_bash", "Dev server")]).await;
            it.ends(Some(&first)).await;
            it.told(AgentEvent::Rests).await;
            let (key, gate) = Gate::closed();
            it.next.send(Prompt { hold: Some(gate), ..said("and now?") }).unwrap();
            // All it had going ends meanwhile. It goes on with that, and neither leaves nor rests.
            it.lists(&[]).await;
            it.over("b1", "Dev server").await;
            it.begins("It has ended.").await;
            it.ends(None).await;
            it.told(text("It has ended.")).await;
            assert!(tokio::time::timeout(Duration::from_millis(500), it.hears()).await.is_err(), "it was given, or told to leave");
            key.open();
            let (words, second, _) = it.prompt().await;
            assert_eq!(words, "and now?");
            it.begins("It ran.").await;
            it.ends(Some(&second)).await;
            assert_eq!(it.hears().await, None);
        })
        .await;
        assert!(rest.contains(&text("It ran.")) && !rest.contains(&AgentEvent::Rests), "{rest:?}");
    }

    #[tokio::test]
    async fn it_is_not_waited_for_without_end() {
        let rest = talk(|_| {}, async |it: &mut Scene| {
            // It took two messages in at once, and does not tell.
            let (_, first, _) = it.prompt().await;
            it.steers.send(said("and this")).unwrap();
            it.prompt().await;
            it.begins("Both.").await;
            it.lists(&[("b1", "local_bash", "Dev server")]).await;
            it.ends(Some(&first)).await;
            it.told(AgentEvent::Rests).await;
            // Its work ended, and it does not go on with that.
            it.lists(&[]).await;
            it.over("b1", "Dev server").await;
            assert_eq!(it.hears().await, None);
        })
        .await;
        assert_eq!(rest, [AgentEvent::Work(vec![])]);
    }

    #[tokio::test]
    async fn a_subagent_asks_while_the_agent_rests() {
        let ask = |id: &str, helper: Value| json!({"type": "control_request", "request_id": id, "request": {"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "ls"}, "tool_use_id": "t", "agent_id": helper}});
        talk(|_| {}, async |it: &mut Scene| {
            let (_, name, _) = it.prompt().await;
            it.begins("Started.").await;
            it.lists(&[("a1", "local_agent", "Read the log")]).await;
            it.says(ask("own", Value::Null)).await;
            it.says(ask("early", json!("a1"))).await;
            it.ends(Some(&name)).await;
            let told = it.told(AgentEvent::Rests).await;
            // Only the agent's own request is over with its turn.
            assert!(told.contains(&AgentEvent::AskGone("own".into())) && !told.contains(&AgentEvent::AskGone("early".into())), "{told:?}");
            it.says(ask("late", json!("a1"))).await;
            it.says(json!({"type": "assistant", "parent_tool_use_id": "call", "message": {"content": [{"type": "text", "text": "Hm."}]}})).await;
            for id in ["early", "late"] {
                it.answers.send(Answer { id: id.into(), decision: Decision::Approve, answers: vec![] }).unwrap();
                let line = it.hears().await.unwrap();
                assert_eq!((&line["response"]["request_id"], &line["response"]["response"]["behavior"]), (&json!(id), &json!("allow")));
                let told = it.told(AgentEvent::AskGone(id.into())).await;
                assert!(!told.iter().any(|e| matches!(e, AgentEvent::Wakes(_))), "{told:?}");
            }
        })
        .await;
    }

    #[tokio::test]
    async fn a_prompt_begins_in_the_mode_the_user_chose() {
        talk(|_| {}, async |it: &mut Scene| {
            let (_, name, _) = it.prompt().await;
            it.begins("Started.").await;
            it.lists(&[("b1", "local_bash", "Dev server")]).await;
            it.says(json!({"type": "system", "subtype": "status", "permissionMode": "plan"})).await;
            it.ends(Some(&name)).await;
            it.told(AgentEvent::Rests).await;
            it.next.send(said("again")).unwrap();
            let v = it.hears().await.unwrap();
            assert_eq!(v["request"], json!({"subtype": "set_permission_mode", "mode": "default"}));
            // How it answers that is no line of the turn.
            it.says(json!({"type": "control_response", "response": {"subtype": "success", "request_id": v["request_id"]}})).await;
            let (words, name, _) = it.prompt().await;
            assert_eq!(words, "again");
            it.ends(Some(&name)).await;
            it.told(AgentEvent::Rests).await;
        })
        .await;
    }

    #[tokio::test]
    async fn a_message_that_cannot_be_made_leaves_everything_as_it_is() {
        // An image that nobody can read: it is a folder.
        let image = crate::attachment::Attachment { name: "a.png".into(), mime: "image/png".into(), path: std::env::temp_dir(), bytes: 3 };
        let bad = Prompt { text: "see this".into(), attachments: vec![image], ..Default::default() };
        let rest = talk(|_| {}, async |it: &mut Scene| {
            let (_, name, _) = it.prompt().await;
            it.begins("Started.").await;
            it.lists(&[("b1", "local_bash", "Dev server")]).await;
            it.told(AgentEvent::Work(vec![server()])).await;
            it.steers.send(bad.clone()).unwrap();
            it.ends(Some(&name)).await;
            let told = it.told(AgentEvent::Rests).await;
            assert!(told.len() == 3 && told.iter().any(|e| matches!(e, AgentEvent::Error(_))), "{told:?}");
            it.next.send(bad).unwrap();
            assert_eq!(it.told(AgentEvent::Rests).await.len(), 2, "it rests as before, and says why");
            it.next.send(said("then without it")).unwrap();
            assert_eq!(it.prompt().await.0, "then without it");
        })
        .await;
        assert!(rest.is_empty(), "{rest:?}");
    }
}
