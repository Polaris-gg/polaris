//! Real devices and the real app: its own state, its own functions, and connections over this
//! computer's network. Only the agent is not one: the test holds the end its answers arrive at.
//!
//! The app reads its folder from the environment, which all tests of a program share. So the test
//! starts itself again as a process of its own, with folders of its own and no agent on its path.

use super::*;
use polaris_core::model::ProviderKind;
use polaris_core::provider::{AgentEvent, Answer, Choice, Question};
use polaris_link::book::Key;
use polaris_link::client::Client;
use polaris_link::ticket::Ticket;
use polaris_link::wire::{Overview, ToDevice, View};
use tokio::sync::mpsc::{Receiver, UnboundedReceiver, unbounded_channel};

const ALONE: &str = "POLARIS_LINK_TEST";

#[test]
fn devices_steer_the_real_app() {
    let dir = std::env::temp_dir().join(format!("polaris-link-app-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("home")).unwrap();
    let run = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "link::in_the_app::alone", "--ignored", "--nocapture"])
        .env(ALONE, &dir)
        .env("POLARIS_HOME", dir.join("polaris"))
        .env("POLARIS_NO_DESKTOP_ENTRY", "1")
        .envs(["HOME", "USERPROFILE", "XDG_CONFIG_HOME", "APPDATA", "LOCALAPPDATA"].map(|k| (k, dir.join("home"))))
        .env("PATH", dir.join("home"))
        .output()
        .unwrap();
    let said = format!("{}\n{}", String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
    assert!(run.status.success() && said.contains("1 passed"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The app, going on as it does in its window: what happens comes in as messages.
struct Desk {
    app: App,
    events: UnboundedReceiver<HostEvent>,
    /// What a device that asks to be paired is allowed, and the numbers that were shown for them.
    allow: Level,
    numbers: Vec<String>,
}

impl Desk {
    fn tell(&mut self, msg: Msg) {
        // What the message starts would run in the window's own loop: agents, too.
        drop(self.app.update(msg));
    }

    /// The app goes on until `f` is done.
    async fn during<T>(&mut self, f: impl Future<Output = T>) -> T {
        let mut f = std::pin::pin!(tokio::time::timeout(Duration::from_secs(20), f));
        loop {
            tokio::select! {
                done = &mut f => return done.expect("took too long"),
                e = self.events.recv() => {
                    let parcel = Arc::new(Mutex::new(Some(e.expect("the host is gone"))));
                    self.tell(Msg::Link(LinkMsg::Event(parcel)));
                    if let Some(ask) = self.app.link.asks.first().cloned() {
                        self.numbers.push(ask.number);
                        self.tell(Msg::Link(LinkMsg::Pick(ask.key, self.allow)));
                        self.tell(Msg::Link(LinkMsg::Decide(ask.key, true)));
                    }
                }
                () = tokio::time::sleep(PACE) => self.tell(Msg::Link(LinkMsg::Look)),
            }
        }
    }

    async fn pair(&mut self, name: &str, level: Level) -> Device {
        self.allow = level;
        self.tell(Msg::Link(LinkMsg::Pair));
        let ticket: Ticket = self.app.link.ticket.as_ref().expect("a code is on show").link.parse().unwrap();
        let mut shown = String::new();
        let (client, news) = self.during(Client::pair(&Key::generate(), name, &ticket, |n| shown = n.to_owned())).await.unwrap();
        assert_eq!(self.numbers.last(), Some(&shown), "both sides show the same number");
        assert!(self.app.link.ticket.is_none(), "the code goes from the screen once it is used");
        Device { client, news, overview: Overview::default(), view: View::default() }
    }

    /// The agent of a thread says something.
    fn agent(&mut self, thread: &str, turn: u64, event: AgentEvent) {
        self.tell(Msg::Agent(thread.to_owned(), turn, event));
    }

    /// All that stands in the composer is `words`, as if the user had typed them.
    fn types(&mut self, words: &str) {
        use iced::widget::text_editor::{Action, Edit};
        self.tell(Msg::Editor(Action::SelectAll));
        self.tell(Msg::Editor(Action::Edit(Edit::Paste(Arc::new(words.to_owned())))));
    }

    /// A turn of a thread's agent, with the end its answers arrive at.
    fn turn(&mut self, thread: &str) -> UnboundedReceiver<Answer> {
        drop(self.app.start_turn(thread.to_owned(), "Tidy up".into(), vec![]));
        assert!(self.app.running.contains_key(thread));
        let (tx, answers) = unbounded_channel();
        self.app.answer_tx.insert(thread.to_owned(), tx);
        answers
    }
}

struct Device {
    client: Client,
    news: Receiver<ToDevice>,
    overview: Overview,
    view: View,
}

impl Device {
    /// Takes in what comes, until `until` has what it wants.
    async fn hear<T>(&mut self, mut until: impl FnMut(&Overview, &View, Option<&ToDevice>) -> Option<T>) -> T {
        if let Some(t) = until(&self.overview, &self.view, None) {
            return t;
        }
        loop {
            let m = self.news.recv().await.expect("the connection ended");
            match &m {
                ToDevice::Overview(news) => self.overview.apply(news.clone()),
                ToDevice::Thread(update) => self.view.apply((**update).clone()).unwrap(),
                _ => {}
            }
            if let Some(t) = until(&self.overview, &self.view, Some(&m)) {
                return t;
            }
        }
    }

    async fn ask(&mut self, command: Command) -> Result<Option<String>, String> {
        let n = self.client.ask(command).await.unwrap();
        self.hear(|_, _, m| match m {
            Some(ToDevice::Reply { id, error, thread }) if *id == n => Some(error.clone().map_or(Ok(thread.clone()), Err)),
            _ => None,
        })
        .await
    }

    async fn watch(&mut self, thread: &str) {
        self.view = View::default();
        self.ask(Command::Watch { thread: Some(thread.into()) }).await.unwrap();
        self.hear(|_, v, _| (v.info.id == thread).then_some(())).await;
    }

    async fn asked(&mut self, id: &str) -> wire::Ask {
        self.hear(|_, v, _| v.waits.asks.iter().find(|a| a.id == id).cloned()).await
    }
}

fn leave(id: &str) -> AgentEvent {
    AgentEvent::Ask(Ask { id: id.into(), kind: AskKind::Command, tool: "Bash".into(), detail: "rm -r build".into(), ..Default::default() })
}

fn answer(thread: &str, ask: &str, decision: wire::Decision) -> Command {
    Command::Answer { thread: thread.into(), ask: ask.into(), decision }
}

#[ignore = "devices_steer_the_real_app runs it, as a process of its own"]
#[tokio::test(flavor = "multi_thread")]
async fn alone() {
    // By itself it would use the state of whoever runs the tests.
    let Some(dir) = std::env::var_os(ALONE).map(std::path::PathBuf::from) else { return };
    assert!(folder().starts_with(&dir), "{}", folder().display());

    // Off, there is nothing: no key, no list of devices, no host.
    let (app, _) = App::new();
    assert!(!app.link.wanted && !app.link.starting && !folder().exists());

    // On, as the window's loop would do it.
    let (host, events) = Host::start(&folder(), "Mac mini").await.unwrap();
    let mut desk = Desk { app, events, allow: Level::View, numbers: vec![] };
    desk.tell(Msg::Link(LinkMsg::Toggle(true)));
    desk.tell(Msg::Link(LinkMsg::Started(Ok(Arc::new(host)))));
    assert!(Book::open(&folder()).unwrap().enabled(), "it is on again after the next start");

    let work = dir.join("work");
    let secret = dir.join("secret");
    for d in [&work, &secret] {
        std::fs::create_dir_all(d).unwrap();
    }
    let store = &mut desk.app.store;
    let project = store.add_project(&work).unwrap();
    let hidden = store.add_project(&secret).unwrap();
    store.state.projects.iter_mut().find(|p| p.id == hidden).unwrap().hidden = true;
    let [one, two, three, unseen] = [&project, &project, &project, &hidden].map(|p| store.add_thread(p, ProviderKind::Claude).unwrap());
    // Turns count from one.
    let (mut heard_one, mut heard_two) = (desk.turn(&one), desk.turn(&two));

    let mut phone = desk.pair("Phone", Level::Reply).await;
    let mut tablet = desk.pair("Tablet", Level::Reply).await;
    assert_ne!(desk.numbers[0], desk.numbers[1]);
    let mut watcher = desk.pair("Watcher", Level::View).await;
    let mut owner = desk.pair("Laptop", Level::Full).await;

    // An approval is answered once: by two devices at the same time.
    desk.agent(&one, 1, leave("leave-1"));
    desk.agent(&two, 2, leave("leave-1"));
    desk.during(async { tokio::join!(phone.watch(&one), tablet.watch(&one)) }).await;
    let (a, b) = desk.during(async { tokio::join!(phone.asked("leave-1"), tablet.asked("leave-1")) }).await;
    assert_eq!((a.detail.as_str(), a.answered), ("rm -r build", false));
    assert_eq!(a, b);
    let yes = phone.ask(answer(&one, "leave-1", wire::Decision::Approve));
    let no = tablet.ask(answer(&one, "leave-1", wire::Decision::Decline));
    let (yes, no) = desk.during(async { tokio::join!(yes, no) }).await;
    assert!(yes.is_ok() != no.is_ok(), "one of the two: {yes:?} {no:?}");
    let won = if yes.is_ok() { Decision::Approve } else { Decision::Decline };
    assert_eq!(yes.and(no).unwrap_err(), OVER);
    // By a click here, while the agent has yet to go on.
    desk.tell(Msg::Answer(one.clone(), "leave-1".into(), Decision::Approve));
    // By the same device again.
    assert_eq!(desk.during(phone.ask(answer(&one, "leave-1", wire::Decision::Approve))).await.unwrap_err(), OVER);
    let took = heard_one.try_recv().unwrap();
    assert_eq!((took.id.as_str(), took.decision), ("leave-1", won));
    assert!(heard_one.try_recv().is_err(), "the agent hears one answer");
    // Both devices see that it is answered.
    desk.during(async { tokio::join!(phone.hear(|_, v, _| v.waits.asks[0].answered.then_some(())), tablet.hear(|_, v, _| v.waits.asks[0].answered.then_some(()))) }).await;

    // Another agent's request may have the same name: it is another request. This time the click
    // comes first.
    assert!(heard_two.try_recv().is_err());
    desk.tell(Msg::Answer(two.clone(), "leave-1".into(), Decision::ApproveForSession));
    assert_eq!(desk.during(phone.ask(answer(&two, "leave-1", wire::Decision::Decline))).await.unwrap_err(), OVER);
    assert_eq!(heard_two.try_recv().unwrap().decision, Decision::ApproveForSession);
    assert!(heard_two.try_recv().is_err());

    // Once the agent has gone on nobody waits for it, and its next request is a new one.
    desk.agent(&one, 1, AgentEvent::AskGone("leave-1".into()));
    assert_eq!(desk.during(phone.ask(answer(&one, "leave-1", wire::Decision::Approve))).await.unwrap_err(), OVER);
    desk.agent(&one, 1, leave("leave-1"));
    assert!(desk.during(phone.ask(answer(&one, "leave-1", wire::Decision::Approve))).await.is_ok());
    assert_eq!(heard_one.try_recv().unwrap().decision, Decision::Approve);
    desk.agent(&one, 1, AgentEvent::AskGone("leave-1".into()));

    // The same goes for questions, and what was answered stays in the thread.
    let options = ["Red", "Blue"].map(|l| Choice { label: l.into(), description: String::new() }).into();
    let question = Question { header: "Color".into(), question: "Which color?".into(), options, multi: false, choices_only: false };
    let which = |id: &str, later: bool| AgentEvent::Ask(Ask { id: id.into(), kind: AskKind::Questions, tool: "question".into(), questions: vec![question.clone()], later, ..Default::default() });
    desk.agent(&one, 1, which("ask-1", false));
    let put = desk.during(tablet.asked("ask-1")).await;
    assert_eq!((put.questions[0].question.as_str(), put.offers.len()), ("Which color?", 0));
    let give = |thread: &str, ask: &str, label: &str| Command::Questions { thread: thread.into(), ask: ask.into(), answers: vec![wire::Picked { question: "Which color?".into(), answers: vec![label.into()] }] };
    assert!(desk.during(tablet.ask(give(&one, "ask-1", "Blue"))).await.is_ok());
    assert_eq!(desk.during(phone.ask(give(&one, "ask-1", "Red"))).await.unwrap_err(), OVER);
    assert_eq!(heard_one.try_recv().unwrap().answers, [("Which color?".to_owned(), "Blue".to_owned())]);
    assert!(heard_one.try_recv().is_err());
    assert_eq!(desk.app.thread(&one).unwrap().answered[0].pairs[0].1, "Blue");
    desk.agent(&one, 1, AgentEvent::AskGone("ask-1".into()));

    // A question that its agent does not wait on. The composer takes the answer meanwhile, but
    // what the agent does wait on comes first, and the answer begun comes back after it.
    let _heard_three = desk.turn(&three);
    desk.app.active_thread = Some(three.clone());
    desk.types("and the docs");
    let step = |id: &str| AgentEvent::ToolUse { id: id.into(), name: polaris_core::questions::TOOL.into(), summary: "Which color?".into() };
    desk.agent(&three, 3, step("m-1"));
    desk.agent(&three, 3, which("m-1", true));
    let stands = |desk: &Desk| {
        let t = desk.app.thread(&three).unwrap();
        (desk.app.editor.text().trim().to_owned(), t.draft.clone(), t.put_by.clone(), desk.app.waits_for(&three))
    };
    let of = |typed: &str, put_by: &str, waits| (typed.to_owned(), typed.to_owned(), put_by.to_owned(), waits);
    assert_eq!(stands(&desk), of("", "and the docs", Some(Status::Input)));
    desk.types("green");
    desk.agent(&three, 3, leave("leave-2"));
    assert_eq!(stands(&desk), of("and the docs", "", Some(Status::Approval)));
    desk.agent(&three, 3, AgentEvent::AskGone("leave-2".into()));
    assert_eq!(stands(&desk), of("green", "and the docs", Some(Status::Input)));
    // It stays when the turn is over, and when Polaris was closed. Then what was typed is all
    // put by. A thread that asks is in sight, even one that was snoozed.
    desk.agent(&three, 3, AgentEvent::Done);
    assert_eq!(stands(&desk), of("green", "and the docs", Some(Status::Input)));
    let now = polaris_core::model::now_secs();
    desk.tell(Msg::Snooze(three.clone(), now + 3600));
    assert_eq!(desk.app.place(desk.app.thread(&three).unwrap(), now), polaris_core::settle::Place::Active);
    desk.app.persist();
    let (again, _) = App::new();
    assert_eq!(again.question_of(&three).map(|(ask, _)| (ask.id.as_str(), ask.later)), Some(("m-1", true)));
    assert_eq!(again.thread(&three).map(|t| (t.draft.as_str(), t.put_by.as_str())), Some(("", "and the docs\n\ngreen")));
    // The answer is a message like any other, and is given once.
    desk.during(tablet.watch(&three)).await;
    desk.during(tablet.asked("m-1")).await;
    assert!(desk.during(tablet.ask(give(&three, "m-1", "Blue"))).await.is_ok());
    assert_eq!(desk.during(phone.ask(give(&three, "m-1", "Red"))).await.unwrap_err(), OVER);
    let t = desk.app.thread(&three).unwrap();
    assert!(matches!(t.messages.last(), Some(Message::User { text, steer: false, .. }) if text == "Which color?\nBlue"), "{:?}", t.messages.last());
    assert!(desk.app.running.contains_key(&three) && t.open_questions.is_empty());
    assert_eq!((t.answered[0].id.as_str(), t.answered[0].pairs[0].1.as_str()), ("m-1", "Blue"));
    assert_eq!(stands(&desk), of("and the docs\n\ngreen", "", None));
    // While its agent is at work the answer waits behind that, as a message would. Another
    // question is put away unanswered, a third goes with the thread that is settled.
    desk.agent(&three, 4, which("m-2", true));
    desk.agent(&three, 4, which("m-3", true));
    assert!(desk.during(tablet.ask(give(&three, "m-2", "Red"))).await.is_ok());
    assert_eq!(desk.app.thread(&three).unwrap().queued[0].text, "Which color?\nRed");
    desk.tell(Msg::Question(crate::app::QuestionMsg::Dismiss("m-2".into())));
    assert_eq!(desk.app.question_of(&three).map(|(ask, _)| ask.id.as_str()), Some("m-3"), "that one is over already");
    desk.tell(Msg::Question(crate::app::QuestionMsg::Dismiss("m-3".into())));
    assert_eq!(stands(&desk), of("and the docs\n\ngreen", "", None));
    desk.agent(&three, 4, which("m-4", true));
    desk.tell(Msg::Settle(three.clone(), true));
    let t = desk.app.thread(&three).unwrap();
    assert!(t.open_questions.is_empty() && t.answered.len() == 2 && desk.app.question_of(&three).is_none());
    // The limit that cut a turn short is what it ended on, also when the turn took a while.
    let t = desk.app.store.thread_mut(&three).unwrap();
    t.messages.extend([Message::Error { text: "Usage limit reached: it resets at 18:00.".into() }, Message::Worked { secs: 3, stopped: false }]);
    assert!(desk.app.out_of_usage());
    desk.app.store.thread_mut(&three).unwrap().messages.push(Message::User { text: "Go on.".into(), attachments: vec![], at: None, steer: false });
    assert!(!desk.app.out_of_usage());

    // What is said to Codex goes into the turn that runs. Nothing is stopped for it: what it is
    // writing it finishes where it began, and what it waits for it still waits for.
    let four = desk.app.store.add_thread(&project, ProviderKind::Codex).unwrap();
    let mut leave_four = desk.turn(&four);
    let (tx, mut heard_four) = unbounded_channel();
    desk.app.steer_tx.insert(four.clone(), tx);
    let talk = |desk: &Desk| -> Vec<String> {
        let line = |m: &Message| match m {
            Message::User { text, steer, .. } => Some(format!("{}: {text}", if *steer { "aside" } else { "asked" })),
            Message::Assistant { text, .. } => Some(format!("said: {text}")),
            Message::Thinking { text } => Some(format!("thought: {text}")),
            Message::Tool { name, .. } => Some(format!("did: {name}")),
            Message::Error { text } => Some(format!("failed: {text}")),
            _ => None,
        };
        desk.app.thread(&four).unwrap().messages.iter().filter_map(line).collect()
    };
    let aside = |text: &str| Command::Send { thread: four.clone(), text: text.into(), steer: true };
    let words = |text: &str| AgentEvent::Text(text.into());
    desk.agent(&four, 5, AgentEvent::Thinking("It is **about".into()));
    assert!(desk.during(phone.ask(aside("in main.rs"))).await.is_ok());
    assert_eq!(heard_four.try_recv().unwrap().prompt, "in main.rs");
    desk.agent(&four, 5, AgentEvent::Thinking(" the queue**".into()));
    desk.agent(&four, 5, AgentEvent::Said);
    desk.agent(&four, 5, AgentEvent::Thinking("Only main.rs".into()));
    desk.agent(&four, 5, words("The queue dr"));
    assert!(desk.during(tablet.ask(aside("quickly"))).await.is_ok());
    desk.agent(&four, 5, words("ains."));
    desk.agent(&four, 5, AgentEvent::Said);
    desk.agent(&four, 5, words("\n\nRight away."));
    desk.agent(&four, 5, leave("leave-3"));
    assert!(desk.during(phone.ask(aside("only that"))).await.is_ok());
    let so_far = ["asked: Tidy up", "thought: It is **about the queue**", "aside: in main.rs", "thought: Only main.rs", "said: The queue drains.", "aside: quickly", "said: Right away.", "aside: only that"];
    assert_eq!(talk(&desk), so_far);
    assert_eq!(desk.app.waits_for(&four), Some(Status::Approval));
    desk.tell(Msg::Answer(four.clone(), "leave-3".into(), Decision::Approve));
    assert_eq!(leave_four.try_recv().unwrap().id, "leave-3");
    desk.agent(&four, 5, AgentEvent::AskGone("leave-3".into()));
    // So does the answer to a question that it does not wait on.
    desk.agent(&four, 5, step("m-1"));
    desk.agent(&four, 5, which("m-1", true));
    assert!(desk.during(tablet.ask(give(&four, "m-1", "Blue"))).await.is_ok());
    let heard: Vec<String> = std::iter::from_fn(|| heard_four.try_recv().ok()).map(|said| said.prompt).collect();
    assert_eq!(heard, ["quickly", "only that", "Which color?\nBlue"]);
    assert!(desk.app.thread(&four).unwrap().queued.is_empty());
    // A turn does not change what it runs with: with another model picked it is stopped, and
    // the next goes on for it, as with the agents that hear nothing while they work.
    desk.app.store.thread_mut(&four).unwrap().fast = true;
    assert!(desk.during(phone.ask(aside("and test it"))).await.is_ok());
    assert!(heard_four.try_recv().is_err() && desk.app.running.contains_key(&four));
    desk.agent(&four, 5, words("Too late."));
    desk.agent(&four, 6, words("Tested."));
    assert_eq!(talk(&desk)[8..], ["did: AskUserQuestion", "aside: Which color?\nBlue", "aside: and test it", "said: Tested."]);
    // One that is over hears nothing either.
    desk.agent(&four, 6, AgentEvent::Done);
    assert!(desk.during(phone.ask(aside("thanks"))).await.is_ok());
    assert_eq!(talk(&desk).last().unwrap(), "asked: thanks");
    desk.app.active_thread = None;
    desk.during(tablet.watch(&one)).await;

    // Each device does what its level allows, in the threads it can see.
    let write = |text: &str| Command::Send { thread: one.clone(), text: text.into(), steer: false };
    assert!(desk.during(watcher.ask(write("hello"))).await.unwrap_err().contains("View only"));
    assert!(desk.during(phone.ask(write("  hello "))).await.is_ok());
    assert_eq!(desk.app.thread(&one).unwrap().queued[0].text, "hello", "it waits behind the turn");
    desk.during(tablet.hear(|_, v, _| (v.waits.queued == ["hello"]).then_some(()))).await;
    assert!(desk.during(phone.ask(Command::Send { thread: unseen.clone(), text: "hello".into(), steer: false })).await.unwrap_err() == GONE);
    for command in [Command::Stop { thread: unseen.clone() }, answer(&unseen, "leave-1", wire::Decision::Approve)] {
        assert_eq!(desk.during(phone.ask(command)).await.unwrap_err(), GONE, "a hidden project's threads are not there");
    }
    let names: Vec<String> = desk.during(watcher.hear(|o, _, _| (!o.projects.is_empty()).then(|| o.projects.iter().map(|p| p.name.clone()).collect()))).await;
    assert_eq!(names, ["work"]);

    // Who may not give a thread Full access does not start one with it.
    let begin = || Command::NewThread { project: project.clone(), text: "Look around".into() };
    let asks_first = desk.during(phone.ask(begin())).await.unwrap().unwrap();
    let acts = desk.during(owner.ask(begin())).await.unwrap().unwrap();
    let access = |id: &str| desk.app.thread(id).unwrap().access;
    assert_eq!((access(&asks_first), access(&acts)), (Access::Supervised, Access::Full));
    let full = || Command::Access { thread: asks_first.clone(), access: "full".into() };
    assert!(desk.during(phone.ask(full())).await.is_err());
    assert_eq!(desk.app.thread(&asks_first).unwrap().access, Access::Supervised);
    assert!(desk.during(owner.ask(full())).await.is_ok());
    assert_eq!(desk.app.thread(&asks_first).unwrap().access, Access::Full);

    // A stop is a stop here, and what was queued waits.
    assert!(desk.during(phone.ask(Command::Stop { thread: one.clone() })).await.is_ok());
    assert!(!desk.app.running.contains_key(&one) && desk.app.thread(&one).unwrap().queue_waits());
    assert!(desk.during(phone.ask(Command::Stop { thread: one.clone() })).await.is_err());

    // A plan is seen as one, and is carried out once.
    let t = desk.app.store.thread_mut(&two).unwrap();
    t.messages.push(Message::Tool { id: "plan-1".into(), name: "ExitPlanMode".into(), summary: String::new(), output: None, is_error: false });
    t.propose("plan-1", "# Tidy up\n\n1. Sweep.".into());
    t.plan_mode = true;
    desk.app.store.state.settings.plan_mode = true;
    desk.tell(Msg::Answer(two.clone(), "leave-1".into(), Decision::Approve));
    desk.agent(&two, 2, AgentEvent::Done);
    desk.during(tablet.watch(&two)).await;
    let plan = desk.during(tablet.hear(|_, v, _| v.messages.iter().find_map(|m| if let wire::Message::Plan { id, text, waits: true } = m { Some((id.clone(), text.clone())) } else { None }))).await;
    assert_eq!(plan, ("plan-1".to_owned(), "# Tidy up\n\n1. Sweep.".to_owned()));
    let go = || Command::Implement { thread: two.clone(), plan: "plan-1".into() };
    assert!(desk.during(tablet.ask(go())).await.is_ok());
    assert!(desk.app.running.contains_key(&two));
    assert!(desk.during(tablet.ask(go())).await.unwrap_err().contains("not wait"));

    // A device that is removed is out at once, and stays out.
    let id = desk.app.link.host.as_ref().unwrap().devices().iter().find(|d| d.name == "Phone").unwrap().id.clone();
    desk.tell(Msg::Link(LinkMsg::Remove(id)));
    let ended = async { while phone.news.recv().await.is_some() {} };
    desk.during(ended).await;

    // A relay: what cannot be one is said in the form.
    let fill = |desk: &mut Desk, at: usize, text: &str| desk.tell(Msg::Link(LinkMsg::Type(at, text.into())));
    desk.tell(Msg::Link(LinkMsg::Form(true)));
    fill(&mut desk, 0, "http://relay.example.com");
    fill(&mut desk, 1, "s3cret");
    desk.tell(Msg::Link(LinkMsg::SaveRelay));
    assert!(desk.app.link.form.as_ref().unwrap().error.as_ref().unwrap().contains("https://"));
    // One that can be is kept, and the devices hear of it before the computer starts anew with it.
    // (Nobody answers there.)
    fill(&mut desk, 0, "https://127.0.0.1:1");
    assert!(desk.app.link.form.as_ref().unwrap().error.is_none());
    desk.tell(Msg::Link(LinkMsg::SaveRelay));
    assert!(desk.app.link.form.is_none());
    let relay = desk.during(tablet.hear(|_, _, m| if let Some(ToDevice::Place { relay, .. }) = m { relay.clone() } else { None })).await;
    assert_eq!((relay.url.as_str(), relay.token.as_str()), ("https://127.0.0.1:1/", "s3cret"));
    desk.tell(Msg::Link(LinkMsg::Restart));
    assert!(desk.app.link.host.is_none() && desk.app.link.wanted && desk.app.link.starting);
    let ended = async { while tablet.news.recv().await.is_some() {} };
    tokio::time::timeout(Duration::from_secs(20), ended).await.unwrap();
    let (host, events) = Host::start(&folder(), "Mac mini").await.unwrap();
    assert_eq!((host.place().relay, host.devices().len()), (Some(relay), 3));
    desk.events = events;
    desk.tell(Msg::Link(LinkMsg::Started(Ok(Arc::new(host)))));
    desk.tell(Msg::Link(LinkMsg::DropRelay));
    assert_eq!(desk.app.link.host.as_ref().unwrap().place().relay, None);
    let mut tablet = desk.pair("Tablet", Level::Reply).await;

    // Off, everybody is.
    desk.tell(Msg::Link(LinkMsg::Toggle(false)));
    let ended = async { while tablet.news.recv().await.is_some() {} };
    tokio::time::timeout(Duration::from_secs(20), ended).await.unwrap();
    assert!(!Book::open(&folder()).unwrap().enabled() && desk.app.link.host.is_none());
}
