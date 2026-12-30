use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    Claude,
    Codex,
    #[serde(rename = "opencode")]
    OpenCode,
    /// Google's Antigravity CLI (`agy`), driven over ACP.
    Antigravity,
    /// The Cursor CLI (`cursor-agent`), driven over ACP.
    Cursor,
    /// Grok Build (`grok`), driven over ACP.
    Grok,
    /// The Pi coding agent (`pi`), driven over its own RPC mode.
    Pi,
    /// Any other agent that speaks ACP, added in Settings (`State::acp_agents`). The thread's
    /// model is `acp:<agent id>`. Not in [`ProviderKind::ALL`]: it has no CLI of its own to find.
    Acp,
}

impl ProviderKind {
    pub const ALL: [ProviderKind; 7] = [ProviderKind::Claude, ProviderKind::Codex, ProviderKind::OpenCode, ProviderKind::Antigravity, ProviderKind::Cursor, ProviderKind::Grok, ProviderKind::Pi];

    pub fn label(self) -> &'static str {
        match self {
            ProviderKind::Claude => "Claude Code",
            ProviderKind::Codex => "Codex",
            ProviderKind::OpenCode => "OpenCode",
            ProviderKind::Antigravity => "Antigravity",
            ProviderKind::Cursor => "Cursor",
            ProviderKind::Grok => "Grok Build",
            ProviderKind::Pi => "Pi",
            ProviderKind::Acp => "ACP agent",
        }
    }

    /// Models offered in the picker (first entry is the default).
    pub fn models(self) -> &'static [&'static str] {
        match self {
            ProviderKind::Claude => &["Default", "opus", "sonnet", "haiku"],
            _ => &["Default"],
        }
    }

    pub fn binary(self) -> &'static str {
        match self {
            ProviderKind::Claude => "claude",
            ProviderKind::Codex => "codex",
            ProviderKind::OpenCode => "opencode",
            ProviderKind::Antigravity => "agy",
            ProviderKind::Cursor => "cursor-agent",
            ProviderKind::Grok => "grok",
            ProviderKind::Pi => "pi",
            ProviderKind::Acp => "acp",
        }
    }
}

impl std::fmt::Display for ProviderKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    /// Hidden projects are kept (with their threads) but not listed in the sidebar.
    #[serde(default)]
    pub hidden: bool,
    /// Run agents for this project inside the bubblewrap sandbox. Opt-in:
    /// the `sandbox` flag older state files carry never did anything.
    #[serde(default)]
    pub isolated: bool,
    #[serde(default)]
    pub created_at: u64,
    /// Set when the folder is on another machine. `path` then points nowhere,
    /// so nothing that works on local files can touch the wrong folder.
    #[serde(default)]
    pub remote: Option<RemoteDir>,
    /// The built-in "Computer" project: threads that work in your home folder, not in a project.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub computer: bool,
    /// Its agents edit what is open in Roblox Studio ([`crate::roblox`]), not files in `path`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub roblox: bool,
    /// Commands that run in its folder with a click ([`crate::scripts`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<crate::scripts::Script>,
    /// The one that ran last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_script: Option<String>,
    /// The pages that were open beside its chats, the newest first ([`crate::browser::remember`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<crate::browser::Visit>,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Message {
    User {
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<crate::attachment::Attachment>,
        /// When it was sent, in Unix seconds. Messages from before this was kept have none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<u64>,
        /// Sent while a turn was running, to steer it: it is part of that turn and starts none.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        steer: bool,
    },
    Assistant {
        text: String,
        /// When it began to arrive.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<u64>,
    },
    Thinking {
        text: String,
    },
    Tool {
        id: String,
        name: String,
        summary: String,
        output: Option<String>,
        is_error: bool,
    },
    Error {
        text: String,
    },
    /// Files this turn changed (diffed against the state when the turn began).
    Changes {
        files: Vec<FileChange>,
    },
    /// "Worked for 1m 23s" marker written when a turn ends.
    Worked {
        secs: u64,
        /// The user stopped the turn.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stopped: bool,
    },
}

impl Message {
    /// A turn starts here: with a prompt, or with what woke the agent (`background.rs`).
    pub fn starts_turn(&self) -> bool {
        self.is_prompt() || crate::background::is(self)
    }

    /// A prompt that starts a turn. One sent to steer a running turn is part of that turn.
    pub fn is_prompt(&self) -> bool {
        matches!(self, Message::User { steer: false, .. })
    }

    /// When the turn began that starts here, as far as that was kept.
    pub fn began(&self) -> Option<u64> {
        match self {
            Message::User { at, steer: false, .. } => *at,
            m => crate::background::at(m),
        }
    }

    /// A card that was kept free for the files of a turn that changed none: nothing shows.
    pub fn is_blank(&self) -> bool {
        matches!(self, Message::Changes { files } if files.is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: String,
    pub added: usize,
    pub removed: usize,
}

/// What a thread is called until something is asked in it.
pub const NEW_THREAD: &str = "New thread";

/// What was said in a thread. A copy shares it until one of the two changes: a copy of the whole
/// state, which is what gets written (`saving.rs`), takes no time.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(from = "Vec<Message>")]
pub struct Talk(Arc<Vec<Message>>);

impl Serialize for Talk {
    fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        self.0.as_slice().serialize(to)
    }
}

impl std::ops::Deref for Talk {
    type Target = Vec<Message>;

    fn deref(&self) -> &Vec<Message> {
        &self.0
    }
}

impl std::ops::DerefMut for Talk {
    fn deref_mut(&mut self) -> &mut Vec<Message> {
        Arc::make_mut(&mut self.0)
    }
}

impl From<Vec<Message>> for Talk {
    fn from(messages: Vec<Message>) -> Self {
        Self(Arc::new(messages))
    }
}

impl<'a> IntoIterator for &'a Talk {
    type Item = &'a Message;
    type IntoIter = std::slice::Iter<'a, Message>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Thread {
    pub id: String,
    pub project_id: String,
    pub provider: ProviderKind,
    pub title: String,
    /// The provider's own session/thread id, used to resume the conversation.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Model override (`--model`); `None` is the provider's default.
    #[serde(default)]
    pub model: Option<String>,
    /// low / medium / high; `None` is the provider's default.
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fast: bool,
    #[serde(default)]
    pub access: crate::catalog::Access,
    #[serde(default)]
    pub messages: Talk,
    #[serde(default)]
    pub updated_at: u64,
    /// What the agent's session does not know of the talk before it: sent ahead of the next
    /// prompt, and kept until the agent answered.
    #[serde(default)]
    pub seed: Option<String>,
    /// The context this thread began with (the summary of the chat it took the place of). It
    /// goes ahead of the first prompt again whenever the agent's session starts anew, as after
    /// "Edit from here".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// Settled (or un-settled) by hand; `None` settles after quiet days.
    #[serde(default)]
    pub settled: Option<bool>,
    #[serde(default)]
    pub snoozed_until: Option<u64>,
    #[serde(default)]
    pub snoozed_at: Option<u64>,
    /// It does not settle by itself, however long it is quiet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stays: bool,
    /// When the user put it into the archive. No list has it then but that one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<u64>,
    /// What was typed in the composer and not sent yet.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub draft: String,
    /// Set on an agent added to another thread: that thread's id. The thread then shows
    /// this agent as one of its tabs, and lists (sidebar, palette, dashboard) leave it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead: Option<String>,
    /// A git worktree this thread works in instead of the project folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<WorktreeRef>,
    /// A turn runs in it. Where this is still so when Polaris starts, the turn was cut off
    /// (`go_on.rs`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub at_work: bool,
    /// When it goes on by itself: once the usage limit it ran into is reset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_at: Option<u64>,
    /// How many of its messages the user had on screen when they last left it (`gone.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<usize>,
    /// A turn finished here while the thread was not on screen.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unread: bool,
    /// Where this thread branched off another one ("Fork from this response").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork: Option<Fork>,
    /// Messages sent while a turn ran: they go one by one as turns end (`queue.rs`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queued: Vec<Queued>,
    /// The queue waits for "Resume": a turn was stopped by hand or failed, or the app was closed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub queue_held: bool,
    /// The agents this thread's agent started for parts of its work (`subagent.rs`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subagents: Vec<Subagent>,
    /// The plans the agent proposed here before building (`plan.rs`), oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plans: Vec<Plan>,
    /// The agent plans before it builds: it looks around and proposes a plan (`plan.rs`). It
    /// counts only while the plan mode setting is on and the agent has such a mode.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plan_mode: bool,
    /// How the agent's session was told to plan, while it has not been told to build again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planning: Option<Planning>,
    /// What the user answered to the agent's questions (`questions.rs`), oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answered: Vec<Answered>,
    /// The agent's questions that wait for an answer while it goes on, or has gone (`questions.rs`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_questions: Vec<crate::questions::Open>,
    /// What stood in the composer when the agent's questions came to take the answer there. It
    /// comes back to it when they are over.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub put_by: String,
    /// The talks that were handed to this thread's agent, as a fork's is that was merged back
    /// (`lineage.rs`), oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub handoffs: Vec<crate::lineage::Handoff>,
    /// The sessions of agents that had this thread before the one that has it (`takeover.rs`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<crate::takeover::Part>,
    /// Where its turns are in the agents' own sessions (`marks.rs`), oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<crate::marks::Mark>,
    /// The next prompt goes on from an earlier point of the agent's session, and `seed` is for
    /// an agent that cannot. Both are kept until the agent answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back: Option<crate::marks::Back>,
    /// How full the context window of the agent's session was when it last said so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<ContextUse>,
    /// What the agent has going in the background, in words for the agent (`background::kept`).
    /// Without its program this is lost, and the next prompt tells it so.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub background: Vec<String>,
}

/// A session of an agent that speaks ACP and was put into plan mode (`provider/acp/plans.rs`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Planning {
    pub session: String,
    /// What was on before: an option's id, or nothing for the session's mode, with its value.
    /// Empty where the agent was told in words.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<(Option<String>, String)>,
}

/// The questions an agent put to the user in one request, with the answers it was given.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Answered {
    /// The tool call that asked: the step with this id is its place in the timeline.
    pub id: String,
    /// Each question with the answer to it.
    pub pairs: Vec<(String, String)>,
}

/// A plan the agent proposed before it builds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// The tool call that proposed it: the step with this id is its place in the timeline.
    pub id: String,
    pub markdown: String,
    #[serde(default)]
    pub status: PlanStatus,
    /// The agent has not written it to its end, and may never have: nobody is asked about it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unfinished: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlanStatus {
    /// It waits for the user's word.
    #[default]
    Active,
    /// The agent was asked to carry it out.
    Completed,
    /// A later plan took its place.
    Superseded,
}

/// An agent that another agent started for a part of its work.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Subagent {
    /// The tool call that started it: the step with this id is its place in the timeline.
    pub id: String,
    /// The provider's own name for it, by which an agent that is resumed is known again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// What it was started for, in a few words.
    pub title: String,
    /// Its kind ("general-purpose", "Explore", ...), if the provider says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// What it was asked.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prompt: String,
    #[serde(default)]
    pub status: SubStatus,
    /// It works on while the agent that started it goes on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub background: bool,
    /// What it is doing now, in the provider's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doing: Option<String>,
    /// Its own steps and what it said.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Message>,
    #[serde(default)]
    pub started_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<u64>,
    /// Tokens it has used so far.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubStatus {
    Running,
    #[default]
    Completed,
    Failed,
    /// Stopped by hand, or gone with the turn that started it.
    Stopped,
}

/// A message that waits behind a thread's running turn.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Queued {
    /// What was typed.
    pub text: String,
    /// The replies quoted with it: they go ahead of the text, as in a message sent at once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quotes: Vec<crate::context::Quote>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<crate::attachment::Attachment>,
}

/// What sending does while a turn runs (the Electron app's `followUpBehavior`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FollowUp {
    /// The message waits, and goes when the turn has ended.
    #[default]
    Queue,
    /// The turn is stopped where it is and goes on with the message.
    Steer,
}

impl FollowUp {
    pub const ALL: [FollowUp; 2] = [FollowUp::Queue, FollowUp::Steer];
}

impl std::fmt::Display for FollowUp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            FollowUp::Queue => "Queue",
            FollowUp::Steer => "Steer",
        })
    }
}

/// Which keys send what is typed in the composer (the Electron app's `sendShortcut`). Shift+Enter
/// begins a new line with each of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SendKey {
    #[default]
    Enter,
    /// Enter sends one line. In a message of several it begins the next, and Ctrl+Enter sends.
    ModEnterMultiline,
    /// Enter begins a new line, Ctrl+Enter sends.
    ModEnter,
}

impl SendKey {
    pub const ALL: [SendKey; 3] = [SendKey::Enter, SendKey::ModEnterMultiline, SendKey::ModEnter];

    /// Enter alone begins a new line in a message that has so many.
    pub fn breaks(self, lines: usize) -> bool {
        match self {
            SendKey::Enter => false,
            SendKey::ModEnterMultiline => lines > 1,
            SendKey::ModEnter => true,
        }
    }
}

impl std::fmt::Display for SendKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let key = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl" };
        match self {
            SendKey::Enter => f.write_str("Enter"),
            SendKey::ModEnterMultiline => write!(f, "{key} + Enter for multiline prompts"),
            SendKey::ModEnter => write!(f, "{key} + Enter always"),
        }
    }
}

/// How wide the chat's column may get in a wide window (the Electron app's `chatWidth`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatWidth {
    #[default]
    Comfortable,
    Wide,
    Full,
}

impl ChatWidth {
    pub const ALL: [ChatWidth; 3] = [ChatWidth::Comfortable, ChatWidth::Wide, ChatWidth::Full];

    /// The most it gets, in pixels.
    pub fn most(self) -> f32 {
        match self {
            ChatWidth::Comfortable => 736.0,
            ChatWidth::Wide => 1152.0,
            ChatWidth::Full => f32::INFINITY,
        }
    }
}

impl std::fmt::Display for ChatWidth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ChatWidth::Comfortable => "Comfortable",
            ChatWidth::Wide => "Wide",
            ChatWidth::Full => "Full",
        })
    }
}

/// Where the windows go that agents open while they test an app ([`crate::screen`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TestWindows {
    /// Into Polaris, and the first one opens the panel's tab for them.
    #[default]
    Tab,
    /// Into Polaris, which opens nothing by itself.
    Background,
    /// On the user's screen, as from a terminal.
    Screen,
}

impl TestWindows {
    pub const ALL: [TestWindows; 3] = [TestWindows::Tab, TestWindows::Background, TestWindows::Screen];
}

impl std::fmt::Display for TestWindows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            TestWindows::Tab => "In a tab",
            TestWindows::Background => "In the background",
            TestWindows::Screen => "On my screen",
        })
    }
}

/// Where a thread branched off another one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fork {
    /// The thread it came from.
    pub from: String,
    /// How many of that thread's messages came along: they are the start of this one.
    pub at: usize,
    /// The thread it came from has gone back to before that point ("Edit from here"), so it
    /// shows no mark for this fork any more.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub detached: bool,
}

/// The app's mascot (Settings → Appearance → Mascot).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mascot {
    /// The Polaris star: a 3D pet that reacts to what the agent does and likes being petted.
    #[default]
    Star,
    /// The Electron app's bots, with the activity orb while a turn runs.
    Orbie,
    /// Frogurt, the 3D frog.
    Frog,
}

impl Mascot {
    pub const ALL: [Mascot; 3] = [Mascot::Star, Mascot::Orbie, Mascot::Frog];

    pub fn label(self) -> &'static str {
        match self {
            Mascot::Star => "Polaris star",
            Mascot::Orbie => "Orbie",
            Mascot::Frog => "Frogurt",
        }
    }
}

/// A worktree made for a thread: where it is, its branch, and the branch it started from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorktreeRef {
    pub path: PathBuf,
    pub branch: String,
    #[serde(default)]
    pub base: Option<String>,
}

impl Thread {
    /// An empty thread.
    pub fn new(id: String, project_id: String, provider: ProviderKind, title: String, updated_at: u64) -> Thread {
        Thread { id, project_id, provider, title, session_id: None, model: None, effort: None, fast: false, access: Default::default(), messages: Talk::default(), updated_at, seed: None, base: None, settled: None, snoozed_until: None, snoozed_at: None, stays: false, archived: None, draft: String::new(), lead: None, worktree: None, at_work: false, resume_at: None, seen: None, unread: false, fork: None, queued: vec![], queue_held: false, subagents: vec![], plans: vec![], plan_mode: false, planning: None, answered: vec![], open_questions: vec![], put_by: String::new(), handoffs: vec![], parts: vec![], marks: vec![], back: None, background: vec![], context: None }
    }

    /// The plan that the tool call under `id` proposed.
    pub fn plan(&self, id: &str) -> Option<&Plan> {
        self.plans.iter().find(|p| p.id == id)
    }

    /// The agent proposed a plan with the tool call under `id`. It takes the place of the plans
    /// that still waited for the user's word.
    pub fn propose(&mut self, id: &str, markdown: String) {
        self.put_plan(id, markdown, false);
    }

    /// The same for a plan that the agent is still writing: this is what there is of it.
    pub fn propose_so_far(&mut self, id: &str, markdown: String) {
        self.put_plan(id, markdown, true);
    }

    fn put_plan(&mut self, id: &str, markdown: String, unfinished: bool) {
        if let Some(known) = self.plans.iter_mut().find(|p| p.id == id) {
            (known.markdown, known.unfinished) = (markdown, unfinished);
            return;
        }
        for waiting in self.plans.iter_mut().filter(|p| p.status == PlanStatus::Active) {
            waiting.status = PlanStatus::Superseded;
        }
        self.plans.push(Plan { id: id.to_owned(), markdown, status: PlanStatus::Active, unfinished });
    }

    /// The plan that waits for the user's word: the latest one, until it is carried out.
    pub fn open_plan(&self) -> Option<&Plan> {
        self.plans.last().filter(|p| p.status == PlanStatus::Active && !p.unfinished)
    }

    /// The helper of its agent's that a request comes from, by what it was given to do. `None`:
    /// the agent itself asks.
    pub fn asked_by(&self, ask: &crate::provider::Ask) -> Option<&str> {
        let helper = ask.helper.as_deref()?;
        Some(self.subagents.iter().find(|s| s.task.as_deref() == Some(helper)).map_or("Subagent", |s| s.title.as_str()))
    }

    /// What its last turn ended on: what is only noted of a turn does not count.
    pub fn ended_on(&self) -> Option<&Message> {
        self.messages.iter().rev().find(|m| !matches!(m, Message::Worked { .. } | Message::Changes { .. }))
    }

    /// The plan under `id` went to an agent to be carried out: it waits no longer.
    pub fn carried_out(&mut self, id: &str) {
        if let Some(plan) = self.plans.iter_mut().find(|p| p.id == id) {
            plan.status = PlanStatus::Completed;
        }
    }

    /// The reasoning level a turn runs with: the picked one, or the closest its model offers.
    pub fn level(&self) -> &'static str {
        crate::catalog::effective_level(self.provider, self.model.as_deref(), self.effort.as_deref())
    }

    /// Fast is only available when this Codex model advertises the tier.
    pub fn fast_tier(&self) -> Option<crate::catalog::FastTier> {
        (self.provider == ProviderKind::Codex).then(|| crate::catalog::fast_tier(self.model.as_deref())).flatten()
    }

    pub fn reasoning_label(&self) -> String {
        let level = crate::catalog::level_label(self.level());
        if self.fast && self.fast_tier().is_some() { format!("{level}, Fast") } else { level.to_owned() }
    }

    /// New activity from the user brings the thread back to the inbox.
    pub fn revive(&mut self) {
        (self.settled, self.snoozed_until, self.snoozed_at, self.archived) = (None, None, None, None);
    }
}

/// App-wide settings (Settings page).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "yes")]
    pub dark: bool,
    /// Multiplies every text size (0.8 to 1.4).
    #[serde(default = "one")]
    pub text_scale: f32,
    #[serde(default = "claude")]
    pub default_provider: ProviderKind,
    #[serde(default = "yes")]
    pub confirm_delete: bool,
    #[serde(default = "yes")]
    pub confirm_delete_thread: bool,
    #[serde(default = "yes")]
    pub open_last_thread: bool,
    /// The panel docked at the chat's right: closed until it is asked for, as in the Electron app.
    #[serde(default)]
    pub show_right_panel: bool,
    /// The thread details card at the chat's top right.
    #[serde(default = "yes")]
    pub show_details: bool,
    #[serde(default)]
    pub isolate_new_projects: bool,
    /// Where Polaris's projects folder is: `clone::IN_DOCUMENTS` or `clone::IN_HOME`;
    /// empty picks Documents when there is one (`clone::projects_root`).
    #[serde(default)]
    pub projects_in: String,
    /// Calm mode: no beams, orbs or hopping bots.
    #[serde(default)]
    pub calm: bool,
    #[serde(default = "yes")]
    pub composer_beam: bool,
    /// The subtle always-on beam around the composer (off by default, as in Electron).
    #[serde(default)]
    pub idle_beam: bool,
    /// Snow falls behind the pages and settles on cards, messages and the composer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub snow: bool,
    /// Frost on the edges of cards, menus and buttons, and cooler lines.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ice: bool,
    /// Starred model ids.
    #[serde(default)]
    pub favorites: Vec<String>,
    /// The user's own names for models, by the id a model is listed under
    /// ([`crate::catalog::listed_model`]). A nickname stands for the model's name in the chat
    /// window and on the Discord card.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub model_nicknames: std::collections::BTreeMap<String, String>,
    /// How threads tell of themselves while the window is out of sight ([`crate::notify`]).
    #[serde(default, skip_serializing_if = "crate::notify::Mode::is_off")]
    pub notification_mode: crate::notify::Mode,
    /// A note inside the window when another thread finishes, fails or needs the user.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_app_notifications: bool,
    /// When the text of a running turn shows ([`crate::streaming`]): by finished paragraphs
    /// unless another way is chosen.
    #[serde(default, skip_serializing_if = "crate::streaming::Mode::is_default")]
    pub response_streaming: crate::streaming::Mode,
    /// The keyboard shortcuts that the user changed, by the names the app has for them: other
    /// keys, or `None` where there are to be none.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub shortcuts: std::collections::BTreeMap<String, Option<crate::keywords::Combo>>,
    /// Keywords over the composer ([`crate::keywords`]): off until they are asked for.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keywords_on: bool,
    /// The words and sentences kept at hand, in the order of the strip.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<crate::keywords::Keyword>,
    /// Whether long words the user types often are offered as keywords.
    #[serde(default = "yes")]
    pub keyword_offers: bool,
    /// Offered words the user turned down: they are not offered again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords_dismissed: Vec<String>,
    /// The editor a project was last opened in from a thread's card ([`crate::editors`]):
    /// "Open in" names it while it is installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_editor: Option<String>,
    /// A font the user uploaded; replaces the interface font (not code or diffs).
    #[serde(default)]
    pub custom_font: Option<CustomFont>,
    /// An installed font family picked from the list (an uploaded font wins over it).
    #[serde(default)]
    pub font_family: Option<String>,
    /// An installed monospace family picked for code, tool output and diffs (`None` keeps the system monospace).
    #[serde(default)]
    pub code_font_family: Option<String>,
    /// Text drawn slightly heavier, as macOS font smoothing (and the Electron app) draws it.
    #[serde(default = "yes")]
    pub font_smoothing: bool,
    /// Always show the composer's usage button, not just the percent left under 20 %.
    #[serde(default)]
    pub usage_always_show: bool,
    /// The agent's usage limits as a gauge beside the send button.
    #[serde(default = "yes")]
    pub usage_meter: bool,
    /// How full the agent's context window is, as a ring beside the send button.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub context_meter: bool,
    /// Discord Rich Presence while Polaris is open.
    #[serde(default = "yes")]
    pub discord: bool,
    /// "In <project>" and the GitHub button on the Discord card. Off: "In a project", no button.
    /// Saved as `discord_project`: older files hold a `discord_show_project` that was on by default,
    /// from when it meant only the button, so it does not say that the user wants names shown.
    #[serde(default, rename = "discord_project")]
    pub discord_show_project: bool,
    /// The thread's title after the project on the Discord card.
    #[serde(default)]
    pub discord_show_names: bool,
    /// Color theme id ("polaris" or one of the built-ins).
    #[serde(default = "polaris_theme")]
    pub theme: String,
    /// Follow the desktop's light or dark scheme instead of `dark`.
    #[serde(default)]
    pub follow_system: bool,
    /// Quiet days after which a thread settles by itself; 0 never.
    #[serde(default = "three")]
    pub auto_settle_days: u32,
    /// The composer of a thread folds up while its messages are scrolled.
    #[serde(default = "yes")]
    pub fold_composer: bool,
    /// Which keys send a message.
    #[serde(default)]
    pub send_key: SendKey,
    #[serde(default)]
    pub chat_width: ChatWidth,
    /// How the time of day is said.
    #[serde(default)]
    pub hours: crate::clock::Hours,
    /// A thread that ran into its agent's usage limit goes on by itself once that is reset.
    #[serde(default)]
    pub auto_resume: bool,
    /// It is snoozed until then.
    #[serde(default)]
    pub snooze_limited: bool,
    /// Turns that were cut off because Polaris was closed, updated or died go on when it starts.
    #[serde(default)]
    pub continue_after_restart: bool,
    /// The blueprint artwork at the top of the sidebar.
    #[serde(default = "yes")]
    pub sidebar_artwork: bool,
    #[serde(default)]
    pub snapshots: bool,
    #[serde(default = "yes")]
    pub snapshot_sound: bool,
    /// Your own picture behind the window.
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub background_enabled: bool,
    /// How strongly the page color covers the picture, percent.
    #[serde(default = "sixty")]
    pub background_dim: u32,
    #[serde(default)]
    pub background_blur: u32,
    /// Transparent mode: the desktop and other windows show through this one.
    #[serde(default)]
    pub transparent: bool,
    /// How solid the window is in transparent mode, percent.
    #[serde(default = "sixty")]
    pub transparent_opacity: u32,
    /// Ask the desktop to blur what shows through (read when the window opens).
    #[serde(default = "yes")]
    pub transparent_blur: bool,
    /// The command palette has been opened once (a "First steps" item).
    #[serde(default)]
    pub palette_opened: bool,
    #[serde(default)]
    pub first_steps_hidden: bool,
    /// Discord application id for the card; empty uses the built-in one.
    #[serde(default)]
    pub discord_client_id: String,
    /// Tell each agent which other agents work in the same project (`team.rs`).
    #[serde(default = "yes")]
    pub team_briefing: bool,
    /// What sending does while a turn runs: queue the message, or steer the turn with it.
    #[serde(default)]
    pub follow_up: FollowUp,
    #[serde(default)]
    pub test_windows: TestWindows,
    /// Plan mode, a legacy feature that is off unless asked for (as in the Electron app):
    /// Build/Plan in the composer, `/plan`, `/default` and Shift+Tab.
    #[serde(default)]
    pub plan_mode: bool,
    /// The activity orb's look per state, as (state, variant); a state not listed uses its default.
    #[serde(default)]
    pub orb_looks: Vec<(String, String)>,
    /// Which mascot keeps you company: the pet on the composer, the avatars and the new-thread hero.
    #[serde(default)]
    pub mascot: Mascot,
    /// Your own picture at the top of the sidebar (a file in the data folder), instead of the artwork.
    #[serde(default)]
    pub banner: Option<String>,
    /// How the Diff tab shows changes.
    #[serde(default, skip_serializing_if = "DiffLook::is_default")]
    pub diff: DiffLook,
    /// How the right panel shows a file.
    #[serde(default, skip_serializing_if = "FileLook::is_default")]
    pub file: FileLook,
    /// Links in the chat and the terminals open beside the chat, not in the system's browser.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub links_inside: bool,
    #[serde(default, skip_serializing_if = "NewPage::is_default")]
    pub new_page: NewPage,
    /// The composer's list after `/` has the skills too. After `$` they always are.
    #[serde(default = "yes")]
    pub slash_skills: bool,
    /// A small model finds the titles of new threads. Off: the first words of the prompt are it.
    #[serde(default = "yes")]
    pub write_titles: bool,
    /// The model that writes commit messages, descriptions of pull requests and titles of threads.
    /// Nothing: one of the thread's agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_model: Option<String>,
    /// What Polaris puts away by itself.
    #[serde(default, skip_serializing_if = "crate::storage::Rules::is_default")]
    pub cleanup: crate::storage::Rules,
    #[serde(default, skip_serializing_if = "crate::source_control::SourceControl::is_default")]
    pub source_control: crate::source_control::SourceControl,
}

/// How the Diff tab shows changes. All off at first, as in the Electron app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiffLook {
    /// What was there and what is there now beside each other, not under each other.
    pub split: bool,
    /// Long lines go on out of sight instead of breaking.
    pub straight: bool,
    /// Changes of nothing but blanks are changes, too.
    pub blanks: bool,
    /// Files start open.
    pub open: bool,
    /// The files are listed beside the changes.
    pub tree: bool,
}

impl DiffLook {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// What a page that is opened beside the chat begins with.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewPage {
    /// The device it is as large as, by its name. Nothing: it fills the panel.
    pub device: Option<String>,
    /// In hundredths. Nothing: 100.
    pub zoom: Option<u16>,
    /// It is told to be dark, or light. Nothing: whatever Polaris is.
    pub dark: Option<bool>,
}

impl NewPage {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// How the right panel shows a file. All off at first, as in the Electron app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileLook {
    /// Long lines go on out of sight instead of breaking.
    pub straight: bool,
    /// Markdown as it reads, not as it is written.
    pub rendered: bool,
    /// Tables as they are written, not as tables.
    pub raw_tables: bool,
    /// Without the project's files beside it.
    pub alone: bool,
}

impl FileLook {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// What one turn cost, per model (Claude reports this; Codex records zero).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UsageRecord {
    pub at: u64,
    pub project_id: String,
    pub provider: ProviderKind,
    pub model: String,
    #[serde(default)]
    pub cost_usd: f64,
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    /// The thread it was for; records from before this was kept have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
}

/// How much of its context window a thread's agent uses, as it said last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextUse {
    /// Tokens.
    pub used: u64,
    /// The size of the window, where the agent tells it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<u64>,
    /// When it said so, in Unix seconds.
    #[serde(default)]
    pub at: u64,
}

impl ContextUse {
    /// The part of the window that is used, 0 to 1.
    pub fn share(&self) -> Option<f32> {
        self.window.filter(|w| *w > 0).map(|w| (self.used as f64 / w as f64).min(1.0) as f32)
    }
}

/// An agent run over ACP: the program, its arguments and the variables it needs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AcpAgent {
    /// Lower-case letters, digits, `.`, `_`, `-`: it names the model id `acp:<id>`.
    pub id: String,
    pub name: String,
    /// A program name (found on `PATH`) or an absolute path. Never a shell line.
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: Vec<(String, String)>,
    #[serde(default)]
    pub version: String,
    /// "registry" or "custom".
    #[serde(default)]
    pub source: String,
}

impl AcpAgent {
    /// The model id a thread uses to pick this agent.
    pub fn model_id(&self) -> String {
        format!("acp:{}", self.id)
    }
}

/// An uploaded font, copied into `<home>/fonts/`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomFont {
    /// File name inside the fonts folder.
    pub file: String,
    /// Family name read from the font itself.
    pub family: String,
}

fn polaris_theme() -> String {
    "polaris".into()
}
fn sixty() -> u32 {
    60
}
fn three() -> u32 {
    3
}
fn one() -> f32 {
    1.0
}
fn claude() -> ProviderKind {
    ProviderKind::Claude
}

impl Default for Settings {
    fn default() -> Self {
        serde_json::from_str("{}").unwrap()
    }
}

/// The longest nickname a model can be given, in characters.
pub const NICKNAME_MAX: usize = 32;

impl Settings {
    /// The nickname of the model listed under `id`, when it has one.
    pub fn nickname(&self, id: &str) -> Option<&str> {
        self.model_nicknames.get(id).map(String::as_str).filter(|n| !n.is_empty())
    }

    /// Gives the model listed under `id` a nickname, or takes its nickname away when `name` has
    /// no words in it. Line breaks and runs of spaces become one space, and what is past
    /// [`NICKNAME_MAX`] characters is cut. Says whether anything changed.
    pub fn set_nickname(&mut self, id: &str, name: &str) -> bool {
        let name: String = name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(NICKNAME_MAX).collect();
        let name = name.trim_end().to_owned();
        if name.is_empty() {
            return self.model_nicknames.remove(id).is_some();
        }
        self.model_nicknames.insert(id.to_owned(), name.clone()).as_ref() != Some(&name)
    }

    /// What a model goes by: its nickname, else its own name. `id` is a thread's pick or what an
    /// agent reported, and `None` when nothing is picked.
    pub fn model_label(&self, p: ProviderKind, id: Option<&str>) -> String {
        crate::catalog::listed_model(p, id).and_then(|m| self.nickname(m.id)).map(str::to_owned).unwrap_or_else(|| crate::catalog::model_name(p, id))
    }
}

/// A Workspace document (plain text).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Doc {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub updated_at: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub docs: Vec<Doc>,
    #[serde(default)]
    pub projects: Vec<Project>,
    #[serde(default)]
    pub threads: Vec<Thread>,
    #[serde(default)]
    pub usage_log: Vec<UsageRecord>,
    #[serde(default)]
    pub tasks: Vec<crate::schedule::Task>,
    #[serde(default)]
    pub themes: Vec<crate::themes::CustomTheme>,
    #[serde(default)]
    pub hosts: Vec<SshHost>,
    /// Agents that speak ACP, from the registry or added by hand (Settings → ACP Agents).
    #[serde(default)]
    pub acp_agents: Vec<AcpAgent>,
    #[serde(default)]
    pub layout: Layout,
    /// Clone URLs used last, newest first, offered again in Add project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_clones: Vec<String>,
    /// Prompts put aside from the composer (`stash.rs`), newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stash: Vec<crate::stash::Stashed>,
    /// The threads pinned to the top of the sidebar, in the user's order (`pins.rs`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<String>,
}

/// How many clone URLs `recent_clones` keeps.
pub const RECENT_CLONES: usize = 8;

impl State {
    /// Puts a clone URL first in `recent_clones`, once, keeping at most `RECENT_CLONES`.
    pub fn note_clone(&mut self, url: &str) {
        let url = url.trim().trim_end_matches('/');
        if url.is_empty() {
            return;
        }
        self.recent_clones.retain(|u| u != url);
        self.recent_clones.insert(0, url.to_owned());
        self.recent_clones.truncate(RECENT_CLONES);
    }

    /// The thread an agent belongs to: its lead's id, or its own when it leads.
    pub fn lead_of<'a>(&'a self, id: &'a str) -> &'a str {
        self.threads.iter().find(|t| t.id == id).and_then(|t| t.lead.as_deref()).unwrap_or(id)
    }

    /// A checkout or another agent binds the draft to its original project.
    pub fn movable_draft(&self, id: &str) -> bool {
        let crew = self.crew(id);
        matches!(crew.as_slice(), [t] if t.id == id && t.lead.is_none() && t.messages.is_empty()
            && t.session_id.is_none() && t.worktree.is_none() && t.seed.is_none())
    }

    /// Every agent of a thread, the lead first, then the others in the order they joined.
    pub fn crew(&self, id: &str) -> Vec<&Thread> {
        let lead = self.lead_of(id);
        let first = self.threads.iter().filter(|t| t.id == lead);
        first.chain(self.threads.iter().filter(|t| t.lead.as_deref() == Some(lead))).collect()
    }
}

/// How the window was arranged when Polaris was last used, restored at the next start.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    /// Window size in logical pixels.
    #[serde(default)]
    pub window: Option<(f32, f32)>,
    /// The right panel's open surfaces in the order of their tabs ("files", "git", ...), the
    /// one in view, and the width the panel was dragged to (0: its usual width).
    #[serde(default)]
    pub panel_tabs: Vec<String>,
    #[serde(default)]
    pub panel_tab: String,
    /// The surfaces shown under each other, from the top; empty while one tab is in view.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panel_stack: Vec<String>,
    /// The files that are open there. A tab names one by its number in this list: "file:0".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panel_files: Vec<PanelFile>,
    #[serde(default)]
    pub panel_width: f32,
    /// The height the terminals under the chat were dragged to (0: their usual height).
    #[serde(default)]
    pub drawer_height: f32,
    /// Folders open in the panel's file tree.
    #[serde(default)]
    pub open_dirs: Vec<PathBuf>,
    #[serde(default)]
    pub show_settled: bool,
    #[serde(default)]
    pub show_snoozed: bool,
    /// The sidebar is folded away.
    #[serde(default)]
    pub sidebar_closed: bool,
    /// The Working shelf is folded.
    #[serde(default)]
    pub hide_working: bool,
    /// Tools → Usage: the tab ("cost", "tokens", "limits") and the range in days.
    #[serde(default)]
    pub usage_tab: String,
    #[serde(default)]
    pub usage_days: u32,
    /// Tools → Import: "sessions" or "apps".
    #[serde(default)]
    pub import_tab: String,
    /// The tool opened last ("skills", "import", "usage" or "pulls"): the sidebar's Tools button
    /// opens it again.
    #[serde(default)]
    pub tool: String,
    /// Two threads side by side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<SplitView>,
}

/// Two threads side by side, each by its first agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SplitView {
    /// The one with the focus.
    pub thread: String,
    /// The other one, and whether it stands at the left.
    pub beside: String,
    #[serde(default)]
    pub left: bool,
}

/// A file that is open in the right panel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelFile {
    /// The folder it was opened from: its tab is there while a thread works in it.
    pub dir: PathBuf,
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SshHost {
    pub id: String,
    pub name: String,
    pub target: String,
    #[serde(default)]
    pub port: Option<u16>,
}

impl SshHost {
    pub fn remote(&self) -> crate::remote::Remote {
        crate::remote::Remote { target: self.target.clone(), port: self.port }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoteDir {
    pub host_id: String,
    pub dir: String,
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Milliseconds since 1970.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn new_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{prefix}-{nanos:x}-{:x}", N.fetch_add(1, Ordering::Relaxed))
}

/// A random name in the form of a UUID (version 4), for a program that takes no other.
pub fn new_uuid() -> String {
    use std::hash::{BuildHasher, Hasher, RandomState};
    // Each hasher starts from keys of its own, which the standard library takes from chance.
    let half = || RandomState::new().build_hasher().finish();
    let (a, b) = (half(), half());
    format!("{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}", a >> 32, a >> 16 & 0xffff, a & 0xfff, 0x8000 | b >> 48 & 0x3fff, b & 0xffff_ffff_ffff)
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn enter_sends_or_begins_a_new_line() {
        let breaks = |key: SendKey| [1, 2].map(|lines| key.breaks(lines));
        assert_eq!(SendKey::ALL.map(breaks), [[false, false], [false, true], [true, true]]);
        // By the names that the Electron app has for them.
        let kept = |key: SendKey| serde_json::to_string(&key).unwrap();
        assert_eq!(SendKey::ALL.map(kept), [r#""enter""#, r#""mod-enter-multiline""#, r#""mod-enter""#]);
    }

    #[test]
    fn a_uuid_is_one_and_never_the_same() {
        let all: std::collections::HashSet<String> = (0..500).map(|_| new_uuid()).collect();
        assert_eq!(all.len(), 500);
        for id in all {
            let parts: Vec<&str> = id.split('-').collect();
            assert_eq!(parts.iter().map(|p| p.len()).collect::<Vec<_>>(), [8, 4, 4, 4, 12], "{id}");
            assert!(parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_hexdigit())), "{id}");
            assert!(parts[2].starts_with('4') && matches!(parts[3].as_bytes()[0], b'8' | b'9' | b'a' | b'b'), "{id}");
        }
    }

    #[test]
    fn project_picker_only_moves_independent_drafts() {
        let mut state: State = serde_json::from_str("{}").unwrap();
        let mut th = Thread::new("t".into(), "p".into(), ProviderKind::Claude, "draft".into(), 0);
        th.draft = "unsent".into();
        state.threads.push(th.clone());
        assert!(state.movable_draft("t"));
        state.threads[0].session_id = Some("session".into());
        assert!(!state.movable_draft("t"));
        state.threads[0].session_id = None;
        state.threads[0].worktree = Some(WorktreeRef { path: "checkout".into(), branch: "test".into(), base: None });
        assert!(!state.movable_draft("t"));
        state.threads[0].worktree = None;
        th.id = "agent".into();
        th.lead = Some("t".into());
        state.threads.push(th);
        assert!(!state.movable_draft("t") && !state.movable_draft("agent"));
    }

    #[test]
    fn recent_clones_dedupe_cap_and_round_trip() {
        let mut state: State = serde_json::from_str("{}").unwrap();
        assert!(state.recent_clones.is_empty(), "old state files load");
        for i in 0..10 {
            state.note_clone(&format!("https://github.com/o/r{i}.git"));
        }
        state.note_clone("https://github.com/o/r5.git/");
        assert_eq!(state.recent_clones.len(), RECENT_CLONES);
        assert_eq!(state.recent_clones[0], "https://github.com/o/r5.git");
        assert_eq!(state.recent_clones.iter().filter(|u| u.ends_with("r5.git")).count(), 1);
        let back: State = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert_eq!(back.recent_clones, state.recent_clones);
    }

    #[test]
    fn layout_and_drafts_round_trip() {
        let l = Layout { panel_tabs: vec!["files".into(), "git".into()], panel_tab: "git".into(), panel_width: 480.0, show_settled: true, usage_tab: "limits".into(), usage_days: 7, tool: "usage".into(), import_tab: "apps".into(), window: Some((900.0, 700.0)), ..Default::default() };
        let back: Layout = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        assert_eq!(back, l);
        let old: State = serde_json::from_str("{}").unwrap();
        assert_eq!(old.layout, Layout::default(), "state files from before keep working");
        let l = Layout { panel_files: vec![PanelFile { dir: "p".into(), path: "p/a.rs".into() }], panel_tabs: vec!["file:0".into()], ..Default::default() };
        assert_eq!(serde_json::from_str::<Layout>(&serde_json::to_string(&l).unwrap()).unwrap(), l);
        // A layout from before the panel had tabs: what it does not know is left out.
        let older: Layout = serde_json::from_str(r#"{"panel_closed":["files"],"show_settled":true}"#).unwrap();
        assert!(older.show_settled && older.panel_tabs.is_empty() && older.panel_width == 0.0);
        let mut th = Thread::new("t".into(), "p".into(), ProviderKind::Claude, "x".into(), 0);
        assert!(!serde_json::to_string(&th).unwrap().contains("draft"), "no draft, no field");
        th.draft = "half a thought".into();
        let back: Thread = serde_json::from_str(&serde_json::to_string(&th).unwrap()).unwrap();
        assert_eq!(back.draft, "half a thought");
    }

    #[test]
    fn messages_keep_the_time_they_were_sent() {
        // From before times were kept: no field, and none is written back.
        let old: Message = serde_json::from_str(r#"{"kind":"user","text":"hi"}"#).unwrap();
        assert!(matches!(&old, Message::User { at: None, .. }));
        assert_eq!(serde_json::to_string(&old).unwrap(), r#"{"kind":"user","text":"hi"}"#);
        let reply = Message::Assistant { text: "ok".into(), at: Some(1_796_493_000) };
        let json = serde_json::to_string(&reply).unwrap();
        assert_eq!(json, r#"{"kind":"assistant","text":"ok","at":1796493000}"#);
        assert!(matches!(serde_json::from_str::<Message>(&json).unwrap(), Message::Assistant { at: Some(1_796_493_000), .. }));
    }

    #[test]
    fn a_steer_is_marked_and_older_messages_read_as_prompts() {
        // From before steering: no field, a prompt that starts a turn, and none is written back.
        let old: Message = serde_json::from_str(r#"{"kind":"user","text":"hi"}"#).unwrap();
        assert!(old.starts_turn());
        assert_eq!(serde_json::to_string(&old).unwrap(), r#"{"kind":"user","text":"hi"}"#);
        let steer = Message::User { text: "the other file".into(), attachments: vec![], at: None, steer: true };
        let json = serde_json::to_string(&steer).unwrap();
        assert_eq!(json, r#"{"kind":"user","text":"the other file","steer":true}"#);
        let back: Message = serde_json::from_str(&json).unwrap();
        assert!(matches!(&back, Message::User { steer: true, .. }) && !back.starts_turn());
        // Only a prompt starts a turn.
        assert!(!Message::Assistant { text: "ok".into(), at: None }.starts_turn());
    }

    #[test]
    fn a_nickname_is_tidied_kept_and_taken_away() {
        let mut st = Settings::default();
        assert_eq!(st.nickname("claude-opus-5-6"), None);
        assert!(st.set_nickname("claude-opus-5-6", "  Big \n  O  "));
        assert_eq!(st.nickname("claude-opus-5-6"), Some("Big O"), "one line, single spaces");
        assert!(!st.set_nickname("claude-opus-5-6", "Big O"), "the same name again changes nothing");
        // No longer than the limit, counted in characters and not in bytes.
        assert!(st.set_nickname("claude-opus-5-6", &"é".repeat(NICKNAME_MAX + 9)));
        assert_eq!(st.nickname("claude-opus-5-6").unwrap().chars().count(), NICKNAME_MAX);
        // A name with no words takes the nickname away, once.
        assert!(st.set_nickname("claude-opus-5-6", "   "));
        assert_eq!(st.nickname("claude-opus-5-6"), None);
        assert!(!st.set_nickname("claude-opus-5-6", ""));
        assert!(st.model_nicknames.is_empty());
    }

    #[test]
    fn a_model_goes_by_its_nickname() {
        let mut st = Settings::default();
        let c = ProviderKind::Claude;
        assert_eq!(st.model_label(c, Some("claude-opus-5-6")), "Claude Opus 5.6");
        st.set_nickname("claude-opus-5-6", "Big O");
        assert_eq!(st.model_label(c, Some("claude-opus-5-6")), "Big O");
        // What a CLI reports for it (a context tag, a snapshot date) is the same model.
        assert_eq!(st.model_label(c, Some("claude-opus-5-6[1m]")), "Big O");
        assert_eq!(st.model_label(c, Some("claude-opus-5-6-20261001")), "Big O");
        // Other models keep their names; one that is not listed is named after its id.
        assert_eq!(st.model_label(c, Some("claude-haiku-5-5")), "Claude Haiku 5.5");
        assert_eq!(st.model_label(c, Some("claude-mystery-9")), "Claude Mystery 9");
        // Nothing picked: the model named then is the one whose nickname shows.
        assert_eq!(st.model_label(c, None), crate::catalog::model_name(c, None));
        st.set_nickname("claude-sonnet-5-6", "Sonny");
        assert_eq!(st.model_label(c, None), "Sonny");
        // OpenCode's own choice is no listed model: it has no nickname to show.
        st.set_nickname("default", "Mine");
        assert_eq!(st.model_label(ProviderKind::OpenCode, Some("default")), "OpenCode");
        assert_eq!(st.model_label(ProviderKind::OpenCode, None), "OpenCode");
    }

    #[test]
    fn notifications_are_an_optional_part_of_the_settings() {
        use crate::notify::Mode;
        // A state file from before notifications reads: they are off, and stay unwritten.
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.notification_mode == Mode::Off && !old.in_app_notifications);
        let written = serde_json::to_string(&old).unwrap();
        assert!(!written.contains("notification_mode") && !written.contains("in_app_notifications"));
        let mut st = old;
        (st.notification_mode, st.in_app_notifications) = (Mode::NotificationsAndSound, true);
        let written = serde_json::to_string(&st).unwrap();
        assert!(written.contains("\"notification_mode\":\"notifications-and-sound\"") && written.contains("\"in_app_notifications\":true"));
        let back: Settings = serde_json::from_str(&written).unwrap();
        assert!(back.notification_mode == Mode::NotificationsAndSound && back.in_app_notifications);
    }

    #[test]
    fn changed_shortcuts_are_an_optional_part_of_the_settings() {
        use crate::keywords::Combo;
        let mut st: Settings = serde_json::from_str("{}").unwrap();
        assert!(st.shortcuts.is_empty() && !serde_json::to_string(&st).unwrap().contains("shortcuts"));
        st.shortcuts = [("sidebar.toggle".to_owned(), Some(Combo::of("e", true, false, false))), ("usage.open".to_owned(), None)].into();
        let written = serde_json::to_string(&st).unwrap();
        assert!(written.contains(r#""shortcuts":{"sidebar.toggle":{"key":"e","command":true},"usage.open":null}"#), "{written}");
        assert_eq!(serde_json::from_str::<Settings>(&written).unwrap().shortcuts, st.shortcuts);
    }

    #[test]
    fn keywords_are_an_optional_part_of_the_settings() {
        // A state file from before keywords reads: they are off, with nothing in the list.
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(!old.keywords_on && old.keywords.is_empty() && old.keyword_offers && old.keywords_dismissed.is_empty());
        let written = serde_json::to_string(&old).unwrap();
        assert!(!written.contains("keywords_on") && !written.contains("\"keywords\"") && !written.contains("keywords_dismissed"));
        // The editor used last is another such part.
        assert!(old.last_editor.is_none() && !written.contains("last_editor"));
        let mut st = old;
        st.keywords_on = true;
        crate::keywords::add(&mut st.keywords, "polaris-core").unwrap();
        st.keywords_dismissed.push("something".into());
        let back: Settings = serde_json::from_str(&serde_json::to_string(&st).unwrap()).unwrap();
        assert!(back.keywords_on);
        assert_eq!(back.keywords, st.keywords);
        assert_eq!(back.keywords_dismissed, ["something"]);
    }

    #[test]
    fn nicknames_are_an_optional_part_of_the_settings() {
        // A state file from before nicknames reads, and one without nicknames is written as before.
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.model_nicknames.is_empty());
        assert!(!serde_json::to_string(&old).unwrap().contains("model_nicknames"));
        let mut st = old;
        st.set_nickname("claude-opus-5-6", "Big O");
        let back: Settings = serde_json::from_str(&serde_json::to_string(&st).unwrap()).unwrap();
        assert_eq!(back.nickname("claude-opus-5-6"), Some("Big O"));
    }
}
