//! Drivers for the agent CLIs. Each one runs a turn and emits [`AgentEvent`]s.

pub mod acp;
pub mod acp_agent;
pub mod antigravity;
pub mod claude;
pub mod codex;
pub mod cursor;
mod elicit;
mod ended;
pub mod grok;
mod input;
mod leaving;
pub mod once;
pub mod opencode;
pub mod pi;

pub use leaving::left;
pub use once::Once;

use crate::model::ProviderKind;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tokio::sync::mpsc::UnboundedSender;

#[derive(Clone, Debug, PartialEq)]
pub enum AgentEvent {
    /// The provider's own session id (save it to resume later).
    Session(String),
    /// So far the agent came in its session (`marks.rs`): a copy of that can end here.
    Mark(crate::marks::Point),
    Text(String),
    /// The agent finished the piece of text it was writing, or the thought, which more may
    /// follow: what it wrote shows whole from here (`crate::streaming`). Not every agent tells;
    /// what it does next, or the end of the turn, says the same.
    Said,
    Thinking(String),
    /// A step begins. `summary`: what the tool was given, the command or the file, whole
    /// ([`GIVEN`]); a row shows the first of it (`unseen::line`).
    ToolUse { id: String, name: String, summary: String },
    /// What the step `id` is about, where that was not known when it began.
    ToolAbout { id: String, summary: String },
    ToolResult { id: String, output: String, is_error: bool },
    /// The model the provider actually runs this turn.
    Model(String),
    /// What the turn cost for one model.
    Cost { model: String, cost_usd: f64, input_tokens: u64, output_tokens: u64 },
    /// Tokens in the context window now, and the window's size; either may be unknown.
    Context { used: Option<u64>, window: Option<u64> },
    OpenCodeContext { used: u64, window: Option<u64>, cache_hit: Option<f64> },
    /// Something a subagent did: `event`, as the agent started by tool call `parent` reported it.
    Sub { parent: String, event: Box<AgentEvent> },
    /// A subagent began, or how it is doing changed. `id`: the tool call that started it.
    SubState { id: String, state: SubState },
    /// The agent waits for the user's leave to do something.
    Ask(Ask),
    /// The request under this id is over: answered, or withdrawn by the agent.
    AskGone(String),
    /// The user allowed these for the rest of the session (rules as the provider writes them).
    Allowed(Vec<String>),
    /// The agent proposed a plan and waits for the user's word on it. `id`: the tool call that
    /// proposed it.
    Plan { id: String, markdown: String },
    /// What there is so far of a plan it is still writing. [`AgentEvent::Plan`] brings the whole.
    PlanSoFar { id: String, markdown: String },
    /// The agent wrote to its list of steps (`todo.rs`).
    Todo(crate::todo::Op),
    /// The agent sums the talk up to make room in its context window (`compaction.rs`).
    Compaction(crate::compaction::Compaction),
    /// The commands it has of its own (`commands.rs`), maybe by name alone.
    Commands(Vec<crate::commands::Command>),
    /// Its session was told to plan, or (`None`) to build again: what the way back takes, for
    /// the turns to come ([`TurnRequest::planning`]).
    Planning(Option<crate::model::Planning>),
    /// What the agent has going in the background now (`background.rs`): all of it, each time.
    Work(Vec<crate::background::Work>),
    /// The turn is over, and the agent's program stays, for what it has going in the background.
    /// From here it takes the next prompt ([`TurnRequest::next`]), or goes on by itself. It has
    /// left with [`AgentEvent::Done`].
    Rests,
    /// After its turn the agent goes on by itself, because of these. With none it does not say of
    /// what, or it goes on with something the user said just as the turn ended.
    Wakes(Vec<crate::background::Report>),
    Done,
    Error(String),
}

impl AgentEvent {
    /// The agent took its prompt in: it says, thinks, does or asks something. Before that a
    /// turn can still fail without the prompt ever having arrived (no sign-in, a limit, a
    /// process that would not start), and a session's id alone does not say that it has: some
    /// agents hand it out before they are given the prompt.
    pub fn heard(&self) -> bool {
        matches!(self, Self::Text(_) | Self::Thinking(_) | Self::ToolUse { .. } | Self::Sub { .. } | Self::SubState { .. } | Self::Ask(_) | Self::Plan { .. } | Self::PlanSoFar { .. } | Self::Todo(_))
    }
}

/// News of a subagent: only what the provider said this time is set.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SubState {
    /// The provider's own name for the agent.
    pub task: Option<String>,
    pub title: Option<String>,
    pub kind: Option<String>,
    pub prompt: Option<String>,
    /// What it is doing now.
    pub doing: Option<String>,
    pub status: Option<crate::model::SubStatus>,
    pub tokens: Option<u64>,
    /// It works on while the agent that started it goes on.
    pub background: bool,
}

/// Something a running agent may only do with the user's leave (the Electron app's pending
/// approval, `ComposerPendingApprovalPanel`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ask {
    /// The provider's name for the request: the answer carries it back.
    pub id: String,
    pub kind: AskKind,
    /// The helper that asks, by the provider's name for it ([`SubState::task`]). `None`: the
    /// agent itself.
    pub helper: Option<String>,
    /// The tool the agent wants to use.
    pub tool: String,
    /// What it wants to do: the command, the file, what the provider says of it. Whole
    /// ([`ASKED`]), as the user decides on what stands there.
    pub detail: String,
    /// What it wants to know from the user ([`AskKind::Questions`]).
    pub questions: Vec<Question>,
    /// The answers this request can take, where they are not the usual four under their usual
    /// names: an agent that speaks ACP names its own (see [`Ask::offered`]).
    pub offers: Vec<Offer>,
    /// The agent goes on without the answer to its questions. It gets that as a message, be its
    /// turn over or not, or never (the Electron app's `responseMode: "message"`).
    pub later: bool,
}

/// One answer a request for leave can take, as its button or its row in the menu says it (the
/// Electron app's `ProviderApprovalOption`).
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub decision: Decision,
    pub label: String,
    /// What the agent warns of with this answer; may be empty.
    pub warning: String,
}

impl Offer {
    /// The answer under its usual name.
    pub fn of(decision: Decision) -> Offer {
        Offer { decision, label: decision.label().to_owned(), warning: String::new() }
    }
}

impl Ask {
    /// The answers to offer, in the order they were named: Decline and Approve are buttons,
    /// the others stand in the menu beside them. Without names of the request's own these are
    /// the Electron app's four (`DEFAULT_APPROVAL_OPTIONS`).
    pub fn offered(&self) -> Vec<Offer> {
        match self.offers.is_empty() {
            true => [Decision::Cancel, Decision::Decline, Decision::ApproveForSession, Decision::Approve].map(Offer::of).into(),
            false => self.offers.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AskKind {
    #[default]
    Command,
    FileRead,
    FileChange,
    /// An MCP server wants to use something of the user's: an app, which [`Ask::tool`] names.
    App,
    /// Not leave to act: the agent has questions of its own for the user.
    Questions,
}

/// A question an agent puts to the user (the Electron app's pending user input,
/// `ComposerPendingUserInputPanel`). Its text is also its name: the answer is given under it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Question {
    /// A word or two over the question.
    pub header: String,
    pub question: String,
    pub options: Vec<Choice>,
    /// Several options may be picked.
    pub multi: bool,
    /// Only one of the options can be the answer: the agent takes no words of the user's own
    /// (the Electron app's `allowCustomAnswer: false`).
    pub choices_only: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub label: String,
    /// What picking it means; may be empty.
    pub description: String,
}

impl AskKind {
    /// The request's heading, as the Electron app words it.
    pub fn label(self) -> &'static str {
        match self {
            AskKind::Command => "Command approval",
            AskKind::FileRead => "File read approval",
            AskKind::FileChange => "File change approval",
            AskKind::App => "App access approval",
            AskKind::Questions => "Question",
        }
    }
}

/// The user's answer to an [`Ask`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Approve,
    /// Approve, and do not ask again for the like of it in this session.
    ApproveForSession,
    /// Approve, and never ask again. Only an MCP server offers this, and it is the one to keep it.
    AlwaysAllow,
    Decline,
    /// Decline, and end the turn.
    Cancel,
}

impl Decision {
    pub fn label(self) -> &'static str {
        match self {
            Decision::Approve => "Approve",
            Decision::ApproveForSession => "Always allow this session",
            Decision::AlwaysAllow => "Always allow",
            Decision::Decline => "Decline",
            Decision::Cancel => "Cancel",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub id: String,
    pub decision: Decision,
    /// To an agent's questions: each question's text with the answer to it.
    pub answers: Vec<(String, String)>,
}

/// Something the user says to an agent whose program runs: while it works ([`TurnRequest::steers`]),
/// or after its turn ([`TurnRequest::next`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prompt {
    pub text: String,
    /// See [`TurnRequest::command`].
    pub command: Option<String>,
    pub attachments: Vec<crate::attachment::Attachment>,
    /// It is not given to the agent before this is open.
    pub hold: Option<Gate>,
    /// The turns from here on run with this, for a program that [`resets`]. `None`: as before.
    pub setting: Option<Setting>,
}

/// What a turn runs with, as in [`TurnRequest`].
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub service_tier: Option<String>,
    pub access: crate::catalog::Access,
    pub plan: bool,
}

impl Prompt {
    /// Returns once it may be given to the agent.
    async fn ready(&self) {
        if let Some(gate) = &self.hold {
            gate.passed().await;
        }
    }

    /// With what was said after it, in one.
    pub(crate) fn and(mut self, next: Prompt) -> Prompt {
        self.text = format!("{}\n\n{}", self.text, next.text);
        self.attachments.extend(next.attachments);
        (self.setting, self.hold) = (next.setting.or(self.setting), next.hold.or(self.hold));
        self
    }
}

/// Whether an agent hears what is said while it works, as far as its driver can hand that on
/// (`supportsActiveSteering` in the Electron app, which has it for more of them). The others are
/// stopped for it, and go on in the same session.
pub fn hears(provider: ProviderKind) -> bool {
    provider != ProviderKind::Pi
}

/// Whether an agent's program stays after its turn while it has something going in the background
/// ([`AgentEvent::Rests`]), as far as its driver knows of that.
pub fn stays(provider: ProviderKind) -> bool {
    matches!(provider, ProviderKind::Claude | ProviderKind::Codex | ProviderKind::Grok | ProviderKind::OpenCode)
}

/// Whether a program that runs with one setting takes `now` along with its next prompt
/// (`requiresIdleBackgroundWork` in the Electron app). Any other would have to be ended for that.
pub fn resets(provider: ProviderKind, was: &Setting, now: &Setting) -> bool {
    match provider {
        ProviderKind::Codex => true,
        // They hear what they may do when they start.
        ProviderKind::Grok => was.access == now.access,
        ProviderKind::OpenCode => (was.access, was.plan) == (now.access, now.plan),
        _ => was == now,
    }
}

/// What comes from the user while a turn runs, at the turn's end of the line.
pub struct Inbox<T>(std::sync::Arc<tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<T>>>);

/// Where a running turn gets the user's answers from.
pub type Answers = Inbox<Answer>;

/// Where its program hears what the user says to it.
pub type Prompts = Inbox<Prompt>;

impl<T> Inbox<T> {
    /// The two ends: the app keeps the first and speaks through it, the turn gets the second.
    pub fn channel() -> (UnboundedSender<T>, Inbox<T>) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        (tx, Inbox(std::sync::Arc::new(tokio::sync::Mutex::new(rx))))
    }

    /// The next thing. `None`: nobody is left to say one.
    pub async fn next(&self) -> Option<T> {
        self.0.lock().await.recv().await
    }

    /// What came and was not taken yet.
    pub(crate) fn left(&self) -> Vec<T> {
        let Ok(mut rx) = self.0.try_lock() else { return vec![] };
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    /// Nothing more is taken, and who sends something is told so. What came before that is left.
    pub(crate) fn close(&self) -> Vec<T> {
        if let Ok(mut rx) = self.0.try_lock() {
            rx.close();
        }
        self.left()
    }

    /// Whether something can still come.
    pub(crate) fn is_open(&self) -> bool {
        self.0.try_lock().is_ok_and(|rx| !rx.is_closed())
    }
}

impl<T> Clone for Inbox<T> {
    fn clone(&self) -> Self {
        Inbox(self.0.clone())
    }
}

impl<T> std::fmt::Debug for Inbox<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Inbox")
    }
}

/// Holds a turn's prompt back while something has to be done before the agent acts on it: the
/// app records the folder first (`rewind::capture_before`). The agent's program starts
/// meanwhile, so that the two take no longer than the slower of them. Every driver waits at
/// the gate just before it gives the agent its prompt ([`TurnRequest::ready`]).
#[derive(Clone, Debug)]
pub struct Gate(tokio::sync::watch::Receiver<bool>);

/// Opens a [`Gate`]. A key that is dropped opens it too: nobody is left to do it.
#[derive(Debug)]
pub struct GateKey(tokio::sync::watch::Sender<bool>);

impl Gate {
    /// A closed gate, and its key.
    pub fn closed() -> (GateKey, Gate) {
        let (key, gate) = tokio::sync::watch::channel(false);
        (GateKey(key), Gate(gate))
    }

    /// Returns once the gate is open.
    pub async fn passed(&self) {
        let _ = self.0.clone().wait_for(|open| *open).await;
    }
}

impl PartialEq for Gate {
    /// The same key opens both.
    fn eq(&self, other: &Gate) -> bool {
        self.0.same_channel(&other.0)
    }
}

impl GateKey {
    pub fn open(self) {
        let _ = self.0.send(true);
    }
}

#[derive(Clone, Debug)]
pub struct TurnRequest {
    pub provider: ProviderKind,
    pub project_dir: PathBuf,
    pub prompt: String,
    /// What Claude Code is to run, behind the prompt: `/name` with what the command or the skill
    /// is given (see `skills::for_claude`). The other agents get theirs in the prompt.
    pub command: Option<String>,
    pub attachments: Vec<crate::attachment::Attachment>,
    pub session_id: Option<String>,
    /// The turn goes on from this point of a session, in a copy that ends there (`marks.rs`):
    /// Claude Code and Codex can do that. `session_id` does not count then.
    pub from: Option<crate::marks::Point>,
    /// The prompt for a new session, with the talk so far ahead of it. The turn begins one if the
    /// session to go on with is gone. `None`: it fails then.
    pub anew: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Codex service tier override for the turn.
    pub service_tier: Option<String>,
    pub access: crate::catalog::Access,
    pub sandbox: bool,
    /// Run on this machine over ssh; `project_dir` is then a folder there.
    pub remote: Option<crate::remote::Remote>,
    /// The agent to run, for [`ProviderKind::Acp`].
    pub acp: Option<crate::model::AcpAgent>,
    /// The user's answers to what the agent asks. `None`: nobody can be asked, and what needs
    /// leave is refused.
    pub answers: Option<Answers>,
    /// What the user says while the turn runs, for an agent that [`hears`] it.
    pub steers: Option<Prompts>,
    /// The prompts of the turns after this one, for a program that [`stays`] for work in the
    /// background. `None`: it leaves with the end of the turn, and what it has going ends with it.
    pub next: Option<Prompts>,
    /// What the user allowed for the session in earlier turns (see [`AgentEvent::Allowed`]).
    pub allowed: Vec<String>,
    /// Plan first: the agent looks around and proposes a plan, and builds nothing (the
    /// agents of `plan::offered`; the others take no notice).
    pub plan: bool,
    /// How the session was told to plan in an earlier turn (see [`AgentEvent::Planning`]).
    pub planning: Option<crate::model::Planning>,
    /// The prompt waits behind this until it is open. `None`: there is nothing to wait for.
    pub hold: Option<Gate>,
    /// Where the windows it opens go (see [`crate::screen`]). `None`: on the user's screen.
    pub seat: Option<crate::screen::Seat>,
    /// A file with MCP servers for this turn only (Claude Code's; the other agents take no
    /// notice). It must be there: Claude Code does not start without it.
    pub mcp: Option<PathBuf>,
    /// The turn is a question on the side, not a thread's.
    pub once: Once,
}

impl TurnRequest {
    /// The turns from here on run with another setting. It names the model as the app does.
    pub(crate) fn takes(&mut self, to: Setting) {
        self.model = match self.provider {
            // Its models have no other name here.
            ProviderKind::OpenCode => to.model,
            _ => crate::catalog::own_id(self.provider, to.model.as_deref()).map(str::to_owned),
        };
        (self.effort, self.service_tier, self.access, self.plan) = (to.effort, to.service_tier, to.access, to.plan);
    }

    /// Returns once the agent may have its prompt. A driver passes here before it gives the
    /// agent anything to act on: where the prompt goes to a running program, after that has
    /// started; where it is an argument of the program, before.
    pub async fn ready(&self) {
        if let Some(gate) = &self.hold {
            gate.passed().await;
        }
    }

    /// The same turn in a session that begins anew, as the one to go on with is gone. `None`: the
    /// agent would not know what is talked about.
    fn begun_anew(&self) -> Option<TurnRequest> {
        let prompt = self.anew.clone()?;
        Some(TurnRequest { prompt, session_id: None, from: None, anew: None, ..self.clone() })
    }

    /// The turn only makes room in the agent's context window (`compaction.rs`).
    pub fn compacts(&self) -> bool {
        (self.session_id.is_some() || self.from.is_some()) && crate::compaction::offered(self.provider) && crate::compaction::asked(&self.prompt, self.attachments.len())
    }

    /// The agent can turn to the user while it works: for leave to act, or with questions of
    /// its own. Claude Code, Codex and the agents that speak ACP are spoken to this way so far:
    /// OpenCode from 2.0 on is one of those (its driver takes the answers away for 1.x).
    pub fn two_way(&self) -> bool {
        use ProviderKind::{Acp, Antigravity, Claude, Codex, Cursor, Grok, OpenCode};
        self.answers.is_some() && matches!(self.provider, Claude | Codex | OpenCode | Antigravity | Cursor | Grok | Acp)
    }

    /// The agent asks before it acts, and the user answers.
    pub fn can_ask(&self) -> bool {
        // Cursor's mode for Supervised (`ask`) neither edits nor runs commands: there is
        // nothing it could ask leave for.
        let looks_only = self.provider == ProviderKind::Cursor && self.access == crate::catalog::Access::Supervised;
        self.two_way() && claude::asks(self.access) && !looks_only
    }

    /// Supervised means "look, do not touch" where nobody can be asked: the project is then
    /// read-only in the sandbox. A turn that asks first may change what it was allowed to.
    pub fn read_only(&self) -> bool {
        self.access == crate::catalog::Access::Supervised && !self.can_ask()
    }
}

/// A turn's request for the drivers' tests: `provider` with this access, and somebody to
/// answer what it asks or nobody.
#[cfg(test)]
pub(crate) fn test_request(provider: ProviderKind, access: crate::catalog::Access, somebody_answers: bool) -> TurnRequest {
    TurnRequest {
        provider,
        project_dir: ".".into(),
        prompt: "hi".into(),
        command: None,
        attachments: vec![],
        session_id: None,
        from: None,
        anew: None,
        model: None,
        effort: None,
        service_tier: None,
        access,
        sandbox: false,
        remote: None,
        acp: None,
        answers: somebody_answers.then(|| Answers::channel().1),
        steers: None,
        next: None,
        allowed: vec![],
        plan: false,
        planning: None,
        hold: None,
        seat: None,
        mcp: None,
        once: Once::No,
    }
}

/// Whether an agent's error says that it does not have the session it was asked for (any more).
fn session_gone(why: &str) -> bool {
    let why = why.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|w| why.contains(w));
    // "No conversation found with session ID: …", "no rollout found for thread id …",
    // "Session not found: …".
    says(&["session", "thread", "conversation"]) && (says(&["not found", "no such", "does not exist", "unknown"]) || (says(&["no "]) && says(&[" found"])))
}

/// What "always allow this session" left for an agent whose process ends with its turn is
/// kept in rules of our own wording (see `codex::RULE` and `acp::RULE`). They are not Claude
/// Code's, which reads the thread's rules as tool names.
pub(crate) fn own_rule(rule: &str) -> bool {
    rule.starts_with(codex::RULE) || rule.starts_with(acp::RULE)
}

/// The next answer of the user, or never one where nobody can be asked.
pub(crate) async fn next_answer(req: &TurnRequest) -> Option<Answer> {
    match &req.answers {
        Some(answers) => answers.next().await,
        None => std::future::pending().await,
    }
}

/// What the user says next to the turn that runs, or never anything.
pub(crate) async fn next_steer(req: &TurnRequest) -> Option<Prompt> {
    match &req.steers {
        Some(steers) => steers.next().await,
        None => std::future::pending().await,
    }
}

/// The prompt of the next turn, or never one.
async fn next_prompt(req: &TurnRequest) -> Option<Prompt> {
    match &req.next {
        Some(next) => next.next().await,
        None => std::future::pending().await,
    }
}

/// Returns once `said` may be given to the agent.
async fn ready(said: Option<&Prompt>) {
    if let Some(said) = said {
        said.ready().await;
    }
}

/// The agent program: found on this computer, or by name on the remote one.
fn program(req: &TurnRequest) -> Option<PathBuf> {
    program_named(req, req.provider.binary())
}

/// The same for a program that is not the provider's own (an ACP agent's command).
fn program_named(req: &TurnRequest, name: &str) -> Option<PathBuf> {
    match req.remote {
        Some(_) => Some(name.into()),
        None => locate_name(name),
    }
}

/// The one place a turn's process is built: over ssh, isolated, or plain.
fn spawn_command(req: &TurnRequest, program: &std::path::Path, args: &[std::ffi::OsString], envs: &[(&str, String)]) -> anyhow::Result<tokio::process::Command> {
    if let Some(remote) = &req.remote {
        return crate::remote::command(remote, &program.to_string_lossy(), args, envs, &req.project_dir.to_string_lossy());
    }
    let mut cmd = crate::sandbox::command(program, args, &req.project_dir, req.sandbox, req.read_only())?;
    cmd.envs(envs.iter().map(|(k, v)| (k, v)));
    // An isolated agent reaches no screen at all.
    if let Some(seat) = req.seat.as_ref().filter(|_| !req.sandbox) {
        let (set, gone) = seat.env();
        for k in gone {
            cmd.env_remove(k);
        }
        cmd.envs(set);
    }
    Ok(cmd)
}

/// Runs one turn to completion, sending events as they arrive.
/// Dropping the returned future kills the agent process.
pub async fn run_turn(req: TurnRequest, tx: UnboundedSender<AgentEvent>) {
    let result = match req.provider {
        ProviderKind::Claude => claude::run(&req, &tx).await,
        ProviderKind::Codex => codex::run(&req, &tx).await,
        ProviderKind::OpenCode => opencode::run(&req, &tx).await,
        ProviderKind::Antigravity => antigravity::run(&req, &tx).await,
        ProviderKind::Cursor => cursor::run(&req, &tx).await,
        ProviderKind::Grok => grok::run(&req, &tx).await,
        ProviderKind::Pi => pi::run(&req, &tx).await,
        ProviderKind::Acp => acp_agent::run(&req, &tx).await,
    };
    if let Err(e) = result {
        let _ = tx.send(AgentEvent::Error(format!("{e:#}")));
    }
    let _ = tx.send(AgentEvent::Done);
}

/// Folders under `$HOME` where installers put programs. An app started from a
/// menu does not see what a shell adds to `PATH`.
pub(crate) fn home_bins(home: &std::path::Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = [".local/bin", ".grok/bin", ".pi/agent/bin", ".opencode/bin", ".claude/local", ".cargo/bin", ".bun/bin", ".npm-global/bin", ".volta/bin", ".local/share/pnpm", ".asdf/shims", ".local/share/mise/shims"]
        .iter()
        .map(|rel| home.join(rel))
        .collect();
    if cfg!(windows) {
        dirs.extend(["AppData/Roaming/npm", "AppData/Local/Programs/OpenAI/Codex/bin", "AppData/Local/pnpm", "scoop/shims"].map(|rel| home.join(rel)));
    } else if cfg!(target_os = "macos") {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    }
    // Node version managers keep one folder per version: newest first.
    for (root, bin) in [(".nvm/versions/node", "bin"), (".local/share/fnm/node-versions", "installation/bin")] {
        let mut versions: Vec<PathBuf> = std::fs::read_dir(home.join(root)).into_iter().flatten().flatten().map(|e| e.path()).collect();
        versions.sort_by_key(|p| version_key(p));
        dirs.extend(versions.into_iter().rev().map(|v| v.join(bin)));
    }
    dirs
}

fn version_key(path: &std::path::Path) -> Vec<u32> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    name.trim_start_matches('v').split('.').map(|n| n.parse().unwrap_or(0)).collect()
}

/// Finds the agent binary on `$PATH` (or common install dirs).
pub fn locate(provider: ProviderKind) -> Option<PathBuf> {
    locate_name(provider.binary())
}

/// Finds a program by name on `$PATH` or in the usual install folders; an absolute path stands for itself.
pub fn locate_name(name: &str) -> Option<PathBuf> {
    let direct = std::path::Path::new(name);
    if direct.is_absolute() {
        return direct.is_file().then(|| direct.to_owned());
    }
    let path = crate::platform::join_path(&std::env::var("PATH").unwrap_or_default(), home_bins(&crate::platform::home()));
    crate::sandbox::find_in_path(name, &path)
}

/// What a sub-agent is at, from the step it began: "Reading README.md".
fn doing(tool: &str, summary: &str) -> String {
    let summary = &short(summary, 160);
    let file = || summary.rsplit(['/', '\\']).next().unwrap_or(summary);
    match tool {
        "Read" => format!("Reading {}", file()),
        "Edit" => format!("Editing {}", file()),
        "Bash" => format!("Running {summary}"),
        "Grep" | "Glob" => format!("Searching for {summary}"),
        "WebFetch" => format!("Fetching {summary}"),
        "TaskOutput" => "Reading what runs in the background".to_owned(),
        // What it was given stands with the step.
        _ if summary.is_empty() || summary.starts_with('{') => tool.to_owned(),
        _ => summary.to_owned(),
    }
}

/// The first of a text, on one line.
pub(crate) fn short(s: &str, max: usize) -> String {
    crate::unseen::line(s, max)
}

/// What an agent is told once its plan is with the user (the Electron app's words).
pub(crate) const PLAN_CAPTURED: &str = "The client captured your proposed plan. Stop here and wait for the user's feedback or implementation request in a later turn.";

/// So much of what a step was given is kept, and of what leave is asked for shown: far more than
/// a command or a list of files needs.
pub(crate) const GIVEN: usize = 8_000;
pub(crate) const ASKED: usize = 20_000;

/// A text as it is, with its line breaks. What is over `max` is left out, and it says so.
pub(crate) fn whole(s: &str, max: usize) -> String {
    let s = s.trim();
    match s.char_indices().nth(max) {
        None => s.to_owned(),
        Some((at, _)) => format!("{}\n[… and {} more characters that are not shown]", &s[..at], s[at..].chars().count()),
    }
}

#[cfg(test)]
mod heard_tests {
    use super::*;

    #[test]
    fn a_text_is_whole_or_says_that_it_is_not() {
        assert_eq!(whole(" cd a &&\n  ls\n", 20), "cd a &&\n  ls");
        assert_eq!(whole("größer", 6), "größer");
        assert_eq!(whole("größer als", 6), "größer\n[… and 4 more characters that are not shown]");
        assert_eq!(doing("Bash", &format!("cat <<'E'\n{}\nE", "x".repeat(500))), format!("Running cat <<'E' {}…", "x".repeat(150)));
        assert_eq!((doing("Deploy", r#"{"to":"harbor"}"#), doing("Deploy", "to harbor")), ("Deploy".to_owned(), "to harbor".to_owned()));
    }

    #[tokio::test]
    async fn a_prompt_waits_at_its_gate_until_the_key_opens_it() {
        use std::time::Duration;
        let (key, gate) = Gate::closed();
        let mut req = test_request(ProviderKind::Claude, Default::default(), false);
        // Nothing to wait for: at once.
        req.ready().await;
        req.hold = Some(gate);
        assert!(tokio::time::timeout(Duration::from_millis(50), req.ready()).await.is_err(), "it went through a closed gate");
        key.open();
        tokio::time::timeout(Duration::from_secs(5), req.ready()).await.expect("the gate is open");
        // A copy of the request waits at the same gate, and finds it open as well.
        tokio::time::timeout(Duration::from_secs(5), req.clone().ready()).await.expect("the gate is open");
        // A key that is gone holds nothing back.
        let (key, gate) = Gate::closed();
        drop(key);
        tokio::time::timeout(Duration::from_secs(5), gate.passed()).await.expect("nobody is left to open it");
    }

    #[test]
    fn an_agent_took_its_prompt_in_once_it_says_or_does_something() {
        let tool = || AgentEvent::ToolUse { id: "t1".into(), name: "Read".into(), summary: "a.rs".into() };
        for said in [AgentEvent::Text("Hi".into()), AgentEvent::Thinking("Hm".into()), tool(), AgentEvent::Sub { parent: "t1".into(), event: Box::new(tool()) }, AgentEvent::Plan { id: "p".into(), markdown: "# Plan".into() }] {
            assert!(said.heard(), "{said:?}");
        }
        // A session's id, the model's name, the window's size and a failure come without it.
        for bare in [AgentEvent::Session("s1".into()), AgentEvent::Model("m".into()), AgentEvent::Context { used: Some(1), window: None }, AgentEvent::Error("Not signed in".into()), AgentEvent::Done] {
            assert!(!bare.heard(), "{bare:?}");
        }
    }
}

#[cfg(test)]
mod bin_tests {
    #[test]
    fn finds_node_manager_folders_newest_first() {
        let home = std::env::temp_dir().join(crate::model::new_id("bins"));
        for v in ["v9.1.0", "v24.2.0"] {
            std::fs::create_dir_all(home.join(".nvm/versions/node").join(v)).unwrap();
        }
        let dirs = super::home_bins(&home);
        let at = |v: &str| dirs.iter().position(|d| d.ends_with(format!(".nvm/versions/node/{v}/bin"))).unwrap();
        assert!(at("v24.2.0") < at("v9.1.0"));
        std::fs::remove_dir_all(home).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_is_gone_when_its_agent_says_so() {
        for why in ["No conversation found with session ID: 1a", "no rollout found for thread id 1a", "thread not found: 1a", "Session not found: ses_1a", r#"Session "1a" not found"#, "Unknown session 1a"] {
            assert!(session_gone(why), "{why}");
        }
        for why in ["the disk is full", "model not found", "session s is archived", "no answer to `session/load` in 60 s", "error: unknown option '--effort'", "You are not signed in."] {
            assert!(!session_gone(why), "{why}");
        }
    }
}
