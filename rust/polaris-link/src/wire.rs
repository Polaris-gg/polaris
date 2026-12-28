//! What a device and its host say to each other: JSON, each message with its length ahead of it.
//!
//! These are types of their own, not Polaris's state: that holds things no other device needs
//! (agents' environment variables, SSH hosts, folders).

use crate::relay::Relay;
use anyhow::{Result, bail, ensure};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use std::cmp::Reverse;
use std::net::SocketAddr;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// The longest message either side sends or takes, in bytes. What a host sends is cut to fit: the
/// limits below, taken together, stay under this.
pub const LONGEST: usize = 1 << 20;
/// How much of a thread goes out at once. Earlier messages come with [`Command::Earlier`].
pub const PAGE: usize = 256 << 10;
/// How much of one text is sent. An app need not copy much more than that out of its state.
pub const TEXT: usize = 64 << 10;
/// The same for a tool's input or output.
const OUTPUT: usize = 16 << 10;
/// The same for names and titles, for queued messages, and for all questions of one request.
const NAME: usize = 256;
const QUEUED: usize = 2 << 10;
const QUESTIONS: usize = 32 << 10;
/// How many of a kind are sent.
const FILES: usize = 200;
const WAITING: usize = 50;
const ASKS: usize = 8;
const OFFERS: usize = 8;
const PROJECTS: usize = 500;
const THREADS: usize = 200;

/// Cuts a text that would take more than `limit` bytes in a message, where some characters are
/// written longer than they are. Whether it was cut.
fn clip(s: &mut String, limit: usize) -> bool {
    let mut takes = 0;
    let end = s.char_indices().find_map(|(i, c)| {
        takes += match c {
            '"' | '\\' | '\n' | '\r' | '\t' => 2,
            c if c.is_ascii_control() => 6,
            c => c.len_utf8(),
        };
        (takes > limit).then_some(i)
    });
    if let Some(end) = end {
        s.truncate(end);
        s.push('\u{2026}');
    }
    end.is_some()
}

/// Reads a list without the entries that only a newer version knows.
fn known<'de, T: DeserializeOwned, D: Deserializer<'de>>(from: D) -> Result<Vec<T>, D::Error> {
    Ok(Vec::<serde_json::Value>::deserialize(from)?.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect())
}

/// How long something is as part of a message.
fn length(of: &impl Serialize) -> usize {
    serde_json::to_vec(of).map_or(0, |v| v.len())
}

/// What a device may do. Each level has what the ones before it have.
#[cfg_attr(feature = "phone", derive(uniffi::Enum))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Read threads.
    View,
    /// Also write to agents, start threads, stop turns and answer what agents ask.
    Reply,
    /// Also change how much a thread's agent may do without asking.
    Full,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::View, Level::Reply, Level::Full];

    pub fn label(self) -> &'static str {
        match self {
            Level::View => "View only",
            Level::Reply => "Reply and approve",
            Level::Full => "Full access",
        }
    }
}

impl std::fmt::Display for Level {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// The first thing a device says.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    /// The device's name for itself.
    pub name: String,
    /// The one-time code of a pairing link. `None`: it was paired before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// What a device that pairs says next, once it has the host's seal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Nonce {
    pub nonce: [u8; 32],
}

/// What a device asks for. The answer carries `id` back ([`ToDevice::Reply`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    #[serde(flatten)]
    pub command: Command,
}

#[cfg_attr(feature = "phone", derive(uniffi::Enum))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Command {
    /// Tell what goes on in this thread from here on (one at a time; `None`: in none).
    Watch { thread: Option<String> },
    /// Tell what came before the messages this device has of the thread it watches: the answer
    /// is [`ToDevice::Earlier`].
    Earlier,
    /// Write to a thread's agent. While its turn runs, the message steers it or waits behind it.
    Send {
        thread: String,
        text: String,
        #[serde(default)]
        steer: bool,
    },
    /// Start a thread in a project with this message. The reply carries the thread's id.
    NewThread { project: String, text: String },
    Stop { thread: String },
    /// Let messages go on that wait after a turn that was stopped or failed.
    Resume { thread: String },
    /// Answer a request for leave.
    Answer { thread: String, ask: String, decision: Decision },
    /// Answer an agent's questions, all of them.
    Questions { thread: String, ask: String, answers: Vec<Picked> },
    /// Have a plan carried out that waits for the user's word ([`Message::Plan`]). To change it,
    /// write to the agent.
    Implement { thread: String, plan: String },
    /// Change what a thread's agent may do without asking (an access mode's name).
    Access { thread: String, access: String },
    /// Have the phone show a notification when its user is wanted and it is not connected.
    /// `token`: what Apple knows the app on it by, in hex (`None`: no more of that). `sandbox`:
    /// Xcode put the app there.
    Notify {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<String>,
        #[serde(default)]
        sandbox: bool,
    },
}

impl Command {
    /// The least a device must be allowed for this.
    pub fn needs(&self) -> Level {
        match self {
            Command::Watch { .. } | Command::Earlier | Command::Notify { .. } => Level::View,
            Command::Access { .. } => Level::Full,
            Command::Send { .. }
            | Command::NewThread { .. }
            | Command::Stop { .. }
            | Command::Resume { .. }
            | Command::Answer { .. }
            | Command::Questions { .. }
            | Command::Implement { .. } => Level::Reply,
        }
    }

    /// The thread it is about.
    pub fn thread(&self) -> Option<&str> {
        match self {
            Command::Earlier | Command::NewThread { .. } | Command::Notify { .. } => None,
            Command::Watch { thread } => thread.as_deref(),
            Command::Send { thread, .. }
            | Command::Stop { thread }
            | Command::Resume { thread }
            | Command::Answer { thread, .. }
            | Command::Questions { thread, .. }
            | Command::Implement { thread, .. }
            | Command::Access { thread, .. } => Some(thread),
        }
    }
}

/// The answer to one question.
#[cfg_attr(feature = "phone", derive(uniffi::Record))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Picked {
    /// The question's words ([`Question::question`]).
    pub question: String,
    /// The labels of the options that were picked, or words of the user's own.
    pub answers: Vec<String>,
}

#[cfg_attr(feature = "phone", derive(uniffi::Enum))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Approve,
    ApproveForSession,
    Decline,
    Cancel,
}

/// What a host tells a device.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "say", rename_all = "snake_case")]
pub enum ToDevice {
    /// The pairing code was right. The host is bound to its nonce by this `seal`, and waits for
    /// the device's [`Nonce`].
    Sealed { seal: [u8; 32] },
    /// Somebody at the host has to allow the device now, and to compare the number that comes of
    /// both nonces. `nonce`: the host's.
    Waiting { nonce: [u8; 32] },
    /// `at`, `relay`: where the host can be found now, which may be elsewhere than when they were
    /// paired. No relay: it has none now.
    Welcome {
        host: String,
        level: Level,
        at: Vec<SocketAddr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        relay: Option<Relay>,
    },
    /// The host can be found elsewhere now.
    Place {
        at: Vec<SocketAddr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        relay: Option<Relay>,
    },
    /// The host lets the device in no further, and closes the connection.
    Refused { why: String },
    /// What the device may do was changed.
    Level { level: Level },
    Overview(News),
    Thread(Box<Update>),
    /// Messages from before those the device has. `start`: the place of the first.
    Earlier { thread: String, start: usize, messages: Vec<Message> },
    /// The thread the device watched is gone.
    Gone { thread: String },
    /// The outcome of a [`Request`]. `error`: it was not done, and why.
    Reply {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<String>,
    },
    /// Something a newer host says.
    #[serde(other)]
    Unknown,
}

#[cfg_attr(feature = "phone", derive(uniffi::Record))]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Overview {
    pub projects: Vec<Project>,
    /// The latest first.
    pub threads: Vec<ThreadInfo>,
}

/// What changed in an [`Overview`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct News {
    /// Forget what is known first.
    pub fresh: bool,
    /// All projects, if any of them changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects: Option<Vec<Project>>,
    /// The threads that are new or changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub threads: Vec<ThreadInfo>,
    /// The ids of those that are gone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gone: Vec<String>,
}

impl Overview {
    fn sort(&mut self) {
        self.threads.sort_by(|a, b| (Reverse(a.updated_at), &a.id).cmp(&(Reverse(b.updated_at), &b.id)));
    }

    /// As much of it as is sent: the latest threads, and no endless names.
    pub(crate) fn fit(mut self) -> Overview {
        self.projects.truncate(PROJECTS);
        self.projects.iter_mut().for_each(|p| { clip(&mut p.name, NAME); });
        self.sort();
        self.threads.truncate(THREADS);
        self.threads.iter_mut().for_each(ThreadInfo::fit);
        self
    }

    /// What takes `old` here (`None`: a device that knows nothing yet). No answer: they are the
    /// same.
    pub fn since(&self, old: Option<&Overview>) -> Option<News> {
        let Some(old) = old else {
            return Some(News { fresh: true, projects: Some(self.projects.clone()), threads: self.threads.clone(), gone: vec![] });
        };
        let news = News {
            fresh: false,
            projects: (self.projects != old.projects).then(|| self.projects.clone()),
            threads: self.threads.iter().filter(|t| !old.threads.contains(t)).cloned().collect(),
            gone: old.threads.iter().filter(|o| !self.threads.iter().any(|t| t.id == o.id)).map(|o| o.id.clone()).collect(),
        };
        (news != News::default()).then_some(news)
    }

    /// Takes in what the host told.
    pub fn apply(&mut self, news: News) {
        if news.fresh {
            *self = Overview::default();
        }
        if let Some(projects) = news.projects {
            self.projects = projects;
        }
        self.threads.retain(|t| !news.gone.contains(&t.id) && !news.threads.iter().any(|n| n.id == t.id));
        self.threads.extend(news.threads);
        self.sort();
    }
}

#[cfg_attr(feature = "phone", derive(uniffi::Record))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
}

#[cfg_attr(feature = "phone", derive(uniffi::Enum))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Idle,
    /// A turn ended that nobody has looked at yet.
    Done,
    Working,
    /// The agent waits for leave.
    Approval,
    /// The agent has questions.
    Input,
    /// A plan waits for the user's word.
    Plan,
    Failed,
    #[serde(other)]
    Unknown,
}

#[cfg_attr(feature = "phone", derive(uniffi::Record))]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ThreadInfo {
    pub id: String,
    /// The thread this one's agent was added to: several agents work in that, each in a thread
    /// of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead: Option<String>,
    pub project: String,
    pub title: String,
    pub agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub access: String,
    pub status: Status,
    pub updated_at: u64,
    pub settled: bool,
}

impl ThreadInfo {
    fn fit(&mut self) {
        clip(&mut self.title, NAME);
        clip(&mut self.agent, NAME);
        if let Some(m) = &mut self.model {
            clip(m, NAME);
        }
    }
}

/// What waits in a thread: messages for its agent, and requests of its agent.
#[cfg_attr(feature = "phone", derive(uniffi::Record))]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Waits {
    /// What waits behind the running turn, the first of it.
    pub queued: Vec<String>,
    /// How many more there are.
    #[serde(default)]
    pub more_queued: u32,
    /// The queue waits for [`Command::Resume`].
    pub held: bool,
    /// The first ones. More come as these are answered.
    pub asks: Vec<Ask>,
}

impl Waits {
    fn fit(&mut self) {
        self.more_queued += self.queued.len().saturating_sub(WAITING) as u32;
        self.queued.truncate(WAITING);
        self.queued.iter_mut().for_each(|q| { clip(q, QUEUED); });
        self.asks.truncate(ASKS);
        self.asks.iter_mut().for_each(Ask::fit);
    }
}

/// Something an agent waits for.
#[cfg_attr(feature = "phone", derive(uniffi::Record))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    pub id: String,
    /// What kind of leave it is, in words.
    pub title: String,
    pub tool: String,
    pub detail: String,
    /// The answers it takes, with their names and what the agent warns of. Empty for questions.
    #[serde(deserialize_with = "known")]
    pub offers: Vec<Offer>,
    pub questions: Vec<Question>,
    /// It was answered already, and the agent has not taken that in yet.
    pub answered: bool,
    /// This is not all of it: it was too long to send. Whoever answers has to be told, as what
    /// they allow is more than they see. Questions that are too long are left out.
    #[serde(default)]
    pub cut: bool,
}

impl Ask {
    fn fit(&mut self) {
        clip(&mut self.title, NAME);
        clip(&mut self.tool, NAME);
        self.cut |= clip(&mut self.detail, OUTPUT);
        self.offers.truncate(OFFERS);
        for o in &mut self.offers {
            clip(&mut o.label, NAME);
            clip(&mut o.warning, 4 * NAME);
        }
        // Their words are what the answers go by, so they are sent whole or not at all.
        if length(&self.questions) > QUESTIONS {
            (self.questions, self.cut) = (vec![], true);
        }
    }
}

#[cfg_attr(feature = "phone", derive(uniffi::Record))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub decision: Decision,
    pub label: String,
    pub warning: String,
}

#[cfg_attr(feature = "phone", derive(uniffi::Record))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Question {
    pub header: String,
    pub question: String,
    pub options: Vec<Choice>,
    pub multi: bool,
    /// Only the options can be the answer, no words of your own.
    pub choices_only: bool,
}

#[cfg_attr(feature = "phone", derive(uniffi::Record))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub label: String,
    /// What picking it means.
    pub description: String,
}

/// A file that a turn changed, with the lines added and removed.
#[cfg_attr(feature = "phone", derive(uniffi::Record))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct File {
    pub path: String,
    pub added: u32,
    pub removed: u32,
}

#[cfg_attr(feature = "phone", derive(uniffi::Enum))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Message {
    User { text: String, files: Vec<String>, steer: bool },
    Assistant { text: String },
    Thinking { text: String },
    Tool { id: String, name: String, summary: String, output: Option<String>, is_error: bool },
    /// What the agent means to do, in Markdown. `waits`: for the user's word
    /// ([`Command::Implement`]).
    Plan { id: String, text: String, waits: bool },
    Error { text: String },
    /// What a turn changed.
    Changes {
        files: Vec<File>,
        /// How many more there are.
        #[serde(default)]
        more: u32,
    },
    /// A turn is over. `stopped`: by hand, before the agent was done.
    Worked {
        secs: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stopped: bool,
    },
    #[serde(other)]
    Unknown,
}

impl Message {
    pub(crate) fn fit(&mut self) {
        match self {
            Message::User { text, files, .. } => {
                clip(text, TEXT);
                files.truncate(FILES);
                files.iter_mut().for_each(|f| { clip(f, NAME); });
            }
            Message::Assistant { text } | Message::Thinking { text } | Message::Plan { text, .. } | Message::Error { text } => { clip(text, TEXT); }
            Message::Tool { name, summary, output, .. } => {
                clip(name, NAME);
                clip(summary, OUTPUT);
                if let Some(o) = output {
                    clip(o, OUTPUT);
                }
            }
            Message::Changes { files, more } => {
                *more += files.len().saturating_sub(FILES) as u32;
                files.truncate(FILES);
                files.iter_mut().for_each(|f| { clip(&mut f.path, 2 * NAME); });
            }
            Message::Worked { .. } | Message::Unknown => {}
        }
    }

    /// What streams in: a reply or a thought.
    fn words(&self) -> Option<(&str, bool)> {
        match self {
            Message::Assistant { text } => Some((text, false)),
            Message::Thinking { text } => Some((text, true)),
            _ => None,
        }
    }
}

/// How many of these messages, from the end, go out at once: one at least.
pub(crate) fn page(messages: &[Message]) -> usize {
    let mut room = PAGE;
    let fit = messages.iter().rev().take_while(|m| {
        let left = room.checked_sub(length(m) + 1);
        room = left.unwrap_or(0);
        left.is_some()
    });
    fit.count().max(messages.len().min(1))
}

/// A thread with its latest messages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub info: ThreadInfo,
    pub waits: Waits,
    /// The place in the thread of the first of `messages`: earlier ones are left out.
    pub start: usize,
    pub messages: Vec<Message>,
}

/// What changed in a [`View`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Update {
    pub thread: String,
    /// Forget what is known of the thread first.
    pub fresh: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info: Option<ThreadInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits: Option<Waits>,
    /// Messages from this place on are replaced by `messages`.
    pub from: usize,
    /// More words for the message just before `from`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub append: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<Message>,
}

impl View {
    /// The place after the last message.
    pub fn end(&self) -> usize {
        self.start + self.messages.len()
    }

    /// As much of it as is sent.
    pub(crate) fn fit(mut self) -> View {
        self.info.fit();
        self.waits.fit();
        self.messages.iter_mut().for_each(Message::fit);
        self
    }

    /// The thread with its last messages, for a device that has nothing of it yet.
    pub fn whole(&self) -> Update {
        let left_out = self.messages.len() - page(&self.messages);
        Update {
            thread: self.info.id.clone(),
            fresh: true,
            info: Some(self.info.clone()),
            waits: Some(self.waits.clone()),
            from: self.start + left_out,
            append: String::new(),
            messages: self.messages[left_out..].to_vec(),
        }
    }

    /// What takes a device here that has `old` from place `has` on. `None`: nothing is new.
    pub fn since(&self, old: &View, has: usize) -> Option<Update> {
        if self == old {
            return None;
        }
        let first = has.max(old.start).max(self.start);
        // Another thread, or one that went back to an earlier message, or on by a great leap.
        if self.info.id != old.info.id || self.start < old.start || self.end() < old.end() || first > old.end() {
            return Some(self.whole());
        }
        let (known, now) = (&old.messages[first - old.start..], &self.messages[first - self.start..]);
        let same = known.iter().zip(now).take_while(|(a, b)| a == b).count();
        let (mut news, mut append) = (same, String::new());
        // A reply that is being written only grows. It is the last message.
        if let ([.., last], Some(b)) = (known, now.get(same))
            && same + 1 == known.len()
            && let (Some((was, a)), Some((is, b))) = (last.words(), b.words())
            && a == b
            && let Some(more) = is.strip_prefix(was)
        {
            append = more.to_owned();
            news += 1;
        }
        if page(&now[news..]) < now.len() - news {
            return Some(self.whole());
        }
        let update = Update {
            thread: self.info.id.clone(),
            fresh: false,
            info: (self.info != old.info).then(|| self.info.clone()),
            waits: (self.waits != old.waits).then(|| self.waits.clone()),
            from: first + news,
            append,
            messages: now[news..].to_vec(),
        };
        // What changed may lie before what the device has.
        let nothing = update.info.is_none() && update.waits.is_none() && update.append.is_empty() && update.messages.is_empty();
        (!nothing).then_some(update)
    }

    /// Takes in what the host told ([`ToDevice::Thread`]). An error: the two do not fit, and the
    /// thread has to be watched anew.
    pub fn apply(&mut self, u: Update) -> Result<()> {
        if u.fresh {
            *self = View { start: u.from, ..View::default() };
        } else if u.thread != self.info.id {
            // It was on its way when the device turned to another thread.
            return Ok(());
        }
        ensure!(u.from >= self.start && u.from <= self.end(), "an update does not fit");
        self.messages.truncate(u.from - self.start);
        if !u.append.is_empty() {
            match self.messages.last_mut() {
                Some(Message::Assistant { text } | Message::Thinking { text }) => text.push_str(&u.append),
                _ => bail!("an update does not fit"),
            }
        }
        self.messages.extend(u.messages);
        if let Some(info) = u.info {
            self.info = info;
        }
        if let Some(waits) = u.waits {
            self.waits = waits;
        }
        Ok(())
    }

    /// Takes in earlier messages ([`ToDevice::Earlier`]).
    pub fn apply_earlier(&mut self, thread: &str, start: usize, mut messages: Vec<Message>) -> Result<()> {
        if thread != self.info.id {
            return Ok(());
        }
        ensure!(start + messages.len() == self.start, "earlier messages do not fit");
        messages.append(&mut self.messages);
        (self.start, self.messages) = (start, messages);
        Ok(())
    }
}

/// Writes one message. One that is too long is not sent at all.
pub async fn write<T: Serialize>(to: &mut (impl AsyncWrite + Unpin), message: &T) -> Result<()> {
    let body = serde_json::to_vec(message)?;
    ensure!(body.len() <= LONGEST, "This is too long to send.");
    to.write_all(&u32::try_from(body.len())?.to_be_bytes()).await?;
    to.write_all(&body).await?;
    Ok(())
}

/// Reads one message of at most `limit` bytes.
pub async fn read<T: DeserializeOwned>(from: &mut (impl AsyncRead + Unpin), limit: usize) -> Result<T> {
    let len = from.read_u32().await? as usize;
    ensure!(len <= limit, "a message is too long");
    // Room is made as the bytes come, not on the sender's word.
    let mut body = Vec::new();
    from.take(len as u64).read_to_end(&mut body).await?;
    ensure!(body.len() == len, "the connection ended in the middle of a message");
    Ok(serde_json::from_slice(&body)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn say(text: &str) -> Message {
        Message::Assistant { text: text.into() }
    }

    fn view(start: usize, messages: Vec<Message>) -> View {
        View { info: ThreadInfo { id: "t".into(), ..Default::default() }, start, messages, ..Default::default() }
    }

    #[test]
    fn a_host_without_a_relay_says_what_it_always_said() {
        for old in [r#"{"say":"welcome","host":"Mac mini","level":"view","at":["192.168.1.5:47811"]}"#, r#"{"say":"place","at":["192.168.1.5:47811"]}"#] {
            let message: ToDevice = serde_json::from_str(old).unwrap();
            assert!(matches!(message, ToDevice::Welcome { relay: None, .. } | ToDevice::Place { relay: None, .. }));
            assert_eq!(serde_json::to_string(&message).unwrap(), old);
            // What is new in a message is passed over by those who do not know it.
            let newer = old.replace("\"at\"", "\"new\":{\"url\":\"u\"},\"at\"");
            assert_eq!(serde_json::from_str::<ToDevice>(&newer).unwrap(), message);
        }
    }

    #[test]
    fn updates_take_a_view_to_the_next() {
        let user = Message::User { text: "hi".into(), files: vec![], steer: false };
        let steps = [
            view(0, vec![user.clone()]),
            view(0, vec![user.clone(), say("One")]),
            view(0, vec![user.clone(), say("One twö")]),
            view(0, vec![user.clone(), say("One twö three"), Message::Worked { secs: 2, stopped: false }]),
            // The start moves on, and a message in the middle changes.
            view(1, vec![say("One twö three"), Message::Worked { secs: 3, stopped: true }, user.clone()]),
            // It went back.
            view(0, vec![user.clone()]),
            view(0, vec![]),
        ];
        let mut old = View::default();
        let mut seen = View::default();
        for (i, step) in steps.iter().enumerate() {
            let update = step.since(&old, seen.start).expect("something changed");
            if i == 2 {
                assert_eq!((update.append.as_str(), update.messages.len()), (" tw\u{f6}", 0), "only the new words are sent");
                assert!(update.info.is_none() && update.waits.is_none(), "what stayed the same is not sent again");
            }
            seen.apply(update).unwrap();
            // The device may keep what the host has let go of.
            assert_eq!(seen.messages[step.start - seen.start..], step.messages, "step {i}");
            old = step.clone();
        }
        assert_eq!(old.since(&old, 0), None);
    }

    #[test]
    fn a_long_thread_comes_in_pages() {
        let messages: Vec<_> = (0..40).map(|i| say(&format!("{i} {}", "x".repeat(30_000)))).collect();
        let long = view(100, messages.clone());
        let first = long.whole();
        assert!(first.from > 100 && length(&first) < PAGE + 1000);
        let mut seen = View::default();
        seen.apply(first).unwrap();
        assert_eq!(seen.messages.last(), messages.last());

        // Something changes that the device does not have: it hears nothing of it.
        let mut changed = long.clone();
        changed.messages[0] = say("other");
        assert_eq!(changed.since(&long, seen.start), None);

        let at = seen.start - 100;
        let from = at - page(&messages[..at]);
        assert!(seen.apply_earlier("t", from, messages[from..at].to_vec()).is_err(), "places count from the thread's first message");
        seen.apply_earlier("other", 0, vec![say("late")]).unwrap();
        seen.apply_earlier("t", 100 + from, messages[from..at].to_vec()).unwrap();
        assert_eq!(seen.messages, messages[from..]);

        // More at once than goes in a page: it starts afresh with the last of it.
        let mut more = long.clone();
        more.messages.extend(messages);
        assert!(more.since(&long, seen.start).unwrap().fresh);
    }

    #[test]
    fn everything_at_its_longest_fits_in_a_message() {
        // Written as `\u001b`, six times as long.
        let long = || "\u{1b}".repeat(200_000);
        let question = |n: usize| Question { header: String::new(), question: "?".repeat(n), options: vec![], multi: false, choices_only: false };
        let ask = Ask {
            id: "1".into(),
            title: long(),
            tool: long(),
            detail: long(),
            offers: vec![Offer { decision: Decision::Approve, label: long(), warning: long() }; 20],
            questions: vec![question(QUESTIONS - 200)],
            answered: false,
            cut: false,
        };
        let info = ThreadInfo { id: "t".into(), title: long(), agent: long(), model: Some(long()), ..Default::default() };
        let waits = Waits { queued: vec![long(); 60], asks: vec![ask.clone(); 9], ..Default::default() };
        let v = View { info: info.clone(), waits, start: 0, messages: vec![say(&long()); 20] }.fit();
        assert!(length(&ToDevice::Thread(v.whole().into())) < LONGEST - TEXT, "and there is room for an `append`");
        assert_eq!((v.waits.queued.len(), v.waits.more_queued), (WAITING, 10));
        assert!(v.waits.asks[0].cut && !v.waits.asks[0].questions.is_empty());

        let mut unanswerable = Ask { detail: "short".into(), questions: vec![question(QUESTIONS)], ..ask };
        unanswerable.fit();
        assert!(unanswerable.cut && unanswerable.questions.is_empty());

        for mut m in [
            Message::User { text: long(), files: vec![long(); 300], steer: false },
            Message::Tool { id: "1".into(), name: long(), summary: long(), output: Some(long()), is_error: false },
            Message::Changes { files: vec![File { path: long(), added: 1, removed: 1 }; 300], more: 0 },
        ] {
            m.fit();
            assert!(length(&m) < PAGE);
        }
        let threads = (0..300).map(|i| ThreadInfo { id: i.to_string(), updated_at: i, ..info.clone() }).collect();
        let o = Overview { projects: vec![Project { id: "p".into(), name: long() }; 600], threads }.fit();
        assert_eq!((o.threads.len(), o.threads[0].updated_at), (THREADS, 299), "the latest stay");
        assert!(length(&ToDevice::Overview(o.since(None).unwrap())) < LONGEST);
    }

    #[test]
    fn long_texts_are_cut_between_characters() {
        let cut = |s: &str, n| {
            let mut s = s.to_owned();
            (clip(&mut s, n), s)
        };
        assert_eq!(cut("short", 5), (false, "short".into()));
        assert_eq!(cut("\u{e9}\u{e9}\u{e9}", 3), (true, "\u{e9}\u{2026}".into()));
        assert_eq!(cut("a\"b", 3), (true, "a\"\u{2026}".into()), "a quote takes two");
    }

    #[test]
    fn only_what_changed_in_the_overview_is_told() {
        let thread = |id: &str, at| ThreadInfo { id: id.into(), updated_at: at, ..Default::default() };
        let project = Project { id: "p".into(), name: "P".into() };
        let one = Overview { projects: vec![project], threads: vec![thread("c", 3), thread("b", 2), thread("a", 1)] };
        let mut seen = Overview::default();
        seen.apply(one.since(None).unwrap());
        assert_eq!(seen, one);
        assert_eq!(one.since(Some(&one)), None);
        let two = Overview { threads: vec![thread("a", 4), thread("d", 4), thread("c", 3)], ..one.clone() };
        let news = two.since(Some(&one)).unwrap();
        assert_eq!((news.projects.as_ref(), news.threads.len(), news.gone.as_slice()), (None, 2, &["b".to_owned()][..]));
        seen.apply(news);
        assert_eq!(seen, two);
    }

    #[test]
    fn an_update_that_does_not_fit_is_refused() {
        let mut v = view(0, vec![say("a")]);
        let update = Update { fresh: false, from: 5, ..v.whole() };
        assert!(v.apply(update.clone()).is_err());
        v.apply(Update { thread: "other".into(), ..update }).unwrap();
        assert_eq!(v.messages, [say("a")], "one for another thread is passed over");
    }

    #[test]
    fn what_a_newer_host_says_is_no_error() {
        assert_eq!(serde_json::from_str::<ToDevice>(r#"{"say":"party"}"#).unwrap(), ToDevice::Unknown);
        assert_eq!(serde_json::from_str::<Message>(r#"{"kind":"hologram"}"#).unwrap(), Message::Unknown);
        let ask = r#"{"id":"1","title":"","tool":"","detail":"","questions":[],"answered":false,"offers":[{"decision":"dance","label":"Dance","warning":""},{"decision":"approve","label":"Yes","warning":""}]}"#;
        assert_eq!(serde_json::from_str::<Ask>(ask).unwrap().offers.iter().map(|o| o.decision).collect::<Vec<_>>(), [Decision::Approve]);
    }

    #[test]
    fn a_command_says_what_it_needs() {
        assert_eq!(Command::Watch { thread: None }.needs(), Level::View);
        assert_eq!(Command::Earlier.needs(), Level::View);
        assert_eq!(Command::Notify { token: None, sandbox: false }.needs(), Level::View);
        assert_eq!(Command::Stop { thread: "t".into() }.needs(), Level::Reply);
        assert_eq!(Command::Implement { thread: "t".into(), plan: "p".into() }.needs(), Level::Reply);
        assert_eq!(Command::Access { thread: "t".into(), access: "full".into() }.needs(), Level::Full);
        assert!(Level::View < Level::Reply && Level::Reply < Level::Full);
    }

    #[tokio::test]
    async fn messages_have_a_limit() {
        let mut buf = Vec::new();
        write(&mut buf, &Hello { name: "x".repeat(100), code: None }).await.unwrap();
        assert!(read::<Hello>(&mut buf.as_slice(), 50).await.is_err());
        assert_eq!(read::<Hello>(&mut buf.as_slice(), 500).await.unwrap().name.len(), 100);
        assert!(read::<Hello>(&mut &buf[..20], 500).await.is_err(), "cut off");
        buf.clear();
        assert!(write(&mut buf, &"x".repeat(LONGEST)).await.is_err() && buf.is_empty(), "nothing goes out");
    }
}
