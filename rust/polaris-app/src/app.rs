//! Application state and update logic. Drawing lives in `view.rs`.

use crate::theme::Tokens;
use iced::futures::{SinkExt, future};
use iced::widget::{markdown, text_editor};
use iced::{Color, Point, Subscription, Task, event, mouse};
use crate::add_project::{AddProject, AddSource};
use crate::notes::Tone;
use crate::browser_tab::WebMsg;
use crate::diff_tab::combined::CombinedMsg;
use crate::resting::Place;
use crate::terminals::TermMsg;
use crate::undo::Deed;
use crate::thread_menu::{MenuMsg, MenuPage, ThreadMenu};
use polaris_core::platform::Pick;
use polaris_core::background::{self, Work};
use polaris_core::catalog::{self, Access};
use polaris_core::compaction;
use polaris_core::context::Quote;
use polaris_core::lineage::Who;
use polaris_core::marks;
use polaris_core::model::*;
use polaris_core::provider::{self, AgentEvent, Setting, TurnRequest};
use polaris_core::store::Store;
use polaris_core::takeover;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;
use polaris_core::git::GitInfo;
use tokio::sync::mpsc::UnboundedSender;

mod agents;
mod composing;
mod frost;
mod hearing;
mod layers;
mod msg;
mod pages;
mod picking;
mod places;
mod plans;
mod projects;
mod questions;
mod sending;
mod settings;
mod start;
mod turn;
mod window;

pub use agents::*;
pub use frost::*;
pub(crate) use hearing::*;
pub use msg::*;
pub(crate) use places::to_go_on;
pub(crate) use plans::download;
use places::*;
use projects::*;
pub use settings::*;
pub use start::*;
pub use turn::*;

/// Widget id of the composer's editor (typing anywhere in a chat lands there).
pub const COMPOSER_ID: &str = "composer";
/// The path field of the dialog that saves a plan into the workspace.
pub const PLAN_PATH_ID: &str = "plan-path";

fn local_hour() -> u32 {
    ((now_secs() as i64 + polaris_core::platform::local_offset()).rem_euclid(86_400) / 3600) as u32
}

pub struct App {
    pub companion: crate::companion::Companion,
    pub store: Store,
    pub dark: bool,
    pub active_thread: Option<String>,
    pub provider: ProviderKind,
    pub path_input: String,
    pub show_hidden: bool,
    pub editor: text_editor::Content,
    /// Files waiting to go with the next prompt.
    pub attachments: Vec<polaris_core::attachment::Attachment>,
    /// Attachments picked in other threads and not sent yet (kept until the app closes).
    pub(crate) attachments_of: HashMap<String, Vec<polaris_core::attachment::Attachment>>,
    /// What was in the composer of each thread on screen when it was opened (`drafts.rs`).
    pub(crate) opened_drafts: Vec<(String, Option<String>)>,
    /// What was typed went out with this message: there is no draft of it to keep.
    typed_went: bool,
    /// The thread whose composer is folded, and the threads that are away from their end
    /// (`feed.rs`).
    pub(crate) composer_folded: Option<String>,
    /// What the composer's "+" offers is out of it (`plus.rs`).
    pub(crate) drops_out: bool,
    pub(crate) away: Vec<String>,
    /// Replies quoted in the composer, and comments on lines: they go with the next prompt
    /// (`context::with_quotes`).
    pub quotes: Vec<Quote>,
    /// What the user is saying about one of them.
    pub comment: Option<crate::citations::Comment>,
    /// Comments on lines that are being written.
    pub(crate) remarks: Vec<crate::remarks::Form>,
    /// Selected text of a reply that can be cited, and the button for it.
    pub cite: Option<CiteAt>,
    cite_n: u64,
    /// The list of queued messages over the composer is unfolded.
    pub queue_open: bool,
    /// The queued message that is being rewritten in the composer.
    pub queue_edit: Option<QueueEdit>,
    /// What running agents wait for leave to do, by thread: the first is the one shown.
    pub asks: HashMap<String, Vec<polaris_core::provider::Ask>>,
    /// Where each running turn takes the answers from.
    pub answer_tx: HashMap<String, tokio::sync::mpsc::UnboundedSender<polaris_core::provider::Answer>>,
    /// Where a running turn hears what the user says to it, if its agent does ([`provider::hears`]).
    pub steer_tx: HashMap<String, tokio::sync::mpsc::UnboundedSender<polaris_core::provider::Prompt>>,
    /// Requests that were answered and are not gone yet: their buttons rest.
    pub answered: HashSet<(String, String)>,
    /// The answers in the making to an agent's questions, by thread.
    pub questions: HashMap<String, QuestionState>,
    /// The same for questions that something else is asked before, by thread and request.
    pub(crate) questions_aside: HashMap<(String, String), polaris_core::questions::Draft>,
    /// The menu of a plan's card, and the dialog that saves a plan into the workspace.
    pub plan_menu: Option<PlanMenu>,
    pub plan_save: Option<PlanSave>,
    /// The plans of threads as Markdown, in the order of `Thread::plans`: parsed when they change.
    pub plan_md: HashMap<String, Vec<crate::chat::PlanMd>>,
    /// What each thread's agent wrote to its list of steps (`todo.rs`): the composer shows it
    /// while the turn runs. Not kept when the app closes.
    pub todos: HashMap<String, polaris_core::todo::List>,
    /// The screens for the windows agents open, by thread. They close with the app.
    pub tests: crate::testwin::Tests,
    /// The thread whose list of steps is unfolded over the composer.
    pub tasks_open: Option<String>,
    /// What the user allowed for the session, by thread: later turns start with it. Not kept
    /// when the app closes.
    pub allowed: HashMap<String, Vec<String>>,
    /// The subagent the panel's "Subagent" tab shows: its thread, and its id.
    pub sub_open: Option<(String, String)>,
    /// What that subagent said, as Markdown: one entry a step, parsed when the steps change.
    pub sub_md: Vec<Option<iced::widget::markdown::Content>>,
    /// Quotes waiting in other threads (kept until the app closes).
    pub(crate) quotes_of: HashMap<String, Vec<Quote>>,
    /// A draft or the layout changed since the state was last saved (saved on the next tick).
    pub(crate) save_soon: bool,
    /// The state could not be written the last time.
    pub(crate) unsaved: bool,
    /// Empty threads turned into computer threads, and the project each came from.
    pub computer_from: HashMap<String, String>,
    pub drop_hover: bool,
    /// The thread beside the one with the focus (`split.rs`), and the one that is dragged.
    pub(crate) beside: Option<crate::split::Beside>,
    pub(crate) dragged: Option<String>,
    pub(crate) sweep: Option<crate::sweep::Sweep>,
    /// Which part of the sidebar it is over (`landing.rs`), and where it was picked up.
    pub(crate) landing: Option<crate::landing::Landing>,
    pub(crate) picked_up: Point,
    /// Several threads of the sidebar that one menu is for.
    pub(crate) chosen: crate::picked::Picked,
    /// Counts how often the chat came in anew, with none of the threads that were on screen.
    pub(crate) scene: u32,
    pub menu: Option<ProjectMenu>,
    pub thread_menu: Option<ThreadMenu>,
    pub(crate) names: crate::naming::Names,
    pub(crate) undos: crate::undo::Undos,
    /// The sidebar row under the pointer (it grows a Settle button).
    pub hover_thread: Option<String>,
    /// Its row stands on a shelf at the sidebar's foot.
    pub(crate) hover_shelf: bool,
    pub show_settled: bool,
    pub show_snoozed: bool,
    /// The pages and threads opened, for the back and forward arrows.
    pub nav: crate::nav::Nav<(Page, Option<String>)>,
    pub sidebar_closed: bool,
    pub(crate) sliding: crate::slides::Slides,
    /// The Working shelf is folded.
    pub hide_working: bool,
    /// The sidebar's filter menu is open.
    pub filter_open: bool,
    /// The one project whose threads the sidebar lists.
    pub project_filter: Option<String>,
    /// Whether the desktop is in dark mode, for "follow the system".
    pub system_dark: bool,
    /// Local time minus UTC, seconds (snooze times).
    pub utc_offset: i64,
    pub cursor: Point,
    pub window: iced::Size,
    /// The window fills a Mac's screen.
    pub(crate) full_screen: bool,
    pub page: Page,
    pub add: Option<AddProject>,
    pub new_pull: Option<crate::new_pull::NewPull>,
    pub popup: Option<Popup>,
    pub model_query: String,
    pub model_menu: Option<ModelMenu>,
    /// Where a walk through the open thread's sent prompts stands (`polaris_core::recall`).
    pub recall: Option<polaris_core::recall::Position>,
    /// The keywords over the composer (`keywords.rs`).
    pub keywords: crate::keywords::Keywords,
    /// Talking into the composer (`voice.rs`).
    pub(crate) talk: crate::voice::Talk,
    /// The page with the shortcuts (`keys_view.rs`).
    pub(crate) keys: crate::keys_view::KeysPage,
    /// The dialog for a thread's icon.
    pub(crate) choosing: Option<crate::own_icons::Choosing>,
    /// The dashboard's arrangement.
    pub(crate) bench: crate::dashboard::Bench,
    /// The thread last gone to with the keys, whose row is to be in sight, and how many there were.
    pub(crate) row_sought: (u64, String),
    pub(crate) leads: crate::next_up::Leads,
    /// The notes in the window's corner, and what the threads were last told to wait for
    /// (`notes.rs`).
    pub notes: crate::notes::Notes,
    /// The system's notifications, and the number on the app's icon.
    pub outside: polaris_core::system_notes::Desk,
    /// The dialog of "Edit from here", while it is open.
    pub rewind: Option<crate::rewind::Rewind>,
    /// The open guide to connecting Roblox Studio, and how many checks it has made.
    pub roblox: Option<crate::roblox_view::Guide>,
    pub roblox_runs: u64,
    /// The projects' actions: the card's list, the dialog, worktrees being set up.
    pub scripts: crate::scripts::Scripts,
    pub ship: crate::shipping::Shipping,
    /// The editors a project can be opened in (`open_in.rs`).
    pub open_in: crate::open_in::OpenIn,
    /// The window has the keyboard: what happens is told inside it, not by the system.
    pub focused: bool,
    pub rail: Rail,
    pub expanded: HashSet<(String, usize)>,
    /// The folders on a card of changed files that were opened or closed apart from the others:
    /// by thread and message.
    pub changed_folders: HashMap<(String, usize), HashSet<String>>,
    /// The menu of the file that was right-clicked.
    pub file_menu: Option<crate::file_menu::FileMenu>,
    pub link_menu: Option<crate::web_links::LinkMenu>,
    pub lineage: crate::lineage::Lineage,
    pub panel: crate::panel::Panel,
    last_save: Instant,
    pub limits: HashMap<String, usize>,
    pub diffs: crate::diff_tab::DiffTab,
    pub combined: crate::diff_tab::combined::Combined,
    /// The files that are open in the right panel.
    pub files: crate::file_tab::Files,
    pub terms: crate::terminals::Terms,
    /// The web pages in the right panel.
    pub web: crate::browser_tab::Web,
    /// What was not committed as a running turn began, where its folder could not be recorded.
    pub(crate) snapshots: HashMap<String, crate::turn_files::Picture>,
    /// Turns that are over and whose files are still being read: the thread, and when it began.
    pub(crate) ending: HashSet<(String, u64)>,
    pub workspace: crate::workspace::Workspace,
    pub studio: crate::skills_view::Studio,
    pub hour: u32,
    pub search: String,
    /// What the settings sidebar is searching for.
    pub settings_search: String,
    /// Which setting its page is shown at, by its name in the search. The number is another one for each.
    pub settings_seek: (u64, Option<&'static str>),
    /// "Legacy features" on the General page is folded open.
    pub legacy_open: bool,
    /// The tool the Tools button opens.
    pub last_tool: Page,
    pub path_open: bool,
    /// Settings is asking whether to move the active projects into the projects folder.
    pub import_armed: bool,
    /// Settings → Storage: a wipe keeps the projects (the default) or takes everything.
    pub wipe_keep: bool,
    pub wipe_armed: bool,
    pub git: HashMap<String, GitInfo>,
    /// The branch of each project's own folder, where `git` can be about a worktree of it.
    pub homes: HashMap<String, Option<String>>,
    pub providers: ProviderInfo,
    /// When the agents were last asked what there is of them ([`App::look_for_agents`]).
    agents_asked: Instant,
    /// The text last copied with a Copy button (that button shows "Copied").
    pub copied: Option<String>,
    /// How many times something was copied: "Copied" is over once the last of them was seen.
    copies: u64,
    /// The blurred window behind an open dialog.
    pub frost: Frost,
    pub bwrap: bool,
    pub started: HashMap<String, Instant>,
    /// Running turns, so they can be stopped.
    pub running: HashMap<String, iced::task::Handle>,
    /// Agents whose program stays after its turn. A thread runs or rests, never both.
    pub(crate) resting: HashMap<String, crate::resting::Resting>,
    /// What agents have going beside their turns.
    pub(crate) work: HashMap<String, Vec<Work>>,
    /// The window was closed: what was to be kept is saved and nothing more may be
    /// (`instance::release`), while the agents that are told of the end leave.
    pub(crate) closing: bool,
    /// Which turn of each thread is the live one: what an earlier one still says is dropped.
    pub(crate) turns: crate::turns::Turns,
    /// Markdown cache for assistant messages, parallel to each thread's messages. Of a reply
    /// that is being written it holds what shows (`streams`).
    pub md: HashMap<String, Vec<Option<crate::chat::Reply>>>,
    /// The replies being written, and how much of each shows.
    pub streams: crate::streamed::Streams,
    /// The composer card's bounds, for placing its pickers.
    pub pill_at: HashMap<PopupKind, iced::Rectangle>,
    /// Claude subscription usage (the composer's usage button).
    pub usage: Option<polaris_core::usage::Usage>,
    pub usage_error: Option<String>,
    pub usage_loading: bool,
    /// Antigravity's limits and OpenCode's statistics (`quota.rs`).
    pub antigravity: Option<Result<Vec<polaris_core::usage::Window>, String>>,
    pub opencode: Option<Result<polaris_core::quota::OpenCode, String>>,
    /// Codex's limits from `codex app-server` (`quota::codex`).
    pub codex_limits: Option<Result<Vec<polaris_core::usage::Window>, String>>,
    pub quota_pending: u8,
    pub(crate) quota_at: u64,
    /// Counts the pointer's moves onto the composer's meters and off them (`meters.rs`).
    pub(crate) meter_moves: u64,
    /// Threads that go on with their full history, with the time of the context that was said of.
    pub(crate) full_history: HashMap<String, u64>,
    /// What the agent CLIs recorded on this computer (`None` until first read).
    /// The scheduled task being edited.
    pub draft: Option<crate::tasks::Draft>,
    pub prs: crate::pulls_view::Pulls,
    pub looks: crate::looks::Looks,
    pub setup: crate::providers_view::Setup,
    pub updater: crate::update_view::Updater,
    pub conn: crate::connections::Connections,
    /// Other devices of yours that are let in (`link.rs`).
    pub link: crate::link::Link,
    pub storage: crate::storage::Storage,
    pub source: crate::source_control::Source,
    pub row_pulls: crate::row_pulls::RowPulls,
    pub diagnostics: crate::diagnostics::Diagnostics,
    pub licenses: crate::licenses::Licenses,
    pub acp: crate::acp_view::AcpUi,
    /// The state Settings shows Frogurt in.
    pub frog_preview: polaris_frog::State,
    /// Whether the app has checked that the GPU frog draws (after it had a moment to).
    pub frog_probed: bool,
    pub palette: Option<crate::palette::Palette>,
    /// A picture of the chat, shown large.
    pub viewer: Option<crate::viewer::Viewer>,
    pub history: Option<polaris_core::history::History>,
    history_loading: bool,
    pub usage_tab: crate::pages::UsageTab,
    pub usage_days: u32,
    pub usage_by_day: bool,
    /// Calm mode: everything under the first charts of the page Usage is open.
    pub usage_details: bool,
    /// What the reader switched on single code blocks and tables of replies.
    pub blocks: crate::chat::Blocks,
    /// The list the word at the composer's caret asks for, and the word (its kind, line and
    /// start) whose list Escape put away.
    pub mention: Option<crate::mention::Mention>,
    pub mention_shut: Option<(crate::mention::Kind, usize, usize)>,
    /// What is known of the agents' own commands.
    pub(crate) known_commands: crate::own_commands::Known,
    /// Threads whose running turn is a command that had to go alone, so what their agent has to
    /// know of the talk before is still untold.
    untold_turns: HashSet<String>,
    pub by_itself: crate::by_itself::ByItself,
    /// Where the composer's card stands, for the list on its top edge.
    pub composer_at: Option<iced::Rectangle>,
    /// The open list of stashed prompts, and the prompt that just went into it.
    pub stash_menu: Option<crate::stash::StashMenu>,
    pub stash_pulse: Option<String>,
    pub import_tab: crate::pages::ImportTab,
    /// Folders with CLI sessions (`None` while scanning), and the ticked ones.
    pub folders: Option<Vec<polaris_core::import::Folder>>,
    pub picked: HashSet<PathBuf>,
    /// What the Import page found on this machine.
    pub sources: Vec<polaris_core::import::Source>,
    pub importing: bool,
    /// The "new chat" dialog is open.
    pub fresh_open: bool,
    /// Per thread with several agents: the agent tab seen last, opened again from the sidebar.
    pub crew_tab: HashMap<String, String>,
    /// What to tell of the threads on screen that were opened with news (`gone.rs`), by thread.
    pub(crate) gone: HashMap<String, crate::gone::Card>,
    /// The chat's "Add agent" choices are showing.
    pub adding_agent: bool,
    /// Installed font families for the picker, read when Appearance opens.
    pub font_families: Vec<String>,
    /// Threads with a turn in flight, and what each is doing.
    pub live: HashMap<String, Live>,
    /// The model each thread's agent last said it runs (for the Discord card between turns).
    pub reported_model: HashMap<String, String>,
    /// Watches the open thread's usage for the fall that flashes the composer.
    pub quota_low: crate::fx::QuotaLow,
    /// Running turns that shared their project folder with another running agent.
    pub shared_turns: HashSet<String>,
    /// By running thread: whether the right panel was open when its turn began, and on what.
    pub panel_before: HashMap<String, (bool, Option<crate::panel::Surface>)>,
    pub presence: polaris_core::discord::Presence,
    pub started_at: u64,
    pub(crate) ticks: u64,
}

impl App {
    /// Reads every project's branch and changes again.
    pub fn git_all(&self) -> Task<Msg> {
        Task::batch(self.store.state.projects.iter().map(|p| self.read_git(p)))
    }

    /// The branch and the changes of a project's folder, or of the open thread's worktree of it.
    pub(crate) fn read_git(&self, p: &Project) -> Task<Msg> {
        let (id, dir, root) = (p.id.clone(), self.checkout_path(p).clone(), p.path.clone());
        let look = move || {
            let git = polaris_core::git::info(&dir)?;
            let home = if dir == root { git.branch.clone() } else { polaris_core::worktree::on_branch(&root) };
            Some((git, home))
        };
        Task::perform(async move { tokio::task::spawn_blocking(look).await.ok().flatten() }, move |git| Msg::GitLoaded(id.clone(), git))
    }

    /// Copies `words`. Whatever offers them says "Copied" for a moment (`useCopyToClipboard`).
    pub fn copy(&mut self, words: String) -> Task<Msg> {
        Task::batch([self.copied_now(words.clone()), iced::clipboard::write(words)])
    }

    /// What offers `this` says "Copied" for a moment.
    pub(crate) fn copied_now(&mut self, this: String) -> Task<Msg> {
        self.copies += 1;
        let n = self.copies;
        self.copied = Some(this);
        Task::perform(tokio::time::sleep(std::time::Duration::from_secs(2)), move |_| Msg::CopySeen(n))
    }

    /// What only works on this computer was asked for a folder that is not on it.
    pub(crate) fn elsewhere(&mut self, place: String) {
        self.say(Tone::Warn, "This folder is on another machine", place);
    }

    pub fn settings(&self) -> &Settings {
        &self.store.state.settings
    }

    /// The menu of a model in the picker, which is there only while the picker is.
    pub fn open_model_menu(&self) -> Option<&ModelMenu> {
        self.model_menu.as_ref().filter(|_| self.popup.as_ref().is_some_and(|p| p.kind == PopupKind::Model))
    }

    pub(crate) fn refresh_git(&self) -> Task<Msg> {
        let Some(t) = self.active_thread.as_deref().and_then(|id| self.thread(id)) else { return Task::none() };
        let Some(p) = self.project(&t.project_id) else { return Task::none() };
        let offers = if p.remote.is_none() { crate::scripts::look(p.id.clone(), self.checkout_path(p).clone()) } else { Task::none() };
        Task::batch([
            offers,
            self.read_git(p),
            self.panel_load(p),
        ])
    }

    pub fn tokens(&self) -> Tokens {
        let settings = &self.store.state.settings;
        let dark = if settings.follow_system { self.system_dark } else { self.dark };
        let mut t = self.theme_tokens(&settings.theme, dark);
        if settings.calm {
            t = Tokens::calm(t.dark);
        }
        t = t.contrast(settings.contrast);
        (t.scale, t.changes) = (settings.text_scale, settings.diff_colors);
        if settings.ice && !settings.calm { t.icy() } else { t }
    }

    pub fn project(&self, id: &str) -> Option<&Project> {
        self.store.state.projects.iter().find(|p| p.id == id)
    }

    pub fn thread(&self, id: &str) -> Option<&Thread> {
        self.store.state.threads.iter().find(|t| t.id == id)
    }

    /// The subagent the panel shows, with the thread it is of.
    pub fn sub_shown(&self) -> Option<(&Thread, &Subagent)> {
        let (owner, id) = self.sub_open.as_ref()?;
        let thread = self.thread(owner)?;
        Some((thread, thread.subagent(id)?))
    }

    /// Reads what the shown subagent said as Markdown again: its steps changed.
    pub fn sub_md_refresh(&mut self) {
        let parsed = self.sub_shown().map(|(_, sub)| sub.steps.iter().map(|m| if let Message::Assistant { text, .. } = m { Some(iced::widget::markdown::Content::parse(&crate::html::read(text))) } else { None }).collect());
        self.sub_md = parsed.unwrap_or_default();
    }

    /// Markdown cache for a thread, built on first use.
    pub fn markdown_for(&mut self, thread_id: &str) {
        if !self.plan_md.contains_key(thread_id) {
            let plans = self.thread(thread_id).map(|t| t.plans.iter().map(crate::chat::PlanMd::parse).collect()).unwrap_or_default();
            self.plan_md.insert(thread_id.to_owned(), plans);
        }
        if self.md.contains_key(thread_id) {
            return;
        }
        let cache = self
            .thread(thread_id)
            .map(|t| {
                t.messages
                    .iter()
                    .enumerate()
                    .map(|(at, m)| match m {
                        Message::Assistant { text, .. } => Some(crate::chat::Reply::parse(self.streams.shown(thread_id, at, text))),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.md.insert(thread_id.to_owned(), cache);
    }

    /// Every message goes through here: when a dialog opens, the window is
    /// captured first (the dialog hidden for that frame) and blurred behind it.
    pub(crate) fn update(&mut self, msg: Msg) -> Task<Msg> {
        // On the way out nothing is taken in any more: see `closing`.
        if self.closing && !matches!(msg, Msg::Closed) {
            return Task::none();
        }
        // These come many times a second: the window is drawn anew, and there is nothing else to do.
        if matches!(msg, Msg::Term(TermMsg::News(_, polaris_core::terminal::News::Fresh)) | Msg::Web(WebMsg::News(_, None))) {
            return Task::none();
        }
        if matches!(msg, Msg::CursorMoved(_) | Msg::Editor(_) | Msg::Doc(_) | Msg::Send | Msg::SendOther | Msg::SendAway | Msg::Combo(..)) {
            self.companion.control(crate::companion::Control::Activity);
            self.link.notices.touch();
        }
        let was = self.modal_open();
        let wrote = matches!(&msg, Msg::Editor(action) if !matches!(action, text_editor::Action::Scroll { .. }));
        let stepping = matches!(msg, Msg::NavBack | Msg::NavForward | Msg::Shortcut(crate::keys::Action::Back | crate::keys::Action::Forward));
        let (page_before, thread_before, text_before) = (self.page, self.active_thread.clone(), self.editor.text());
        let (sight_before, out_before) = (self.sight(), self.panels_out());
        let task = self.update_inner(msg);
        let task = Task::batch([task, self.split_sync(thread_before.as_deref())]);
        self.slides_sync(out_before, self.page != page_before || self.active_thread != thread_before);
        let sight = self.sight();
        if sight != sight_before {
            let here = self.active_lead().map(str::to_owned);
            self.chosen.clear(here.as_deref());
            sight_before.iter().filter(|id| !sight.contains(id)).for_each(|left| self.seen_so_far(left));
            sight.iter().filter(|id| !sight_before.contains(id)).for_each(|opened| self.mark_read(opened));
            // The page fades in when it shows something else, not when a thread comes or goes
            // beside one that stays.
            self.scene += u32::from(!sight.iter().any(|id| sight_before.contains(id)));
            self.away.retain(|id| sight.contains(id));
            let lists: Vec<u64> = sight.iter().map(crate::view::key_of).collect();
            crate::select::shown(&lists);
            crate::anim::tracked(&lists);
            crate::minimap::shown(&lists);
        }
        self.gone_sync();
        if self.page != Page::Dashboard {
            self.bench.rest();
        }
        self.doc_rest();
        self.names_sync();
        // "Edit from here?" asks about a prompt of the thread on screen: it goes when that does.
        if self.rewind.as_ref().is_some_and(|r| !r.busy && (self.page != Page::Chat || self.active_thread.as_deref() != Some(r.thread_id.as_str()))) {
            self.rewind = None;
        }
        // What a thread's agent no longer waits for is forgotten: its next wait is news again.
        let asks = &self.asks;
        self.notes.forget_waits(|thread| asks.get(thread).is_some_and(|waiting| !waiting.is_empty()));
        // Settings listens for a shortcut only while the page that asked is in sight.
        if self.page != page_before {
            self.keywords.listening = None;
            self.keywords.clash = None;
            self.keys = Default::default();
        }
        // A walk through the sent prompts is over once its thread is left or the recalled
        // prompt was edited, even when the edit is undone by hand afterwards.
        if self.recall.as_ref().is_some_and(|p| self.active_thread != thread_before || self.editor.text() != p.recalled) {
            self.recall = None;
        }
        // A selection is of the thread it was made in: its button does not follow elsewhere, and
        // neither does a picture shown large.
        if self.page != page_before || self.active_thread != thread_before {
            (self.cite, self.viewer, self.comment) = (None, None, None);
        }
        // A queued message is rewritten in its own thread's composer: elsewhere what was typed
        // stays behind as that thread's draft, and the message as it was.
        if self.active_thread != thread_before {
            self.queue_edit = None;
            // A subagent's tab goes with the thread it was opened from.
            if self.sub_open.take().is_some() {
                self.sub_md.clear();
                self.panel.close(crate::panel::Surface::Subagent);
            }
        }
        // While an agent's questions wait, what stands in the composer is the answer to the one
        // on show, however it got there: typed, pasted, or come back with its thread.
        let retyped = !self.questions.is_empty() && self.editor.text() != text_before;
        let opened = self.page != page_before || self.active_thread != thread_before;
        let moved_on = self.page != page_before || self.active_thread != thread_before || self.editor.text() != text_before;
        self.swap_draft(thread_before, text_before);
        self.fold_sync(wrote || moved_on);
        self.split_words();
        self.drafts_opened(&sight_before);
        self.hover_sync();
        if retyped {
            self.question_typed();
        }
        self.quota_low.step(self.usage_left(), self.settings().usage_low, Instant::now());
        let task = if opened && self.awaits_words() { Task::batch([task, iced::widget::operation::focus(COMPOSER_ID)]) } else { task };
        // Whatever moved the composer's caret may have opened, changed or closed its list.
        let task = Task::batch([task, self.refresh_mention(), self.link_tell(), self.files_sync(), self.terms_sync(), self.web_sync(), self.diff_sync(), self.combined_sync(), self.strip_sync()]);
        // The stash's list is a quick pick, not a panel: typing on, or anything else opening, ends it.
        if self.stash_menu.is_some() && (moved_on || self.mention.is_some() || self.popup_held() || self.modal_open()) {
            self.stash_menu = None;
        }
        if crate::view::TOOLS.iter().any(|x| x.0 == self.page) {
            self.last_tool = self.page;
        }
        self.keep_layout();
        // Walking through the history must not add to it.
        if !stepping {
            self.note_place();
        }
        match (was, self.modal_open()) {
            (false, true) => {
                self.frost = Frost::Capturing;
                let shot = iced::window::latest().and_then(iced::window::screenshot).map(Msg::FrostShot);
                // A window that cannot be captured (minimised, say) still opens the dialog.
                let fallback = Task::perform(tokio::time::sleep(std::time::Duration::from_millis(250)), |_| Msg::Frosted(None));
                Task::batch([task, shot, fallback])
            }
            (true, false) => {
                self.frost = Frost::None;
                task
            }
            _ => task,
        }
    }

    pub(crate) fn update_inner(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            msg @ (Msg::GoImport | Msg::Import(..) | Msg::ImportPick | Msg::ImportPicked(..) | Msg::GoUsage | Msg::Imported(..) | Msg::GoHome |
            Msg::GoWorkspace | Msg::GoTools | Msg::OpenTool(..) | Msg::GoSkills | Msg::NewDoc | Msg::OpenDoc(..) | Msg::Doc(..) |
            Msg::SettingsSearch(..) | Msg::SettingsFound | Msg::OpenSettings | Msg::CloseSettings |
            Msg::GoSetting(..) | Msg::ToggleLegacy | Msg::GoSection(..) | Msg::HistoryLoaded(..) | Msg::GoPulls | Msg::UsageTab(..) |
            Msg::UsageDays(..) | Msg::UsageBreakdown(..) | Msg::UsageDetails(..) | Msg::ImportTab(..) | Msg::SessionsScanned(..) | Msg::PickFolder(..) | Msg::PickAll(..) |
            Msg::ImportFolders | Msg::ImportArm(..) | Msg::ImportActive) => return self.pages_msg(msg),
            msg @ (Msg::AntigravityLoaded(..) | Msg::OpenCodeLoaded(..) | Msg::CodexLimitsLoaded(..) | Msg::ProvidersLoaded(..) | Msg::RefreshUsage |
            Msg::UsageLoaded(..)) => return self.agents_msg(msg),
            msg @ (Msg::OpenPopup(..) | Msg::ClosePopup | Msg::ModelQuery(..) | Msg::SetRail(..) | Msg::PickModel(..) | Msg::PickAccess(..) |
            Msg::ToggleFavorite(..) | Msg::OpenModelMenu(..) | Msg::CloseModelMenu | Msg::NicknameEdit | Msg::NicknameInput(..) | Msg::NicknameSave |
            Msg::NicknameReset | Msg::SetDefaultProvider(..) | Msg::PickLevel(..) | Msg::FreshOpen | Msg::PickAgent(..) | Msg::ToggleAddAgent |
            Msg::FreshClose) => return self.picking_msg(msg),
            msg @ (Msg::OpenAdd | Msg::CloseAdd | Msg::AddPick(..) | Msg::AddInput(..) | Msg::AddDest(..) | Msg::AddBrowse | Msg::AddBrowsed(..) |
            Msg::AddSubmit | Msg::AddFinished(..) | Msg::TogglePathInput | Msg::OpenPath(..) | Msg::NewComputerThread | Msg::DraftProject(..) |
            Msg::ComputerThread(..) | Msg::PathInput(..) | Msg::AddProject | Msg::ToggleHiddenSection | Msg::OpenMenu(..) | Msg::MenuMode(..) |
            Msg::RenameInput(..) | Msg::RenameSubmit | Msg::SetHidden(..) | Msg::DeleteProject(..) | Msg::CopyPath(..) | Msg::DuplicateProject(..) |
            Msg::Duplicated(..) | Msg::OpenFolder(..) | Msg::OpenTerminal(..) | Msg::ProjectMenuFromThread(..) | Msg::FilterMenu(..) |
            Msg::FilterProject(..) | Msg::Isolate(..)) => return self.projects_msg(msg),
            msg @ (Msg::TypeAhead(..) | Msg::Editor(..) | Msg::Recall(..) | Msg::PickAttachments | Msg::DropHover(..) | Msg::NewLine | Msg::Paste |
            Msg::Pasted(..) | Msg::PasteText(..) | Msg::AttachPaths(..) | Msg::Attached(..) | Msg::Reply(..) | Msg::DropQuote(..) |
            Msg::Selected(..) | Msg::CiteReady(..) | Msg::Cite | Msg::RemoveAttachment(..)) => return self.composing_msg(msg),
            msg @ (Msg::NextScheme | Msg::Scale(..) | Msg::Toggle(..) | Msg::SetTheme(..) | Msg::SetScheme(..) | Msg::SystemTheme(..) |
            Msg::SetOrb(..) | Msg::FrogPreview(..) | Msg::SetMascot(..) | Msg::SetNotificationMode(..) | Msg::SetFollowUp(..) | Msg::SetSendKey(..) |
            Msg::SetChatWidth(..) | Msg::SetHours(..) | Msg::Set(..) | Msg::SetResponseStreaming(..) | Msg::SetAutoSettle(..) | Msg::SetTextModel(..) |
            Msg::SetProjectsIn(..) | Msg::WipeKeep(..) | Msg::WipeArm(..) | Msg::Wipe | Msg::PickFont | Msg::FontPicked(..) | Msg::SetFont(..) |
            Msg::SetCodeFont(..) | Msg::ResetFont | Msg::FontLoaded(..) | Msg::FamiliesLoaded(..)) => return self.settings_msg(msg),
            msg @ (Msg::DragWindow | Msg::Minimize | Msg::ToggleMaximize | Msg::CloseWindow | Msg::Closed | Msg::ResizeEdge(..) |
            Msg::CursorMoved(..) | Msg::WindowResized(..) | Msg::FullScreen(..) | Msg::WindowFocus(..)) => return self.window_msg(msg),
            msg @ (Msg::FrostShot(..) | Msg::Frosted(..)) => return self.frost_msg(msg),
            Msg::Star(c) => self.companion.control(c),
            Msg::SelectThread(id) => {
                (self.panel.note, self.panel.picking, self.ship.open) = (None, false, false);
                self.open_in.picking = false;
                self.adding_agent = false;
                // A thread with several agents opens on the tab seen last.
                let id = self.tab_of(&id);
                self.markdown_for(&id);
                if self.active_thread.as_ref() != Some(&id) && !self.sight().contains(&id) {
                    self.tasks_open = None;
                }
                self.active_thread = Some(id);
                self.menu = None;
                self.page = Page::Chat;
                return self.refresh_git();
            }
            Msg::Limit(msg) => return self.limit_update(msg),
            Msg::Asked(folder) => {
                let front = iced::window::latest().and_then(|id| Task::batch([iced::window::minimize(id, false), iced::window::gain_focus(id)]));
                let open = folder.and_then(|dir| self.thread_in(&dir)).map_or(Task::none(), |id| Task::done(Msg::SelectThread(id)));
                return Task::batch([front, open]);
            }
            Msg::ReviewNext => return self.review_next(),
            Msg::Leads(held) => return self.leads_held(held),
            Msg::LeadsStill(round) => self.leads.shown = round == self.leads.round,
            Msg::StepTo(id) => {
                self.row_sought = (self.row_sought.0 + 1, id.clone());
                return self.update_inner(Msg::SelectThread(id));
            }
            Msg::CopySaying(words, said) => {
                self.say_on("copied", crate::notes::Tone::Good, said, "");
                return self.copy(words);
            }
            Msg::CopyPull(number) => {
                self.say_on("copied", crate::notes::Tone::Good, format!("#{number} copied"), "");
                return self.copy(format!("#{number}"));
            }
            Msg::GoToSaid(thread, at, words) => return self.go_to_said(thread, at, &words),
            Msg::GoneClose(id) => drop(self.gone.remove(&id)),
            Msg::ToggleWork(id, idx) => {
                self.read_thoughts(&id, idx);
                let key = (id, idx);
                if !self.expanded.remove(&key) {
                    self.expanded.insert(key);
                }
            }
            Msg::ShowEarlier(id) => *self.limits.entry(id).or_insert(60) += 60,
            Msg::ShowFrom(id, at) => {
                let all = self.thread(&id).map_or(0, |t| t.messages.len());
                let shown = self.limits.entry(id).or_insert(60);
                *shown = all.saturating_sub(at).max(*shown);
            }
            Msg::Diff(msg) => return self.diff_update(msg),
            Msg::Combined(msg) => return self.combined_update(msg),
            Msg::Storage(msg) => return self.storage_update(msg),
            Msg::Source(msg) => return self.source_update(msg),
            Msg::RowPulls(project, trees, marks) => self.row_pulls_read(&project, &trees, marks),
            Msg::Diag(msg) => return self.diag_update(msg),
            Msg::Keys(msg) => return self.keys_update(msg),
            Msg::License(msg) => self.license_update(msg),
            Msg::Split(m) => return self.split_update(m),
            Msg::Files(msg) => return self.files_update(msg),
            Msg::TurnPicture(id, began, picture) => {
                if self.running.contains_key(&id) && self.thread(&id).and_then(|t| crate::turn_files::last_sent(&t.messages)) == Some(began) {
                    self.snapshots.insert(id, picture);
                }
            }
            Msg::TurnChanges(changed) => return self.turn_changed(changed),
            Msg::Meter(m) => return self.meter_update(m),
            Msg::Escape => {
                if let Some(close) = self.escape() {
                    return self.update_inner(close);
                }
            }
            Msg::NewPull(m) => return self.new_pull_update(m),
            Msg::Many(m) => return self.many_update(m),
            Msg::Search(q) => self.search = q,
            Msg::GitLoaded(id, git) => {
                self.diff_stale(&id);
                self.files.stale();
                self.git.remove(&id);
                self.homes.remove(&id);
                if let Some((git, home)) = git {
                    self.homes.insert(id.clone(), home);
                    self.git.insert(id, git);
                }
            }
            Msg::StartThread => return self.update_inner(self.new_thread_msg(crate::keys::shift_held())),
            Msg::NewThread(project_id) => {
                self.menu = None;
                self.page = Page::Chat;
                match self.fresh_thread(&project_id, None) {
                    Ok(id) => self.active_thread = Some(id),
                    Err(e) => self.failed("Could not create thread", e),
                }
            }
            Msg::CloseMenu => self.menu = None,
            Msg::CopyText(s) => return self.copy(s),
            Msg::CopyCode(s) => {
                self.say(Tone::Good, "Copied", crate::view::clip_chars(s.lines().next().unwrap_or(""), 120));
                return self.copy(s);
            }
            Msg::CopySeen(n) => {
                if self.copies == n {
                    self.copied = None;
                }
            }
            Msg::LinkClicked(uri) => return self.open_link(uri, crate::keys::command_held()),
            Msg::Hover(id) => {
                self.hover_shelf = self.thread(&id).is_some_and(|th| self.on_a_shelf(th));
                self.hover_thread = Some(id);
            }
            Msg::Unhover(id) => {
                if self.hover_thread.as_deref() == Some(id.as_str()) {
                    self.hover_thread = None;
                }
            }
            Msg::ThreadMenu(msg) => return self.menu_update(msg),
            Msg::Name(msg) => return self.name_update(msg),
            Msg::Undo(msg) => return self.undo_update(msg),
            Msg::Board(msg) => return self.board_update(msg),
            Msg::Skill(msg) => return self.skill_update(msg),
            Msg::Icon(msg) => return self.icon_update(msg),
            Msg::Terminal(id) => {
                self.thread_menu = None;
                if let Some(dir) = self.thread_dir(&id) && let Err(e) = polaris_core::platform::open_terminal(&dir) {
                    self.failed("Could not open a terminal", e);
                }
            }
            Msg::CreateWorktree(id) => {
                self.thread_menu = None;
                self.popup = None;
                return self.new_worktree(&id);
            }
            Msg::Checkpoint(m) => return self.checkpoint_update(m),
            Msg::Sweep(m) => self.sweep_update(m),
            Msg::Settle(id, settled) => {
                if settled {
                    // Questions that nobody waits for an answer to are done with, too, and so is
                    // what an agent has going after its turn.
                    for one in self.store.state.crew(&id).iter().map(|t| t.id.clone()).collect::<Vec<_>>() {
                        self.close_questions(&one, None);
                        self.end_rest(&one);
                    }
                }
                return self.file(&id, settled.then_some(Deed::Settled), |t| {
                    t.revive();
                    t.settled = Some(settled);
                });
            }
            Msg::Snooze(id, until) => {
                return self.file(&id, Some(Deed::Snoozed), |t| {
                    t.revive();
                    (t.snoozed_at, t.snoozed_until) = (Some(now_secs().max(t.updated_at)), Some(until));
                });
            }
            Msg::Wake(id) => {
                let (now, days) = (now_secs(), self.settings().auto_settle_days);
                return self.file(&id, None, |t| polaris_core::settle::wake(t, now, days));
            }
            Msg::ToggleSettled => self.show_settled = !self.show_settled,
            Msg::ToggleSnoozed => self.show_snoozed = !self.show_snoozed,
            Msg::ToggleWorking => self.hide_working = !self.hide_working,
            Msg::ToggleSidebar => self.sidebar_closed = !self.sidebar_closed,
            Msg::NavBack => return self.step(false),
            Msg::NavForward => return self.step(true),
            Msg::Task(msg) => return self.task_update(msg),
            Msg::Pr(msg) => return self.pr_update(msg),
            Msg::Look(msg) => return self.look_update(msg),
            Msg::Setup(msg) => return self.setup_update(msg),
            Msg::Update(msg) => return self.update_update(msg),
            Msg::Conn(msg) => return self.conn_update(msg),
            Msg::Link(msg) => return self.link_update(msg),
            Msg::Acp(msg) => return self.acp_update(msg),
            Msg::FrogProbe => self.frog_probed = true,
            m @ (Msg::ToggleFast | Msg::TuneTier(_) | Msg::TuneStep(_) | Msg::TuneEnd(_)) => {
                self.tune_update(&m);
            }
            Msg::Shortcut(action) => {
                // (Not by way of `update`: what that does after a message is done once for this one.)
                if let Some(msg) = self.shortcut(action) {
                    return self.update_inner(msg);
                }
            }
            Msg::Combo(combo, free) => {
                use crate::keywords::{Chip, KeywordMsg};
                // Settings listens for a shortcut: these keys are the answer, and do nothing else
                // meanwhile.
                if self.keys.listening.is_some() {
                    return self.keys_update(crate::keys_view::KeysMsg::Pressed(combo));
                }
                if self.keywords.listening.is_some() {
                    return self.keyword_update(KeywordMsg::Pressed(combo));
                }
                if self.scripts.listening() {
                    return self.script_update(crate::scripts::ScriptMsg::Pressed(combo));
                }
                // The page of the usage has its spans by number.
                if let Some(days) = crate::pages::span(&combo).filter(|_| self.page == Page::Usage && self.usage_tab != crate::pages::UsageTab::Limits && !self.covered()) {
                    return self.update_inner(Msg::UsageDays(days));
                }
                // A field may have typed what is pressed with Alt alone.
                if (combo.command || free)
                    && let Some(action) = crate::keys::action(&combo)
                {
                    return self.update_inner(Msg::Shortcut(action));
                }
                // What was just done to a thread goes back, also before what was typed earlier.
                if free && !self.covered() && crate::undo::comes_first() && crate::undo::is_key(&combo) {
                    return self.undo_update(crate::undo::UndoMsg::Back);
                }
                // A keyword's own shortcut, unless a field took the key for itself or a
                // dialog or a menu is over the chat.
                if free
                    && !self.covered()
                    && self.settings().keywords_on
                    && let Some(i) = self.settings().keywords.iter().position(|k| k.shortcut.as_ref() == Some(&combo))
                {
                    return self.keyword_update(KeywordMsg::Insert(Chip::Own(i)));
                }
                // An action of the open project.
                if free
                    && !self.covered()
                    && self.page == Page::Chat
                    && let Some(msg) = self.script_for(&combo)
                {
                    return self.update_inner(msg);
                }
            }
            Msg::Snap(msg) => return self.snap_update(msg),
            Msg::Panel(msg) => return self.panel_update(msg),
            Msg::Palette(msg) => return self.palette_update(msg),
            Msg::Viewer(msg) => return self.viewer_update(msg),
            Msg::Diagram(msg) => return self.diagram_update(msg),
            Msg::Term(msg) => return self.term_update(msg),
            Msg::Web(msg) => return self.web_update(msg),
            Msg::Confirm if self.terms.asked.is_some() => return self.term_update(TermMsg::Answer(true)),
            Msg::Confirm => {
                if let Some(id) = self.web.asking().filter(|_| self.web.asks_for_keys() && !self.covered()) {
                    return self.web_update(WebMsg::Answer(id, true));
                }
            }
            Msg::Nothing => {}
            Msg::HideFirstSteps => {
                self.store.state.settings.first_steps_hidden = true;
                self.persist();
            }
            Msg::ToggleWrap(key) => {
                if !self.blocks.turned.remove(&key) {
                    self.blocks.turned.insert(key);
                }
            }
            Msg::Mention(m) => return self.mention_update(m),
            Msg::Keyword(m) => return self.keyword_update(m),
            Msg::PutSign(put) => return self.put_sign(put),
            Msg::Voice(m) => return self.voice_update(m),
            Msg::ComposerAt(r) => self.composer_at = Some(r),
            Msg::Stash(m) => return self.stash_update(m),
            Msg::ToggleCells(key) => {
                if !self.blocks.collapsed.remove(&key) {
                    self.blocks.collapsed.insert(key);
                }
            }
            Msg::Note(msg) => return self.note_update(msg),
            Msg::Outside(msg) => return self.outside_update(msg),
            Msg::Rewind(msg) => return self.rewind_update(msg),
            Msg::Roblox(msg) => return self.roblox_update(msg),
            Msg::Script(msg) => return self.script_update(msg),
            Msg::Ship(msg) => return self.ship_update(msg),
            Msg::OpenIn(msg) => return self.open_in_update(msg),
            Msg::Changes(msg) => return self.changes_update(msg),
            Msg::File(msg) => return self.file_update(msg),
            Msg::WebLink(msg) => return self.web_link_update(msg),
            Msg::Named(msg) => return self.named_update(msg),
            Msg::Lineage(msg) => return self.lineage_update(msg),
            Msg::Streaming => self.streams_look(),
            Msg::Tests(m) => return self.tests_update(m),
            Msg::DeleteThread(id) => return self.delete_thread(&id),
            Msg::Stop => {
                if let Some(id) = self.active_thread.clone() {
                    return self.stop_turn(&id).unwrap_or_else(Task::none);
                }
            }
            Msg::EndWork(id) => drop(self.end_rest(&id)),
            Msg::Send => return self.send(polaris_core::queue::mode(self.settings().follow_up, false)),
            Msg::SendOther => return self.send(polaris_core::queue::mode(self.settings().follow_up, true)),
            Msg::SendAs(mode) => return self.send(mode),
            Msg::SendAway => return self.send_away(),
            Msg::Feed(id, scrolled) => return self.feed_update(id, scrolled),
            Msg::Queue(msg) => return self.queue_update(msg),
            Msg::Question(msg) => return self.question_update(msg),
            Msg::Plan(msg) => return self.plan_update(msg),
            Msg::ToggleTasks => self.tasks_open = self.active_thread.clone().filter(|id| self.tasks_open.as_ref() != Some(id)),
            Msg::Answer(thread_id, id, decision) => {
                self.popup = None;
                return self.answer_ask(&thread_id, &id, decision, vec![]).0;
            }
            Msg::OpenSubagent(thread_id, id) => {
                self.sub_open = Some((thread_id, id));
                self.sub_md_refresh();
                self.show_surface(crate::panel::Surface::Subagent);
            }
            Msg::FreshStart(mode) => return self.fresh_start(mode),
            Msg::ForkFrom(id, at) => match self.store.fork_thread(&id, at) {
                Ok(fork) => return self.update_inner(Msg::SelectThread(fork)),
                Err(e) => self.failed("Could not fork the thread", e),
            },
            Msg::Quote(m) => return self.quote_update(m),
            Msg::Remark(m) => return self.remark_update(m),
            Msg::Tick => {
                self.ticks += 1;
                let threads = &self.store.state.threads;
                self.scripts.keep(|id| threads.iter().any(|t| t.id == id));
                self.forget_places();
                self.refresh_matugen();
                // What could not be written is tried again every half minute: there may be room by now.
                let (behind, was) = (self.store.behind(), self.unsaved);
                self.unsaved = behind;
                if was && !behind {
                    self.say(Tone::Good, "Everything is saved again", "");
                }
                if self.note_held() | std::mem::take(&mut self.save_soon) | (behind && self.ticks % 6 == 0) {
                    self.persist();
                }
                let written = self.store.trouble();
                self.report(written);
                if self.ticks % 12 == 0 {
                    self.hour = local_hour();
                }
                self.sync_presence();
                let signing_in = if self.setup.tick() { self.setup_update(crate::providers_view::SetupMsg::Check) } else { Task::none() };
                // Scheduled tasks are checked every 15 s.
                let tasks = if self.ticks % 3 == 0 { self.run_due_tasks() } else { Task::none() };
                let tasks = Task::batch([tasks, self.link_missed(), self.pull_beat(), self.row_pulls_beat(), self.term_beat(), self.voice_beat(), self.update_beat(), self.backdrop_tick(), self.fetch_beat(), self.storage_tick(), self.sends_on()]);
                // The composer glow and usage button need fresh limits without opening the popup.
                if self.ticks % 60 == 0 {
                    return Task::batch([tasks, signing_in, self.fetch_usage(), self.fetch_quota(false), self.load_history()]);
                }
                return Task::batch([tasks, signing_in]);
            }
            Msg::RefreshGit => return self.git_all(),
            Msg::PillAt(kind, r) => {
                self.pill_at.insert(kind, r);
            }
            Msg::Shot(s) => return crate::shot::save(s),
            Msg::Agent(thread_id, turn, ev) => {
                // A turn that was stopped or steered may still have events on their way.
                if !self.turns.current(&thread_id, turn) {
                    return Task::none();
                }
                // Between its turns an agent says other things, too.
                let ev = match self.at_rest(&thread_id, ev) {
                    Ok(task) => return task,
                    Err(ev) => ev,
                };
                self.companion.event(&thread_id, &ev);
                let over = matches!(ev, AgentEvent::Done | AgentEvent::Rests);
                // A step that is over may have changed files.
                if matches!(ev, AgentEvent::ToolResult { .. })
                    && let Some(project) = self.thread(&thread_id).map(|t| t.project_id.clone())
                {
                    self.diff_stale(&project);
                    self.files.stale();
                }
                self.apply_event(&thread_id, ev);
                // A request for leave or a question that is new is told (`notes.rs`).
                let waits = self.waits_news(&thread_id);
                // Save while the answer streams (at most twice a second), so a restart keeps it.
                if !over && self.last_save.elapsed().as_millis() >= 500 {
                    self.last_save = Instant::now();
                    self.persist();
                }
                if over {
                    // What is queued goes on after a turn that ended well, and waits after one that failed.
                    let (mut news, mut dry) = (None, false);
                    if let Some(t) = self.store.thread_mut(&thread_id) {
                        let how = polaris_core::queue::ended(&t.messages);
                        t.turn_ended(how);
                        let limit = t.messages.iter().rev().find_map(|m| if let Message::Error { text } = m { Some(is_limit_error(text)) } else { None }).unwrap_or(false);
                        dry = limit && how == polaris_core::queue::Ended::Failed;
                        news = polaris_core::notify::ended_news(how, !t.queued.is_empty() && !t.queue_held, limit);
                    }
                    let news = news.filter(|news| !self.tells_later(&thread_id, *news));
                    let told = news.map_or(Task::none(), |news| self.tell(&thread_id, news));
                    let told = if dry { Task::batch([told, self.ran_out(&thread_id)]) } else { told };
                    // The queue goes on once the turn's changed files are noted (`Msg::TurnChanges`).
                    let next = match self.turn_files(&thread_id) {
                        Some(files) => files,
                        None => self.queue_next(&thread_id),
                    };
                    return Task::batch([self.refresh_git(), next, told]);
                }
                return waits;
            }
        }
        Task::none()
    }

    /// Where a thread belongs right now.
    pub fn place(&self, t: &Thread, now: u64) -> polaris_core::settle::Place {
        let crew = self.store.state.crew(&t.id);
        // What waits for the user is in sight (`threadRaisedHandWhileSnoozed`).
        if crew.iter().any(|a| self.waits_for(&a.id).is_some()) {
            return polaris_core::settle::Place::Active;
        }
        let running = crew.iter().any(|a| self.running.contains_key(&a.id));
        // A pinned one stays until the user puts it away.
        let days = if self.store.state.is_pinned(&t.id) { 0 } else { self.settings().auto_settle_days };
        polaris_core::settle::place(t, now, days, running)
    }

    pub(crate) fn report(&mut self, r: anyhow::Result<()>) {
        if let Err(e) = r {
            self.failed("Could not save the change", e);
        }
    }

    pub fn checkout_path<'a>(&'a self, project: &'a Project) -> &'a PathBuf {
        self.active_thread.as_deref().and_then(|id| self.thread(id))
            .filter(|t| t.project_id == project.id && project.remote.is_none())
            .and_then(|t| t.worktree.as_ref()).map_or(&project.path, |w| &w.path)
    }

    /// The folder a thread works in on this computer: its worktree, else its project's.
    pub(crate) fn thread_dir(&self, id: &str) -> Option<PathBuf> {
        let th = self.thread(id)?;
        let project = self.project(&th.project_id)?;
        if project.remote.is_some() { return None }
        Some(th.worktree.as_ref().map_or_else(|| project.path.clone(), |w| w.path.clone()))
    }

    /// The folder that a thread's agent works in, as the agent knows it: on another machine it is
    /// one there.
    pub(crate) fn workplace<'a>(&'a self, th: &'a Thread) -> Option<&'a Path> {
        if let Some(tree) = &th.worktree {
            return Some(&tree.path);
        }
        let project = self.project(&th.project_id)?;
        Some(project.remote.as_ref().map_or(project.path.as_path(), |there| Path::new(&there.dir)))
    }

    /// Light, dark, or as the system has it.
    pub(crate) fn scheme(&self) -> Scheme {
        let st = self.settings();
        if st.follow_system { Scheme::System } else if st.dark { Scheme::Dark } else { Scheme::Light }
    }

    /// Whether the look was ever changed (a "First steps" item).
    pub fn look_changed(&self) -> bool {
        self.settings().theme != "polaris" || self.settings().background.is_some()
    }

    pub fn persist(&mut self) {
        self.bind_keys();
        crate::frame::follow(self.tokens().s(crate::view::BAR));
        self.keep_doc();
        self.note_held();
        let r = self.store.save();
        self.report(r);
    }

    /// The card Discord shows for the current state; sent on every tick (it dedups).
    pub fn sync_presence(&self) {
        use polaris_core::discord::{Snapshot, Status};
        let st = self.settings();
        if !st.discord {
            self.presence.set(None);
            return;
        }
        self.presence.set_client_id(&st.discord_client_id);
        let live = self.live.iter().max_by_key(|(_, l)| l.since);
        let focus = live.map(|(id, _)| id.clone()).or_else(|| (self.page == Page::Chat).then(|| self.active_thread.clone()).flatten());
        let thread = focus.as_deref().and_then(|id| self.thread(id));
        let project = thread.and_then(|t| self.project(&t.project_id));
        // The model follows the open thread even when the card may not name it (another page).
        let model_thread = thread.or_else(|| self.active_thread.as_deref().and_then(|id| self.thread(id)));
        let model = card_model(
            st,
            model_thread.map(|t| t.provider).unwrap_or(self.provider),
            live.and_then(|(_, l)| l.model.as_deref()),
            model_thread.and_then(|t| t.model.as_deref()),
            model_thread.and_then(|t| self.reported_model.get(&t.id)).map(String::as_str),
        );
        let snap = Snapshot {
            status: Some(match live {
                Some((_, l)) if l.thinking => Status::Thinking,
                Some(_) => Status::Working,
                None => Status::Idle,
            }),
            model,
            started: self.started_at,
            github: if st.discord_show_project { project.and_then(|p| polaris_core::discord::github_url(&p.path)) } else { None },
            show_project: st.discord_show_project,
            place: polaris_core::discord::place(st.discord_show_project, st.discord_show_names, project.map(|p| p.name.as_str()), thread.map(|t| t.title.as_str())),
        };
        self.presence.set(Some(polaris_core::discord::render(&snap)));
    }
}

