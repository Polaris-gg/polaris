//! Polaris Link in the app: Settings → Connections → "Your devices", what paired devices see,
//! and what they ask for. The connections themselves are `polaris-link`'s.
//!
//! The window owns all state, so a device's command is carried out here, by the same functions
//! as a click. What devices see is copied out of the state a few times a second at most, and
//! only while one is connected.

use crate::app::*;
use crate::settings_view::{card, copy_button, setting_row, small_button};
use crate::sidebar::Status;
use crate::theme::Tokens;
use crate::ui;
use crate::uifont::text;
use crate::view::*;
use iced::widget::{column, container, image, row, space};
use iced::{Alignment, Length, Task};
use polaris_core::catalog::Access;
use polaris_core::model::{Message, Queued, Thread};
use polaris_core::provider::{Ask, AskKind, Decision};
use polaris_core::questions::Draft;
use polaris_core::queue::Mode;
use polaris_link::book::Book;
use polaris_link::host::{Host, HostEvent, PAIRING, PairAsk};
use polaris_link::relay::{Relay, Relayed};
use polaris_link::wire::{self, Command, Level};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How often devices are told what is new, at most.
const PACE: Duration = Duration::from_millis(100);
/// The threads devices see: this many, the latest.
const THREADS: usize = 200;
/// The messages of a thread that are kept on show: the last ones, this many or a few more. A
/// device asks for earlier ones by the hundred.
const MESSAGES: usize = 200;
const EARLIER: usize = 100;
/// What toasts about a device that wants to come in go by.
const TOPIC: &str = "pairing";
/// Devices that are connected hear of another relay within this time, before the host starts anew
/// with it.
const NEWS: Duration = Duration::from_secs(1);

/// An event on its way through a message, which has to be `Clone`: taken out once.
pub type Parcel = Arc<Mutex<Option<HostEvent>>>;

#[derive(Debug, Clone)]
pub enum LinkMsg {
    Toggle(bool),
    Started(Result<Arc<Host>, String>),
    Event(Parcel),
    Pair,
    EndPair,
    /// The access picked for a device that asks to be paired.
    Pick(u64, Level),
    Decide(u64, bool),
    SetLevel(String, Level),
    Remove(String),
    /// A server is being set up or changed, or none any more.
    Form(Option<Server>),
    /// Something was typed there: the address (0), or the token or the key (1).
    Type(usize, String),
    Save,
    Drop(Server),
    /// Show a notification on the phones that want them.
    Test,
    /// What came of one, by the device. `true`: it was a test.
    Told(bool, Result<Vec<(String, polaris_link::push::Reply)>, String>),
    /// Start anew, with the relay that was set.
    Restart,
    /// Look whether there is something new to tell.
    Look,
}

/// A server of the user's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Server {
    /// Devices that are elsewhere come in through it.
    Relay,
    /// It has notifications shown on phones.
    Push,
}

#[derive(Default)]
pub struct Link {
    /// It is on, or about to be.
    wanted: bool,
    /// The host is being started: a second one would find its port taken.
    starting: bool,
    host: Option<Arc<Host>>,
    /// Why it is not on.
    error: Option<String>,
    /// The pairing link on show.
    ticket: Option<Shown>,
    /// The server being set up.
    form: Option<Form>,
    pub notices: notices::Notices,
    asks: Vec<PairAsk>,
    picks: HashMap<u64, Level>,
    /// Devices that are connected now.
    online: HashSet<String>,
    /// What each watched thread was when it was last told of. Nothing: it was not there.
    marks: HashMap<String, Option<u64>>,
    told: Option<Instant>,
    /// A look is on its way.
    due: bool,
}

/// A server's address, and its token or key, as typed so far, and what is wrong with them.
struct Form {
    of: Server,
    typed: [String; 2],
    error: Option<String>,
}

/// A pairing link and its QR code, which is drawn `side` wide and high.
struct Shown {
    link: String,
    code: image::Handle,
    side: f32,
}

impl Link {
    /// Lets no device in any more, until it is turned on again or the app starts anew.
    pub fn stop(&mut self) {
        if let Some(h) = &self.host {
            h.stop();
        }
        *self = Link { starting: self.starting, ..Link::default() };
    }
}

fn folder() -> std::path::PathBuf {
    polaris_core::store::home_dir().join("link")
}

fn start() -> Task<Msg> {
    let stream = iced::stream::channel(64, async move |mut out: iced::futures::channel::mpsc::Sender<Msg>| {
        use iced::futures::SinkExt;
        let name = polaris_core::platform::computer_name();
        match Host::start(&folder(), &name).await {
            Err(e) => drop(out.send(Msg::Link(LinkMsg::Started(Err(format!("{e:#}"))))).await),
            Ok((host, mut events)) => {
                let _ = out.send(Msg::Link(LinkMsg::Started(Ok(Arc::new(host))))).await;
                while let Some(e) = events.recv().await {
                    let _ = out.send(Msg::Link(LinkMsg::Event(Arc::new(Mutex::new(Some(e)))))).await;
                }
            }
        }
    });
    Task::run(stream, |m| m)
}

/// The picture of a QR code. (iced's own widget for it stays on screen after it is gone where
/// there is no graphics card.) Black on white in every theme: cameras expect that.
fn qr(link: String) -> anyhow::Result<Shown> {
    /// Pixels to a square: half as many are shown, so that it stays sharp on a fine screen.
    const SCALE: usize = 8;
    /// Squares of white around the code.
    const EDGE: usize = 4;
    let code = qrcode::QrCode::with_error_correction_level(&link, qrcode::EcLevel::L)?;
    let (n, squares) = (code.width(), code.to_colors());
    let side = (n + 2 * EDGE) * SCALE;
    let dark = |x: usize, y: usize| {
        let (Some(x), Some(y)) = ((x / SCALE).checked_sub(EDGE), (y / SCALE).checked_sub(EDGE)) else { return false };
        x < n && y < n && squares[y * n + x] == qrcode::Color::Dark
    };
    let pixels: Vec<u8> = (0..side * side).flat_map(|i| if dark(i % side, i / side) { [0, 0, 0, 255] } else { [255; 4] }).collect();
    Ok(Shown { link, code: image::Handle::from_rgba(side as u32, side as u32, pixels), side: side as f32 / 2.0 })
}

/// A text out of the state, no more of it than is sent: `polaris-link` cuts the last of it and
/// marks the place.
fn some(s: &str) -> String {
    s[..s.floor_char_boundary(wire::TEXT + 4)].to_owned()
}

fn message(m: &Message) -> wire::Message {
    match m {
        Message::User { text, attachments, steer, .. } => wire::Message::User { text: some(&polaris_core::context::readable(text)), files: attachments.iter().map(|a| a.name.clone()).collect(), steer: *steer },
        Message::Assistant { text, .. } => wire::Message::Assistant { text: some(text) },
        Message::Thinking { text } => wire::Message::Thinking { text: some(text) },
        Message::Tool { id, name, summary, output, is_error } => {
            // A device shows it on a line.
            let summary = polaris_core::unseen::line(summary, 160);
            wire::Message::Tool { id: id.clone(), name: name.clone(), summary, output: output.as_deref().map(some), is_error: *is_error }
        }
        Message::Error { text } => wire::Message::Error { text: some(text) },
        Message::Changes { files } => wire::Message::Changes { files: files.iter().map(|f| wire::File { path: f.path.clone(), added: f.added as u32, removed: f.removed as u32 }).collect(), more: 0 },
        Message::Worked { secs, stopped } => wire::Message::Worked { secs: *secs, stopped: *stopped },
    }
}

/// Notes what a message is. Its texts only grow or are filled in, so their length and their last
/// words do for all of them.
fn note(m: &Message, h: &mut impl Hasher) {
    let mut words = |s: &str| (s.len(), &s.as_bytes()[s.len().saturating_sub(16)..]).hash(h);
    match m {
        Message::User { text, .. } | Message::Assistant { text, .. } | Message::Thinking { text } | Message::Error { text } => words(text),
        Message::Tool { summary, output, .. } => {
            words(summary);
            words(output.as_deref().unwrap_or("\0"));
        }
        Message::Changes { files } => files.iter().for_each(|f| (&f.path, f.added, f.removed).hash(h)),
        Message::Worked { secs, stopped } => (secs, stopped).hash(h),
    }
}

/// The place of the first message that is kept on show. It moves on in steps, so that most
/// updates only add at the end.
fn first(messages: usize) -> usize {
    messages.saturating_sub(MESSAGES) / 50 * 50
}

/// An answer that a device can give. Leave for good is given at the computer only.
fn decision(d: Decision) -> Option<wire::Decision> {
    match d {
        Decision::Approve => Some(wire::Decision::Approve),
        Decision::ApproveForSession => Some(wire::Decision::ApproveForSession),
        Decision::AlwaysAllow => None,
        Decision::Decline => Some(wire::Decision::Decline),
        Decision::Cancel => Some(wire::Decision::Cancel),
    }
}

/// `by`: the helper of the thread's agent that asks, if it is one.
fn ask(a: &Ask, by: Option<&str>, answered: bool) -> wire::Ask {
    let questions = a.kind == AskKind::Questions;
    wire::Ask {
        id: a.id.clone(),
        title: by.map_or_else(|| a.kind.label().to_owned(), |by| format!("{} · {by}", a.kind.label())),
        tool: a.tool.clone(),
        // As here: signs that nobody sees are written out.
        detail: some(&polaris_core::unseen::written_out(&a.detail)),
        offers: if questions { vec![] } else { a.offered().into_iter().filter_map(|o| Some(wire::Offer { decision: decision(o.decision)?, label: o.label, warning: o.warning })).collect() },
        questions: a
            .questions
            .iter()
            .map(|q| wire::Question {
                header: q.header.clone(),
                question: q.question.clone(),
                options: q.options.iter().map(|o| wire::Choice { label: o.label.clone(), description: o.description.clone() }).collect(),
                multi: q.multi,
                choices_only: q.choices_only,
            })
            .collect(),
        answered,
        cut: false,
    }
}

/// A device's answers to an agent's questions, by the same rules as those given here.
fn answers(a: &Ask, given: &[wire::Picked]) -> Result<Vec<(String, String)>, String> {
    let mut draft = Draft::new(&a.questions);
    for (i, q) in a.questions.iter().enumerate() {
        let Some(wire::Picked { answers: picked, .. }) = given.iter().find(|p| p.question == q.question) else { continue };
        let mut taken = HashSet::new();
        for label in picked.iter().filter(|l| taken.insert(l.as_str())) {
            if q.options.iter().any(|o| o.label == *label) {
                draft.toggle(&a.questions, i, label);
            } else if q.choices_only || picked.len() > 1 {
                return Err(format!("\u{201c}{label}\u{201d} is not one of the options."));
            } else {
                draft.set_custom(i, label);
            }
        }
    }
    draft.answers(&a.questions).ok_or_else(|| "Every question needs an answer.".into())
}

const GONE: &str = "That thread is not there any more.";
const OVER: &str = "That request was answered already, or the agent no longer waits for it.";

impl App {
    /// Starts to listen for devices, if that was on when Polaris closed.
    pub fn link_boot(&mut self) -> Task<Msg> {
        match Book::open(&folder()) {
            Ok(book) if book.enabled() => self.link_update(LinkMsg::Toggle(true)),
            Ok(_) => Task::none(),
            Err(e) => {
                self.link.error = Some(format!("{e:#}"));
                Task::none()
            }
        }
    }

    pub fn link_update(&mut self, msg: LinkMsg) -> Task<Msg> {
        let host = self.link.host.clone();
        let mut done = Ok(());
        match msg {
            LinkMsg::Toggle(true) => {
                (self.link.wanted, self.link.error) = (true, None);
                if host.is_none() && !std::mem::replace(&mut self.link.starting, true) {
                    return start();
                }
            }
            LinkMsg::Toggle(false) => {
                if let Some(h) = &host {
                    done = h.set_enabled(false);
                }
                self.link.stop();
                self.hush(TOPIC);
            }
            LinkMsg::Started(started) => {
                self.link.starting = false;
                match started {
                    Err(e) => (self.link.wanted, self.link.error) = (false, Some(e)),
                    // It was switched off again meanwhile.
                    Ok(h) if !self.link.wanted => h.stop(),
                    Ok(h) => {
                        done = h.set_enabled(true);
                        self.link.host = Some(h);
                    }
                }
            }
            LinkMsg::Event(parcel) => {
                let event = parcel.lock().ok().and_then(|mut p| p.take());
                if let (Some(event), Some(h)) = (event, &host) {
                    return self.link_event(event, h);
                }
            }
            LinkMsg::Pair => {
                if let Some(h) = &host {
                    match qr(h.pair().to_string()) {
                        Ok(shown) => {
                            self.link.ticket = Some(shown);
                            // It goes from the screen when it is of no use any more.
                            return Task::perform(tokio::time::sleep(PAIRING), |()| Msg::Link(LinkMsg::Look));
                        }
                        Err(e) => done = Err(e),
                    }
                }
            }
            LinkMsg::EndPair => {
                self.link.ticket = None;
                if let Some(h) = &host {
                    h.end_pairing();
                }
            }
            LinkMsg::Pick(key, level) => drop(self.link.picks.insert(key, level)),
            LinkMsg::Decide(key, yes) => {
                let level = self.link.picked(key);
                self.link_asked(key);
                if let Some(h) = &host {
                    h.decide(key, yes.then_some(level));
                }
            }
            LinkMsg::SetLevel(id, level) => {
                if let Some(h) = &host {
                    done = h.set_level(&id, level);
                }
            }
            LinkMsg::Remove(id) => {
                if let Some(h) = &host {
                    done = h.remove(&id);
                }
            }
            LinkMsg::Form(of) => {
                let known = |of| match of {
                    Server::Relay => host.and_then(|h| h.place().relay).map(|r| [r.url, r.token]),
                    Server::Push => host.and_then(|h| h.push()).map(|p| [p.at, p.key]),
                };
                self.link.form = of.map(|of| Form { of, typed: known(of).unwrap_or_default(), error: None });
            }
            LinkMsg::Type(i, text) => {
                if let Some(f) = &mut self.link.form {
                    (f.typed[i], f.error) = (text, None);
                }
            }
            LinkMsg::Save => {
                if let Some(f) = &mut self.link.form {
                    let [at, secret] = &f.typed;
                    let wrong = match f.of {
                        Server::Relay => match Relay::new(at, secret) {
                            Ok(relay) => return self.link_relay(Some(relay)),
                            Err(e) => e,
                        },
                        Server::Push => match polaris_link::push::Service::new(at, secret) {
                            Ok(service) => {
                                self.link_push(Some(service));
                                return Task::none();
                            }
                            Err(e) => e,
                        },
                    };
                    f.error = Some(wrong.to_string());
                }
            }
            LinkMsg::Drop(Server::Relay) => return self.link_relay(None),
            LinkMsg::Drop(Server::Push) => self.link_push(None),
            LinkMsg::Test => return self.link_send(polaris_link::push::What::Test),
            LinkMsg::Told(test, told) => self.link_told(test, told),
            LinkMsg::Restart => {
                if host.is_some() {
                    self.link.stop();
                    self.hush(TOPIC);
                    (self.link.wanted, self.link.starting) = (true, true);
                    return start();
                }
            }
            LinkMsg::Look => {
                // `link_tell` does the telling, after every message.
                self.link.due = false;
                if host.is_none_or(|h| !h.pairing()) {
                    self.link.ticket = None;
                }
            }
        }
        if let Err(e) = done {
            self.failed("Could not save your devices", e);
        }
        Task::none()
    }

    /// Takes another relay, or none.
    fn link_relay(&mut self, relay: Option<Relay>) -> Task<Msg> {
        let Some(host) = &self.link.host else { return Task::none() };
        let same = host.place().relay == relay;
        if let Err(e) = host.set_relay(relay) {
            self.failed("Could not save the relay", e);
            return Task::none();
        }
        self.link.form = None;
        if same { Task::none() } else { Task::perform(tokio::time::sleep(NEWS), |()| Msg::Link(LinkMsg::Restart)) }
    }

    fn link_event(&mut self, event: HostEvent, host: &Host) -> Task<Msg> {
        match event {
            HostEvent::PairAsk(ask) => {
                // The code is used up: it gives way to the question.
                self.link.ticket = None;
                if self.page != Page::Settings(Section::Connections) {
                    self.remind(TOPIC, format!("\u{201c}{}\u{201d} wants to connect", ask.name), "Allow or decline it in Settings \u{2192} Connections.");
                }
                self.link.asks.push(ask);
            }
            HostEvent::PairGone(key) => self.link_asked(key),
            HostEvent::Devices => {
                self.link.online = host.online();
                self.link.told = None;
            }
            HostEvent::Look => {
                self.link.marks.clear();
                self.link.told = None;
            }
            HostEvent::Earlier { thread, before, reply } => {
                // Left unanswered where the thread is not that long any more.
                if let Some(t) = self.link_thread(&thread).filter(|t| before <= t.messages.len()) {
                    reply.send(self.link_messages(t, before.saturating_sub(EARLIER)..before));
                }
            }
            HostEvent::Trouble(why) => self.failed("Could not save your devices", why),
            // The card asks the host itself.
            HostEvent::Relay => {}
            HostEvent::Command { device, command, reply } => {
                let (outcome, task) = self.link_command(device.level, command);
                reply.send(outcome);
                self.link.told = None;
                return task;
            }
        }
        Task::none()
    }

    /// A device that wanted to come in was answered, or left.
    fn link_asked(&mut self, key: u64) {
        self.link.asks.retain(|a| a.key != key);
        self.link.picks.remove(&key);
        if self.link.asks.is_empty() {
            self.hush(TOPIC);
        }
    }

    /// A thread that devices see.
    fn link_thread(&self, id: &str) -> Option<&Thread> {
        self.thread(id).filter(|t| self.project(&t.project_id).is_some_and(|p| !p.hidden))
    }

    /// Does what a device asks for. That it may, the host has checked.
    fn link_command(&mut self, level: Level, command: Command) -> (Result<Option<String>, String>, Task<Msg>) {
        let no = |why: &str| (Err(why.to_owned()), Task::none());
        let ok = |task| (Ok(None), task);
        if command.thread().is_some_and(|id| self.link_thread(id).is_none()) {
            return no(GONE);
        }
        // What goes wrong shows here as a toast, too.
        let before = self.notes.latest();
        match command {
            // The host sees to these.
            Command::Watch { .. } | Command::Earlier | Command::Notify { .. } => ok(Task::none()),
            Command::Send { thread, text, steer } => {
                let message = Queued { text: text.trim().to_owned(), ..Queued::default() };
                if message.text.is_empty() {
                    return no("There is nothing to send.");
                }
                if self.rewinding(&thread) || self.rewind.as_ref().is_some_and(|r| r.thread_id == thread) {
                    return no("The thread is being taken back to an earlier message on the computer.");
                }
                if steer && self.question_of(&thread).is_some() {
                    return no("The agent has a question: answer that first.");
                }
                let (task, sent) = self.send_in(&thread, &message, if steer { Mode::Steer } else { Mode::Queue });
                if sent == Sent::Not { (Err(self.link_why(before)), task) } else { ok(task) }
            }
            Command::NewThread { project, text } => {
                let text = text.trim().to_owned();
                if self.project(&project).is_none_or(|p| p.hidden) {
                    return no("That project is not there any more.");
                }
                if text.is_empty() {
                    return no("There is nothing to send.");
                }
                let id = match self.store.add_thread(&project, self.provider) {
                    Ok(id) => id,
                    Err(e) => {
                        self.failed("Could not create thread", e);
                        return (Err(self.link_why(before)), Task::none());
                    }
                };
                // A new thread acts without asking. One that a device may not set to that has
                // to ask.
                if level < Level::Full && let Some(t) = self.store.thread_mut(&id) {
                    t.access = Access::Supervised;
                }
                let task = self.start_turn(id.clone(), text, vec![]);
                if self.thread(&id).is_none_or(|t| t.messages.is_empty()) {
                    let _ = self.store.delete_thread(&id);
                    return (Err(self.link_why(before)), task);
                }
                (Ok(Some(id)), task)
            }
            Command::Stop { thread } => {
                match self.stop_turn(&thread) {
                    Some(task) => ok(task),
                    // The turn has just ended, and what its agent left running is to stop, too.
                    None if self.end_rest(&thread) => ok(Task::none()),
                    None => no("No turn runs in that thread."),
                }
            }
            Command::Resume { thread } => {
                if self.running.contains_key(&thread) || !self.thread(&thread).is_some_and(Thread::queue_waits) {
                    return no("Nothing waits to be sent in that thread.");
                }
                let task = self.queue_resume(&thread);
                if self.running.contains_key(&thread) { ok(task) } else { (Err(self.link_why(before)), task) }
            }
            Command::Answer { thread, ask, decision: given } => {
                let Some(waits) = self.asks.get(&thread).and_then(|l| l.iter().find(|a| a.id == ask && a.kind != AskKind::Questions)) else { return no(OVER) };
                let Some(offer) = waits.offered().into_iter().find(|o| decision(o.decision) == Some(given)) else { return no("The agent does not take that answer.") };
                let (task, went) = self.answer_ask(&thread, &ask, offer.decision, vec![]);
                if went { ok(task) } else { no(OVER) }
            }
            Command::Questions { thread, ask, answers: given } => {
                // Leave to act comes first here, too.
                let Some((waits, _)) = self.question_of(&thread).filter(|(a, _)| a.id == ask) else { return no(OVER) };
                let later = waits.later;
                match answers(waits, &given) {
                    Err(e) => no(&e),
                    Ok(a) => match self.answer_ask(&thread, &ask, Decision::Approve, a) {
                        (task, true) => ok(task),
                        // The message that such an answer makes was not taken.
                        (task, false) if later => (Err(self.link_why(before)), task),
                        _ => no(OVER),
                    },
                }
            }
            Command::Implement { thread, plan } => {
                let Some(plan) = self.thread(&thread).and_then(|t| self.plan_waiting(t)).filter(|p| p.id == plan).cloned() else { return no("That plan does not wait any more.") };
                let (task, sent) = self.answer_plan(&thread, &plan, &Queued::default());
                if sent == Sent::Not { (Err(self.link_why(before)), task) } else { ok(task) }
            }
            Command::Access { thread, access } => {
                let Some(access) = Access::ALL.into_iter().find(|a| a.name() == access) else { return no("There is no such access mode.") };
                if let Some(t) = self.store.thread_mut(&thread) {
                    t.access = access;
                }
                self.persist();
                ok(Task::none())
            }
        }
    }

    /// Why the app did not do something, for the device that asked: what the toast here says
    /// since `before` in its title. What it says below may name folders, and stays here.
    fn link_why(&self, before: u64) -> String {
        match self.notes.title_after(before) {
            Some(title) => format!("{title}. Polaris on the computer says more."),
            None => "The agent could not be started.".into(),
        }
    }

    /// Tells connected devices what is new, at [`PACE`]. Called after every message.
    pub fn link_tell(&mut self) -> Task<Msg> {
        let Some(host) = self.link.host.clone().filter(|_| !self.link.online.is_empty()) else { return Task::none() };
        if self.link.told.is_some_and(|at| at.elapsed() < PACE) {
            if std::mem::replace(&mut self.link.due, true) {
                return Task::none();
            }
            return Task::perform(tokio::time::sleep(PACE), |()| Msg::Link(LinkMsg::Look));
        }
        self.link.told = Some(Instant::now());
        host.show(self.link_overview());
        let watched = host.watched();
        self.link.marks.retain(|id, _| watched.contains(id));
        for id in watched {
            let thread = self.link_thread(&id);
            let mark = thread.map(|t| self.link_mark(t));
            if self.link.marks.get(&id) != Some(&mark) {
                host.show_thread(&id, thread.map(|t| self.link_view(t)));
                self.link.marks.insert(id, mark);
            }
        }
        Task::none()
    }

    fn link_overview(&self) -> wire::Overview {
        let projects: Vec<_> = self.store.state.projects.iter().filter(|p| !p.hidden).map(|p| wire::Project { id: p.id.clone(), name: p.name.clone() }).collect();
        let shown: HashSet<&str> = projects.iter().map(|p| p.id.as_str()).collect();
        let mut threads: Vec<&Thread> = self.store.state.threads.iter().filter(|t| !t.messages.is_empty() && shown.contains(t.project_id.as_str())).collect();
        threads.sort_by_key(|t| std::cmp::Reverse(t.updated_at));
        let threads = threads.into_iter().take(THREADS).map(|t| self.link_info(t)).collect();
        wire::Overview { projects, threads }
    }

    fn link_info(&self, t: &Thread) -> wire::ThreadInfo {
        let status = match self.status_told(t) {
            // The turn is over: that its agent will go on by itself is not told to devices.
            Some(Status::Waiting) if t.unread => wire::Status::Done,
            None | Some(Status::Waiting) => wire::Status::Idle,
            Some(Status::Done) => wire::Status::Done,
            Some(Status::Failed | Status::Limited) => wire::Status::Failed,
            Some(Status::Working) => wire::Status::Working,
            Some(Status::Input) => wire::Status::Input,
            Some(Status::Approval) => wire::Status::Approval,
            Some(Status::PlanReady) => wire::Status::Plan,
        };
        wire::ThreadInfo {
            id: t.id.clone(),
            lead: t.lead.clone(),
            project: t.project_id.clone(),
            title: t.title.clone(),
            agent: t.provider.label().into(),
            model: t.model.clone(),
            access: t.access.name().into(),
            status,
            updated_at: t.updated_at,
            settled: t.settled == Some(true),
        }
    }

    fn link_waits(&self, t: &Thread) -> wire::Waits {
        wire::Waits {
            queued: t.queued.iter().map(|q| some(&q.text)).collect(),
            more_queued: 0,
            held: t.queue_waits(),
            asks: self.asks.get(&t.id).into_iter().flatten().map(|a| ask(a, t.asked_by(a), self.is_answered(&t.id, &a.id))).collect(),
        }
    }

    /// Changes whenever what devices see of a thread does.
    fn link_mark(&self, t: &Thread) -> u64 {
        let mut h = std::hash::DefaultHasher::new();
        format!("{:?}{:?}", self.link_info(t), self.link_waits(t)).hash(&mut h);
        t.plans.iter().for_each(|p| (&p.id, p.markdown.len(), p.status as u8).hash(&mut h));
        for m in &t.messages {
            std::mem::discriminant(m).hash(&mut h);
            note(m, &mut h);
        }
        h.finish()
    }

    fn link_view(&self, t: &Thread) -> wire::View {
        let start = first(t.messages.len());
        wire::View { info: self.link_info(t), waits: self.link_waits(t), start, messages: self.link_messages(t, start..t.messages.len()) }
    }

    fn link_messages(&self, t: &Thread, part: Range<usize>) -> Vec<wire::Message> {
        let waiting = self.plan_waiting(t).map(|p| p.id.as_str());
        let one = |m: &Message| match m {
            // The step that proposed a plan is where the plan is shown.
            Message::Tool { id, .. } if let Some(plan) = t.plan(id) => wire::Message::Plan { id: id.clone(), text: some(&plan.markdown), waits: waiting == Some(id) },
            m => message(m),
        };
        t.messages[part].iter().map(one).collect()
    }

    /// "Your devices", at the top of Settings → Connections.
    pub fn s_devices(&self, t: Tokens) -> El<'_> {
        let link = &self.link;
        let small = |s: String| text(s).size(t.s(12.0)).color(t.muted_foreground);
        let state = match (&link.host, link.wanted) {
            (Some(h), _) => place(h.place().at.iter().filter(|a| a.is_ipv4()).map(ToString::to_string).collect()),
            (None, true) => "Starting\u{2026}".into(),
            (None, false) => "Off. No other device can reach Polaris.".into(),
        };
        let mut rows = vec![setting_row(t, "Let paired devices connect", &state, ui::toggle(t, link.wanted, |on| Msg::Link(LinkMsg::Toggle(on))))];
        let taken = link.host.as_ref().and_then(|h| h.port_taken());
        let taken = taken.map(|port| format!("Another program uses port {port}, where your devices look for Polaris. Close it, then turn this off and on again."));
        if let Some(e) = link.error.clone().or(taken) {
            rows.push(container(text(e).size(t.s(12.0)).color(t.error_text)).padding([12, 16]).into());
        }
        let Some(host) = &link.host else { return card(t, Some("Your devices"), rows) };
        let relay = host.place().relay;

        for ask in &link.asks {
            let picked = link.picked(ask.key);
            let levels = ui::segments(t, Level::ALL.map(|l| (l.label().into(), None, l == picked, Some(Msg::Link(LinkMsg::Pick(ask.key, l))))));
            let words = column![
                text(format!("\u{201c}{}\u{201d} wants to connect", ask.name)).size(t.s(14.0)).font(crate::uifont::medium()).color(t.foreground),
                small("Allow it only if the device in your hand shows this number, too:".into()),
                text(spaced(&ask.number)).size(t.s(26.0)).font(crate::uifont::code_font()).color(t.foreground),
            ]
            .spacing(6);
            let decide = |yes| Msg::Link(LinkMsg::Decide(ask.key, yes));
            let buttons = row![levels, space::horizontal(), ui::btn("Decline").small().on(decide(false)).el(t), ui::btn("Allow").small().primary().on(decide(true)).el(t)]
                .spacing(8)
                .align_y(Alignment::Center);
            rows.push(container(column![words, buttons, small(hint(picked).into())].spacing(12)).padding([14, 16]).into());
        }
        match &link.ticket {
            Some(shown) if host.pairing() => {
                let picture = image(shown.code.clone()).width(shown.side).height(shown.side).filter_method(image::FilterMethod::Nearest).border_radius(8);
                let side = column![
                    text("Scan this with the other device, or paste the link there. Then allow the device here.").size(t.s(13.0)).color(t.foreground),
                    small(if relay.is_some() {
                        "It works once, for ten minutes. The relay's token is in it as well, and stays good after that: never share it or show it in a screenshot.".into()
                    } else {
                        "It works once, for ten minutes. Until then it is a secret: do not share it or show it in a screenshot.".into()
                    }),
                    row![copy_button(t, "Copy link", shown.link.clone(), self.copied.as_deref()), small_button(t, "Cancel", Msg::Link(LinkMsg::EndPair), false)].spacing(8),
                ]
                .spacing(12)
                .width(Length::Fill);
                rows.push(container(row![picture, side].spacing(20).align_y(Alignment::Center)).padding(16).into());
            }
            _ => rows.push(setting_row(
                t,
                "Pair a device",
                if relay.is_some() {
                    "It can be on the same network, or anywhere else through your relay."
                } else {
                    "It has to be on the same network. If it cannot connect, let Polaris through this computer's firewall."
                },
                small_button(t, "Show code", Msg::Link(LinkMsg::Pair), false),
            )),
        }
        for d in host.devices() {
            let seen = if link.online.contains(&d.id) { "Connected".to_owned() } else { format!("Last connected {}", ago(polaris_core::model::now_secs().saturating_sub(d.last_seen))) };
            let id = d.id.clone();
            let level = ui::select(t, Level::ALL.to_vec(), Some(d.level), move |l| Msg::Link(LinkMsg::SetLevel(id.clone(), l)));
            let controls = row![level, small_button(t, "Remove", Msg::Link(LinkMsg::Remove(d.id.clone())), true)].spacing(8).align_y(Alignment::Center);
            rows.push(setting_row(t, &d.name, &format!("{seen}. {}", hint(d.level)), controls.into()));
        }
        rows.push(self.s_relay(t, relay, host.relayed()));
        rows.push(self.s_push(t, host));
        card(t, Some("Your devices"), rows)
    }

    /// The relay, for devices that cannot reach this computer directly.
    fn s_relay(&self, t: Tokens, relay: Option<Relay>, stands: Relayed) -> El<'_> {
        if let Some(form) = self.link.form.as_ref().filter(|f| f.of == Server::Relay) {
            let about = "Its address, and the token out of its settings. Your devices hear of it when they connect the next time.";
            return server_form(t, form, "Relay", about, ["https://relay.example.com", "Token"], None);
        }
        let edit = |label| small_button(t, label, Msg::Link(LinkMsg::Form(Some(Server::Relay))), false);
        let Some(relay) = relay else {
            let about = "For devices that are elsewhere, such as a phone on mobile data. It runs on a server of yours and cannot read what goes through it.";
            return setting_row(t, "Relay", about, edit("Set up"));
        };
        let controls = row![edit("Change"), small_button(t, "Remove", Msg::Link(LinkMsg::Drop(Server::Relay)), true)].spacing(8);
        setting_row(t, "Relay", &relay_line(&relay, stands), controls.into())
    }
}

/// A server of the user's own is set up here. `more`: another button.
fn server_form<'a>(t: Tokens, form: &'a Form, title: &'a str, about: &'a str, hints: [&'static str; 2], more: Option<El<'a>>) -> El<'a> {
    let (steps, shares, secret) = match form.of {
        Server::Relay => ("https://github.com/polaris-gg/polaris/blob/main/relay/README.md", [3, 2], true),
        Server::Push => ("https://github.com/polaris-gg/polaris/blob/main/relay/push/README.md", [2, 3], false),
    };
    let save = Msg::Link(LinkMsg::Save);
    let field = |i: usize| -> El<'a> {
        let done = save.clone();
        crate::fields::input(hints[i], &form.typed[i], move |s| Msg::Link(LinkMsg::Type(i, s)), move |f| {
            let f = f.font(crate::uifont::current()).size(t.s(13.0)).padding([7, 10]).width(Length::FillPortion(shares[i]));
            f.secure(secret && i == 1).on_submit(done).style(move |_, s| input_style(t, s))
        })
    };
    let buttons = row![small_button(t, "How to set one up", Msg::LinkClicked(steps.into()), false)]
        .push(more)
        .push(space::horizontal())
        .push(small_button(t, "Cancel", Msg::Link(LinkMsg::Form(None)), false))
        .push(ui::btn("Save").small().primary().on(save.clone()).el(t))
        .spacing(8)
        .align_y(Alignment::Center);
    let mut words = column![text(title).size(t.s(14.0)).font(crate::uifont::medium()).color(t.foreground), text(about).size(t.s(12.0)).color(t.muted_foreground)].spacing(6);
    if let Some(e) = &form.error {
        words = words.push(text(e.as_str()).size(t.s(12.0)).color(t.error_text));
    }
    container(column![words, row![field(0), field(1)].spacing(8), buttons].spacing(12)).padding([14, 16]).into()
}

impl Link {
    /// The access a device that asks to be paired gets if it is allowed now.
    fn picked(&self, key: u64) -> Level {
        self.picks.get(&key).copied().unwrap_or(Level::Reply)
    }
}

/// Where this computer can be reached, in a line.
fn place(mut at: Vec<String>) -> String {
    /// A computer can have many addresses that no phone can reach (virtual machines, containers).
    const SHOWN: usize = 3;
    at.sort();
    let more = at.len().saturating_sub(SHOWN);
    at.truncate(SHOWN);
    match (at.is_empty(), more) {
        (true, _) => "On, but this computer is in no network.".into(),
        (_, 0) => format!("On, at {}.", at.join(", ")),
        (_, n) => format!("On, at {} and {n} more.", at.join(", ")),
    }
}

/// The relay's name, and how this computer stands with it.
fn relay_line(relay: &Relay, stands: Relayed) -> String {
    let name = relay.url.split_once("://").map_or(relay.url.as_str(), |(_, name)| name).trim_end_matches('/');
    match stands {
        Relayed::Connected => format!("Connected to {name}. Your devices can be anywhere."),
        Relayed::Refused => format!("{name} does not take this token."),
        Relayed::Away => format!("{name} does not answer. Devices on the same network still connect."),
    }
}

/// Six digits are read out, and compared, by threes.
fn spaced(number: &str) -> String {
    match number.split_at_checked(3) {
        Some((a, b)) if !b.is_empty() => format!("{a} {b}"),
        _ => number.to_owned(),
    }
}

fn ago(secs: u64) -> String {
    let many = |n: u64, what: &str| format!("{n} {what}{} ago", if n == 1 { "" } else { "s" });
    match secs {
        0..60 => "just now".into(),
        60..3600 => many(secs / 60, "minute"),
        3600..86400 => many(secs / 3600, "hour"),
        _ => many(secs / 86400, "day"),
    }
}

/// What a level means, for somebody who has to pick one.
fn hint(level: Level) -> &'static str {
    match level {
        Level::View => "It reads your threads and changes nothing.",
        Level::Reply => "It reads your threads, writes to agents, starts threads and approves what agents ask. That is no sandbox: what it approves runs on this computer, and a thread with Full access asks nobody.",
        Level::Full => "It steers your threads as this computer does, and can give them Full access, so that agents act without asking. Only for devices you trust like this computer.",
    }
}

mod notices;

#[cfg(test)]
mod in_the_app;

#[cfg(test)]
mod tests {
    use super::*;
    use polaris_core::provider::{Choice, Offer, Question};

    fn question(text: &str, multi: bool, choices_only: bool) -> Question {
        let options = ["Red", "Blue"].map(|l| Choice { label: l.into(), description: String::new() }).into();
        Question { header: String::new(), question: text.into(), options, multi, choices_only }
    }

    #[test]
    fn answers_follow_the_rules_of_the_questions() {
        let a = Ask { id: "1".into(), kind: AskKind::Questions, tool: String::new(), questions: vec![question("One?", false, true), question("Many?", true, false)], ..Default::default() };
        let give = |one: &[&str], many: &[&str]| {
            let picked = |question: &str, l: &[&str]| wire::Picked { question: question.into(), answers: l.iter().map(|s| (*s).to_owned()).collect() };
            answers(&a, &[picked("One?", one), picked("Many?", many)])
        };
        assert_eq!(give(&["Red"], &["Red", "Blue", "Red"]).unwrap(), [("One?".into(), "Red".into()), ("Many?".into(), "Red, Blue".into())]);
        assert_eq!(give(&["Red"], &["my own words"]).unwrap()[1].1, "my own words");
        assert!(give(&["Green"], &["Red"]).is_err(), "only the options are taken");
        assert!(give(&["Red"], &["Red", "Green"]).is_err());
        assert!(give(&["Red"], &[]).is_err() && answers(&a, &[]).is_err(), "all have to be answered");
    }

    #[test]
    fn leave_for_good_is_given_at_the_computer_only() {
        let offers = [Decision::Decline, Decision::ApproveForSession, Decision::AlwaysAllow, Decision::Approve].map(Offer::of).into();
        let sent = ask(&Ask { id: "1".into(), kind: AskKind::App, tool: "Safari".into(), detail: "Allow ChatGPT to use Safari?".into(), offers, ..Default::default() }, None, false);
        assert_eq!(sent.offers.iter().map(|o| o.decision).collect::<Vec<_>>(), [wire::Decision::Decline, wire::Decision::ApproveForSession, wire::Decision::Approve]);
    }

    #[test]
    fn a_device_is_asked_for_all_of_a_command_and_shows_its_step_on_a_line() {
        let command = format!("cd build\n{}\nrm -rf old \u{202e}cod.", "echo pier\n".repeat(60));
        let sent = ask(&Ask { id: "1".into(), kind: AskKind::Command, tool: "Bash".into(), detail: command.clone(), ..Default::default() }, Some("Sweep the pier"), false);
        assert_eq!(sent.title, "Command approval · Sweep the pier", "a helper asks");
        assert_eq!(sent.detail, command.replace('\u{202e}', "\\u{202e}"));
        let step = message(&Message::Tool { id: "1".into(), name: "Bash".into(), summary: command, output: None, is_error: false });
        let wire::Message::Tool { summary, .. } = step else { panic!("not a step") };
        assert!(summary.starts_with("cd build echo pier echo pier") && summary.ends_with('…') && summary.chars().count() == 161, "{summary}");
    }

    #[test]
    fn no_more_of_a_text_is_copied_than_is_sent() {
        assert_eq!(some("short"), "short");
        let long = "\u{e9}".repeat(wire::TEXT);
        assert!((wire::TEXT + 1..=wire::TEXT + 4).contains(&some(&long).len()), "a little more, so that it is marked as cut");
    }

    #[test]
    fn a_message_is_noted_by_its_length_and_its_end() {
        let mark = |m: &Message| {
            let mut h = std::hash::DefaultHasher::new();
            note(m, &mut h);
            h.finish()
        };
        let tool = |output: Option<&str>| Message::Tool { id: "1".into(), name: "Bash".into(), summary: "ls".into(), output: output.map(Into::into), is_error: false };
        let marks = [None, Some(""), Some("a"), Some("b")].map(|o| mark(&tool(o)));
        assert_eq!(marks.iter().collect::<HashSet<_>>().len(), 4);
        assert_eq!(mark(&tool(Some("a"))), marks[2]);
        assert_ne!(mark(&Message::Error { text: "\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}a".into() }), mark(&Message::Error { text: "\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}b".into() }));
    }

    #[test]
    fn a_code_has_whole_squares_and_white_around_it() {
        let shown = qr(format!("polaris://pair?id={}&code={}&at=192.168.1.5:47811", "a".repeat(64), "b".repeat(32))).unwrap();
        let image::Handle::Rgba { width, height, pixels, .. } = &shown.code else { panic!("not pixels") };
        let (n, squares) = (*width as usize, *width as usize / 8);
        assert_eq!((width, *width as usize % 8, shown.side), (height, 0, n as f32 / 2.0));
        let dark = |x: usize, y: usize| {
            let at = |x: usize, y: usize| pixels[(y * n + x) * 4] == 0;
            let all = (0..64).filter(|i| at(x * 8 + i % 8, y * 8 + i / 8)).count();
            assert!(matches!(all, 0 | 64), "a square is of one color");
            all == 64
        };
        assert!((0..squares).all(|i| (0..4).all(|e| ![dark(i, e), dark(e, i), dark(i, squares - 1 - e), dark(squares - 1 - e, i)].contains(&true))));
        // The mark in the corner that readers look for.
        let row = |y: usize| (4..11).map(|x| if dark(x, y) { '#' } else { '.' }).collect::<String>();
        assert_eq!([4, 5, 6, 10].map(row), ["#######", "#.....#", "#.###.#", "#######"]);
    }

    #[test]
    fn the_first_message_moves_in_steps() {
        assert_eq!([0, 200, 249, 250, 299, 300].map(first), [0, 0, 0, 50, 50, 100]);
    }

    #[test]
    fn the_card_words_places_and_numbers() {
        let at = |n: usize| place((1..=n).rev().map(|i| format!("10.0.0.{i}:47811")).collect());
        assert_eq!(at(0), "On, but this computer is in no network.");
        assert_eq!(at(2), "On, at 10.0.0.1:47811, 10.0.0.2:47811.");
        assert_eq!(at(5), "On, at 10.0.0.1:47811, 10.0.0.2:47811, 10.0.0.3:47811 and 2 more.");
        assert_eq!(spaced("012345"), "012 345");
        let relay = Relay::new("https://relay.example.com:8443", "s3cret").unwrap();
        let lines = [Relayed::Connected, Relayed::Refused, Relayed::Away].map(|r| relay_line(&relay, r));
        assert!(lines.iter().all(|l| l.contains("relay.example.com:8443") && !l.contains("s3cret") && !l.contains("//")), "{lines:?}");
        assert_eq!([5, 60, 7300, 200_000].map(ago), ["just now", "1 minute ago", "2 hours ago", "2 days ago"]);
    }
}
