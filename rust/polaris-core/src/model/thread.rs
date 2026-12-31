//! A thread: what was said in it, and what is kept of its agents, plans and copies.

use super::*;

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
    /// What else waits there.
    #[serde(default, skip_serializing_if = "Held::is_empty")]
    pub held: Held,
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
    /// The icon the user gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<crate::own_icon::OwnIcon>,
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

/// The files and quotes that wait in a composer beside its words.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Held {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<crate::attachment::Attachment>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub quotes: Vec<crate::context::Quote>,
}

impl Held {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.quotes.is_empty()
    }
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
        Thread { id, project_id, provider, title, session_id: None, model: None, effort: None, fast: false, access: Default::default(), messages: Talk::default(), updated_at, seed: None, base: None, settled: None, snoozed_until: None, snoozed_at: None, stays: false, archived: None, draft: String::new(), held: Held::default(), lead: None, worktree: None, at_work: false, resume_at: None, seen: None, unread: false, fork: None, queued: vec![], queue_held: false, subagents: vec![], plans: vec![], plan_mode: false, planning: None, answered: vec![], open_questions: vec![], put_by: String::new(), handoffs: vec![], parts: vec![], marks: vec![], back: None, background: vec![], context: None, icon: None }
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
