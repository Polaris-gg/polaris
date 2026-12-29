//! A stand-in for Polaris and its agents, for the tests and `examples/host.rs`: it keeps threads
//! in memory, and its agent only repeats what it is told. No real agent runs.
//!
//! A message with "approve" in it makes the agent ask for leave, one with "question" makes it
//! ask something, and one with "plan" makes it plan first.

use polaris_link::book::Device;
use polaris_link::host::{Host, HostEvent};
use polaris_link::wire::*;
use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

const OVER: &str = "That request was answered already, or the agent no longer waits for it.";
const GONE: &str = "That thread is not there any more.";

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[derive(Default)]
pub struct Thread {
    pub info: ThreadInfo,
    pub waits: Waits,
    pub messages: Vec<Message>,
    /// What the agent has yet to write, a word at a time.
    left: VecDeque<String>,
}

impl Thread {
    pub fn new(id: &str, title: &str) -> Thread {
        let info = ThreadInfo { id: id.into(), project: "p".into(), title: title.into(), agent: "Stand-in".into(), access: "supervised".into(), updated_at: now(), ..Default::default() };
        Thread { info, ..Default::default() }
    }

    fn view(&self) -> View {
        let start = self.messages.len().saturating_sub(200);
        View { info: self.info.clone(), waits: self.waits.clone(), start, messages: self.messages[start..].to_vec() }
    }

    fn write(&mut self, text: &str) {
        self.left = text.split_inclusive(' ').map(Into::into).collect();
        self.messages.push(Message::Assistant { text: String::new() });
        self.info.status = Status::Working;
    }

    fn begin(&mut self, text: String) {
        let mut ask = Ask { id: format!("ask-{}", self.messages.len()), title: "Run a command".into(), tool: "Bash".into(), detail: "echo hello".into(), offers: vec![], questions: vec![], answered: false, cut: false };
        self.messages.push(Message::User { text: text.clone(), files: vec![], steer: false });
        if text.contains("approve") {
            ask.offers = [(Decision::Decline, "Decline"), (Decision::Approve, "Approve")].map(|(decision, label)| Offer { decision, label: label.into(), warning: String::new() }).into();
            self.info.status = Status::Approval;
            self.waits.asks.push(ask);
        } else if text.contains("question") {
            let options = ["Red", "Blue"].map(|o| Choice { label: o.into(), description: String::new() }).into();
            ask.title = "Question".into();
            ask.questions = vec![Question { header: "Color".into(), question: "Which color?".into(), options, multi: false, choices_only: false }];
            self.info.status = Status::Input;
            self.waits.asks.push(ask);
        } else if text.contains("plan") {
            self.messages.push(Message::Plan { id: ask.id, text: "# Say hello\n\n1. Say it.".into(), waits: true });
            self.info.status = Status::Plan;
        } else {
            self.write(&format!("You said: {text}. This is a stand-in, so that is all there is to it, word by word."));
        }
    }

    fn running(&self) -> bool {
        !self.left.is_empty() || !self.waits.asks.is_empty()
    }
}

#[derive(Default)]
pub struct App {
    /// One, to begin with.
    pub threads: Vec<Thread>,
    /// Every command that came through.
    pub did: Vec<Command>,
}

impl App {
    pub fn new() -> App {
        App { threads: vec![Thread::new("t0", "First thread")], ..App::default() }
    }

    pub fn thread(&mut self, id: &str) -> Option<&mut Thread> {
        self.threads.iter_mut().find(|t| t.info.id == id)
    }

    /// The agents write one word each. Whether any did.
    pub fn work(&mut self) -> bool {
        let mut wrote = false;
        for t in &mut self.threads {
            let Some(word) = t.left.pop_front() else { continue };
            wrote = true;
            t.info.updated_at = now();
            if let Some(Message::Assistant { text }) = t.messages.last_mut() {
                text.push_str(&word);
            }
            if t.left.is_empty() {
                t.info.status = Status::Done;
                if !t.waits.queued.is_empty() {
                    let next = t.waits.queued.remove(0);
                    t.begin(next);
                }
            }
        }
        wrote
    }

    pub fn show(&self, host: &Host) {
        let projects = vec![Project { id: "p".into(), name: "Example".into() }];
        host.show(Overview { projects, threads: self.threads.iter().map(|t| t.info.clone()).collect() });
        for id in host.watched() {
            host.show_thread(&id, self.threads.iter().find(|t| t.info.id == id).map(Thread::view));
        }
    }

    /// Does what a device asks. What is not a device's to ask comes back.
    pub fn take(&mut self, event: HostEvent) -> Option<HostEvent> {
        match event {
            HostEvent::Command { device, command, reply } => {
                self.did.push(command.clone());
                reply.send(self.carry_out(&device, command));
                None
            }
            HostEvent::Earlier { thread, before, reply } => {
                if let Some(messages) = self.thread(&thread).and_then(|t| t.messages.get(..before)) {
                    reply.send(messages[before.saturating_sub(100)..].to_vec());
                }
                None
            }
            HostEvent::Look => None,
            other => Some(other),
        }
    }

    fn carry_out(&mut self, device: &Device, command: Command) -> Result<Option<String>, String> {
        match command {
            Command::Watch { .. } | Command::Earlier | Command::Notify { .. } => return Err("The host sees to that.".into()),
            Command::NewThread { text, .. } => {
                let id = format!("t{}", self.threads.len());
                let mut t = Thread::new(&id, &text);
                if device.level == Level::Full {
                    t.info.access = "full".into();
                }
                t.begin(text);
                self.threads.push(t);
                return Ok(Some(id));
            }
            Command::Send { thread, text, steer } => {
                let t = self.thread(&thread).ok_or(GONE)?;
                match t.running() && !steer {
                    true => t.waits.queued.push(text),
                    false => t.begin(text),
                }
            }
            Command::Stop { thread } => {
                let t = self.thread(&thread).ok_or(GONE)?;
                if !t.running() {
                    return Err("No turn runs in that thread.".into());
                }
                t.left.clear();
                t.waits.asks.clear();
                t.waits.held = !t.waits.queued.is_empty();
                t.info.status = Status::Idle;
            }
            Command::Resume { thread } => {
                let t = self.thread(&thread).ok_or(GONE)?;
                if !std::mem::take(&mut t.waits.held) {
                    return Err("Nothing waits to be sent in that thread.".into());
                }
                let next = t.waits.queued.remove(0);
                t.begin(next);
            }
            Command::Answer { thread, ask, decision } => {
                let t = self.thread(&thread).ok_or(GONE)?;
                let at = t.waits.asks.iter().position(|a| a.id == ask && a.questions.is_empty()).ok_or(OVER)?;
                t.waits.asks.remove(at);
                t.write(&format!("The answer was: {decision:?}."));
            }
            Command::Questions { thread, ask, answers } => {
                let t = self.thread(&thread).ok_or(GONE)?;
                let at = t.waits.asks.iter().position(|a| a.id == ask && !a.questions.is_empty()).ok_or(OVER)?;
                t.waits.asks.remove(at);
                t.write(&format!("The answers were: {answers:?}."));
            }
            Command::Implement { thread, plan } => {
                let t = self.thread(&thread).ok_or(GONE)?;
                let waiting = t.messages.iter_mut().find_map(|m| match m {
                    Message::Plan { id, waits, .. } if *id == plan => Some(waits),
                    _ => None,
                });
                if !waiting.is_some_and(std::mem::take) {
                    return Err("That plan does not wait any more.".into());
                }
                t.begin("Do it.".into());
            }
            Command::Access { thread, access } => self.thread(&thread).ok_or(GONE)?.info.access = access,
        }
        Ok(None)
    }
}
