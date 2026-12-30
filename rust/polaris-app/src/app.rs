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

/// The backdrop of an open dialog.
#[derive(Default)]
pub enum Frost {
    #[default]
    None,
    /// The window is being captured; the dialog waits one frame so it is not in the picture.
    Capturing,
    Open { since: Instant, picture: Option<(iced::widget::image::Handle, Instant)> },
}

/// A quarter-size, blurred copy of the window for behind a dialog.
pub fn frost_picture(w: u32, h: u32, rgba: Vec<u8>) -> Option<iced::widget::image::Handle> {
    let full = ::image::RgbaImage::from_raw(w, h, rgba)?;
    let (sw, sh) = ((w / 4).max(1), (h / 4).max(1));
    let small = ::image::imageops::resize(&full, sw, sh, ::image::imageops::FilterType::Triangle);
    let blurred = ::image::imageops::fast_blur(&small, 6.0);
    Some(iced::widget::image::Handle::from_rgba(sw, sh, blurred.into_raw()))
}

/// Widget id of the composer's editor (typing anywhere in a chat lands there).
pub const COMPOSER_ID: &str = "composer";
/// The path field of the dialog that saves a plan into the workspace.
pub const PLAN_PATH_ID: &str = "plan-path";

/// The family the interface wears: an uploaded font, else a picked system family.
pub fn ui_family(st: &Settings) -> Option<String> {
    st.custom_font.as_ref().map(|f| f.family.clone()).or_else(|| st.font_family.clone())
}

/// How the agent is busy right now, for the Discord card and the composer glow.
#[derive(Clone, Debug)]
pub struct Live {
    pub thinking: bool,
    pub tool: Option<String>,
    /// When the current tool (or thought) began, unix seconds.
    pub since: u64,
    /// Which of the thread's messages is the thought that it has not finished.
    pub(crate) thought: Option<usize>,
    pub model: Option<String>,
    /// The agent of the turn. The thread can be given to another one while it works.
    pub who: Who,
    /// What it runs with. The thread's settings can be changed meanwhile, and count from the next
    /// turn on.
    pub setup: Setting,
    pub place: Place,
    /// Takes the next prompt, where the program can stay after the turn (`resting.rs`).
    pub(crate) next: Option<UnboundedSender<provider::Prompt>>,
    /// The prompt tells of work that was lost, and the agent has not taken it in yet.
    pub(crate) lost: bool,
}

impl Live {
    /// From here on its program runs with other settings.
    fn runs(&mut self, setup: Setting) {
        self.model = setup.model.clone().or(self.model.take());
        self.setup = setup;
    }
}

/// The picker's entry for "no custom font".
pub const DEFAULT_FONT_LABEL: &str = "Default (Inter)";

/// How long a closing window waits for agents that are told of the end of their turn
/// (`polaris_core::provider::left`): they answer in well under a second, and a tool that has to
/// be stopped first gets five from OpenCode.
const LEAVE_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// The size the window opens at: what a screenshot asks for (`POLARIS_SHOT_SIZE=1453x795`),
/// else the size it had last time, unless that is too small to be right.
fn opening_size(forced: Option<&str>, saved: Option<(f32, f32)>) -> iced::Size {
    let forced = forced.and_then(|s| {
        let (w, h) = s.split_once('x')?;
        Some((w.trim().parse::<f32>().ok()?, h.trim().parse::<f32>().ok()?))
    });
    let (w, h) = forced.or(saved.filter(|(w, h)| *w >= 480.0 && *h >= 360.0)).unwrap_or((1280.0, 820.0));
    iced::Size::new(w, h)
}

/// [`opening_size`] here and now. Screenshots do not take the remembered size.
fn opening_size_now(layout: &Layout) -> iced::Size {
    let saved = if std::env::var_os("POLARIS_SHOT").is_some() { None } else { layout.window };
    opening_size(std::env::var("POLARIS_SHOT_SIZE").ok().as_deref(), saved)
}

pub fn run() -> iced::Result {
    let opened = Store::open_default();
    let state = opened.as_ref().ok().map(|store| &store.state);
    let size = opening_size_now(&state.map(|s| s.layout.clone()).unwrap_or_default());
    // iced sets blur only when it makes the window, so a change needs a restart.
    let blur = state.is_some_and(|s| s.settings.transparent && s.settings.transparent_blur);
    // Reading it takes a while when there is much of it, so the app goes on with this one.
    let opened = std::cell::Cell::new(Some(opened));
    let mut app = iced::application(move || App::with(opened.take().unwrap_or_else(Store::open_default)), App::update, App::window_view).default_font(crate::uifont::current());
    for file in crate::uifont::BUNDLED {
        app = app.font(file);
    }
    let app = app
        .title("Polaris Rust")
        .theme(|app: &App| app.tokens().iced_theme())
        .subscription(App::subscription)
        .window(iced::window::Settings {
            size,
            decorations: false,
            transparent: true,
            blur,
            icon: crate::desktop_entry::window_icon(),
            platform_specific: platform_window(),
            // Closing goes through `Msg::CloseWindow`, whoever asks for it.
            exit_on_close_request: false,
            ..Default::default()
        })
        .style(|_, _| iced::theme::Style { background_color: Color::TRANSPARENT, text_color: Color::WHITE })
        .antialiasing(true)
        .scale_factor(|_| crate::shot::scale());
    if crate::headless::wanted() { crate::headless::run(app) } else { app.run() }
}

/// The id Linux desktops use to pair the window with its menu entry.
#[cfg(target_os = "linux")]
fn platform_window() -> iced::window::settings::PlatformSpecific {
    iced::window::settings::PlatformSpecific { application_id: crate::desktop_entry::APP_ID.to_string(), ..Default::default() }
}

#[cfg(not(target_os = "linux"))]
fn platform_window() -> iced::window::settings::PlatformSpecific {
    Default::default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Project,
    General,
    Appearance,
    Keybindings,
    SnapShots,
    Providers,
    AcpAgents,
    Integrations,
    ScheduledTasks,
    SourceControl,
    Storage,
    Connections,
    Archive,
    Updates,
    Diagnostics,
    Licenses,
}

impl Section {
    /// Same order and labels as the web app's settings sidebar. The last two are opened from General.
    pub const ALL: [Section; 14] = [
        Section::General,
        Section::Appearance,
        Section::Project,
        Section::Keybindings,
        Section::SnapShots,
        Section::Providers,
        Section::AcpAgents,
        Section::Integrations,
        Section::ScheduledTasks,
        Section::SourceControl,
        Section::Storage,
        Section::Connections,
        Section::Archive,
        Section::Updates,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Section::Project => "Project",
            Section::General => "General",
            Section::Appearance => "Appearance",
            Section::Keybindings => "Keybindings",
            Section::SnapShots => "SnapShots",
            Section::Providers => "Providers",
            Section::AcpAgents => "ACP Agents",
            Section::Integrations => "Integrations",
            Section::ScheduledTasks => "Scheduled Tasks",
            Section::SourceControl => "Source Control",
            Section::Storage => "Storage",
            Section::Connections => "Connections",
            Section::Archive => "Archive",
            Section::Updates => "Updates",
            Section::Diagnostics => "Diagnostics",
            Section::Licenses => "Open-source licenses",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Dashboard,
    Workspace,
    Skills,
    Usage,
    Import,
    PullRequests,
    /// The changes of several threads in one list.
    Combined,
    Chat,
    Settings(Section),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    System,
    Light,
    Dark,
}

/// Right-click on a model of the picker: the menu that gives it a nickname.
#[derive(Clone, Debug)]
pub struct ModelMenu {
    pub model_id: String,
    pub at: Point,
    /// The nickname as typed so far, once the menu's field is open.
    pub naming: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub enum Flag {
    IsolateNew,
    SidebarArtwork,
    ConfirmDelete,
    ConfirmDeleteThread,
    WriteTitles,
    OpenLastThread,
    AutoResume,
    SnoozeLimited,
    ContinueAfterRestart,
    RightPanel,
    Details,
    Calm,
    FontSmoothing,
    ComposerBeam,
    IdleBeam,
    FoldComposer,
    Snow,
    Ice,
    UsageAlways,
    UsageMeter,
    ContextMeter,
    Discord,
    DiscordProject,
    DiscordNames,
    TeamBriefing,
    PlanMode,
    Keywords,
    KeywordOffers,
    InAppNotifications,
    SlashSkills,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PopupKind {
    DraftProject,
    Access,
    /// The card of the usage meter.
    Usage,
    /// The card of the context window's meter.
    Context,
    /// The model picker.
    Model,
    /// The reasoning menu.
    Tune,
    /// Where a new thread works: the project's folder or a worktree.
    Checkout,
    /// The branches of a new thread's project.
    Branch,
    /// The surfaces the right panel can open (its plus button).
    Surfaces,
    /// The other answers to an agent's request (the approval's "more" button).
    Approval,
    /// The thread details, over the chat where they have no room beside it.
    Details,
    /// What can be done with the thread on screen, under its title.
    Thread,
    /// The tools a tool's page can switch to (the arrow beside its name in the title bar).
    Tools,
    /// The projects whose threads can be reviewed together.
    Combined,
    /// The other way to carry out a plan (the arrow beside "Implement").
    Implement,
    /// Which changes the Diff tab shows, and what it compares a branch with.
    DiffScope,
    DiffBase,
    /// The editors that an open file (its number) can be opened in.
    FileEditors(u32),
    /// What is in a folder of its path: the file's number, and that of the part.
    Crumb(u32, usize),
    /// What else can be done with a web page, and the devices it can be shown as on, by the number
    /// of its tab.
    Page(u32),
    Devices(u32),
}

#[derive(Clone, Debug)]
pub struct Popup {
    pub kind: PopupKind,
    /// It is there while the pointer rests on what opened it, and goes with the pointer
    /// (`meters.rs`).
    pub hover: bool,
}

/// The model picker's left rail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Rail {
    Starred,
    /// One agent's models.
    Of(ProviderKind),
}

pub type ProviderInfo = Vec<(ProviderKind, Option<(PathBuf, String)>)>;

#[derive(Clone, Debug)]
pub enum Menu {
    Main,
    ConfirmDelete,
    Rename(String),
}

#[derive(Clone, Debug)]
pub struct ProjectMenu {
    pub project_id: String,
    pub at: Point,
    pub mode: Menu,
}

/// Selected text of a reply, and where its "Cite" button goes.
#[derive(Debug, Clone)]
pub struct CiteAt {
    pub text: String,
    /// The reply it is of.
    pub source: u64,
    /// Where the pointer let go, in the window.
    pub at: iced::Point,
    n: u64,
    /// The button is in sight: it waits a moment, so that a double or triple click can finish.
    pub shown: bool,
}

/// What the list of queued messages over the composer asks for (`QueuedRunsControl.tsx`).
#[derive(Debug, Clone)]
pub enum QueueMsg {
    /// Folds or unfolds the list.
    Toggle,
    Remove(usize),
    /// Sends the message now, as a steer of the running turn.
    Steer(usize),
    /// Puts the message in the composer to be rewritten.
    Edit(usize),
    CancelEdit,
    /// The first message was dragged to the place of the second, which is further on (`true`)
    /// or further up; by their keys (`polaris_core::queue::keys`).
    Move(u64, u64, bool),
}

/// What became of a message that was to be sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sent {
    /// It is in the thread.
    Went,
    /// It waits in the thread's queue.
    Waits,
    /// It is still the sender's.
    Not,
}

/// What the user does with an agent's questions over the composer
/// (`ComposerPendingUserInputPanel.tsx`). All but the last are of the thread on show.
#[derive(Debug, Clone)]
pub enum QuestionMsg {
    /// An option of the question on show was clicked: its request, and the option's place.
    Pick(String, usize),
    /// On to the next question; with the last one answered, the answers go to the agent.
    Advance,
    Previous,
    /// Folds the question and its options away, or brings them back.
    Fold,
    /// Puts the questions of this request away without an answer, if its agent waits for none.
    Dismiss(String),
    /// A moment after the one option of a question was picked: on to the next, if that
    /// question (its thread, request and place) is still the one on show.
    AutoAdvance(String, String, usize),
}

/// The answers being given to the questions an agent asked in a thread.
#[derive(Debug, Clone)]
pub struct QuestionState {
    /// The request they answer.
    pub id: String,
    pub draft: polaris_core::questions::Draft,
    /// The question whose words and options are folded away. The next one shows unfolded.
    pub folded: Option<usize>,
}

/// What the user does with a proposed plan's card (`ProposedPlanCard.tsx`).
#[derive(Debug, Clone)]
pub enum PlanMsg {
    /// The card's "…" button: the thread, and the plan (the step that proposed it).
    Menu(String, String),
    CloseMenu,
    /// The menu's rows, for the plan the menu is of.
    Copy,
    Download,
    /// The name of the file it went to, or nothing when the user picked none.
    Downloaded(Result<Option<String>, String>),
    SaveOpen,
    /// The dialog "Save plan to workspace": its path, its button, how the writing went.
    SavePath(String),
    Save,
    Saved(Result<String, String>),
    SaveClose,
    /// Build or Plan for a thread (the composer's switch, `/plan`, `/default`): the thread,
    /// and whether it is to plan first.
    Mode(String, bool),
    /// Shift+Tab in the composer: the other mode for the thread on show.
    ToggleMode,
    /// "Implement in a new thread": the plan that waits in the thread on show goes to a
    /// thread of its own to be carried out.
    ImplementNew,
}

/// The menu of a plan's card, open at a point of the window.
#[derive(Debug, Clone)]
pub struct PlanMenu {
    pub thread_id: String,
    pub plan_id: String,
    pub at: Point,
}

/// The dialog that saves a plan into the thread's folder.
#[derive(Debug, Clone)]
pub struct PlanSave {
    pub thread_id: String,
    pub plan_id: String,
    /// Where to, relative to that folder.
    pub path: String,
    pub busy: bool,
    pub error: Option<String>,
}

/// A queued message that is being rewritten in the composer.
#[derive(Debug, Clone)]
pub struct QueueEdit {
    pub thread_id: String,
    pub index: usize,
    /// What the composer held before: its text, attachments and quotes come back afterwards.
    draft: (String, Vec<polaris_core::attachment::Attachment>, Vec<Quote>),
}

#[derive(Debug, Clone)]
pub enum Msg {
    Star(crate::companion::Control),
    SelectThread(String),
    NewThread(String),
    /// The New thread button: it asks for the project when there are several, unless Shift is held.
    StartThread,
    /// A new thread in the "Computer" project (your home folder).
    NewComputerThread,
    /// Moves the open, still empty thread to the Computer (`true`) or back to its project.
    ComputerThread(bool),
    DraftProject(String),
    PathInput(String),
    AddProject,
    ToggleHiddenSection,
    Editor(text_editor::Action),
    Send,
    Stop,
    /// "Stop" for what a thread's agent has going after its turn (`resting.rs`).
    EndWork(String),
    /// An event of the thread's turn with this number (`turns.rs`).
    Agent(String, u64, AgentEvent),
    CursorMoved(Point),
    OpenMenu(String),
    CloseMenu,
    MenuMode(Menu),
    RenameInput(String),
    RenameSubmit,
    SetHidden(String, bool),
    DeleteProject(String),
    CopyPath(String),
    /// The window captured for a dialog's blurred backdrop, and the blurred result.
    FrostShot(iced::window::Screenshot),
    Frosted(Option<iced::widget::image::Handle>),
    /// Hides the toast with this number.
    /// A piece of code in a reply was clicked, which copies it.
    CopyCode(String),
    /// "Copied" was there to be seen for long enough.
    CopySeen(u64),
    /// Copy a reply or a code block to the clipboard.
    CopyText(String),
    OpenFolder(String),
    /// Copy a project's folder to a new numbered folder and open a thread there.
    DuplicateProject(String),
    /// The copy is made (or not); the project it came from.
    Duplicated(String, Result<PathBuf, String>),
    /// A terminal in a project's folder.
    OpenTerminal(String),
    LinkClicked(markdown::Uri),
    DeleteThread(String),
    Hover(String),
    Unhover(String),
    ThreadMenu(MenuMsg),
    Name(crate::naming::NameMsg),
    Undo(crate::undo::UndoMsg),
    Terminal(String),
    CreateWorktree(String),
    Checkpoint(crate::checkpoints::CheckpointMsg),
    Settle(String, bool),
    Snooze(String, u64),
    Wake(String),
    ProjectMenuFromThread(String),
    ToggleSettled,
    ToggleSnoozed,
    ToggleWorking,
    /// Folds the sidebar away, or brings it back.
    ToggleSidebar,
    /// To the page or thread shown before this one, and back again.
    NavBack,
    /// Opens the next thread that waits for the user.
    ReviewNext,
    /// To the words found in a message: the thread, its place there, and how they stand in it.
    GoToSaid(String, usize, String),
    /// Puts away what a thread tells of the time the user was gone.
    GoneClose(String),
    NavForward,
    /// The sidebar's filter menu, open or closed.
    FilterMenu(bool),
    /// Lists one project's threads only; `None` lists all.
    FilterProject(Option<String>),
    SetTheme(String),
    SetScheme(Scheme),
    SystemTheme(iced::theme::Mode),
    SetAutoSettle(u32),
    /// Where the projects folder is (`clone::IN_DOCUMENTS` or `clone::IN_HOME`).
    SetProjectsIn(String),
    /// The model that writes commit messages and descriptions; empty for one of the thread's agent.
    SetTextModel(String),
    /// Show or hide the confirmation for moving active projects into the projects folder.
    ImportArm(bool),
    /// Move them.
    ImportActive,
    /// What a wipe keeps: the projects and their threads, or nothing.
    WipeKeep(bool),
    /// Show or hide the wipe's confirmation.
    WipeArm(bool),
    /// Wipe Polaris's data and start again.
    Wipe,
    UsageTab(crate::pages::UsageTab),
    UsageDays(u32),
    /// The Usage page's table: by day (or hour) rather than by model.
    UsageBreakdown(bool),
    /// Switches line wrap in the code block with this key.
    ToggleWrap(u64),
    /// Cuts the cells of the table with this key to one line, or shows them whole again.
    ToggleCells(u64),
    /// The list a word in the composer asks for (`@`, `/`, `$`).
    Mention(crate::mention::MentionMsg),
    Keyword(crate::keywords::KeywordMsg),
    /// Where the composer's card stands in the window.
    ComposerAt(iced::Rectangle),
    Stash(crate::stash::StashMsg),
    ImportTab(crate::pages::ImportTab),
    SessionsScanned(Vec<polaris_core::import::Folder>),
    Task(crate::tasks::TaskMsg),
    Pr(crate::pulls_view::PrMsg),
    Look(crate::looks::LookMsg),
    Setup(crate::providers_view::SetupMsg),
    Update(crate::update_view::UpdMsg),
    Conn(crate::connections::ConnMsg),
    Link(crate::link::LinkMsg),
    Acp(crate::acp_view::AcpMsg),
    /// The model picker: Advanced view on or off; a stop chosen; a key step; Home or End.
    SetOrb(String, String),
    FrogPreview(polaris_frog::State),
    SetMascot(polaris_core::model::Mascot),
    FrogProbe,
    ToggleFast,
    TuneTier(usize),
    /// A level picked from the reasoning menu's rows: sets it and closes the menu.
    PickLevel(usize),
    /// A keyboard shortcut was pressed.
    Shortcut(crate::keys::Action),
    /// A key pressed with the command key or Alt held, or a function key, and whether no field
    /// took it for itself: an app shortcut, a keyword's, or the answer Settings listens for.
    Combo(polaris_core::keywords::Combo, bool),
    /// Settings → Keybindings (`keys_view.rs`).
    Keys(crate::keys_view::KeysMsg),
    /// Opens a thread and brings its row in the sidebar into sight.
    StepTo(String),
    /// The keys that lead to a thread together with its number are held, or no longer are.
    Leads(bool),
    /// They were for a while.
    LeadsStill(u64),
    /// Light, dark, or as the system has it: the next of the three.
    NextScheme,
    /// Copies the number of a pull request.
    CopyPull(u64),
    TuneStep(i32),
    TuneEnd(bool),
    Snap(crate::snapshots::SnapMsg),
    /// The project panel on the right (files, git, context, activity).
    Panel(crate::panel::PanelMsg),
    GoPulls,
    Palette(crate::palette::PaletteMsg),
    Viewer(crate::viewer::ViewerMsg),
    Diagram(crate::diagrams::DiagramMsg),
    Term(crate::terminals::TermMsg),
    Web(crate::browser_tab::WebMsg),
    /// Enter, where no field took it.
    Confirm,
    /// Swallows clicks on a card so they do not close its backdrop.
    Nothing,
    HideFirstSteps,
    HistoryLoaded(polaris_core::history::History),
    PickFolder(PathBuf),
    PickAll(bool),
    ImportFolders,
    SkillOpen(polaris_core::skills::Skill),
    SkillFilter(String),
    SkillSource(bool),
    OpenPopup(PopupKind),
    ClosePopup,
    Meter(crate::meters::MeterMsg),
    /// The Escape key: closes the topmost thing that is open over the window.
    Escape,
    ModelQuery(String),
    SetRail(Rail),
    PickModel(String),
    PickAccess(Access),
    ToggleFavorite(String),
    /// Right-click on a model of the picker.
    OpenModelMenu(String),
    CloseModelMenu,
    /// Opens the menu's field, with the nickname the model has.
    NicknameEdit,
    NicknameInput(String),
    NicknameSave,
    NicknameReset,
    /// An arrow key at the edge of the composer: a step through the thread's sent prompts.
    Recall(polaris_core::recall::Direction),
    /// A key nobody else took while a chat is open: focus the composer and type it there.
    TypeAhead(String),
    OpenSettings,
    CloseSettings,
    GoSection(Section),
    /// A setting found by the settings search: its name, and the page it is on.
    GoSetting(&'static str, Section),
    /// Folds "Legacy features" on the General page open or shut.
    ToggleLegacy,
    Scale(f32),
    Toggle(Flag),
    GitLoaded(String, Option<GitInfo>),
    ProvidersLoaded(ProviderInfo),
    WindowResized(iced::Size),
    Search(String),
    /// The settings sidebar's search field, and Enter in it (opens the first match).
    SettingsSearch(String),
    SettingsFound,
    OpenAdd,
    CloseAdd,
    NewPull(crate::new_pull::NewPullMsg),
    AddPick(Option<AddSource>),
    AddInput(String),
    AddDest(PathBuf),
    AddBrowse,
    AddBrowsed(Option<PathBuf>),
    AddSubmit,
    AddFinished(Result<PathBuf, String>),
    /// Several repositories in one project (`add_project.rs`).
    Many(crate::add_project::ManyMsg),
    ToggleWork(String, usize),
    ShowEarlier(String),
    /// Shows a thread's messages from this one on at least.
    ShowFrom(String, usize),
    /// The panel's Diff tab (`diff_tab.rs`).
    Diff(crate::diff_tab::DiffMsg),
    Combined(CombinedMsg),
    Storage(crate::storage::StorageMsg),
    Source(crate::source_control::SourceMsg),
    Diag(crate::diagnostics::DiagMsg),
    License(crate::licenses::LicenseMsg),
    /// Two threads side by side (`split.rs`).
    Split(crate::split::SplitMsg),
    Files(crate::file_tab::FilesMsg),
    /// What was not committed as a turn began, where its folder could not be recorded (`turn_files.rs`).
    TurnPicture(String, u64, crate::turn_files::Picture),
    /// The files a turn changed.
    TurnChanges(crate::turn_files::Changed),
    DragWindow,
    Minimize,
    ToggleMaximize,
    CloseWindow,
    /// The agents that had to be told of the end have left: the window goes.
    Closed,
    ResizeEdge(iced::window::Direction),
    GoWorkspace,
    /// The sidebar's Tools button: the tool used last.
    GoTools,
    /// A tool picked in the title bar's list.
    OpenTool(Page),
    GoSkills,
    NewDoc,
    OpenDoc(String),
    DocEditor(text_editor::Action),
    DocTitle(String),
    DeleteDoc(String),
    GoHome,
    GoImport,
    GoUsage,
    Import(Vec<polaris_core::import::Source>),
    ImportPick,
    ImportPicked(Option<PathBuf>),
    AntigravityLoaded(Result<Vec<polaris_core::usage::Window>, String>),
    OpenCodeLoaded(Result<polaris_core::quota::OpenCode, String>),
    CodexLimitsLoaded(Result<Vec<polaris_core::usage::Window>, String>),
    /// The usage limit cut a turn short: ask the agent to go on.
    Limit(crate::by_itself::LimitMsg),
    Imported(Result<polaris_core::import::Found, String>),
    /// Polaris was started again: come to the front, with this folder open.
    Asked(Option<PathBuf>),
    SetDefaultProvider(ProviderKind),
    TogglePathInput,
    OpenPath(PathBuf),
    /// Turns the bubblewrap sandbox on or off for a project.
    Isolate(String, bool),
    RefreshGit,
    PillAt(PopupKind, iced::Rectangle),
    RefreshUsage,
    UsageLoaded(Result<polaris_core::usage::Usage, String>),
    Shot(iced::window::Screenshot),
    FreshOpen,
    /// Show this agent of a thread (its tab).
    PickAgent(String),
    ToggleAddAgent,
    FreshClose,
    FreshStart(Fresh),
    PickFont,
    FontPicked(Option<PathBuf>),
    PickAttachments,
    /// Files chosen or dropped; they are copied into the attachment store.
    AttachPaths(Vec<PathBuf>),
    Attached(Vec<Result<polaris_core::attachment::Attachment, String>>),
    RemoveAttachment(usize),
    /// Starts a new chat that carries this one up to the end of the turn the message is in.
    ForkFrom(String, usize),
    /// Quotes a reply in the composer, to answer it.
    Reply(String, usize),
    DropQuote(usize),
    /// Text of the chat was selected (where the pointer let go), or that is over.
    Selected(Option<crate::select::Selected>),
    /// The moment after a selection in which another click may still follow has passed.
    CiteReady(u64),
    /// Quotes the selected text of a reply in the composer.
    Cite,
    /// The quotes in the composer and over sent messages (`citations.rs`).
    Quote(crate::citations::QuoteMsg),
    /// The messages of this thread were scrolled, or what stands over them was pressed (`feed.rs`).
    Feed(String, crate::feed::Scrolled),
    /// Comments on lines of a file or a diff (`remarks.rs`).
    Remark(crate::remarks::RemarkMsg),
    /// Copies the first, and says the second.
    CopySaying(String, &'static str),
    /// Sends the other way while a turn runs: steers where sending queues, queues where it steers.
    SendOther,
    /// Sends it and opens a new thread: the agent works while the next thing is written.
    SendAway,
    /// Sends one way, whatever the setting says (the scripted sends of a screenshot run).
    SendAs(polaris_core::queue::Mode),
    Queue(QueueMsg),
    Question(QuestionMsg),
    Plan(PlanMsg),
    /// The windows agents open while testing (`testwin.rs`).
    Tests(crate::testwin::TestMsg),
    /// Folds and unfolds the agent's list of steps over the composer.
    ToggleTasks,
    SetFollowUp(polaris_core::model::FollowUp),
    SetSendKey(polaris_core::model::SendKey),
    SetChatWidth(polaris_core::model::ChatWidth),
    SetHours(polaris_core::clock::Hours),
    SetResponseStreaming(polaris_core::streaming::Mode),
    /// Time to look at the replies being written (`streamed.rs`).
    Streaming,
    SetNotificationMode(polaris_core::notify::Mode),
    /// The window got or lost the keyboard.
    WindowFocus(bool),
    /// The notes in the window's corner (`notes.rs`).
    Note(crate::notes::NoteMsg),
    /// The system's notifications (`outside.rs`).
    Outside(crate::outside::OutsideMsg),
    /// "Edit from here": a thread goes back to before one of its prompts (`rewind.rs`).
    Rewind(crate::rewind::RewindMsg),
    Roblox(crate::roblox_view::RobloxMsg),
    Script(crate::scripts::ScriptMsg),
    /// Committing, pushing, pulling, and the branch's pull request.
    Ship(crate::shipping::ShipMsg),
    OpenIn(crate::open_in::OpenInMsg),
    /// The card of the files a turn changed.
    Changes(crate::changes::ChangesMsg),
    /// The menu of a file.
    File(crate::file_menu::FileMsg),
    /// The menu of a link to the web.
    WebLink(crate::web_links::WebLinkMsg),
    /// A file that a text names.
    Named(crate::named::NamedMsg),
    Lineage(crate::lineage::LineageMsg),
    /// Shows what a subagent did in the panel at the right: the thread it is of, and its id.
    OpenSubagent(String, String),
    /// Answers what a running agent asked: the thread, the request's id, the answer.
    Answer(String, String, polaris_core::provider::Decision),
    /// A file is being dragged over the window.
    DropHover(bool),
    /// Ctrl+V in the composer: files or an image on the clipboard attach, text pastes.
    Paste,
    /// Shift+Enter in the composer: a new line that keeps a "- " list going.
    NewLine,
    Pasted(Result<polaris_core::attachment::Pasted, String>),
    PasteText(Option<String>),
    ResetFont,
    SetFont(String),
    SetCodeFont(String),
    FontLoaded(Result<(), String>),
    FamiliesLoaded(Vec<String>),
    Tick,
}

/// How a new chat in the same project begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fresh {
    /// Nothing carried over.
    Blank,
    /// The agent studies the project and writes it down (like `/init`).
    Init,
    /// A compressed summary of the current chat goes along with the first prompt.
    Summary,
}

fn local_hour() -> u32 {
    ((now_secs() as i64 + polaris_core::platform::local_offset()).rem_euclid(86_400) / 3600) as u32
}

impl App {
    /// False only when we know the provider's CLI is not on this machine (a model list still loading is not locked).
    pub fn provider_available(&self, p: ProviderKind) -> bool {
        if p == ProviderKind::Acp {
            return !self.store.state.acp_agents.is_empty();
        }
        self.providers.is_empty() || self.providers.iter().any(|(k, f)| *k == p && f.is_some())
    }
}

/// How long the answers of the agents hold ([`App::look_for_agents`]).
const ASK_AGAIN: std::time::Duration = std::time::Duration::from_secs(60);

impl App {
    /// Finds out which agents there are, and what models they have.
    pub(crate) fn look_for_agents(&mut self) -> Task<Msg> {
        self.agents_asked = Instant::now();
        load_providers()
    }
}

fn load_providers() -> Task<Msg> {
    Task::perform(
        async {
            let mut out: ProviderInfo = vec![];
            for p in ProviderKind::ALL {
                let found = match provider::locate(p) {
                    Some(path) => {
                        let v = polaris_core::platform::acmd(&path).arg("--version").output().await;
                        let v = v.ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default();
                        Some((path, v))
                    }
                    None => None,
                };
                if let (ProviderKind::Antigravity, Some((path, _))) = (p, &found)
                    && !catalog::antigravity_models_known()
                {
                    // Which models the signed-in account offers (the only call that asks Google).
                    if let Ok(o) = polaris_core::platform::acmd(path).arg("models").stdin(std::process::Stdio::null()).output().await {
                        catalog::set_antigravity_models(&String::from_utf8_lossy(&o.stdout));
                    }
                }
                if let (ProviderKind::Claude, Some(_)) = (p, &found) {
                    // The catalog Claude Code last fetched, read from its cache on disk.
                    catalog::load_claude_models();
                }
                if let (ProviderKind::OpenCode, Some((path, version))) = (p, &found) {
                    // OpenCode knows which models this machine can use.
                    if let Ok(o) = polaris_core::platform::acmd(path).arg("models").stdin(std::process::Stdio::null()).output().await {
                        catalog::set_opencode_models(&String::from_utf8_lossy(&o.stdout));
                    }
                    provider::opencode::refresh_variants(path, version).await;
                }
                if let (ProviderKind::Codex, Some((path, _))) = (p, &found)
                    && !catalog::codex_models_known()
                {
                    // The signed-in account's own list, from its app-server.
                    if let Ok(Ok((list, default, efforts))) = tokio::time::timeout(std::time::Duration::from_secs(20), provider::codex::fetch_models(path)).await {
                        catalog::set_codex_models(&list, default.as_deref(), efforts);
                    }
                }
                if let Some((path, _)) = &found
                    && !catalog::listed_known(p)
                {
                    let asked = async {
                        match p {
                            ProviderKind::Cursor => provider::cursor::fetch_models(path).await,
                            ProviderKind::Grok => provider::grok::fetch_models(path).await,
                            ProviderKind::Pi => provider::pi::fetch_models(path).await,
                            _ => Ok(vec![]),
                        }
                    };
                    if let Ok(Ok(list)) = tokio::time::timeout(std::time::Duration::from_secs(20), asked).await {
                        catalog::set_listed(p, &list);
                    }
                }
                out.push((p, found));
            }
            out
        },
        Msg::ProvidersLoaded,
    )
}

/// Native file dialog for a font, through whatever the desktop provides.
async fn pick_font() -> Option<PathBuf> {
    polaris_core::platform::pick(Pick::File, "Choose a font", &["ttf", "otf"]).await.into_iter().next()
}

/// Native multi-file dialog.
async fn pick_files() -> Vec<PathBuf> {
    polaris_core::platform::pick(Pick::Files, "Attach files", &[]).await
}

/// Native folder dialog.
async fn pick_folder() -> Option<PathBuf> {
    polaris_core::platform::pick(Pick::Folder, "Choose a folder", &[]).await.into_iter().next()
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
    /// Empty threads turned into computer threads, and the project each came from.
    pub computer_from: HashMap<String, String>,
    pub drop_hover: bool,
    /// The thread beside the one with the focus (`split.rs`), and the one that is dragged.
    pub(crate) beside: Option<crate::split::Beside>,
    pub(crate) dragged: Option<String>,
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
    /// The page with the shortcuts (`keys_view.rs`).
    pub(crate) keys: crate::keys_view::KeysPage,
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
    pub active_doc: Option<String>,
    pub doc_editor: text_editor::Content,
    pub skills: Vec<polaris_core::skills::Skill>,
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
    closing: bool,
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
    pub reading: Option<crate::skills_view::Reading>,
    pub skill_filter: String,
    pub skill_source: bool,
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
    pub presence: polaris_core::discord::Presence,
    pub started_at: u64,
    ticks: u64,
}

impl App {
    #[cfg(test)]
    pub(crate) fn new() -> (Self, Task<Msg>) {
        Self::with(Store::open_default())
    }

    /// The app with what was saved, or without it when that cannot be read.
    fn with(opened: anyhow::Result<Store>) -> (Self, Task<Msg>) {
        let (store, unread) = match opened {
            Ok(s) => (s, None),
            Err(e) => (Store::open(std::env::temp_dir().join("polaris-rust-state.json")).expect("temp state"), Some(e)),
        };
        // A run that was cut off by quitting did not finish.
        let mut store = store;
        for task in store.state.tasks.iter_mut().filter(|t| t.last_status == polaris_core::schedule::RunStatus::Running) {
            task.last_status = polaris_core::schedule::RunStatus::Failed;
            task.last_error = Some("Polaris closed during the run.".into());
        }
        let dark = match std::env::var("POLARIS_THEME").ok().as_deref() {
            Some("light") => false,
            Some("dark") => true,
            _ => store.state.settings.dark,
        };
        let default_provider = store.state.settings.default_provider;
        let window = opening_size_now(&store.state.layout);
        let client_id = if store.state.settings.discord_client_id.trim().is_empty() {
            polaris_core::discord::DEFAULT_CLIENT_ID.to_owned()
        } else {
            store.state.settings.discord_client_id.trim().to_owned()
        };
        let mut app = Self {
            companion: Default::default(),
            store,
            dark,
            active_thread: None,
            provider: default_provider,
            path_input: String::new(),
            show_hidden: false,
            editor: text_editor::Content::new(),
            attachments: vec![],
            attachments_of: HashMap::new(),
            opened_drafts: vec![],
            typed_went: false,
            composer_folded: None,
            away: vec![],
            quotes: vec![],
            comment: None,
            remarks: vec![],
            cite: None,
            cite_n: 0,
            queue_open: true,
            queue_edit: None,
            asks: HashMap::new(),
            answer_tx: HashMap::new(),
            steer_tx: HashMap::new(),
            answered: HashSet::new(),
            questions: HashMap::new(),
            questions_aside: HashMap::new(),
            plan_menu: None,
            plan_save: None,
            plan_md: HashMap::new(),
            todos: HashMap::new(),
            tests: HashMap::new(),
            tasks_open: None,
            allowed: HashMap::new(),
            sub_open: None,
            sub_md: Vec::new(),
            quotes_of: HashMap::new(),
            save_soon: false,
            computer_from: HashMap::new(),
            drop_hover: false,
            beside: None,
            dragged: None,
            landing: None,
            picked_up: Point::ORIGIN,
            chosen: Default::default(),
            scene: 0,
            menu: None,
            thread_menu: None,
            names: Default::default(),
            undos: Default::default(),
            draft: None,
            prs: Default::default(),
            panel: Default::default(),
            updater: Default::default(),
            looks: Default::default(),
            setup: Default::default(),
            conn: Default::default(),
            link: Default::default(),
            acp: Default::default(),
            frog_preview: polaris_frog::State::Idle,
            frog_probed: false,
            palette: None,
            viewer: None,
            history: None,
            history_loading: false,
            usage_tab: crate::pages::UsageTab::Limits,
            usage_days: 30,
            usage_by_day: false,
            blocks: Default::default(),
            mention: None,
            mention_shut: None,
            known_commands: Default::default(),
            untold_turns: HashSet::new(),
            by_itself: Default::default(),
            composer_at: None,
            stash_menu: None,
            stash_pulse: None,
            import_tab: crate::pages::ImportTab::Sessions,
            folders: None,
            picked: HashSet::new(),
            reading: None,
            skill_filter: String::new(),
            skill_source: false,
            hover_thread: None,
            hover_shelf: false,
            show_settled: false,
            show_snoozed: false,
            nav: Default::default(),
            sidebar_closed: false,
            hide_working: false,
            filter_open: false,
            project_filter: None,
            system_dark: true,
            utc_offset: polaris_core::settle::local_offset(),
            cursor: Point::ORIGIN,
            // Until the window tells of its size: the system need not, if it is what was asked for.
            window,
            page: Page::Dashboard,
            add: None,
            new_pull: None,
            popup: None,
            model_query: String::new(),
            model_menu: None,
            recall: None,
            keywords: Default::default(),
            keys: Default::default(),
            row_sought: Default::default(),
            leads: Default::default(),
            notes: Default::default(),
            outside: Default::default(),
            rewind: None,
            roblox: None,
            roblox_runs: 0,
            scripts: Default::default(),
            ship: Default::default(),
            open_in: Default::default(),
            focused: true,
            rail: Rail::Of(ProviderKind::Claude),
            copied: None,
            copies: 0,
            frost: Frost::None,
            expanded: HashSet::new(),
            changed_folders: HashMap::new(),
            file_menu: None,
            link_menu: None,
            lineage: Default::default(),
            last_save: Instant::now(),
            limits: HashMap::new(),
            diffs: Default::default(),
            storage: Default::default(),
            source: Default::default(),
            diagnostics: Default::default(),
            licenses: Default::default(),
            combined: Default::default(),
            files: Default::default(),
            terms: Default::default(),
            web: Default::default(),
            snapshots: HashMap::new(),
            ending: HashSet::new(),
            active_doc: None,
            doc_editor: text_editor::Content::new(),
            skills: vec![],
            hour: local_hour(),
            search: String::new(),
            settings_search: String::new(),
            settings_seek: (0, None),
            legacy_open: false,
            last_tool: Page::Skills,
            path_open: false,
            import_armed: false,
            wipe_keep: true,
            wipe_armed: false,
            git: HashMap::new(),
            providers: vec![],
            agents_asked: Instant::now(),
            bwrap: polaris_core::sandbox::bwrap_available(),
            started: HashMap::new(),
            running: HashMap::new(),
            resting: HashMap::new(),
            work: HashMap::new(),
            closing: false,
            turns: Default::default(),
            md: HashMap::new(),
            streams: Default::default(),
            pill_at: HashMap::new(),
            usage: None,
            usage_error: None,
            usage_loading: false,
            antigravity: None,
            opencode: None,
            codex_limits: None,
            quota_pending: 0,
            quota_at: 0,
            meter_moves: 0,
            full_history: HashMap::new(),
            sources: vec![],
            importing: false,
            fresh_open: false,
            crew_tab: HashMap::new(),
            gone: HashMap::new(),
            adding_agent: false,
            font_families: vec![],
            live: HashMap::new(),
            reported_model: HashMap::new(),
            quota_low: Default::default(),
            shared_turns: HashSet::new(),
            presence: polaris_core::discord::Presence::start(&client_id),
            started_at: now_secs(),
            ticks: 0,
        };
        app.refresh_matugen();
        app.refresh_keyword_offers();
        // Tests say times one way on every computer.
        if cfg!(not(test)) {
            app.settings().hours.set();
        }
        crate::uifont::set(ui_family(app.settings()).as_deref());
        crate::uifont::set_code(app.settings().code_font_family.as_deref());
        // Before the first glyph is drawn: the glyph cache keeps whatever it rasterized first.
        cosmic_text::set_smoothing(app.settings().font_smoothing);
        let layout = app.store.state.layout.clone();
        app.restore_layout(&layout);
        app.sync_acp_models();
        if let Some(e) = unread {
            app.warn_for_good("Could not read the saved state", format!("Polaris started empty and leaves the file as it is. {}. {e:#}", e.root_cause()));
        }
        if crate::driver::failed() {
            app.warn_for_good("The graphics driver failed", "Polaris started again without it. It draws on the processor now, which has more to do. Restart Polaris to try the driver again.");
        }
        if let Some(what) = app.store.left_out() {
            app.warn_for_good("Some of what is saved is left out", format!("This version cannot read it: {what}. It stays in the file for the newer Polaris that wrote it."));
        }
        // `polaris /path/to/repo` opens that folder as a project.
        if let Some(id) = std::env::args().nth(1).and_then(|arg| app.thread_in(&PathBuf::from(arg))) {
            app.page = Page::Chat;
            app.active_thread = Some(id);
        }
        match std::env::var("POLARIS_SHOT_PAGE").as_deref() {
            Ok("chat") => app.page = Page::Chat,
            // A thread with nothing in it yet.
            Ok("draft") => {
                app.page = Page::Chat;
                app.active_thread = app.store.state.threads.iter().find(|t| t.messages.is_empty()).map(|t| t.id.clone()).or(app.active_thread.take());
            }
            // The right panel: its list of surfaces, or one of them ("files", "git", ...).
            Ok(page @ ("panel" | "files" | "git" | "agents" | "context" | "activity")) => {
                app.page = Page::Chat;
                app.store.state.settings.show_right_panel = true;
                if let Some(s) = crate::panel::Surface::from_key(page) {
                    app.panel.tabs = vec![crate::panel::Surface::Files, crate::panel::Surface::Git];
                    if !app.panel.tabs.contains(&s) {
                        app.panel.tabs.push(s);
                    }
                    app.panel.active = Some(s);
                }
            }
            Ok("dashboard") => app.page = Page::Dashboard,
            Ok("combined") => drop(app.combined_update(CombinedMsg::Open(None))),
            Ok("workspace") => app.page = Page::Workspace,
            Ok("keybindings") => app.page = Page::Settings(Section::Keybindings),
            Ok("integrations") => app.page = Page::Settings(Section::Integrations),
            Ok("storage") => app.page = Page::Settings(Section::Storage),
            Ok("archive") => app.page = Page::Settings(Section::Archive),
            Ok("updates") => app.page = Page::Settings(Section::Updates),
            Ok("source") => app.page = Page::Settings(Section::SourceControl),
            Ok("diagnostics") => app.page = Page::Settings(Section::Diagnostics),
            Ok("licenses") => app.page = Page::Settings(Section::Licenses),
            Ok("acp") => app.page = Page::Settings(Section::AcpAgents),
            Ok("project") => app.page = Page::Settings(Section::Project),
            Ok("filter") => {
                app.page = Page::Chat;
                app.filter_open = true;
            }
            Ok("projmenu") => {
                app.page = Page::Chat;
                app.menu = app.store.state.projects.first().map(|p| ProjectMenu { project_id: p.id.clone(), at: Point::new(60.0, 120.0), mode: Menu::Main });
            }
            Ok("add") => {
                app.page = Page::Chat;
                app.path_open = true;
            }
            Ok("diff") => {
                app.page = Page::Chat;
                app.store.state.settings.show_right_panel = true;
                app.panel.open(crate::panel::Surface::Diff);
            }
            Ok("usage") => app.page = Page::Usage,
            Ok("appearance") => app.page = Page::Settings(Section::Appearance),
            Ok("general") => app.page = Page::Settings(Section::General),
            Ok("tools") => {
                app.page = Page::Usage;
                app.popup = Some(Popup { kind: PopupKind::Tools, hover: false });
                app.pill_at.insert(PopupKind::Tools, iced::Rectangle::new(Point::new(326.0, 6.0), iced::Size::new(80.0, 28.0)));
            }
            Ok("setsearch") => {
                app.page = Page::Settings(Section::General);
                app.settings_search = "font".into();
            }
            Ok("menu") => {
                // The oldest thread settled, the newest with its snooze menu open.
                if let Some(old) = app.store.state.threads.iter_mut().min_by_key(|t| t.updated_at) {
                    old.settled = Some(true);
                }
                app.show_settled = true;
                app.thread_menu = app.store.state.threads.iter().max_by_key(|t| t.updated_at).map(|t| ThreadMenu::new(t.id.clone(), Point::new(140.0, 120.0), MenuPage::Snooze));
                app.page = Page::Chat;
            }
            Ok(page @ ("cost" | "tokens")) => {
                app.page = Page::Usage;
                app.usage_tab = if page == "cost" { crate::pages::UsageTab::Cost } else { crate::pages::UsageTab::Tokens };
            }
            Ok("tasks") => {
                if let Some(p) = app.store.state.projects.first() {
                    let task = |title: &str, schedule| polaris_core::schedule::Task {
                        id: new_id("task"), title: title.into(), prompt: "Summarize what changed.".into(), enabled: true, schedule,
                        project_id: p.id.clone(), provider: ProviderKind::Claude, model: None, access: Access::Auto, same_thread: false,
                        thread_id: None, next_run_at: Some(now_secs() + 5000), last_run_at: None, last_status: Default::default(), last_error: None, run_count: 0,
                    };
                    app.store.state.tasks = vec![
                        task("Morning summary", polaris_core::schedule::Schedule::FixedTime { minutes: 540, weekdays: vec![1, 2, 3, 4, 5] }),
                        task("Check the build", polaris_core::schedule::Schedule::Interval { every_secs: 7200 }),
                    ];
                }
                app.page = Page::Settings(Section::ScheduledTasks);
            }
            Ok("taskform") => {
                app.page = Page::Settings(Section::ScheduledTasks);
                let _ = app.task_update(crate::tasks::TaskMsg::New);
            }
            Ok("pulls" | "prdiff") => {
                app.page = Page::PullRequests;
            }
            Ok("palette") => {
                app.palette = Some(Default::default());
            }
            Ok("newthread") => app.palette = Some(crate::palette::Palette { view: crate::palette::View::NewThreadIn, ..Default::default() }),
            Ok("custom") => {
                app.page = Page::Settings(Section::Appearance);
                let _ = app.look_update(crate::looks::LookMsg::Customize);
            }
            Ok("snapshots") => {
                app.store.state.settings.snapshots = true;
                app.page = Page::Settings(Section::SnapShots);
            }
            Ok("connections") => app.page = Page::Settings(Section::Connections),
            Ok("providers") => app.page = Page::Settings(Section::Providers),
            Ok("providersask") => {
                app.page = Page::Settings(Section::Providers);
                let ask = crate::providers_view::SetupMsg::Ask(polaris_core::model::ProviderKind::Claude, polaris_core::setup::Action::Install);
                let _ = app.setup_update(ask);
            }
            Ok("skills") => {
                app.page = Page::Skills;
                app.load_skills();
            }
            Ok("import") => {
                app.page = Page::Import;
                app.sources = polaris_core::import::discover();
                app.folders = Some(polaris_core::import::scan_sessions());
            }
            _ => {}
        }
        if app.active_thread.is_none()
            && app.store.state.settings.open_last_thread
            && let Some(split) = &layout.split
        {
            app.split_restore(split);
        }
        if app.active_thread.is_none() && app.store.state.settings.open_last_thread {
            app.active_thread = app
                .store
                .state
                .threads
                .iter()
                .filter(|t| app.in_a_list(t) && (!app.unsent(t) || app.draft_says(t).is_some()))
                .max_by_key(|t| t.updated_at)
                .map(|t| t.id.clone());
        }
        app.drop_empty_threads();
        let all_git = Task::batch([app.git_all(), app.refresh_git()]);
        let first_run = app.store.state.projects.is_empty() && polaris_core::import::default_db().exists();
        let import = if first_run {
            let found = polaris_core::import::discover().into_iter().filter(|s| s.path == polaris_core::import::default_db()).collect();
            vec![app.import_task(found)]
        } else {
            vec![]
        };
        if let Some(id) = app.active_thread.clone() {
            app.markdown_for(&id);
        }
        // Messages still queued from the last run wait for "Resume": no turn runs now.
        if polaris_core::queue::hold_all(&mut app.store.state.threads) {
            app.save_soon = true;
        }
        // A turn that ran then is over, too. With a setting for that on it goes on in a moment.
        app.save_soon |= app.store.state.threads.iter().any(|t| t.at_work);
        app.by_itself = crate::by_itself::ByItself::new(&mut app.store.state.threads);
        // Nor does a subagent: one the last run left at work is over.
        if polaris_core::subagent::stop_all(&mut app.store.state.threads) {
            app.save_soon = true;
        }
        let custom = app.settings().custom_font.as_ref().and_then(polaris_core::font::load).map(|b| iced::font::load(b).map(|r| Msg::FontLoaded(r.map_err(|e| format!("{e:?}")))));
        let open = app.load_pulls(Default::default(), Default::default());
        let signed = match app.page {
            Page::Settings(Section::Providers) => app.setup_update(crate::providers_view::SetupMsg::Check),
            Page::Settings(Section::SourceControl) => app.source_update(crate::source_control::SourceMsg::Look),
            Page::Settings(Section::Diagnostics) => app.diag_update(crate::diagnostics::DiagMsg::Look),
            _ => Task::none(),
        };
        let usage = Task::batch([app.fetch_usage(), app.fetch_quota(false), app.load_history(), open, signed, app.load_backdrop()]);
        // What a question had put by is the draft again: the answer to it was never given, or
        // the question still waits, and puts it by anew.
        for t in app.store.state.threads.iter_mut().filter(|t| !t.put_by.is_empty()) {
            t.draft = polaris_core::questions::carry(&std::mem::take(&mut t.put_by), &t.draft);
        }
        if let Some(t) = app.active_thread.as_deref().and_then(|id| app.thread(id)) {
            app.editor = text_editor::Content::with_text(&t.draft);
        }
        for id in app.store.state.threads.iter().filter(|t| !t.open_questions.is_empty()).map(|t| t.id.clone()).collect::<Vec<_>>() {
            app.reopen_questions(&id);
            app.notes.asked_before(&id);
        }
        app.sync_presence();
        // What the system made of the size asked for (a smaller screen, tiled windows).
        let size = iced::window::latest().and_then(iced::window::size).map(Msg::WindowResized);
        let probe = Task::perform(async { tokio::time::sleep(std::time::Duration::from_millis(2500)).await }, |_| Msg::FrogProbe);
        let scale = iced::window::latest().and_then(iced::window::scale_factor).map(|s| { crate::bot::set_scale(s); Msg::Nothing });
        let boot = Task::batch([all_git, scale, size, probe, load_providers(), crate::open_in::look(), usage, iced::system::theme().map(Msg::SystemTheme), started_again()].into_iter().chain(custom).chain(import).chain(crate::shot::boot()));
        let boot = Task::batch([boot, app.link_boot()]);
        app.bind_keys();
        app.split_words();
        app.drafts_opened(&[]);
        app.sight().iter().for_each(|id| app.mark_read(id));
        app.note_place();
        (app, boot)
    }

    /// The smallest percent left for the open thread's model (`None` while unknown or without limits).
    pub fn usage_left(&self) -> Option<f32> {
        let t = self.thread(self.active_thread.as_deref()?)?;
        self.usage_left_for(t.provider, t.model.as_deref())
    }

    pub fn usage_left_for(&self, p: ProviderKind, model: Option<&str>) -> Option<f32> {
        self.limits_for(p, model).iter().map(|w| 100.0 - w.used).reduce(f32::min)
    }

    /// The limits a model runs into: Claude's session and weekly (and the Opus or Sonnet weekly only
    /// for that model), Codex's, and OpenCode Go's for Go models. OpenCode's free models have none.
    pub fn limits_for(&self, p: ProviderKind, model: Option<&str>) -> Vec<&polaris_core::usage::Window> {
        let model = model.unwrap_or(catalog::default_model(p).id).to_ascii_lowercase();
        match p {
            ProviderKind::Claude => self.usage.iter().flat_map(|u| &u.windows).filter(|w| limit_applies(&w.label, &model)).collect(),
            ProviderKind::Codex => self.codex_limits.iter().flatten().flatten().collect(),
            ProviderKind::OpenCode if model.starts_with("opencode-go/") => self.opencode.iter().flatten().flat_map(|o| &o.go).collect(),
            ProviderKind::OpenCode => vec![],
            ProviderKind::Antigravity => self.antigravity.iter().flatten().flatten().collect(),
            // These CLIs do not report their limits.
            ProviderKind::Cursor | ProviderKind::Grok | ProviderKind::Pi | ProviderKind::Acp => vec![],
        }
    }

    /// A thread ran out of usage: its limit is at 0 %, or its last turn ended on a limit error.
    pub fn out_of_usage(&self, t: &Thread) -> bool {
        self.ran_dry(t) || self.usage_left_for(t.provider, t.model.as_deref()).is_some_and(|l| l <= 0.0)
    }

    pub fn fetch_usage(&mut self) -> Task<Msg> {
        if self.usage_loading {
            return Task::none();
        }
        self.usage_loading = true;
        Task::perform(async { polaris_core::usage::fetch().await.map_err(|e| format!("{e:#}")) }, Msg::UsageLoaded)
    }

    /// Antigravity and OpenCode, unless read within the last minute (or `force`).
    pub fn fetch_quota(&mut self, force: bool) -> Task<Msg> {
        if self.quota_pending > 0 || (!force && now_secs().saturating_sub(self.quota_at) < 60) {
            return Task::none();
        }
        self.quota_pending = 3;
        self.quota_at = now_secs();
        Task::batch([
            Task::perform(async { polaris_core::quota::antigravity().await.map_err(|e| format!("{e:#}")) }, Msg::AntigravityLoaded),
            Task::perform(async { polaris_core::quota::opencode().await.map_err(|e| format!("{e:#}")) }, Msg::OpenCodeLoaded),
            Task::perform(async { polaris_core::quota::codex().await.map_err(|e| format!("{e:#}")) }, Msg::CodexLimitsLoaded),
        ])
    }

    /// Reads every project's branch and changes again.
    pub fn git_all(&self) -> Task<Msg> {
        Task::batch(self.store.state.projects.iter().map(|p| {
            let (id, dir) = (p.id.clone(), self.checkout_path(p).clone());
            Task::perform(
                async move { tokio::task::spawn_blocking(move || polaris_core::git::info(&dir)).await.ok().flatten() },
                move |g| Msg::GitLoaded(id.clone(), g),
            )
        }))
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

    fn import_task(&mut self, sources: Vec<polaris_core::import::Source>) -> Task<Msg> {
        self.importing = true;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || polaris_core::import::gather(&sources).map_err(|e| format!("{e:#}")))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()))
            },
            Msg::Imported,
        )
    }

    pub(crate) fn refresh_git(&self) -> Task<Msg> {
        let Some(t) = self.active_thread.as_deref().and_then(|id| self.thread(id)) else { return Task::none() };
        let Some(p) = self.project(&t.project_id) else { return Task::none() };
        let (id, dir) = (p.id.clone(), self.checkout_path(p).clone());
        let offers = if p.remote.is_none() { crate::scripts::look(id.clone(), dir.clone()) } else { Task::none() };
        Task::batch([
            offers,
            Task::perform(
                async move { tokio::task::spawn_blocking(move || polaris_core::git::info(&dir)).await.ok().flatten() },
                move |g| Msg::GitLoaded(id.clone(), g),
            ),
            self.panel_load(p),
        ])
    }

    pub fn tokens(&self) -> Tokens {
        let settings = &self.store.state.settings;
        let dark = if settings.follow_system { self.system_dark } else { self.dark };
        let mut t = self.theme_tokens(&settings.theme, dark);
        t.scale = self.store.state.settings.text_scale;
        if settings.ice { t.icy() } else { t }
    }

    pub fn project(&self, id: &str) -> Option<&Project> {
        self.store.state.projects.iter().find(|p| p.id == id)
    }

    pub fn thread(&self, id: &str) -> Option<&Thread> {
        self.store.state.threads.iter().find(|t| t.id == id)
    }

    /// The latest thread of the project in a folder. Both are made when they are not there yet.
    fn thread_in(&mut self, dir: &Path) -> Option<String> {
        let id = self.store.add_project(dir).ok()?;
        self.latest_thread_of(&id).or_else(|| self.fresh_thread(&id, None).ok())
    }

    pub fn latest_thread_of(&self, project_id: &str) -> Option<String> {
        self.store
            .state
            .threads
            .iter()
            .filter(|t| t.project_id == project_id && self.in_a_list(t) && !self.unsent(t))
            .max_by_key(|t| t.updated_at)
            .map(|t| t.id.clone())
    }

    /// What a keyboard shortcut does with what is in view; nothing where it does not apply.
    fn shortcut(&self, action: crate::keys::Action) -> Option<Msg> {
        use crate::keys::Action as A;
        let chat = self.page == Page::Chat;
        let thread = self.active_thread.clone().filter(|_| chat);
        let project = self.active_project_id();
        let popup = |kind: PopupKind| chat.then(|| if self.popup.as_ref().is_some_and(|p| p.kind == kind) { Msg::ClosePopup } else { Msg::OpenPopup(kind) });
        match action {
            A::Sidebar => Some(Msg::ToggleSidebar),
            A::Back => Some(Msg::NavBack),
            A::Forward => Some(Msg::NavForward),
            A::ThreadAbove => self.thread_beside(-1).filter(|_| !self.covered()).map(Msg::StepTo),
            A::ThreadBelow => self.thread_beside(1).filter(|_| !self.covered()).map(Msg::StepTo),
            A::ReviewNext => Some(Msg::ReviewNext),
            A::Palette => Some(Msg::Palette(crate::palette::PaletteMsg::Toggle)),
            A::GoToFile => Some(Msg::Palette(crate::palette::PaletteMsg::Find(crate::palette::View::Files))),
            A::FindText => Some(Msg::Palette(crate::palette::PaletteMsg::Find(crate::palette::View::Text))),
            A::Usage => Some(Msg::GoUsage),
            A::OtherSide => self.beside_lead().map(|_| Msg::Split(crate::split::SplitMsg::Other)),
            A::NewThread => Some(self.new_thread_msg(false)),
            A::NewThreadHere => Some(self.new_thread_msg(true)),
            A::NewComputerThread => Some(Msg::NewComputerThread),
            A::OpenIn => project.map(|id| Msg::OpenIn(crate::open_in::OpenInMsg::Favorite(id))),
            A::Terminal => thread.map(|_| Msg::Term(TermMsg::Flip)),
            A::Browser => thread.map(|_| Msg::Web(WebMsg::Flip)),
            A::RightPanel => chat.then_some(Msg::Toggle(Flag::RightPanel)),
            // Closes the tab in view, as in the Electron app; with none open the key is left alone.
            A::CloseRightPanel => self.panel.active.filter(|_| chat && self.settings().show_right_panel).map(|s| Msg::Panel(crate::panel::PanelMsg::Close(s))),
            A::Diff => thread.map(|_| Msg::Diff(crate::diff_tab::DiffMsg::Flip)),
            A::ModelPicker => popup(PopupKind::Model),
            A::Effort => popup(PopupKind::Tune),
            A::Access => popup(PopupKind::Access),
            // The two under a new thread's composer (`context_strip`).
            A::Checkout | A::Branch => {
                let project = self.thread(thread.as_deref()?).filter(|t| t.messages.is_empty()).and_then(|t| self.project(&t.project_id)).filter(|p| !p.computer)?;
                let branch = action == A::Branch;
                popup(if branch { PopupKind::Branch } else { PopupKind::Checkout }).filter(|_| !branch || self.git.get(&project.id).is_some_and(|git| git.branch.is_some()))
            }
            A::Pin => {
                let lead = self.thread(self.store.state.lead_of(thread.as_deref()?)).filter(|t| self.listed(t) && !self.unsent(t))?;
                Some(Msg::ThreadMenu(crate::thread_menu::MenuMsg::Pin(lead.id.clone(), !self.store.state.is_pinned(&lead.id))))
            }
            A::CopyPull => self.pull_in_sight().map(Msg::CopyPull),
            A::Appearance => Some(Msg::NextScheme),
            A::Themes => Some(Msg::Palette(crate::palette::PaletteMsg::List(crate::palette::View::Themes))),
            A::CopyThread => self.reference(self.thread(thread.as_deref()?)?).map(|(_, words, said)| Msg::CopySaying(words, said)),
            A::SendAway => thread.filter(|_| !self.covered()).map(|_| Msg::SendAway),
            // Only the open picker hears these: elsewhere they are the text field's.
            A::RailUp | A::RailDown => self.popup.as_ref().filter(|p| p.kind == PopupKind::Model).map(|_| Msg::SetRail(self.rail_beside(if action == A::RailUp { -1 } else { 1 }))),
            A::Settle => {
                let lead = self.store.state.lead_of(thread.as_deref()?).to_owned();
                let settled = self.thread(&lead).is_some_and(|t| self.place(t, now_secs()) == polaris_core::settle::Place::Settled);
                Some(Msg::Settle(lead, !settled))
            }
            A::Stash => chat.then_some(Msg::Stash(crate::stash::StashMsg::Key)),
            A::SteerQueued => self.thread(thread.as_deref()?).filter(|t| !self.covered() && self.steers_next(t)).map(|_| Msg::Queue(QueueMsg::Steer(0))),
            A::EditQueued => self.thread(thread.as_deref()?).filter(|t| self.edits_last(t)).map(|t| Msg::Queue(QueueMsg::Edit(t.queued.len() - 1))),
            // Models while they are listed, else threads.
            A::Nth(n) if self.popup.as_ref().is_some_and(|p| p.kind == PopupKind::Model) => self.nth_model(n).map(|id| Msg::PickModel(id.to_owned())),
            A::Nth(n) => self.thread_rows().get(n).filter(|_| !self.covered()).map(|th| Msg::StepTo(th.id.clone())),
        }
    }

    /// The thread's first queued message can be sent now, as a steer of its turn.
    pub fn steers_next(&self, thread: &Thread) -> bool {
        self.running.contains_key(&thread.id) && !thread.queued.is_empty() && !self.queue_edit.as_ref().is_some_and(|e| e.thread_id == thread.id && e.index == 0)
    }

    /// The thread's last queued message can be taken into the composer.
    pub fn edits_last(&self, thread: &Thread) -> bool {
        !thread.queued.is_empty() && self.queue_edit.is_none()
    }

    fn subscription(&self) -> Subscription<Msg> {
        Subscription::batch([
            // Shortcuts and the palette's keys work wherever focus is.
            event::listen_with(hear_keys),
            event::listen_with(hear_rest),
            iced::time::every(std::time::Duration::from_secs(5)).map(|_| Msg::Tick),
            self.notes.beats(),
            // Only while a reply is being written.
            if self.streams.any() { iced::time::every(crate::streamed::LOOK).map(|_| Msg::Streaming) } else { Subscription::none() },
            if self.settings().snapshots {
                iced::time::every(std::time::Duration::from_secs(1)).map(|_| Msg::Snap(crate::snapshots::SnapMsg::Poll))
            } else {
                Subscription::none()
            },
            // The clock of a worktree that is being set up, and of a commit, push or pull.
            if self.scripts.at_work() || self.ship.at_work() { iced::time::every(std::time::Duration::from_secs(1)).map(|_| Msg::Nothing) } else { Subscription::none() },
            iced::window::resize_events().map(|(_, size)| Msg::WindowResized(size)),
            // Alt+F4, the taskbar, the session ending: the same way out as the window's own button.
            iced::window::close_requests().map(|_| Msg::CloseWindow),
            iced::system::theme_changes().map(Msg::SystemTheme),
        ])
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

    /// Whether a pop-up takes the keys: not one that is there only while the pointer rests on
    /// what opened it.
    pub fn popup_held(&self) -> bool {
        self.popup.as_ref().is_some_and(|p| !p.hover)
    }

    /// A dialog (new chat, add project, new pull request, palette, saving a plan, going back to
    /// before a prompt) is open.
    pub fn modal_open(&self) -> bool {
        self.fresh_open || self.add.is_some() || self.new_pull.is_some() || self.palette.is_some() || self.plan_save.is_some() || self.rewind.is_some() || self.terms.asked.is_some() || self.roblox.is_some() || self.scripts.editing.is_some() || self.ship.dialog.is_some()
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
        if matches!(msg, Msg::CursorMoved(_) | Msg::Editor(_) | Msg::DocEditor(_) | Msg::Send | Msg::SendOther | Msg::SendAway | Msg::Combo(..)) {
            self.companion.control(crate::companion::Control::Activity);
            self.link.notices.touch();
        }
        let was = self.modal_open();
        let wrote = matches!(&msg, Msg::Editor(action) if !matches!(action, text_editor::Action::Scroll { .. }));
        let stepping = matches!(msg, Msg::NavBack | Msg::NavForward | Msg::Shortcut(crate::keys::Action::Back | crate::keys::Action::Forward));
        let (page_before, thread_before, text_before) = (self.page, self.active_thread.clone(), self.editor.text());
        let sight_before = self.sight();
        let task = self.update_inner(msg);
        let task = Task::batch([task, self.split_sync(thread_before.as_deref())]);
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
        let moved_on = self.page != page_before || self.active_thread != thread_before || self.editor.text() != text_before;
        self.swap_draft(thread_before, text_before);
        self.fold_sync(wrote || moved_on);
        self.split_words();
        self.drafts_opened(&sight_before);
        self.hover_sync();
        if retyped {
            self.question_typed();
        }
        self.quota_low.step(self.usage_left(), Instant::now());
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

    /// Whether a layer is open over the window.
    fn layer_open(&self, layer: Layer) -> bool {
        match layer {
            Layer::Drag => self.dragged.is_some(),
            Layer::KeywordListen => self.keywords.listening.is_some() || self.keys.listening.is_some(),
            Layer::Palette => self.palette.is_some(),
            Layer::Viewer => self.viewer.is_some(),
            Layer::Fresh => self.fresh_open,
            Layer::ModelMenu => self.open_model_menu().is_some(),
            Layer::Popup => self.popup.is_some(),
            Layer::PlanSave => self.plan_save.is_some(),
            Layer::Rewind => self.rewind.is_some(),
            Layer::TermClose => self.terms.asked.is_some(),
            Layer::Roblox => self.roblox.is_some(),
            Layer::ScriptListen => self.scripts.listening(),
            Layer::Script => self.scripts.editing.is_some(),
            Layer::Ship => self.ship.dialog.is_some(),
            Layer::NewPull => self.new_pull.is_some(),
            Layer::Add => self.add.is_some(),
            Layer::PlanMenu => self.plan_menu.is_some(),
            Layer::Filter => self.filter_open,
            // A thread's menu or that of a tab of the panel: a click beside one closes it, so never both.
            Layer::ThreadMenu => self.thread_menu.is_some() || self.panel.tab_menu.is_some(),
            Layer::FileMenu => self.file_menu.is_some(),
            Layer::LinkMenu => self.link_menu.is_some(),
            Layer::TermMenu => self.terms.menu_open(),
            Layer::PageList => self.web.listing().is_some(),
            Layer::ProjectMenu => self.menu.is_some(),
            Layer::KeywordMenu => self.keywords.menu.is_some(),
            Layer::Comment => self.comment.is_some(),
            Layer::Stash => self.stash_menu.is_some(),
            Layer::PageAsk => self.web.asks_for_keys(),
            Layer::Naming => self.names.changing(),
            Layer::Picked => self.chosen.any(),
            Layer::KeywordField => self.keywords.adding.is_some() && self.settings().keywords_on && self.page == Page::Chat,
        }
    }

    /// Whether a dialog or a menu is over the page (the fields of the keyword strip and of a
    /// thread's title, and what a web page asks, are part of the page).
    pub fn covered(&self) -> bool {
        topmost(|layer| !matches!(layer, Layer::KeywordField | Layer::Naming | Layer::Picked | Layer::PageAsk) && self.layer_open(layer)).is_some()
    }

    /// The same of what takes the keys: a pop-up does not that only comes with the pointer.
    pub(crate) fn keys_taken(&self) -> bool {
        let takes = |layer| match layer {
            Layer::KeywordField | Layer::Naming | Layer::Picked => false,
            Layer::Popup => self.popup_held(),
            layer => self.layer_open(layer),
        };
        topmost(takes).is_some()
    }

    /// What Escape does: closes the topmost thing open over the window with that thing's own
    /// message, so it goes exactly as its close button would. A dialog that is at work stays.
    fn escape(&self) -> Option<Msg> {
        let open = |layer| self.layer_open(layer);
        Some(match topmost(open)? {
            Layer::Drag => Msg::Split(crate::split::SplitMsg::Cancel),
            Layer::KeywordListen if self.keys.listening.is_some() => Msg::Keys(crate::keys_view::KeysMsg::Listen(None)),
            Layer::KeywordListen => Msg::Keyword(crate::keywords::KeywordMsg::Listen(None)),
            Layer::Palette => Msg::Palette(crate::palette::PaletteMsg::Escape),
            Layer::Viewer => Msg::Viewer(crate::viewer::ViewerMsg::Close),
            Layer::Fresh => Msg::FreshClose,
            Layer::ModelMenu => Msg::CloseModelMenu,
            Layer::Popup => Msg::ClosePopup,
            Layer::PlanSave if self.plan_save.as_ref().is_some_and(|s| s.busy) => return None,
            Layer::PlanSave => Msg::Plan(PlanMsg::SaveClose),
            Layer::Rewind if self.rewind.as_ref().is_some_and(|r| r.busy) => return None,
            Layer::Rewind => Msg::Rewind(crate::rewind::RewindMsg::Close),
            Layer::TermClose => Msg::Term(TermMsg::Answer(false)),
            Layer::Roblox => Msg::Roblox(crate::roblox_view::RobloxMsg::Close),
            Layer::ScriptListen => Msg::Script(crate::scripts::ScriptMsg::Listen(false)),
            Layer::Script => Msg::Script(crate::scripts::ScriptMsg::Close),
            Layer::PlanMenu => Msg::Plan(PlanMsg::CloseMenu),
            Layer::NewPull if self.new_pull.as_ref().is_some_and(|np| np.busy) => return None,
            Layer::NewPull => Msg::NewPull(crate::new_pull::NewPullMsg::Close),
            Layer::Ship => Msg::Ship(crate::shipping::ShipMsg::Close),
            Layer::Add => Msg::CloseAdd,
            Layer::Filter => Msg::FilterMenu(false),
            Layer::ThreadMenu if self.panel.tab_menu.is_some() => Msg::Panel(crate::panel::PanelMsg::CloseTabMenu),
            Layer::ThreadMenu => Msg::ThreadMenu(MenuMsg::Close),
            Layer::FileMenu => Msg::File(crate::file_menu::FileMsg::Close),
            Layer::LinkMenu => Msg::WebLink(crate::web_links::WebLinkMsg::Close),
            Layer::TermMenu => Msg::Term(TermMsg::CloseMenu),
            Layer::PageList => Msg::Web(WebMsg::Choose(None)),
            Layer::PageAsk => Msg::Web(WebMsg::Answer(self.web.asking()?, false)),
            Layer::ProjectMenu => Msg::CloseMenu,
            Layer::KeywordMenu => Msg::Keyword(crate::keywords::KeywordMsg::CloseMenu),
            Layer::Comment => Msg::Quote(crate::citations::QuoteMsg::Cancel),
            Layer::Stash => Msg::Stash(crate::stash::StashMsg::Close),
            Layer::Naming => Msg::Name(crate::naming::NameMsg::Drop),
            Layer::Picked => Msg::ThreadMenu(crate::thread_menu::MenuMsg::Unpick),
            Layer::KeywordField => Msg::Keyword(crate::keywords::KeywordMsg::Adding(None)),
        })
    }

    /// The arrangement as it is now, in the form the state file keeps.
    fn layout(&self) -> Layout {
        use crate::pages::{ImportTab, UsageTab};
        use crate::panel::Surface;
        // A path that is no text would keep all of the state from being written.
        let mut open_dirs: Vec<PathBuf> = self.panel.open_dirs.iter().filter(|dir| dir.to_str().is_some()).cloned().collect();
        open_dirs.sort();
        let files = self.files.saved();
        let key = |s: &Surface| match s {
            Surface::Subagent | Surface::Terminal(_) | Surface::Browser(_) => None,
            Surface::File(id) => files.iter().position(|(file, _)| file == id).map(|at| format!("file:{at}")),
            _ => Some(s.key().to_owned()),
        };
        Layout {
            window: (self.window.width > 0.0 && self.window.height > 0.0).then_some((self.window.width, self.window.height)),
            panel_tabs: self.panel.tabs.iter().filter_map(key).collect(),
            panel_tab: self.panel.active.as_ref().and_then(key).unwrap_or_default(),
            panel_stack: if self.panel.stacked() { self.panel.shown().iter().filter_map(key).collect() } else { vec![] },
            panel_files: files.iter().map(|(_, file)| file.clone()).collect(),
            panel_width: self.panel.width,
            drawer_height: self.terms.height,
            open_dirs,
            show_settled: self.show_settled,
            show_snoozed: self.show_snoozed,
            sidebar_closed: self.sidebar_closed,
            hide_working: self.hide_working,
            usage_tab: match self.usage_tab {
                UsageTab::Cost => "cost",
                UsageTab::Tokens => "tokens",
                UsageTab::Limits => "limits",
            }
            .into(),
            usage_days: self.usage_days,
            import_tab: match self.import_tab {
                ImportTab::Sessions => "sessions",
                ImportTab::Apps => "apps",
            }
            .into(),
            tool: crate::view::tool_of(self.last_tool).1.to_owned(),
            split: self.split_saved(),
        }
    }

    /// Puts a saved arrangement back (at startup).
    fn restore_layout(&mut self, l: &Layout) {
        use crate::pages::{ImportTab, UsageTab};
        use crate::panel::Surface;
        let files = self.files.restore(&l.panel_files);
        let tab = |key: &String| match key.strip_prefix("file:") {
            Some(at) => at.parse::<usize>().ok().and_then(|at| *files.get(at)?).map(Surface::File),
            None => Surface::from_key(key),
        };
        self.panel.tabs = l.panel_tabs.iter().filter_map(tab).collect();
        self.panel.tabs.dedup();
        self.files.restored(&self.panel.tabs);
        self.panel.active = tab(&l.panel_tab).filter(|s| self.panel.tabs.contains(s)).or(self.panel.tabs.first().copied());
        self.panel.stack = l.panel_stack.iter().filter_map(tab).filter(|s| self.panel.tabs.contains(s)).collect();
        self.panel.width = l.panel_width;
        self.terms.height = l.drawer_height;
        self.panel.open_dirs = l.open_dirs.iter().filter(|d| d.is_dir()).cloned().collect();
        self.show_settled |= l.show_settled;
        self.show_snoozed |= l.show_snoozed;
        (self.sidebar_closed, self.hide_working) = (l.sidebar_closed, l.hide_working);
        match l.usage_tab.as_str() {
            "cost" => self.usage_tab = UsageTab::Cost,
            "tokens" => self.usage_tab = UsageTab::Tokens,
            "limits" => self.usage_tab = UsageTab::Limits,
            _ => {}
        }
        if l.usage_days > 0 {
            self.usage_days = l.usage_days;
        }
        match l.import_tab.as_str() {
            "sessions" => self.import_tab = ImportTab::Sessions,
            "apps" => self.import_tab = ImportTab::Apps,
            _ => {}
        }
        if let Some((w, h)) = l.window {
            self.window = iced::Size::new(w, h);
        }
        if let Some(tool) = crate::view::TOOLS.iter().find(|x| x.1 == l.tool) {
            self.last_tool = tool.0;
        }
    }

    /// Notes a changed arrangement; it is written with the next save.
    fn keep_layout(&mut self) {
        let now = self.layout();
        if now != self.store.state.layout {
            self.store.state.layout = now;
            self.save_soon = true;
        }
    }

    /// A thread on screen has been seen: what its agents finished is no news anymore.
    fn mark_read(&mut self, thread_id: &str) {
        let lead = self.store.state.lead_of(thread_id).to_owned();
        self.catch_up(&lead);
        for th in self.store.state.threads.iter_mut().filter(|th| th.unread && (th.id == lead || th.lead.as_deref() == Some(lead.as_str()))) {
            th.unread = false;
            self.save_soon = true;
        }
    }

    /// Adds the page on screen to the history, unless it is the place noted last.
    fn note_place(&mut self) {
        let thread = if self.page == Page::Chat { self.active_lead() } else { None };
        if self.nav.current().is_some_and(|(page, id)| *page == self.page && id.as_deref() == thread) {
            return;
        }
        let place = (self.page, thread.map(str::to_owned));
        self.nav.visit(place);
    }

    /// Whether a place can still be opened (its thread may have been deleted since).
    fn place_lives(&self, (_, thread): &(Page, Option<String>)) -> bool {
        thread.as_deref().is_none_or(|id| self.thread(id).is_some())
    }

    /// One step through the places opened before (or after) this one, past threads deleted since.
    fn step(&mut self, forward: bool) -> Task<Msg> {
        let hops = if forward { self.nav.ahead().position(|p| self.place_lives(p)) } else { self.nav.behind().position(|p| self.place_lives(p)) };
        let Some(hops) = hops else { return Task::none() };
        let mut place = None;
        for _ in 0..=hops {
            place = if forward { self.nav.forward() } else { self.nav.back() };
        }
        place.map_or(Task::none(), |p| self.open_place(p))
    }

    /// Shows a place of the history.
    fn open_place(&mut self, (page, thread): (Page, Option<String>)) -> Task<Msg> {
        let go = match (page, thread) {
            (Page::Chat, Some(id)) => Msg::SelectThread(id),
            (Page::Chat, None) => {
                (self.page, self.active_thread) = (Page::Chat, None);
                return Task::none();
            }
            (Page::Dashboard, _) => Msg::GoHome,
            (Page::Workspace, _) => Msg::GoWorkspace,
            (Page::Skills, _) => Msg::GoSkills,
            (Page::Usage, _) => Msg::GoUsage,
            (Page::Import, _) => Msg::GoImport,
            (Page::PullRequests, _) => Msg::GoPulls,
            (Page::Combined, _) => Msg::Combined(CombinedMsg::Open(self.combined.project.clone())),
            (Page::Settings(section), _) => Msg::GoSection(section),
        };
        self.update_inner(go)
    }

    /// Each thread keeps its own unsent text, attachments and quotes: leaving a thread stores them with it,
    /// opening one brings its own back. A message that both switched threads and filled the
    /// composer (a pull request review, a fresh chat) keeps what it filled in.
    fn swap_draft(&mut self, before: Option<String>, text_before: String) {
        let text_now = self.editor.text();
        let went = std::mem::take(&mut self.typed_went);
        if self.active_thread == before {
            if text_now != text_before
                && let Some(t) = before.as_deref().and_then(|id| self.store.thread_mut(id))
            {
                t.draft = draft_of(&text_now);
                self.save_soon = true;
            }
            return;
        }
        let left = if went { String::new() } else { text_before };
        let filled = text_now != left;
        if let Some(old) = before {
            if let Some(t) = self.store.thread_mut(&old) {
                t.draft = draft_of(&left);
            }
            let held = std::mem::take(&mut self.attachments);
            if !held.is_empty() {
                self.attachments_of.insert(old.clone(), held);
            }
            let quoted = std::mem::take(&mut self.quotes);
            if !quoted.is_empty() {
                self.quotes_of.insert(old, quoted);
            }
        }
        if let Some(new) = self.active_thread.clone() {
            self.attachments = self.attachments_of.remove(&new).unwrap_or_default();
            self.quotes = self.quotes_of.remove(&new).unwrap_or_default();
            if !filled {
                let draft = self.thread(&new).map(|t| t.draft.clone()).unwrap_or_default();
                match self.beside.as_mut().and_then(|beside| beside.words_if(&draft)) {
                    // The one that had the focus shows its own in return.
                    Some(words) => std::mem::swap(&mut self.editor, words),
                    None => self.editor = text_editor::Content::with_text(&draft),
                }
            } else if let Some(t) = self.store.thread_mut(&new) {
                t.draft = draft_of(&text_now);
            }
        }
        self.save_soon = true;
    }

    pub(crate) fn update_inner(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Star(c) => self.companion.control(c),
            Msg::FrostShot(shot) => {
                if matches!(self.frost, Frost::Capturing) {
                    self.frost = Frost::Open { since: Instant::now(), picture: None };
                    let (w, h, rgba) = (shot.size.width, shot.size.height, shot.rgba.to_vec());
                    let blur = Task::perform(async move { tokio::task::spawn_blocking(move || frost_picture(w, h, rgba)).await.ok().flatten() }, Msg::Frosted);
                    return Task::batch([blur, self.dialog_focus()]);
                }
            }
            Msg::Frosted(picture) => match &mut self.frost {
                Frost::Capturing => {
                    self.frost = Frost::Open { since: Instant::now(), picture: None };
                    return self.dialog_focus();
                }
                Frost::Open { picture: slot @ None, .. } => *slot = picture.map(|p| (p, Instant::now())),
                _ => {}
            },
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
            Msg::GoImport => {
                self.page = Page::Import;
                self.sources = polaris_core::import::discover();
                return scan_sessions();
            }
            Msg::Import(sources) => {
                if !self.importing {
                    self.say_on("import", Tone::Busy, "Importing…", "");
                    return self.import_task(sources);
                }
            }
            Msg::ImportPick => return Task::perform(pick_folder(), Msg::ImportPicked),
            Msg::ImportPicked(dir) => {
                let Some(dir) = dir else { return Task::none() };
                let found = polaris_core::import::in_folder(&dir);
                if found.is_empty() {
                    self.say(Tone::Info, "Nothing to import", format!("No projects or threads were found in {}.", dir.display()));
                } else {
                    for s in found {
                        if !self.sources.iter().any(|x| x.path == s.path) {
                            self.sources.insert(0, s);
                        }
                    }
                }
            }
            Msg::GoUsage => {
                self.popup = None;
                self.page = Page::Usage;
                return Task::batch([self.fetch_usage(), self.fetch_quota(false), self.load_history()]);
            }
            Msg::AntigravityLoaded(r) => {
                self.quota_pending = self.quota_pending.saturating_sub(1);
                self.antigravity = Some(r);
                self.limits_read(ProviderKind::Antigravity);
            }
            Msg::OpenCodeLoaded(r) => {
                self.quota_pending = self.quota_pending.saturating_sub(1);
                self.opencode = Some(r);
                self.limits_read(ProviderKind::OpenCode);
            }
            Msg::CodexLimitsLoaded(r) => {
                self.quota_pending = self.quota_pending.saturating_sub(1);
                self.codex_limits = Some(r);
                self.limits_read(ProviderKind::Codex);
            }
            Msg::Limit(msg) => return self.limit_update(msg),
            Msg::Imported(r) => {
                self.importing = false;
                match r.and_then(|found| polaris_core::import::add(&mut self.store, found).map_err(|e| format!("{e:#}"))) {
                    Ok(n) => {
                        self.say_on("import", Tone::Good, "Import finished", n.to_string());
                        if self.active_thread.is_none() {
                            self.active_thread = self.store.state.threads.iter().max_by_key(|t| t.updated_at).map(|t| t.id.clone());
                        }
                        if let Some(id) = self.active_thread.clone() {
                            self.markdown_for(&id);
                        }
                        return self.refresh_git();
                    }
                    Err(e) => self.say_on("import", Tone::Error, "Import failed", e),
                }
            }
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
            Msg::NextScheme => {
                let (next, name) = match self.scheme() {
                    Scheme::System => (Scheme::Light, "Light"),
                    Scheme::Light => (Scheme::Dark, "Dark"),
                    Scheme::Dark => (Scheme::System, "System"),
                };
                self.say_on("appearance", crate::notes::Tone::Info, format!("Appearance: {name}"), "");
                return self.update_inner(Msg::SetScheme(next));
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
            Msg::GoHome => {
                self.page = Page::Dashboard;
                self.hour = local_hour();
                return Task::batch([self.fetch_quota(false), self.load_history(), self.load_pulls(Default::default(), Default::default())]);
            }
            Msg::GoWorkspace => self.page = Page::Workspace,
            Msg::GoTools => return self.update_inner(Msg::OpenTool(self.last_tool)),
            Msg::OpenTool(page) => {
                self.popup = None;
                let go = match page {
                    Page::Import => Msg::GoImport,
                    Page::Usage => Msg::GoUsage,
                    Page::PullRequests => Msg::GoPulls,
                    Page::Combined => Msg::Combined(CombinedMsg::Open(self.combined.project.clone())),
                    _ => Msg::GoSkills,
                };
                return self.update_inner(go);
            }
            Msg::GoSkills => {
                self.load_skills();
                self.page = Page::Skills;
            }
            Msg::NewDoc => match self.store.add_doc() {
                Ok(id) => {
                    self.doc_editor = text_editor::Content::new();
                    self.active_doc = Some(id);
                }
                Err(e) => self.failed("Could not add the document", e),
            },
            Msg::OpenDoc(id) => {
                let text = self.store.state.docs.iter().find(|d| d.id == id).map(|d| d.text.clone()).unwrap_or_default();
                self.doc_editor = text_editor::Content::with_text(&text);
                self.active_doc = Some(id);
            }
            Msg::DocEditor(action) => {
                let edit = action.is_edit();
                self.doc_editor.perform(action);
                if edit && let Some(id) = self.active_doc.clone() {
                    let text = self.doc_editor.text();
                    if let Some(d) = self.store.doc_mut(&id) {
                        d.text = text;
                        d.updated_at = now_secs();
                    }
                    self.persist();
                }
            }
            Msg::DocTitle(title) => {
                if let Some(id) = self.active_doc.clone() {
                    if let Some(d) = self.store.doc_mut(&id) {
                        d.title = title;
                    }
                    self.persist();
                }
            }
            Msg::DeleteDoc(id) => {
                self.active_doc = None;
                let r = self.store.delete_doc(&id);
                self.report(r);
            }
            Msg::DragWindow => return iced::window::latest().and_then(iced::window::drag),
            Msg::Minimize => return iced::window::latest().and_then(|id| iced::window::minimize(id, true)),
            Msg::ToggleMaximize => return iced::window::latest().and_then(iced::window::toggle_maximize),
            Msg::CloseWindow => {
                // The draft typed last is saved on the way out.
                if let Some(t) = self.active_thread.clone().and_then(|id| self.store.thread_mut(&id)) {
                    t.draft = draft_of(&self.editor.text());
                }
                self.persist();
                // The process may take a moment longer than the window.
                polaris_core::instance::release();
                self.closing = true;
                crate::leave::for_certain(LEAVE_LIMIT);
                self.link.stop();
                // Turns that run end here. An agent that is told when a turn is stopped (OpenCode
                // goes on, the next time its service starts, with a turn that just died) is told
                // now, and the window waits out of sight until it has left.
                let resting = self.resting.drain().map(|(_, rest)| rest.handle);
                for turn in self.running.drain().map(|(_, turn)| turn).chain(resting) {
                    turn.abort();
                }
                // So does what sets a worktree up.
                self.scripts.stop();
                // So does an agent that writes the description of a pull request.
                if let Some(np) = &mut self.new_pull {
                    np.writing = None;
                }
                let hide = iced::window::latest().and_then(|id| iced::window::set_mode(id, iced::window::Mode::Hidden));
                // A press on a notification would open nothing any more.
                let told = self.outside.clear();
                let leave = async move {
                    let _ = tokio::join!(polaris_core::provider::left(LEAVE_LIMIT), tokio::time::timeout(std::time::Duration::from_secs(1), told));
                };
                let leave = Task::perform(leave, |()| Msg::Closed);
                return Task::batch([hide, leave]);
            }
            Msg::Closed => {
                crate::leave::for_certain(std::time::Duration::ZERO);
                return iced::window::latest().and_then(iced::window::close);
            }
            Msg::ResizeEdge(dir) => return iced::window::latest().and_then(move |id| iced::window::drag_resize(id, dir)),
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
            Msg::OpenPopup(kind @ (PopupKind::Usage | PopupKind::Context)) => return self.open_meter(kind, false),
            Msg::OpenPopup(kind) => {
                self.popup = Some(Popup { kind, hover: false });
                self.model_menu = None;
                self.model_query.clear();
                if kind == PopupKind::DiffBase {
                    self.diffs.query.clear();
                    return iced::widget::operation::focus(crate::diff_page::BASE_SEARCH_ID);
                }
                if matches!(kind, PopupKind::FileEditors(_)) {
                    // An editor installed since the last look is in the list.
                    return crate::open_in::look();
                }
                if kind == PopupKind::Model {
                    if let Some(t) = self.active_thread.as_deref().and_then(|id| self.thread(id)) {
                        self.rail = Rail::Of(t.provider);
                    }
                    // So that a new sign-in or a new agent shows up. Every one of them is started
                    // for it, so not each time.
                    let look = if self.agents_asked.elapsed() > ASK_AGAIN { self.look_for_agents() } else { Task::none() };
                    return Task::batch([look, iced::widget::operation::focus(crate::popups::MODEL_SEARCH_ID)]);
                }
            }
            Msg::ClosePopup => {
                self.popup = None;
                self.model_menu = None;
            }
            Msg::Escape => {
                if let Some(close) = self.escape() {
                    return self.update_inner(close);
                }
            }
            Msg::ModelQuery(q) => self.model_query = q,
            Msg::SetRail(r) => self.rail = r,
            Msg::PickModel(id) => {
                self.popup = None;
                self.model_menu = None;
                if let (Some(tid), Some(m)) = (self.active_thread.clone(), catalog::find_model(&id)) {
                    if !self.provider_available(m.provider) {
                        return Task::none();
                    }
                    let (to, running) = (Who { provider: m.provider, model: Some(m.id.to_owned()) }, self.running.contains_key(&tid));
                    let other = self.thread(&tid).is_some_and(|t| !Who::of(t).same(&to));
                    if other {
                        // These are the other agent's: what it was allowed, and how it named its model.
                        self.allowed.remove(&tid);
                        self.reported_model.remove(&tid);
                        self.panel.cache_hit.remove(&tid);
                    }
                    if let Some(t) = self.store.thread_mut(&tid) {
                        t.fast &= t.provider == m.provider;
                        takeover::give(t, to, running);
                        // A level the new model lacks becomes the closest one it has.
                        if t.effort.is_some() {
                            t.effort = Some(t.level().to_owned());
                        }
                    }
                    self.persist();
                }
            }
            Msg::TypeAhead(txt) => {
                // The palette comes into sight a moment late (see `Frost`): what is typed until
                // then is meant for it.
                if let Some(p) = &self.palette {
                    let more = p.typed(&txt);
                    return Task::batch([self.palette_update(more), iced::widget::operation::focus(crate::palette::INPUT_ID)]);
                }
                // With the right panel's list of surfaces in sight, a surface's letter opens it.
                if let Some(s) = self.launcher_surface(&txt) {
                    return self.panel_update(crate::panel::PanelMsg::Open(s));
                }
                if txt == "/" && matches!(self.page, Page::Settings(_)) && !self.modal_open() {
                    return iced::widget::operation::focus(crate::settings_view::SEARCH_ID);
                }
                // On the page of the usage a letter goes to each of its views.
                if let Some(tab) = crate::pages::UsageTab::of(&txt).filter(|_| self.page == Page::Usage && !self.covered()) {
                    return self.update_inner(Msg::UsageTab(tab));
                }
                // With an agent's question in sight, a digit picks that option of it.
                if let Some(pick) = self.question_digit(&txt) {
                    return self.question_update(pick);
                }
                let open = self.page == Page::Chat
                    && self.active_thread.is_some()
                    && !self.popup_held()
                    && !self.modal_open()
                    && self.menu.is_none();
                if open {
                    use text_editor::{Action, Edit, Motion};
                    // Keep the draft and add to its end, as if the caret had been there.
                    self.editor.perform(Action::Move(Motion::DocumentEnd));
                    for c in txt.chars() {
                        self.editor.perform(Action::Edit(Edit::Insert(c)));
                    }
                    return iced::widget::operation::focus(COMPOSER_ID);
                }
            }
            Msg::PickAccess(a) => {
                self.popup = None;
                if let Some(tid) = self.active_thread.clone() {
                    if let Some(t) = self.store.thread_mut(&tid) {
                        t.access = a;
                    }
                    self.persist();
                }
            }
            Msg::ToggleFavorite(id) => {
                let f = &mut self.store.state.settings.favorites;
                match f.iter().position(|x| *x == id) {
                    Some(i) => {
                        f.remove(i);
                    }
                    None => f.push(id),
                }
                self.persist();
            }
            Msg::OpenModelMenu(model_id) => {
                self.model_menu = Some(ModelMenu { model_id, at: self.cursor, naming: None });
            }
            Msg::CloseModelMenu => {
                self.model_menu = None;
                return iced::widget::operation::focus(crate::popups::MODEL_SEARCH_ID);
            }
            Msg::NicknameEdit => {
                if let Some(menu) = &mut self.model_menu {
                    menu.naming = Some(self.store.state.settings.nickname(&menu.model_id).unwrap_or_default().to_owned());
                    return iced::widget::operation::focus(crate::popups::NICKNAME_ID).chain(iced::widget::operation::select_all(crate::popups::NICKNAME_ID));
                }
            }
            Msg::NicknameInput(typed) => {
                if let Some(ModelMenu { naming: Some(name), .. }) = &mut self.model_menu {
                    *name = typed.chars().take(NICKNAME_MAX).collect();
                }
            }
            Msg::NicknameSave => {
                // A name with no words in it takes the nickname away, as Reset does.
                if let Some(ModelMenu { model_id, naming: Some(name), .. }) = self.model_menu.take()
                    && self.store.state.settings.set_nickname(&model_id, &name)
                {
                    self.persist();
                }
                return iced::widget::operation::focus(crate::popups::MODEL_SEARCH_ID);
            }
            Msg::NicknameReset => {
                if let Some(menu) = self.model_menu.take() && self.store.state.settings.set_nickname(&menu.model_id, "") {
                    self.persist();
                }
                return iced::widget::operation::focus(crate::popups::MODEL_SEARCH_ID);
            }
            Msg::OpenAdd => {
                self.menu = None;
                self.popup = None;
                self.filter_open = false;
                self.add = Some(AddProject::new(self.projects_root()));
            }
            Msg::CloseAdd => self.add = None,
            Msg::NewPull(m) => return self.new_pull_update(m),
            Msg::AddPick(src) => {
                if let Some(a) = &mut self.add {
                    a.source = src;
                    a.input.clear();
                    if a.cloning.take().is_some() {
                        a.busy = false;
                    }
                    a.error = None;
                }
            }
            Msg::AddInput(s) => {
                if let Some(a) = &mut self.add {
                    a.input = s;
                    a.error = None;
                }
            }
            Msg::AddDest(s) => {
                if let Some(a) = &mut self.add {
                    a.dest = s;
                }
            }
            Msg::AddBrowse => return Task::perform(pick_folder(), Msg::AddBrowsed),
            Msg::AddBrowsed(Some(p)) => {
                if let Some(a) = &mut self.add {
                    if a.source == Some(AddSource::Folder) {
                        a.input = p.to_string_lossy().into_owned();
                    } else {
                        a.dest = p;
                    }
                }
            }
            Msg::AddBrowsed(None) => {}
            Msg::AddSubmit => {
                let Some(a) = &mut self.add else { return Task::none() };
                let Some(src) = a.source else { return Task::none() };
                if a.busy {
                    return Task::none();
                }
                let input = a.input.clone();
                let parent = a.dest.clone();
                a.error = None;
                match src {
                    AddSource::Folder => {
                        let p = polaris_core::clone::expand_home(&input);
                        if !p.is_dir() {
                            a.error = Some("That folder does not exist".into());
                            return Task::none();
                        }
                        return Task::done(Msg::AddFinished(Ok(p)));
                    }
                    AddSource::New | AddSource::Roblox => {
                        return Task::done(Msg::AddFinished(polaris_core::clone::create_folder(&parent, &input, true).map_err(|e| format!("{e:#}"))));
                    }
                    AddSource::Many => return self.clone_many(),
                    AddSource::Clone(host) => {
                        a.busy = true;
                        return Task::perform(
                            async move { polaris_core::clone::clone_repo(host, &input, &parent).await.map_err(|e| format!("{e:#}")) },
                            Msg::AddFinished,
                        );
                    }
                }
            }
            Msg::Many(m) => return self.many_update(m),
            Msg::AddFinished(Err(e)) => {
                if let Some(a) = &mut self.add {
                    a.busy = false;
                    a.error = Some(e);
                }
            }
            Msg::AddFinished(Ok(path)) => {
                // A clone that worked is offered again next time.
                let added = self.add.take();
                let roblox = added.as_ref().is_some_and(|a| a.source == Some(AddSource::Roblox));
                if let Some(AddProject { source: Some(AddSource::Clone(host)), input, .. }) = added
                    && let Ok(url) = polaris_core::clone::clone_url(host, &input)
                {
                    self.store.state.note_clone(&url);
                }
                match self.store.add_project(&path) {
                    Ok(id) => {
                        self.page = Page::Chat;
                        self.active_thread = self.latest_thread_of(&id).or_else(|| self.fresh_thread(&id, None).ok());
                        if roblox {
                            if let Some(p) = self.store.project_mut(&id) {
                                p.roblox = true;
                            }
                            self.persist();
                            let guide = self.roblox_update(crate::roblox_view::RobloxMsg::Open(id));
                            return Task::batch([self.refresh_git(), guide]);
                        }
                        return self.refresh_git();
                    }
                    Err(e) => self.failed("Failed to add project", e),
                }
            }
            Msg::Search(q) => self.search = q,
            Msg::SettingsSearch(q) => self.settings_search = q,
            Msg::SettingsFound => {
                if let Some((title, section)) = crate::settings_view::search_settings(&self.settings_search).first().copied() {
                    self.settings_search.clear();
                    return self.update_inner(Msg::GoSetting(title, section));
                }
            }
            Msg::SetDefaultProvider(p) => {
                self.store.state.settings.default_provider = p;
                self.provider = p;
                self.persist();
            }
            Msg::TogglePathInput => {
                self.popup = None;
                self.path_open = !self.path_open;
            }
            Msg::OpenPath(p) => {
                // A path starting with "-" must not be read as an option.
                let p = if p.to_string_lossy().starts_with('-') { PathBuf::from(".").join(p) } else { p };
                polaris_core::platform::open_path(&p);
            }
            Msg::OpenSettings => {
                self.page = Page::Settings(Section::General);
                self.menu = None;
            }
            Msg::CloseSettings => {
                // Back to the main app: the last place that is neither Settings nor a tool's page
                // (`components/sidebar/mainAppLocation.ts`).
                let aside = |page: Page| matches!(page, Page::Settings(_)) || crate::view::TOOLS.iter().any(|x| x.0 == page);
                let place = self.nav.behind().find(|p| !aside(p.0) && self.place_lives(p)).cloned();
                return self.open_place(place.unwrap_or((Page::Dashboard, None)));
            }
            Msg::GoSetting(title, section) => {
                // A setting in a folded part of its page: the part opens.
                if crate::settings_view::LEGACY.contains(&title) {
                    self.legacy_open = true;
                }
                let task = self.update_inner(Msg::GoSection(section));
                self.settings_seek = (self.settings_seek.0 + 1, Some(title));
                return task;
            }
            Msg::ToggleLegacy => self.legacy_open = !self.legacy_open,
            Msg::GoSection(s) => {
                self.popup = None;
                self.settings_search.clear();
                self.settings_seek.1 = None;
                self.page = Page::Settings(s);
                self.draft = None;
                if s == Section::SourceControl {
                    return self.source_update(crate::source_control::SourceMsg::Look);
                }
                if s == Section::Diagnostics {
                    return self.diag_update(crate::diagnostics::DiagMsg::Look);
                }
                if s == Section::Providers {
                    return Task::batch([self.look_for_agents(), self.setup_update(crate::providers_view::SetupMsg::Check)]);
                }
                if s == Section::Appearance && self.font_families.is_empty() {
                    return Task::perform(async { tokio::task::spawn_blocking(polaris_core::font::system_families).await.unwrap_or_default() }, Msg::FamiliesLoaded);
                }
            }
            Msg::Scale(delta) => {
                let s = &mut self.store.state.settings;
                s.text_scale = ((s.text_scale + delta) * 100.0).round().clamp(80.0, 140.0) / 100.0;
                self.persist();
            }
            Msg::Toggle(flag) => {
                // Without room beside the chat, the details open over it from their button.
                if matches!(flag, Flag::Details) && !self.details_fit() {
                    self.popup = match self.popup.take() {
                        Some(p) if p.kind == PopupKind::Details => None,
                        _ => Some(Popup { kind: PopupKind::Details, hover: false }),
                    };
                    return Task::none();
                }
                if matches!(flag, Flag::RightPanel) {
                    (self.panel.maximized, self.panel.dragging) = (false, false);
                }
                let s = &mut self.store.state.settings;
                match flag {
                    Flag::ConfirmDelete => s.confirm_delete = !s.confirm_delete,
                    Flag::ConfirmDeleteThread => s.confirm_delete_thread = !s.confirm_delete_thread,
                    Flag::WriteTitles => s.write_titles = !s.write_titles,
                    Flag::OpenLastThread => s.open_last_thread = !s.open_last_thread,
                    Flag::AutoResume => s.auto_resume = !s.auto_resume,
                    Flag::SnoozeLimited => s.snooze_limited = !s.snooze_limited,
                    Flag::ContinueAfterRestart => s.continue_after_restart = !s.continue_after_restart,
                    Flag::RightPanel => s.show_right_panel = !s.show_right_panel,
                    Flag::Details => s.show_details = !s.show_details,
                    Flag::Calm => s.calm = !s.calm,
                    Flag::FontSmoothing => s.font_smoothing = !s.font_smoothing,
                    Flag::ComposerBeam => s.composer_beam = !s.composer_beam,
                    Flag::IdleBeam => s.idle_beam = !s.idle_beam,
                    Flag::FoldComposer => s.fold_composer = !s.fold_composer,
                    Flag::Snow => s.snow = !s.snow,
                    Flag::Ice => s.ice = !s.ice,
                    Flag::UsageAlways => s.usage_always_show = !s.usage_always_show,
                    Flag::UsageMeter => s.usage_meter = !s.usage_meter,
                    Flag::ContextMeter => s.context_meter = !s.context_meter,
                    Flag::IsolateNew => s.isolate_new_projects = !s.isolate_new_projects,
                    Flag::SidebarArtwork => s.sidebar_artwork = !s.sidebar_artwork,
                    Flag::Discord => s.discord = !s.discord,
                    Flag::TeamBriefing => s.team_briefing = !s.team_briefing,
                    Flag::DiscordProject => s.discord_show_project = !s.discord_show_project,
                    Flag::DiscordNames => s.discord_show_names = !s.discord_show_names,
                    Flag::PlanMode => s.plan_mode = !s.plan_mode,
                    Flag::Keywords => s.keywords_on = !s.keywords_on,
                    Flag::KeywordOffers => s.keyword_offers = !s.keyword_offers,
                    Flag::InAppNotifications => s.in_app_notifications = !s.in_app_notifications,
                    Flag::SlashSkills => s.slash_skills = !s.slash_skills,
                }
                if matches!(flag, Flag::Keywords | Flag::KeywordOffers) {
                    self.keywords.adding = None;
                    self.refresh_keyword_offers();
                }
                self.persist();
                self.sync_presence();
            }
            Msg::GitLoaded(id, g) => {
                self.diff_stale(&id);
                self.files.stale();
                match g {
                    Some(g) => self.git.insert(id, g),
                    None => self.git.remove(&id),
                };
            }
            Msg::ProvidersLoaded(p) => self.providers = p,
            Msg::StartThread => return self.update_inner(self.new_thread_msg(crate::keys::shift_held())),
            Msg::NewThread(project_id) => {
                self.menu = None;
                self.page = Page::Chat;
                match self.fresh_thread(&project_id, None) {
                    Ok(id) => self.active_thread = Some(id),
                    Err(e) => self.failed("Could not create thread", e),
                }
            }
            Msg::NewComputerThread => {
                self.menu = None;
                self.page = Page::Chat;
                match self.store.computer_project().and_then(|p| self.fresh_thread(&p, None)) {
                    Ok(id) => self.active_thread = Some(id),
                    Err(e) => self.failed("Could not create thread", e),
                }
            }
            Msg::DraftProject(target) => {
                self.popup = None;
                let Some(id) = self.active_thread.clone() else { return Task::none() };
                if self.movable(&id) && self.project(&target).is_some_and(|p| !p.hidden && !p.computer) {
                    self.store.thread_mut(&id).unwrap().project_id = target;
                    self.computer_from.remove(&id);
                    self.persist();
                    return self.refresh_git();
                }
            }
            Msg::ComputerThread(on) => {
                self.popup = None;
                let Some(id) = self.active_thread.clone() else { return Task::none() };
                if !self.movable(&id) {
                    return Task::none();
                }
                let target = if on {
                    match self.store.computer_project() {
                        Ok(p) => Some(p),
                        Err(e) => {
                            self.failed("Could not leave the project", e);
                            None
                        }
                    }
                } else {
                    self.computer_from.remove(&id)
                };
                if let Some(target) = target {
                    let from = self.store.thread_mut(&id).map(|t| std::mem::replace(&mut t.project_id, target));
                    if let (true, Some(from)) = (on, from) {
                        self.computer_from.insert(id, from);
                    }
                    self.persist();
                    return self.refresh_git();
                }
            }
            Msg::PathInput(s) => self.path_input = s,
            Msg::AddProject => {
                let raw = self.path_input.trim().to_owned();
                let path = match raw.strip_prefix("~/") {
                    Some(rest) => polaris_core::platform::home().join(rest),
                    None => PathBuf::from(&raw),
                };
                match self.store.add_project(&path) {
                    Ok(id) => {
                        self.path_input.clear();
                        match self.fresh_thread(&id, None) {
                            Ok(t) => self.active_thread = Some(t),
                            Err(e) => self.failed("Could not create thread", e),
                        }
                    }
                    Err(e) => self.failed("Failed to add project", e),
                }
            }
            Msg::ToggleHiddenSection => self.show_hidden = !self.show_hidden,
            Msg::Editor(action) => self.editor.perform(action),
            Msg::Recall(direction) => {
                use polaris_core::recall::{self, Direction};
                use text_editor::{Action, Motion};
                // The key moves the caret wherever it can: only from the first line going back,
                // and from the last going forward, is it the history's (`isCaretOnVisualEdge`).
                let before = self.editor.cursor();
                self.editor.perform(Action::Move(if direction == Direction::Back { Motion::Up } else { Motion::Down }));
                if self.editor.cursor() != before {
                    return Task::none();
                }
                let Some(thread) = self.active_thread.as_deref().and_then(|id| self.thread(id)) else { return Task::none() };
                let entries = recall::entries(&thread.messages);
                if let Some((position, prompt)) = recall::step(direction, &entries, self.recall.as_ref(), &self.editor.text()) {
                    self.editor = text_editor::Content::with_text(&prompt);
                    self.editor.perform(Action::Move(Motion::DocumentEnd));
                    self.recall = position;
                    // A recalled prompt opens no list (`setComposerTrigger(null)`): a word at its
                    // end that would open one stays shut, as if Escape had put the list away.
                    self.mention_shut = self.mention_word().map(|(line, word)| (word.kind, line, word.start));
                    self.mention = None;
                }
            }
            Msg::CursorMoved(p) => {
                self.cursor = p;
                if self.panel.dragging {
                    return self.panel_update(crate::panel::PanelMsg::DragTo(p.x));
                }
                if self.terms.held() {
                    return self.term_update(TermMsg::Drag(p.y));
                }
            }
            Msg::OpenMenu(project_id) => {
                self.menu = Some(ProjectMenu { project_id, at: self.cursor, mode: Menu::Main });
            }
            Msg::CloseMenu => self.menu = None,
            Msg::MenuMode(mode) => {
                if let Some(m) = &mut self.menu {
                    m.mode = mode;
                }
            }
            Msg::RenameInput(s) => {
                if let Some(ProjectMenu { mode: Menu::Rename(v), .. }) = &mut self.menu {
                    *v = s;
                }
            }
            Msg::RenameSubmit => {
                if let Some(ProjectMenu { project_id, mode: Menu::Rename(name), .. }) = self.menu.take() && !name.trim().is_empty() {
                    let r = self.store.rename_project(&project_id, name.trim().to_owned()); self.report(r);
                }
            }
            Msg::SetHidden(id, hidden) => {
                self.menu = None;
                let r = self.store.set_hidden(&id, hidden); self.report(r);
                if hidden && let Some(t) = self.active_thread.clone() && self.thread(&t).is_some_and(|t| t.project_id == id) {
                    self.active_thread = None;
                }
            }
            Msg::DeleteProject(id) => {
                self.menu = None;
                let doomed: Vec<String> = self
                    .store
                    .state
                    .threads
                    .iter()
                    .filter(|t| t.project_id == id)
                    .map(|t| t.id.clone())
                    .collect();
                self.forget_checkpoints(&doomed);
                for t in &doomed {
                    if let Some(h) = self.running.remove(t) {
                        h.abort();
                    }
                    self.end_rest(t);
                    self.md.remove(t);
                    self.streams.forget(t);
                    self.plan_md.remove(t);
                    self.todos.remove(t);
                }
                if self.active_thread.as_ref().is_some_and(|a| doomed.contains(a)) {
                    self.active_thread = None;
                }
                let r = self.store.delete_project(&id); self.report(r);
            }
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
            Msg::CopyPath(id) => {
                self.menu = None;
                if let Some(p) = self.project(&id) {
                    let path = if p.remote.is_some() { self.location(p) } else { self.checkout_path(p).display().to_string() };
                    self.say(Tone::Good, "Path copied", path.clone());
                    return iced::clipboard::write(path);
                }
            }
            Msg::DuplicateProject(id) => {
                self.menu = None;
                match self.project(&id) {
                    Some(p) if p.remote.is_some() || p.computer => self.say(Tone::Warn, "This project cannot be duplicated", "Only a project folder on this computer can be."),
                    Some(p) => {
                        let (src, name, root) = (p.path.clone(), p.name.clone(), self.projects_root());
                        self.say_on("duplicate", Tone::Busy, format!("Copying {name}…"), "");
                        return Task::perform(async move { polaris_core::clone::duplicate(src, root, name).await.map_err(|e| format!("{e:#}")) }, move |r| Msg::Duplicated(id.clone(), r));
                    }
                    None => {}
                }
            }
            Msg::Duplicated(from, Err(e)) => {
                let name = self.project(&from).map(|p| p.name.clone()).unwrap_or_default();
                self.say_on("duplicate", Tone::Error, format!("Could not duplicate {name}"), e);
            }
            Msg::Duplicated(from, Ok(path)) => {
                let (isolated, roblox) = self.project(&from).map_or((false, false), |p| (p.isolated, p.roblox));
                let scripts = self.project(&from).map(|p| p.scripts.clone()).unwrap_or_default();
                match self.store.add_project(&path) {
                    Ok(id) => {
                        // The copy keeps the original's isolation, whatever new projects get.
                        if let Some(p) = self.store.state.projects.iter_mut().find(|p| p.id == id) {
                            (p.isolated, p.roblox, p.scripts) = (isolated, roblox, scripts);
                        }
                        self.page = Page::Chat;
                        self.active_thread = self.fresh_thread(&id, None).ok();
                        self.hush("duplicate");
                        self.persist();
                        return self.refresh_git();
                    }
                    Err(e) => self.say_on("duplicate", Tone::Error, "Could not add the copy", format!("{e:#}")),
                }
            }
            Msg::OpenFolder(id) => {
                self.menu = None;
                match self.project(&id) {
                    Some(p) if p.remote.is_some() => self.elsewhere(self.location(p)),
                    Some(p) => return self.open_in_system(self.checkout_path(p).clone()),
                    None => {}
                }
            }
            Msg::OpenTerminal(id) => {
                self.menu = None;
                match self.project(&id) {
                    Some(p) if p.remote.is_some() => self.elsewhere(self.location(p)),
                    Some(p) => {
                        if let Err(e) = polaris_core::platform::open_terminal(self.checkout_path(p)) {
                            self.failed("Could not open a terminal", e);
                        }
                    }
                    None => {}
                }
            }
            Msg::LinkClicked(uri) => return self.open_link(uri, crate::keys::command_held()),
            Msg::WindowResized(size) => self.window = size,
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
            Msg::ProjectMenuFromThread(project_id) => {
                let at = self.thread_menu.take().map(|m| m.at).unwrap_or(self.cursor);
                self.menu = Some(ProjectMenu { project_id, at, mode: Menu::Main });
            }
            Msg::ToggleSettled => self.show_settled = !self.show_settled,
            Msg::ToggleSnoozed => self.show_snoozed = !self.show_snoozed,
            Msg::ToggleWorking => self.hide_working = !self.hide_working,
            Msg::ToggleSidebar => self.sidebar_closed = !self.sidebar_closed,
            Msg::NavBack => return self.step(false),
            Msg::NavForward => return self.step(true),
            Msg::FilterMenu(open) => {
                (self.menu, self.thread_menu, self.popup) = (None, None, None);
                self.filter_open = open;
            }
            Msg::FilterProject(id) => {
                self.chosen.clear(None);
                self.project_filter = id;
                self.filter_open = false;
            }
            Msg::SetTheme(id) => {
                self.store.state.settings.theme = id;
                let r = self.store.save();
                self.report(r);
            }
            Msg::SetScheme(scheme) => {
                let s = &mut self.store.state.settings;
                s.follow_system = scheme == Scheme::System;
                if !s.follow_system {
                    s.dark = scheme == Scheme::Dark;
                    self.dark = s.dark;
                }
                let r = self.store.save();
                self.report(r);
                return iced::system::theme().map(Msg::SystemTheme);
            }
            Msg::SystemTheme(mode) => match mode {
                iced::theme::Mode::Light => self.system_dark = false,
                iced::theme::Mode::Dark => self.system_dark = true,
                iced::theme::Mode::None => {}
            },
            Msg::HistoryLoaded(history) => {
                self.history = Some(history);
                self.history_loading = false;
            }
            Msg::Task(msg) => return self.task_update(msg),
            Msg::Pr(msg) => return self.pr_update(msg),
            Msg::Look(msg) => return self.look_update(msg),
            Msg::Setup(msg) => return self.setup_update(msg),
            Msg::Update(msg) => return self.update_update(msg),
            Msg::Conn(msg) => return self.conn_update(msg),
            Msg::Link(msg) => return self.link_update(msg),
            Msg::Acp(msg) => return self.acp_update(msg),
            Msg::SetOrb(state, variant) => {
                if state == "reset" {
                    self.store.state.settings.orb_looks.clear();
                    self.persist();
                } else {
                    self.set_orb(&state, &variant);
                }
            }
            Msg::FrogPreview(s) => self.frog_preview = s,
            Msg::SetMascot(m) => {
                self.store.state.settings.mascot = m;
                self.persist();
            }
            Msg::FrogProbe => self.frog_probed = true,
            m @ (Msg::ToggleFast | Msg::TuneTier(_) | Msg::TuneStep(_) | Msg::TuneEnd(_)) => {
                self.tune_update(&m);
            }
            Msg::PickLevel(index) => {
                self.tune_update(&Msg::TuneTier(index));
                self.popup = None;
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
            Msg::GoPulls => return self.open_pulls_page(),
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
            Msg::UsageTab(tab) => self.usage_tab = tab,
            Msg::UsageDays(days) => self.usage_days = days,
            Msg::UsageBreakdown(by_day) => self.usage_by_day = by_day,
            Msg::ToggleWrap(key) => {
                if !self.blocks.unwrapped.remove(&key) {
                    self.blocks.unwrapped.insert(key);
                }
            }
            Msg::Mention(m) => return self.mention_update(m),
            Msg::Keyword(m) => return self.keyword_update(m),
            Msg::ComposerAt(r) => self.composer_at = Some(r),
            Msg::Stash(m) => return self.stash_update(m),
            Msg::ToggleCells(key) => {
                if !self.blocks.collapsed.remove(&key) {
                    self.blocks.collapsed.insert(key);
                }
            }
            Msg::ImportTab(tab) => self.import_tab = tab,
            Msg::SessionsScanned(found) => {
                self.picked.retain(|p| found.iter().any(|f| &f.path == p));
                self.folders = Some(found);
            }
            Msg::PickFolder(path) => {
                if !self.picked.remove(&path) {
                    self.picked.insert(path);
                }
            }
            Msg::PickAll(all) => {
                self.picked = if all { self.folders.iter().flatten().map(|f| f.path.clone()).collect() } else { HashSet::new() };
            }
            Msg::ImportFolders => {
                let chosen: Vec<_> = self.folders.iter().flatten().filter(|f| self.picked.contains(&f.path)).cloned().collect();
                match polaris_core::import::import_folders(&mut self.store, chosen) {
                    Ok(report) => {
                        self.say(Tone::Good, "Import finished", report.to_string());
                        self.picked.clear();
                        return self.refresh_git();
                    }
                    Err(e) => self.failed("Import failed", e),
                }
            }
            Msg::SkillOpen(skill) => self.reading = Some(crate::skills_view::Reading::open(skill)),
            Msg::SkillFilter(q) => self.skill_filter = q,
            Msg::SkillSource(source) => self.skill_source = source,
            Msg::SetNotificationMode(mode) => {
                self.store.state.settings.notification_mode = mode;
                if !mode.alerts() {
                    drop(self.outside.clear());
                }
                self.persist();
            }
            Msg::WindowFocus(focused) => {
                self.focused = focused;
                self.leads = Default::default();
                // Who comes back has seen what was told outside, and may have changed files elsewhere.
                if focused {
                    drop(self.outside.clear());
                    self.diffs.stale = true;
                    self.combined.stale_all();
                    self.files.stale();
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
            Msg::SetFollowUp(how) => {
                self.store.state.settings.follow_up = how;
                let r = self.store.save();
                self.report(r);
            }
            Msg::SetSendKey(key) => {
                self.store.state.settings.send_key = key;
                self.persist();
            }
            Msg::SetChatWidth(width) => {
                self.store.state.settings.chat_width = width;
                self.persist();
            }
            Msg::SetHours(hours) => {
                self.store.state.settings.hours = hours;
                hours.set();
                self.persist();
            }
            Msg::SetResponseStreaming(mode) => {
                self.store.state.settings.response_streaming = mode;
                let r = self.store.save();
                self.report(r);
                // A reply that is being written goes by the new choice from here.
                self.streams_look();
            }
            Msg::Streaming => self.streams_look(),
            Msg::Tests(m) => return self.tests_update(m),
            Msg::SetAutoSettle(days) => {
                self.store.state.settings.auto_settle_days = days;
                let r = self.store.save();
                self.report(r);
            }
            Msg::SetTextModel(id) => {
                self.store.state.settings.text_model = Some(id).filter(|id| !id.is_empty());
                let r = self.store.save();
                self.report(r);
            }
            Msg::SetProjectsIn(place) => {
                self.store.state.settings.projects_in = place;
                self.import_armed = false;
                let r = self.store.save();
                self.report(r);
            }
            Msg::ImportArm(on) => self.import_armed = on,
            Msg::WipeKeep(keep) => (self.wipe_keep, self.wipe_armed) = (keep, false),
            Msg::WipeArm(on) => self.wipe_armed = on,
            Msg::Wipe => {
                self.wipe_armed = false;
                if !self.running.is_empty() {
                    self.say(Tone::Warn, "An agent is still working", "Wipe when it has finished.");
                    return Task::none();
                }
                // Paired devices are wiped too: none may be let in, or noted, after that.
                self.link.stop();
                // What agents still have going goes with their threads.
                for thread in self.resting.keys().cloned().collect::<Vec<_>>() {
                    self.end_rest(&thread);
                }
                // So are the sign-ins of web pages, which are in files that the browser holds on to.
                self.web.end(true);
                if let Err(e) = self.store.wipe(self.wipe_keep) {
                    self.failed("Could not wipe the data", e);
                    return Task::none();
                }
                // Start over in a fresh window: nothing loaded from the old data stays in memory.
                return match std::env::current_exe().map_err(anyhow::Error::from).and_then(|exe| crate::driver::restart(&exe)) {
                    Ok(()) => {
                        crate::leave::for_certain(std::time::Duration::ZERO);
                        iced::exit()
                    }
                    Err(e) => {
                        self.warn_for_good("Wiped. Restart Polaris to finish", format!("{e:#}"));
                        Task::none()
                    }
                };
            }
            Msg::ImportActive => {
                self.import_armed = false;
                let root = self.projects_root();
                let ids: Vec<String> = self.import_candidates().iter().map(|p| p.id.clone()).collect();
                let (mut moved, mut failed) = (vec![], vec![]);
                for id in ids {
                    let Some(p) = self.project(&id) else { continue };
                    let (name, path) = (p.name.clone(), p.path.clone());
                    // An agent at work in it (or in a project inside it) keeps its folder, and so
                    // does what one has going there after its turn.
                    let inside = |tid: &String| self.thread(tid).and_then(|t| self.project(&t.project_id)).is_some_and(|q| q.path.starts_with(&path));
                    if self.running.keys().any(inside) {
                        failed.push(format!("{name}: an agent is working in it"));
                        continue;
                    }
                    if self.resting.keys().any(inside) {
                        failed.push(format!("{name}: something that an agent started still runs in it"));
                        continue;
                    }
                    match self.store.move_project_into(&id, &root) {
                        Ok(dest) => moved.push(dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(name)),
                        Err(e) => failed.push(format!("{e:#}")),
                    }
                }
                if !moved.is_empty() {
                    self.say(Tone::Good, format!("Moved into {}", crate::add_project::tilde(&root)), moved.join(", "));
                }
                if !failed.is_empty() {
                    self.say(Tone::Error, "Some projects were not moved", failed.join("; "));
                }
                return self.refresh_git();
            }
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
            Msg::Isolate(project_id, on) => {
                if on && self.project(&project_id).is_some_and(|p| p.remote.is_some()) {
                    self.menu = None;
                    self.say(Tone::Warn, "This project cannot be isolated", "Isolation only covers agents that run on this computer.");
                    return Task::none();
                }
                if on && !self.bwrap {
                    let (title, about) = if cfg!(target_os = "linux") { ("Isolation needs bubblewrap", "Install it (bwrap), then try again.") } else { ("This project cannot be isolated", "Isolation is only available on Linux.") };
                    self.say(Tone::Warn, title, about);
                } else {
                    let r = self.store.set_sandbox(&project_id, on);
                    self.report(r);
                    self.menu = None;
                }
            }
            Msg::FreshOpen => {
                self.thread_menu = None;
                self.fresh_open = true;
            }
            Msg::PickAgent(id) => {
                let lead = self.store.state.lead_of(&id).to_owned();
                self.crew_tab.insert(lead, id.clone());
                self.panel.note = None;
                self.markdown_for(&id);
                self.active_thread = Some(id);
                self.page = Page::Chat;
            }
            Msg::ToggleAddAgent => {
                self.thread_menu = None;
                self.adding_agent = !self.adding_agent;
            }
            Msg::FreshClose => self.fresh_open = false,
            Msg::FreshStart(mode) => return self.fresh_start(mode),
            Msg::PickAttachments => {
                if !polaris_core::platform::has_dialog() {
                    self.say(Tone::Error, "No file dialog found", "Install xdg-desktop-portal, zenity or kdialog, or drop files onto the window.");
                    return Task::none();
                }
                return Task::perform(pick_files(), Msg::AttachPaths);
            }
            Msg::DropHover(on) => self.drop_hover = on,
            Msg::NewLine => {
                use crate::composer_lists::{NewLine, on_new_line};
                use text_editor::{Action, Edit, Motion};
                let line_no = self.editor.cursor().position.line;
                let line = self.editor.line(line_no).map(|l| l.text.into_owned()).unwrap_or_default();
                match on_new_line(&line) {
                    NewLine::Plain => self.editor.perform(Action::Edit(Edit::Enter)),
                    NewLine::Continue(prefix) => {
                        self.editor.perform(Action::Edit(Edit::Enter));
                        self.editor.perform(Action::Edit(Edit::Paste(std::sync::Arc::new(prefix))));
                    }
                    NewLine::EndList => {
                        self.editor.perform(Action::Move(Motion::End));
                        self.editor.perform(Action::Select(Motion::Home));
                        self.editor.perform(Action::Edit(Edit::Backspace));
                    }
                }
            }
            Msg::Paste => {
                return Task::perform(
                    async { polaris_core::attachment::from_clipboard().await.map_err(|e| format!("{e:#}")) },
                    Msg::Pasted,
                );
            }
            Msg::Pasted(Ok(polaris_core::attachment::Pasted::Nothing)) => return iced::clipboard::read().map(Msg::PasteText),
            Msg::Pasted(Ok(polaris_core::attachment::Pasted::Text(s))) => return self.update_inner(Msg::PasteText(Some(s))),
            Msg::Pasted(Ok(polaris_core::attachment::Pasted::Files(found))) => self.attachments.extend(found),
            Msg::Pasted(Err(e)) => self.failed("Could not attach what was pasted", e),
            Msg::PasteText(text) => {
                if let Some(s) = text.filter(|s| !s.is_empty()) {
                    self.editor.perform(text_editor::Action::Edit(text_editor::Edit::Paste(std::sync::Arc::new(s))));
                }
            }
            Msg::AttachPaths(paths) => {
                self.drop_hover = false;
                if paths.is_empty() || self.active_thread.is_none() || self.page != Page::Chat {
                    return Task::none();
                }
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            paths.iter().map(|p| polaris_core::attachment::import(p).map_err(|e| format!("{e:#}"))).collect()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Msg::Attached,
                );
            }
            Msg::Attached(results) => {
                for r in results {
                    match r {
                        Ok(a) => self.attachments.push(a),
                        Err(e) => self.failed("Could not attach a file", e),
                    }
                }
            }
            Msg::ForkFrom(id, at) => match self.store.fork_thread(&id, at) {
                Ok(fork) => return self.update_inner(Msg::SelectThread(fork)),
                Err(e) => self.failed("Could not fork the thread", e),
            },
            Msg::Reply(id, at) => {
                if self.active_thread.as_deref() == Some(id.as_str())
                    && let Some(Message::Assistant { text, .. }) = self.thread(&id).and_then(|t| t.messages.get(at))
                {
                    let reply = text.clone();
                    self.quote_reply(&reply);
                    // Quoted now or there already: what is typed next answers it.
                    return iced::widget::operation::focus(COMPOSER_ID);
                }
            }
            Msg::DropQuote(i) => {
                if i < self.quotes.len() {
                    self.quotes.remove(i);
                }
            }
            Msg::Selected(selected) => {
                self.cite = None;
                // Only a reply can be cited, and only when all that is selected is part of one.
                if let Some((s, source)) = selected.filter(|s| !s.text.trim().is_empty()).and_then(|s| s.source.map(|source| (s, source))).filter(|(_, source)| source & crate::said::PROMPT == 0) {
                    self.cite_n += 1;
                    let n = self.cite_n;
                    self.cite = Some(CiteAt { text: s.text, source, at: s.at, n, shown: false });
                    // `SELECTION_MULTI_CLICK_INTERVAL_MS`
                    return Task::perform(tokio::time::sleep(std::time::Duration::from_millis(500)), move |_| Msg::CiteReady(n));
                }
            }
            Msg::CiteReady(n) => {
                if let Some(cite) = self.cite.as_mut().filter(|c| c.n == n) {
                    cite.shown = true;
                }
            }
            Msg::Cite => return self.cite_selection(),
            Msg::Quote(m) => return self.quote_update(m),
            Msg::Remark(m) => return self.remark_update(m),
            Msg::RemoveAttachment(i) => {
                if i < self.attachments.len() {
                    self.attachments.remove(i);
                }
            }
            Msg::PickFont => return Task::perform(pick_font(), Msg::FontPicked),
            Msg::FontPicked(None) => {}
            Msg::FontPicked(Some(path)) => match polaris_core::font::install(&path) {
                Ok(f) => {
                    let load = polaris_core::font::load(&f).map(|b| iced::font::load(b).map(|r| Msg::FontLoaded(r.map_err(|e| format!("{e:?}")))));
                    crate::uifont::set(Some(&f.family));
                    self.store.state.settings.custom_font = Some(f);
                    self.store.state.settings.font_family = None;
                    self.persist();
                    return load.unwrap_or_else(Task::none);
                }
                Err(e) => self.failed("Could not add the font", e),
            },
            Msg::SetFont(family) => {
                // A system family replaces an uploaded font.
                polaris_core::font::remove();
                let st = &mut self.store.state.settings;
                st.custom_font = None;
                st.font_family = (family != DEFAULT_FONT_LABEL).then_some(family);
                crate::uifont::set(st.font_family.as_deref());
                self.persist();
            }
            Msg::SetCodeFont(family) => {
                let st = &mut self.store.state.settings;
                st.code_font_family = (family != DEFAULT_FONT_LABEL).then_some(family);
                crate::uifont::set_code(st.code_font_family.as_deref());
                self.persist();
            }
            Msg::ResetFont => {
                polaris_core::font::remove();
                let st = &mut self.store.state.settings;
                st.custom_font = None;
                st.font_family = None;
                crate::uifont::set(None);
                self.persist();
            }
            Msg::FontLoaded(Err(e)) => self.failed("Could not load the font", e),
            Msg::FontLoaded(Ok(())) => crate::uifont::refresh(),
            Msg::FamiliesLoaded(f) => self.font_families = f,
            Msg::Tick => {
                self.ticks += 1;
                let threads = &self.store.state.threads;
                self.scripts.keep(|id| threads.iter().any(|t| t.id == id));
                self.refresh_matugen();
                if std::mem::take(&mut self.save_soon) {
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
                let tasks = Task::batch([tasks, self.link_missed(), self.pull_beat(), self.fetch_beat(), self.storage_tick(), self.sends_on()]);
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
            Msg::RefreshUsage => return Task::batch([self.fetch_usage(), self.fetch_quota(true), self.load_history()]),
            Msg::UsageLoaded(r) => {
                self.usage_loading = false;
                match r {
                    Ok(u) => {
                        self.usage = Some(u);
                        self.usage_error = None;
                    }
                    Err(e) => self.usage_error = Some(e),
                }
                self.limits_read(ProviderKind::Claude);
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

    /// Changes where a thread sits in the sidebar, and saves.
    /// Polaris's projects folder, where new projects go.
    pub fn projects_root(&self) -> PathBuf {
        polaris_core::clone::projects_root(&self.settings().projects_in)
    }

    /// The projects _Import active projects_ moves: on this computer, shown, with a thread
    /// that is not settled, and not in the projects folder yet. One inside another that
    /// moves goes along with it, so it is not listed itself.
    pub fn import_candidates(&self) -> Vec<&Project> {
        let root = self.projects_root();
        let root = root.canonicalize().unwrap_or(root);
        let now = now_secs();
        let active = |p: &Project| self.store.state.threads.iter().any(|t| t.project_id == p.id && self.place(t, now) != polaris_core::settle::Place::Settled);
        let picked: Vec<&Project> = self
            .store
            .state
            .projects
            .iter()
            .filter(|p| !p.computer && p.remote.is_none() && !p.hidden && !p.path.starts_with(&root) && !root.starts_with(&p.path) && p.path.is_dir() && active(p))
            .collect();
        picked.iter().filter(|p| !picked.iter().any(|q| q.id != p.id && p.path.starts_with(&q.path) && p.path != q.path)).copied().collect()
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

    /// Light, dark, or as the system has it.
    pub(crate) fn scheme(&self) -> Scheme {
        let st = self.settings();
        if st.follow_system { Scheme::System } else if st.dark { Scheme::Dark } else { Scheme::Light }
    }

    /// The composer's button, or Enter. `mode`: what that does while a turn runs.
    fn send(&mut self, mode: polaris_core::queue::Mode) -> Task<Msg> {
        self.send_typed(mode).0
    }

    /// The same, and whether what was typed is in the thread now.
    pub(crate) fn send_typed(&mut self, mode: polaris_core::queue::Mode) -> (Task<Msg>, Sent) {
        let not = |task| (task, Sent::Not);
        let Some(thread_id) = self.active_thread.clone() else { return not(Task::none()) };
        // "Edit from here?" is waiting for its answer: nothing goes out from under it.
        if self.rewind.is_some() {
            return not(Task::none());
        }
        let message = Queued { text: self.editor.text().trim().to_owned(), quotes: self.quotes.clone(), attachments: self.attachments.clone() };
        // A queued message is being rewritten in the composer: sending saves it.
        if self.queue_edit.as_ref().is_some_and(|e| e.thread_id == thread_id) {
            let nothing = message == Queued::default();
            return not(if nothing { Task::none() } else { self.queue_end_edit(true) });
        }
        // An agent's questions wait: what is typed is the answer to the one on show, and
        // sending goes on to the next.
        if self.question_of(&thread_id).is_some() {
            return not(self.question_update(QuestionMsg::Advance));
        }
        let (task, sent) = self.send_in(&thread_id, &message, mode);
        // The box clears only once the message is in the thread: a send that fails keeps it.
        if sent != Sent::Not {
            self.editor = text_editor::Content::new();
            self.typed_went = true;
            self.attachments.clear();
            self.quotes.clear();
            self.queue_open |= sent == Sent::Waits;
        }
        (task, sent)
    }

    /// Sends a message in a thread, by the rules of the composer: from there, or from another
    /// device (`link.rs`). `mode`: what that does while a turn runs.
    pub(crate) fn send_in(&mut self, thread_id: &str, message: &Queued, mode: polaris_core::queue::Mode) -> (Task<Msg>, Sent) {
        use polaris_core::queue::Mode;
        let not = |task| (task, Sent::Not);
        let Some(thread) = self.thread(thread_id) else { return not(Task::none()) };
        let words_only = message.quotes.is_empty() && message.attachments.is_empty();
        let nothing = words_only && message.text.is_empty();
        // `/plan` or `/default` alone switches the thread's mode and goes to nobody. (The
        // Electron app looks at this after a waiting plan's answer, so that `/default` typed
        // under a plan would go to the agent as a refinement.)
        if let Some(plan) = polaris_core::plan::standalone(&message.text).filter(|_| words_only && self.plan_offered(thread)) {
            self.plan_mode(thread_id, plan);
            return (Task::none(), Sent::Went);
        }
        // A plan waits for the user's word: words refine it, and nothing typed has it carried
        // out. What has something attached goes as a message of its own.
        let answers = message.attachments.is_empty() && crate::send::plan_answer(!message.text.is_empty(), thread.queue_waits()).is_some();
        if let Some(plan) = self.plan_waiting(thread).filter(|_| answers).cloned() {
            return self.answer_plan(thread_id, &plan, message);
        }
        let running = self.running.contains_key(thread_id);
        if nothing {
            // Nothing to send: the button lets a queue that waits go on (`showResume`).
            return not(if running { Task::none() } else { self.queue_resume(thread_id) });
        }
        // Summing the talk up is a turn of its own: it waits for the one that runs, and what is
        // written while it goes on waits for it.
        let compacts = compaction::offered(thread.provider) && compaction::asked(&message.text, message.quotes.len() + message.attachments.len());
        if compacts && !running && !compaction::possible(thread) {
            self.say(Tone::Info, "There is nothing to compact yet", "");
            return not(Task::none());
        }
        let waits = running && (mode == Mode::Queue || compacts || compaction::is_turn(thread));
        let Some(project) = self.project(&thread.project_id) else { return not(Task::none()) };
        if project.remote.is_some() && !message.attachments.is_empty() {
            self.say(Tone::Warn, "Attachments cannot be sent to another machine yet", "Remove them to send.");
            return not(Task::none());
        }
        if waits || self.scripts.holds(thread_id) {
            // It waits behind the running turn (`QueuedRunsControl.tsx`), in the thread's queue,
            // or until the thread's worktree is set up.
            if let Some(t) = self.store.thread_mut(thread_id) {
                t.queued.push(message.clone());
            }
            self.persist();
            return (Task::none(), Sent::Waits);
        }
        // The replies quoted with it go ahead of the words.
        let prompt = polaris_core::context::with_quotes(&message.quotes, &message.text);
        let (task, went) = self.send_now(thread_id, prompt, message.attachments.clone());
        let waits = self.scripts.holds(thread_id);
        (task, if waits { Sent::Waits } else if went { Sent::Went } else { Sent::Not })
    }

    /// Sends `prompt` in the thread now. Sent while a turn runs, it steers it
    /// (`ComposerPrimaryActions.tsx`): an agent that hears what is said while it works goes on
    /// with it. Any other is stopped where it is and goes on in the same session with what was
    /// said. The turn stays open, so its clock and the files it has changed so far carry over.
    /// `false`: the prompt did not go.
    pub(crate) fn send_now(&mut self, thread_id: &str, prompt: String, attachments: Vec<polaris_core::attachment::Attachment>) -> (Task<Msg>, bool) {
        if self.hears_now(thread_id) {
            let setting = self.reset(thread_id);
            let said = self.as_said(thread_id, &prompt, &attachments).map(|said| provider::Prompt { setting: setting.clone(), ..said });
            if self.steer_tx.get(thread_id).zip(said).is_some_and(|(tx, said)| tx.send(said).is_ok()) {
                if let Some((setup, live)) = setting.zip(self.live.get_mut(thread_id)) {
                    live.runs(setup);
                }
                self.keep_prompt(thread_id, prompt, attachments, now_secs(), true);
                return (Task::none(), true);
            }
        }
        let steer = match self.running.remove(thread_id) {
            Some(h) => {
                h.abort();
                self.companion.cancel(thread_id);
                // What it had written when it was stopped is its reply so far.
                self.stream_end(thread_id);
                true
            }
            None => false,
        };
        // It was given to another agent meanwhile: that one cannot go on with this turn. It ends as
        // if stopped by hand, and the prompt starts one of its own.
        let others = self.live.get(thread_id).zip(self.thread(thread_id)).is_some_and(|(l, t)| !l.who.same(&Who::of(t)));
        let (steer, files) = if steer && others { (false, self.turn_stopped(thread_id)) } else { (steer, Task::none()) };
        let before = self.thread(thread_id).map_or(0, |t| t.messages.len());
        let task = Task::batch([files, self.start_turn_with(thread_id.to_owned(), prompt, attachments, steer)]);
        // Or its worktree is made again first, and it waits in the queue.
        let went = self.thread(thread_id).is_some_and(|t| t.messages.len() > before) || self.scripts.holds(thread_id);
        if steer && !went {
            // It could not go on: the turn that was stopped for it is over, as if stopped by hand.
            let files = self.turn_stopped(thread_id);
            return (Task::batch([task, files]), false);
        }
        (task, went)
    }

    /// Plan mode can be switched on for a thread (`planModeUiEnabled`): the setting is on and
    /// the thread's agent has such a mode.
    pub fn plan_offered(&self, thread: &Thread) -> bool {
        self.settings().plan_mode && polaris_core::plan::offered(thread.provider)
    }

    /// The plan that waits for the user's word in a thread: its turn is over, and its agent
    /// asks nothing (`shouldShowPlanFollowUpPrompt`).
    pub fn plan_waiting<'a>(&self, thread: &'a Thread) -> Option<&'a polaris_core::model::Plan> {
        if self.running.contains_key(&thread.id) || self.asks.get(&thread.id).is_some_and(|asks| !asks.is_empty()) {
            return None;
        }
        polaris_core::plan::ready(self.settings().plan_mode, thread)
    }

    /// The plan the composer of the thread on show answers: none while something is attached
    /// (that goes as a message of its own) or a queued message is rewritten.
    pub fn plan_follow_up<'a>(&self, thread: &'a Thread) -> Option<&'a polaris_core::model::Plan> {
        if !self.files_of(thread).is_empty() || self.queue_edit.as_ref().is_some_and(|e| e.thread_id == thread.id) {
            return None;
        }
        self.plan_waiting(thread)
    }

    /// What the composer offers in place of its round button while a plan waits.
    pub fn plan_answer(&self, thread: &Thread) -> Option<crate::send::PlanAnswer> {
        self.plan_follow_up(thread)?;
        crate::send::plan_answer(!self.words_of(thread).text().trim().is_empty(), thread.queue_waits())
    }

    /// Answers the plan that waits in a thread (`onSubmitPlanFollowUp`). Words go to the agent,
    /// which plans on. Nothing typed asks for the plan to be carried out: the thread goes back
    /// to building, and the plan waits no longer.
    pub(crate) fn answer_plan(&mut self, thread_id: &str, plan: &polaris_core::model::Plan, message: &Queued) -> (Task<Msg>, Sent) {
        let (text, stays) = polaris_core::plan::follow_up(&message.text, &plan.markdown);
        if !stays && let Some(t) = self.store.thread_mut(thread_id) {
            t.plan_mode = false;
            t.carried_out(&plan.id);
        }
        // The replies quoted with it go ahead of the words.
        let prompt = polaris_core::context::with_quotes(&message.quotes, &text);
        let (task, went) = self.send_now(thread_id, prompt, vec![]);
        if went {
            return (task, Sent::Went);
        }
        if !stays && let Some(t) = self.store.thread_mut(thread_id) {
            // It did not go: the plan waits as before.
            t.plan_mode = true;
            if let Some(waiting) = t.plans.iter_mut().find(|p| p.id == plan.id) {
                waiting.status = polaris_core::model::PlanStatus::Active;
            }
        }
        (task, Sent::Not)
    }

    /// Has a thread plan first, or build. Where plan mode is not offered it builds
    /// (`handleInteractionModeChange`).
    fn plan_mode(&mut self, thread_id: &str, plan: bool) {
        let offered = self.thread(thread_id).is_some_and(|t| self.plan_offered(t));
        if let Some(t) = self.store.thread_mut(thread_id).filter(|t| t.plan_mode != plan && (offered || !plan)) {
            t.plan_mode = plan;
            self.persist();
        }
    }

    /// "Implement in a new thread" (`onImplementPlanInNewThread`): a thread in the same project
    /// and checkout, with the same agent and model, is asked to carry the plan out, and opens.
    /// It builds, with the access a new thread has.
    fn implement_in_new_thread(&mut self) -> Task<Msg> {
        let Some(src) = self.active_thread.as_deref().and_then(|id| self.thread(id)).cloned() else { return Task::none() };
        let Some(plan) = self.plan_follow_up(&src).cloned() else { return Task::none() };
        let id = match self.store.add_thread(&src.project_id, src.provider) {
            Ok(id) => id,
            Err(e) => {
                self.failed("Could not start implementation thread", e);
                return Task::none();
            }
        };
        if let Some(t) = self.store.thread_mut(&id) {
            t.title = polaris_core::plan::thread_title(&plan.markdown);
            (t.model, t.effort, t.fast, t.worktree) = (src.model.clone(), src.effort.clone(), src.fast, src.worktree.clone());
        }
        let before = self.notes.latest();
        let task = self.start_turn(id.clone(), polaris_core::plan::implementation_prompt(&plan.markdown), vec![]);
        if self.thread(&id).is_none_or(|t| t.messages.is_empty()) {
            // It did not start: no empty thread is left behind, and the plan waits as before.
            let why = self.notes.take_after(before).unwrap_or_else(|| "The agent could not be started.".into());
            let _ = self.store.delete_thread(&id);
            self.failed("Could not start implementation thread", why);
            return Task::none();
        }
        if let Some(t) = self.store.thread_mut(&src.id) {
            t.carried_out(&plan.id);
        }
        self.persist();
        Task::batch([task, self.update_inner(Msg::SelectThread(id))])
    }

    /// The turn of this thread is over or gone: so is what it waited on. What its agent wants to
    /// know without waiting for it stays.
    pub(crate) fn forget_asks(&mut self, thread_id: &str) {
        self.asks_kept(thread_id, |ask| ask.later);
        self.answered.retain(|(thread, _)| thread != thread_id);
        self.answer_tx.remove(thread_id);
        self.steer_tx.remove(thread_id);
        self.sync_questions(thread_id);
    }

    fn asks_kept(&mut self, thread_id: &str, keep: impl Fn(&provider::Ask) -> bool) {
        if let Some(list) = self.asks.get_mut(thread_id) {
            list.retain(keep);
            if list.is_empty() {
                self.asks.remove(thread_id);
            }
        }
    }

    /// Puts the questions that a thread keeps open to the user: when Polaris starts, and when
    /// the thread went back and may have fewer.
    pub(crate) fn reopen_questions(&mut self, thread_id: &str) {
        let open: Vec<_> = self.thread(thread_id).into_iter().flat_map(|t| &t.open_questions).map(polaris_core::questions::Open::ask).collect();
        self.asks_kept(thread_id, |ask| !ask.later);
        if !open.is_empty() {
            self.asks.entry(thread_id.to_owned()).or_default().extend(open);
        }
        self.sync_questions(thread_id);
    }

    /// Questions whose agent does not wait for the answer are over, answered or not: those of
    /// the request `id`, or all of the thread.
    pub(crate) fn close_questions(&mut self, thread_id: &str, id: Option<&str>) {
        let over = |ask: &str| id.is_none_or(|id| id == ask);
        let Some(t) = self.store.thread_mut(thread_id).filter(|t| t.open_questions.iter().any(|q| over(&q.id))) else { return };
        t.open_questions.retain(|q| !over(&q.id));
        self.asks_kept(thread_id, |ask| !ask.later || !over(&ask.id));
        self.sync_questions(thread_id);
        self.persist();
    }

    /// Whether a request was answered already, and its agent has not taken that in yet.
    pub fn is_answered(&self, thread_id: &str, ask_id: &str) -> bool {
        self.answered.iter().any(|(thread, ask)| thread == thread_id && ask == ask_id)
    }

    /// Answers what a thread's agent asks. All answers take this way, those given here and those
    /// of other devices (`link.rs`), and the first one counts. `false`: it was answered already,
    /// nobody waits for it any more, or the message it makes did not go.
    pub(crate) fn answer_ask(&mut self, thread_id: &str, id: &str, decision: provider::Decision, answers: Vec<(String, String)>) -> (Task<Msg>, bool) {
        let ask = self.asks.get(thread_id).and_then(|asks| asks.iter().find(|a| a.id == id)).filter(|_| !self.is_answered(thread_id, id)).cloned();
        let Some(ask) = ask else { return (Task::none(), false) };
        if ask.later {
            // Its agent went on: it is told as the user would tell it, as soon as it can listen.
            let message = Queued { text: polaris_core::questions::message(&answers), ..Default::default() };
            let mode = if self.hears_now(thread_id) { polaris_core::queue::Mode::Steer } else { polaris_core::queue::Mode::Queue };
            let (task, sent) = self.send_in(thread_id, &message, mode);
            if sent != Sent::Not {
                if let Some(t) = self.store.thread_mut(thread_id)
                    && polaris_core::questions::note(t, &ask, answers)
                {
                    self.md.entry(thread_id.to_owned()).or_default().push(None);
                }
                self.close_questions(thread_id, Some(id));
            }
            return (task, sent != Sent::Not);
        }
        let answer = provider::Answer { id: id.to_owned(), decision, answers: answers.clone() };
        if !self.answer_tx.get(thread_id).is_some_and(|tx| tx.send(answer).is_ok()) {
            return (Task::none(), false);
        }
        self.answered.insert((thread_id.to_owned(), id.to_owned()));
        if ask.kind == provider::AskKind::Questions {
            // What was asked and answered stays in the timeline, at the step that asked.
            if let Some(t) = self.store.thread_mut(thread_id)
                && polaris_core::questions::note(t, &ask, answers)
            {
                self.md.entry(thread_id.to_owned()).or_default().push(None);
            }
            self.persist();
        }
        (Task::none(), true)
    }

    /// Folds the list of steps over a thread's composer, if it is the unfolded one.
    fn fold_tasks(&mut self, thread_id: &str) {
        if self.tasks_open.as_deref() == Some(thread_id) {
            self.tasks_open = None;
        }
    }

    /// What a thread's agent waits for from the user, as the lists of threads tell it: leave
    /// to act comes before questions (`resolveThreadStatusPill`).
    pub fn waits_for(&self, thread_id: &str) -> Option<crate::sidebar::Status> {
        use polaris_core::provider::AskKind;
        let asks = self.asks.get(thread_id)?;
        Some(if asks.iter().any(|a| a.kind != AskKind::Questions) { crate::sidebar::Status::Approval } else { crate::sidebar::Status::Input })
    }

    /// The request for leave that is put to the user in a thread: the first one. Leave comes
    /// before questions, as in the Electron app.
    pub fn approval_ask(&self, thread_id: &str) -> Option<&polaris_core::provider::Ask> {
        self.asks.get(thread_id)?.iter().find(|a| a.kind != polaris_core::provider::AskKind::Questions)
    }

    /// The request whose questions wait for the user in a thread, with the answers given so far.
    pub fn question_of(&self, thread_id: &str) -> Option<(&polaris_core::provider::Ask, &QuestionState)> {
        let ask = self.asks.get(thread_id)?.first().filter(|_| self.approval_ask(thread_id).is_none())?;
        Some((ask, self.questions.get(thread_id).filter(|q| q.id == ask.id)?))
    }

    /// The unsent text of a thread, wherever it is kept: behind a queued message that is being
    /// rewritten, in the composer if the thread is the one on show, or with the thread.
    fn draft_text(&self, thread_id: &str) -> String {
        if let Some(edit) = self.queue_edit.as_ref().filter(|e| e.thread_id == thread_id) {
            edit.draft.0.clone()
        } else if self.active_thread.as_deref() == Some(thread_id) {
            draft_of(&self.editor.text())
        } else {
            self.thread(thread_id).map(|t| t.draft.clone()).unwrap_or_default()
        }
    }

    fn set_draft_text(&mut self, thread_id: &str, text: &str) {
        if self.draft_text(thread_id) == text {
            return;
        }
        if let Some(edit) = self.queue_edit.as_mut().filter(|e| e.thread_id == thread_id) {
            edit.draft.0 = text.to_owned();
            return;
        }
        if self.active_thread.as_deref() == Some(thread_id) {
            self.editor = text_editor::Content::with_text(text);
            self.editor.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
        }
        if let Some(t) = self.store.thread_mut(thread_id) {
            t.draft = text.to_owned();
            self.save_soon = true;
        }
    }

    /// Keeps the answers in the making in step with what a thread's agent asks. While its
    /// questions wait the composer takes the answer: what stood there is put by, and comes
    /// back when the questions are over, or something else is asked before them.
    fn sync_questions(&mut self, thread_id: &str) {
        use polaris_core::provider::AskKind;
        let asks = self.asks.get(thread_id).map_or(&[][..], Vec::as_slice);
        self.questions_aside.retain(|(thread, id), _| thread != thread_id || asks.iter().any(|a| a.id == *id));
        let now = asks.first().filter(|a| a.kind == AskKind::Questions && self.approval_ask(thread_id).is_none()).cloned();
        if self.questions.get(thread_id).map(|q| &q.id) == now.as_ref().map(|a| &a.id) {
            return;
        }
        if let Some(mut gone) = self.questions.remove(thread_id) {
            let mut typed = self.draft_text(thread_id);
            // They still wait: the answers given so far come back with them.
            if let Some(ask) = self.asks.get(thread_id).and_then(|asks| asks.iter().find(|a| a.id == gone.id)) {
                let at = gone.draft.at(&ask.questions);
                if !ask.questions.get(at).is_some_and(|q| q.choices_only) {
                    gone.draft.set_custom(at, &std::mem::take(&mut typed));
                }
                self.questions_aside.insert((thread_id.to_owned(), gone.id), gone.draft);
            }
            // An answer that was still being typed stays, behind the text that was put by.
            let put_by = self.store.thread_mut(thread_id).map(|t| std::mem::take(&mut t.put_by)).unwrap_or_default();
            self.set_draft_text(thread_id, &polaris_core::questions::carry(&put_by, &typed));
        }
        if let Some(ask) = now {
            let draft = self.questions_aside.remove(&(thread_id.to_owned(), ask.id.clone())).unwrap_or_else(|| polaris_core::questions::Draft::new(&ask.questions));
            self.put_by(thread_id);
            let answer = draft.custom(draft.at(&ask.questions)).to_owned();
            self.set_draft_text(thread_id, &answer);
            self.questions.insert(thread_id.to_owned(), QuestionState { id: ask.id, draft, folded: None });
        }
    }

    /// Puts what stands in a thread's composer by, behind what was put by before.
    fn put_by(&mut self, thread_id: &str) {
        let text = self.draft_text(thread_id);
        if let Some(t) = self.store.thread_mut(thread_id) {
            t.put_by = polaris_core::questions::carry(&t.put_by, &text);
        }
        self.set_draft_text(thread_id, "");
    }

    /// While an agent's questions wait, what is typed in the composer is the answer to the
    /// one on show: words put its picked options aside (`setPendingUserInputCustomAnswer`).
    fn question_typed(&mut self) {
        let Some(thread_id) = self.active_thread.clone() else { return };
        if self.queue_edit.as_ref().is_some_and(|e| e.thread_id == thread_id) {
            return;
        }
        let Some(at) = self.question_of(&thread_id).filter(|(ask, _)| !self.is_answered(&thread_id, &ask.id)).map(|(ask, q)| q.draft.at(&ask.questions)) else { return };
        // A question that takes only its options takes no words.
        if self.question_of(&thread_id).is_some_and(|(ask, _)| ask.questions.get(at).is_some_and(|q| q.choices_only)) {
            return;
        }
        let typed = draft_of(&self.editor.text());
        if let Some(q) = self.questions.get_mut(&thread_id) {
            q.draft.set_custom(at, &typed);
        }
    }

    /// A digit typed outside any field picks that option of the question on show. Folded
    /// away, the numbers are not in sight and pick nothing.
    fn question_digit(&self, typed: &str) -> Option<QuestionMsg> {
        let thread_id = self.active_thread.as_deref().filter(|_| self.page == Page::Chat && !self.popup_held() && !self.modal_open())?;
        let (ask, q) = self.question_of(thread_id)?;
        let at = q.draft.at(&ask.questions);
        let option = polaris_core::questions::digit(typed, ask.questions.get(at)?.options.len()).filter(|_| q.folded != Some(at))?;
        Some(QuestionMsg::Pick(ask.id.clone(), option))
    }

    fn question_update(&mut self, msg: QuestionMsg) -> Task<Msg> {
        let (thread_id, msg) = match msg {
            QuestionMsg::AutoAdvance(thread_id, id, place) => {
                let on_show = self.question_of(&thread_id).is_some_and(|(ask, q)| ask.id == id && q.draft.at(&ask.questions) == place);
                if !on_show {
                    return Task::none();
                }
                (thread_id, QuestionMsg::Advance)
            }
            other => match self.active_thread.clone() {
                Some(thread_id) => (thread_id, other),
                None => return Task::none(),
            },
        };
        let Some((ask, state)) = self.question_of(&thread_id) else { return Task::none() };
        // The answers went already: nothing changes them.
        if self.is_answered(&thread_id, &ask.id) {
            return Task::none();
        }
        let (ask, mut state) = (ask.clone(), state.clone());
        let at = state.draft.at(&ask.questions);
        let typed = self.draft_text(&thread_id);
        let mut then = Task::none();
        match msg {
            QuestionMsg::Pick(id, option) => {
                let Some(q) = ask.questions.get(at).filter(|_| id == ask.id) else { return Task::none() };
                let Some(label) = q.options.get(option).map(|o| o.label.clone()) else { return Task::none() };
                state.draft.toggle(&ask.questions, at, &label);
                // Words typed as the answer give way to the option, and are kept for later.
                self.put_by(&thread_id);
                if !q.multi {
                    // The one option is the answer: the next question comes by itself.
                    let (thread_id, id) = (thread_id.clone(), ask.id.clone());
                    then = Task::perform(tokio::time::sleep(std::time::Duration::from_millis(200)), move |_| Msg::Question(QuestionMsg::AutoAdvance(thread_id.clone(), id.clone(), at)));
                }
            }
            QuestionMsg::Advance => {
                state.draft.set_custom(at, &typed);
                if !state.draft.can_advance(&ask.questions) {
                    return Task::none();
                }
                if !state.draft.is_last(&ask.questions) {
                    state.draft.index = at + 1;
                    state.folded = None;
                    let next = state.draft.custom(at + 1).to_owned();
                    self.set_draft_text(&thread_id, &next);
                } else if let Some(answers) = state.draft.answers(&ask.questions) {
                    self.set_draft_text(&thread_id, "");
                    let (task, went) = self.answer_ask(&thread_id, &ask.id, provider::Decision::Approve, answers);
                    if !went {
                        self.set_draft_text(&thread_id, &typed);
                    }
                    then = task;
                }
            }
            QuestionMsg::Previous => {
                if at == 0 {
                    return Task::none();
                }
                state.draft.set_custom(at, &typed);
                state.draft.index = at - 1;
                state.folded = None;
                let before = state.draft.custom(at - 1).to_owned();
                self.set_draft_text(&thread_id, &before);
            }
            QuestionMsg::Fold => state.folded = if state.folded == Some(at) { None } else { Some(at) },
            QuestionMsg::Dismiss(id) => self.close_questions(&thread_id, Some(&id)),
            QuestionMsg::AutoAdvance(..) => {}
        }
        // Those that are over are gone, and others may be on show already.
        if let Some(on_show) = self.questions.get_mut(&thread_id).filter(|q| q.id == state.id) {
            *on_show = state;
        }
        then
    }

    /// Stops the turn that runs in a thread. `None`: none does.
    pub(crate) fn stop_turn(&mut self, thread_id: &str) -> Option<Task<Msg>> {
        self.running.remove(thread_id)?.abort();
        self.companion.cancel(thread_id);
        Some(self.turn_stopped(thread_id))
    }

    /// The turn was stopped by hand: it is over, and what is queued behind it waits for "Resume".
    fn turn_stopped(&mut self, thread_id: &str) -> Task<Msg> {
        self.task_stopped(thread_id, "Stopped.");
        if let Some(t) = self.store.thread_mut(thread_id) {
            t.turn_ended(polaris_core::queue::Ended::Stopped);
        }
        self.finish_turn(thread_id, true);
        // What it had done by then stays done.
        Task::batch([self.refresh_git(), self.turn_files(thread_id).unwrap_or_else(Task::none)])
    }

    /// Sends the thread's next queued message, if its turn is over and nothing holds the queue.
    pub(crate) fn queue_next(&mut self, thread_id: &str) -> Task<Msg> {
        if self.running.contains_key(thread_id) || self.scripts.holds(thread_id) {
            return Task::none();
        }
        // The message that goes next is being rewritten: it goes once that is done.
        if self.queue_edit.as_ref().is_some_and(|e| e.thread_id == thread_id && e.index == 0) {
            return Task::none();
        }
        let Some(next) = self.store.thread_mut(thread_id).and_then(Thread::next_queued) else { return Task::none() };
        let before = self.thread(thread_id).map_or(0, |t| t.messages.len());
        let prompt = polaris_core::context::with_quotes(&next.quotes, &next.text);
        let task = self.start_turn(thread_id.to_owned(), prompt, next.attachments.clone());
        if self.thread(thread_id).is_some_and(|t| t.messages.len() > before) {
            self.queue_shifted(thread_id, 0);
        } else if self.scripts.holds(thread_id) {
            // It is first in line again, until its worktree is there.
        } else if let Some(t) = self.store.thread_mut(thread_id) {
            // It could not start (the notice says why): it is first in line again, and the queue waits.
            t.requeue(next);
        }
        self.persist();
        task
    }

    /// Message `gone` left the thread's queue: the one being rewritten keeps its place.
    fn queue_shifted(&mut self, thread_id: &str, gone: usize) {
        if let Some(e) = self.queue_edit.as_mut().filter(|e| e.thread_id == thread_id && e.index > gone) {
            e.index -= 1;
        }
    }

    /// "Resume": a queue that waits goes on.
    pub(crate) fn queue_resume(&mut self, thread_id: &str) -> Task<Msg> {
        match self.store.thread_mut(thread_id) {
            Some(t) if t.queue_waits() => t.queue_held = false,
            _ => return Task::none(),
        }
        self.queue_next(thread_id)
    }

    /// Ends the rewriting of a queued message. `save`: what the composer holds becomes the
    /// message. Either way the composer gets back what it held before.
    fn queue_end_edit(&mut self, save: bool) -> Task<Msg> {
        let Some(edit) = self.queue_edit.take() else { return Task::none() };
        let (text, attachments, quotes) = edit.draft;
        let message = polaris_core::model::Queued {
            text: self.editor.text().trim().to_owned(),
            quotes: std::mem::replace(&mut self.quotes, quotes),
            attachments: std::mem::replace(&mut self.attachments, attachments),
        };
        self.editor = text_editor::Content::with_text(&text);
        if save && let Some(slot) = self.store.thread_mut(&edit.thread_id).and_then(|t| t.queued.get_mut(edit.index)) {
            *slot = message;
        }
        self.persist();
        // It may have been first in line with its turn over: now it goes.
        self.queue_next(&edit.thread_id)
    }

    fn queue_update(&mut self, msg: QueueMsg) -> Task<Msg> {
        let Some(id) = self.active_thread.clone() else { return Task::none() };
        match msg {
            QueueMsg::Toggle => self.queue_open = !self.queue_open,
            QueueMsg::Remove(i) => {
                // The one being rewritten has "Cancel" in place of this.
                if self.queue_edit.as_ref().is_some_and(|e| e.thread_id == id && e.index == i) {
                    return Task::none();
                }
                if self.store.thread_mut(&id).and_then(|t| t.unqueue(i)).is_some() {
                    self.queue_shifted(&id, i);
                    self.persist();
                }
            }
            QueueMsg::Steer(i) => {
                if !self.running.contains_key(&id) || self.queue_edit.as_ref().is_some_and(|e| e.thread_id == id && e.index == i) {
                    return Task::none();
                }
                let Some(t) = self.thread(&id) else { return Task::none() };
                let Some(q) = t.queued.get(i).cloned() else { return Task::none() };
                if compaction::is_turn(t) || (compaction::offered(t.provider) && compaction::asked(&q.text, q.quotes.len() + q.attachments.len())) {
                    self.say(Tone::Warn, "Context compaction must run as a separate turn", "Queue it or wait for the active turn to finish.");
                    return Task::none();
                }
                let (task, went) = self.send_now(&id, polaris_core::context::with_quotes(&q.quotes, &q.text), q.attachments);
                if went {
                    if let Some(t) = self.store.thread_mut(&id) {
                        t.unqueue(i);
                    }
                    self.queue_shifted(&id, i);
                }
                self.persist();
                return task;
            }
            QueueMsg::Edit(i) => {
                if self.queue_edit.is_some() {
                    return Task::none();
                }
                let Some(q) = self.thread(&id).and_then(|t| t.queued.get(i).cloned()) else { return Task::none() };
                let draft = (draft_of(&self.editor.text()), std::mem::replace(&mut self.attachments, q.attachments), std::mem::replace(&mut self.quotes, q.quotes));
                self.editor = text_editor::Content::with_text(&q.text);
                self.editor.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
                self.queue_edit = Some(QueueEdit { thread_id: id, index: i, draft });
                self.queue_open = true;
                return iced::widget::operation::focus(COMPOSER_ID);
            }
            QueueMsg::CancelEdit => return self.queue_end_edit(false),
            QueueMsg::Move(held, other, after) => {
                let Some(t) = self.store.thread_mut(&id) else { return Task::none() };
                let keys = polaris_core::queue::keys(&t.queued);
                let at = |key: u64| keys.iter().position(|k| *k == key);
                // Said twice, or one of them has gone meanwhile: nothing to do.
                if let (Some(from), Some(to)) = (at(held), at(other))
                    && (from < to) == after
                    && t.move_queued(from, to)
                {
                    if let Some(e) = self.queue_edit.as_mut().filter(|e| e.thread_id == id) {
                        e.index = polaris_core::queue::moved(e.index, from, to);
                    }
                    self.save_soon = true;
                }
            }
        }
        Task::none()
    }

    /// Sends a prompt in a thread, whether or not it is the one on screen.
    pub fn start_turn(&mut self, thread_id: String, prompt: String, attachments: Vec<polaris_core::attachment::Attachment>) -> Task<Msg> {
        self.start_turn_with(thread_id, prompt, attachments, false)
    }

    /// `steer`: the prompt goes on with the turn that was just stopped for it and starts none.
    fn start_turn_with(&mut self, thread_id: String, prompt: String, attachments: Vec<polaris_core::attachment::Attachment>, steer: bool) -> Task<Msg> {
        if self.running.contains_key(&thread_id) || self.rewinding(&thread_id) {
            return Task::none();
        }
        let Some(mut thread) = self.thread(&thread_id).cloned() else { return Task::none() };
        let Some(mut project) = self.project(&thread.project_id).cloned() else { return Task::none() };
        if !steer && self.worktree_away(&thread) {
            // The folder is made again first. The prompt goes once that is done.
            if let Some(t) = self.store.thread_mut(&thread_id) {
                let (quotes, words) = polaris_core::context::split_quotes(&prompt);
                t.queued.insert(0, Queued { text: words.to_owned(), quotes, attachments });
                t.queue_held = false;
            }
            return if self.scripts.holds(&thread_id) { Task::none() } else { self.bring_back(&thread_id) };
        }
        if let Some(w) = &thread.worktree {
            if !w.path.join(".git").is_file() || project.remote.is_some() {
                self.say(Tone::Error, "Thread worktree unavailable", "Its folder is gone, or is no Git worktree any more.");
                return Task::none();
            }
            project.path = w.path.clone();
        }
        let remote = match self.remote_of(&project) {
            Ok(r) => r,
            Err(e) => {
                self.failed("Could not start the agent on the other machine", e);
                return Task::none();
            }
        };

        // Its program may still be there, for what it started in an earlier turn (`resting.rs`).
        let (setup, place) = (self.setup_of(&thread), Place::of(&project));
        let Ok(there) = self.stayed(&thread, &setup, &place) else { return Task::none() };

        // Another agent had the thread until now: this one is told what its session does not know.
        // (Steered in its first turn, it was told already, and `seed` still has it.)
        if !steer && takeover::given(&thread) && let Some(t) = self.store.thread_mut(&thread_id) {
            takeover::take_over(t);
            thread = t.clone();
        }

        self.markdown_for(&thread_id);
        // "/compact" goes as it is: with anything ahead of it, it would be a prompt like any other.
        let compacts = compaction::offered(thread.provider) && compaction::asked(&prompt, attachments.len());
        // Other agents in this folder: a briefing goes ahead of the prompt so they keep out of each other's way.
        let briefing = if self.settings().team_briefing && !compacts { polaris_core::team::briefing(&self.teammates(&thread)) } else { None };
        self.share_folder(&thread_id);
        // What the agent's session does not know of the talk before it goes ahead of the prompt,
        // and again with the next one until the agent answered (`apply_event`): a turn that fails
        // before that never took it in. After "Edit from here" and in a fork, it goes on from an
        // earlier point, if it can.
        let next = marks::next(&thread);
        if next.from.is_none() && let Some(t) = self.store.thread_mut(&thread_id) {
            t.back = None;
        }
        // Steered before the agent said anything, it may not have taken in what was asked: that
        // goes along again (`turns::steered`).
        let (said, files) = if steer { crate::turns::steered(&thread.messages, &prompt, &attachments) } else { (prompt.clone(), attachments.clone()) };
        // Work that went with its last program would be waited for in vain.
        let lost = if there.is_none() { background::lost(&thread.background) } else { None };
        let ahead = |new: bool, talk: Option<&String>| {
            let mut ahead = String::new();
            if new && project.roblox {
                ahead += &format!("{}---\n", polaris_core::roblox::BRIEFING);
            }
            if let Some(b) = &briefing {
                ahead += &format!("{b}---\n");
            }
            for piece in lost.iter().chain(talk) {
                ahead += &format!("{piece}\n---\n");
            }
            ahead
        };
        let form = if compacts { polaris_core::commands::Form::First(said.clone()) } else { self.form_of(&said, &thread, &project, next.untold.is_some() || lost.is_some()) };
        // The session can turn out to be gone, and then a new one is told what was said.
        let anew = next.anew.as_ref().map(|talk| crate::own_commands::put_together(said.clone(), form.clone(), &ahead(true, Some(talk))));
        let anew = anew.filter(|sent| !sent.alone).map(|sent| sent.prompt);
        let new = thread.session_id.is_none() && next.from.is_none();
        let sent_as = crate::own_commands::put_together(said, form, &ahead(new, next.untold.as_ref()));
        if sent_as.alone && next.untold.is_some() {
            self.untold_turns.insert(thread_id.clone());
        } else {
            self.untold_turns.remove(&thread_id);
        }
        let sent = now_secs();
        // The folder as it is before the agent touches it, for "Edit from here" (`rewind.rs`):
        // recorded off this thread while the agent's program starts, with the prompt held back
        // until that is done. A prompt that steers a turn is part of that turn, and a folder on
        // another machine is not here to be recorded.
        let (key, hold) = (!steer && remote.is_none()).then(provider::Gate::closed).unzip();
        if let Some(there) = there {
            let other = self.resting.get(&thread_id).is_some_and(|rest| rest.live.setup != setup).then_some(setup);
            let said = provider::Prompt { text: sent_as.prompt, command: sent_as.command, attachments: files, hold, setting: other.clone() };
            if there.send(said).is_err() {
                // It left at this very moment.
                self.end_rest(&thread_id);
                return self.start_turn_with(thread_id, prompt, attachments, steer);
            }
            self.keep_files_place(&thread_id);
            self.keep_prompt(&thread_id, prompt, attachments, sent, steer);
            let Some(mut rest) = self.resting.remove(&thread_id) else { return Task::none() };
            if let Some(setup) = other {
                rest.live.runs(setup);
            }
            return self.goes_on(&thread_id, rest, sent, key);
        }
        // Claude Code takes the server from us; a sandbox would keep it from Studio anyway.
        let studio = project.roblox && thread.provider == ProviderKind::Claude && !project.isolated && remote.is_none();
        let mcp = match studio.then(polaris_core::roblox::server).flatten().map(|s| s.waiting().config()) {
            Some(Err(e)) => {
                self.failed("The agent has to do without Roblox Studio", e);
                None
            }
            other => other.and_then(Result::ok),
        };
        self.keep_files_place(&thread_id);
        self.keep_prompt(&thread_id, prompt, attachments, sent, steer);
        let named = self.name_soon(&thread_id);

        // What the agent asks before it acts is answered through here. An agent that was
        // stopped for a steer starts again: what it asked is gone with it.
        self.forget_asks(&thread_id);
        let (answer_tx, answers) = provider::Answers::channel();
        // Making room in its context is all it does in such a turn.
        let (steer_tx, steers) = (provider::hears(thread.provider) && !compacts).then(provider::Prompts::channel).unzip();
        // Where the program can stay for what it started, the next prompt goes to it.
        let (next_tx, prompts) = provider::stays(thread.provider).then(provider::Prompts::channel).unzip();
        self.work.remove(&thread_id);
        self.new_steps(&thread_id);
        self.answer_tx.insert(thread_id.clone(), answer_tx);
        self.steer_tx.extend(steer_tx.map(|tx| (thread_id.clone(), tx)));
        // An isolated agent and one on another machine cannot reach a screen here.
        let (seat, follow) = if project.isolated || remote.is_some() { (None, Task::none()) } else { self.test_seat(&thread_id) };
        let req = TurnRequest {
            provider: thread.provider,
            project_dir: remote.as_ref().map_or_else(|| project.path.clone(), |(_, dir)| dir.into()),
            prompt: sent_as.prompt,
            command: sent_as.command,
            attachments: files,
            session_id: thread.session_id.clone(),
            from: next.from,
            anew,
            model: setup.model.clone(),
            effort: setup.effort.clone(),
            service_tier: setup.service_tier.clone(),
            access: setup.access,
            sandbox: project.isolated && remote.is_none(),
            remote: remote.map(|(r, _)| r),
            acp: thread.model.as_deref().and_then(|m| m.strip_prefix("acp:")).and_then(|id| self.store.state.acp_agents.iter().find(|a| a.id == id)).cloned(),
            answers: Some(answers),
            steers,
            next: prompts,
            allowed: self.allowed.get(&thread_id).cloned().unwrap_or_default(),
            plan: setup.plan,
            planning: thread.planning.clone(),
            hold,
            seat,
            mcp,
            once: provider::Once::No,
        };
        let lost = lost.is_some() && !sent_as.alone;
        self.live.insert(thread_id.clone(), Live { thinking: true, tool: None, since: now_secs(), thought: None, model: thread.model.clone(), who: Who::of(&thread), setup, place, next: next_tx, lost });
        // A steered turn keeps its clock and its picture of the files from before it began.
        if !(steer && self.started.contains_key(&thread_id)) {
            self.started.insert(thread_id.clone(), Instant::now());
        }
        let recorded = if steer {
            Task::none()
        } else {
            self.snapshots.remove(&thread_id);
            self.record(&thread_id, sent, key)
        };
        let (id, turn) = (thread_id.clone(), self.turns.begin(&thread_id));
        let stream = iced::stream::channel(64, async move |mut out: iced::futures::channel::mpsc::Sender<Msg>| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let forward = async {
                while let Some(ev) = rx.recv().await {
                    let _ = out.send(Msg::Agent(id.clone(), turn, ev)).await;
                }
            };
            future::join(provider::run_turn(req, tx), forward).await;
        });
        let (task, handle) = Task::run(stream, |m| m).abortable();
        self.companion.start(&thread_id);
        self.under_way(&thread_id);
        self.running.insert(thread_id, handle);
        Task::batch([task, follow, recorded, named])
    }

    /// The list of steps over the composer is the running turn's own: the last turn's goes out of
    /// sight, folded.
    pub(crate) fn new_steps(&mut self, thread_id: &str) {
        if let Some(list) = self.todos.get_mut(thread_id) {
            list.begin();
        }
        self.fold_tasks(thread_id);
    }

    /// Keeps a thread with several agents in step with them: an agent's activity moves the
    /// thread up the sidebar, and a prompt to any of them brings it back to the inbox.
    pub fn touch_lead(&mut self, agent_id: &str, revive: bool) {
        let lead = self.store.state.lead_of(agent_id).to_owned();
        if lead == agent_id {
            return;
        }
        if let Some(t) = self.store.thread_mut(&lead) {
            t.updated_at = now_secs();
            if revive {
                t.revive();
            }
        }
    }

    /// The user's words stand in the thread, sent at `at`. `steer`: they are part of its turn.
    fn keep_prompt(&mut self, thread_id: &str, prompt: String, attachments: Vec<polaris_core::attachment::Attachment>, at: u64, steer: bool) {
        self.markdown_for(thread_id);
        if let Some(t) = self.store.thread_mut(thread_id) {
            // One that was given a title before its first prompt keeps it. That of an added agent
            // is its lead's until then.
            if t.messages.is_empty() && (t.title == NEW_THREAD || t.lead.is_some()) {
                t.title = crate::naming::begun_with(&prompt, &attachments);
            }
            t.revive();
            t.messages.push(Message::User { text: prompt, attachments, at: Some(at), steer });
            t.updated_at = at;
        }
        self.touch_lead(thread_id, true);
        self.md.entry(thread_id.to_owned()).or_default().push(None);
        // One more prompt to read for the words typed often.
        self.refresh_keyword_offers();
        self.persist();
    }

    /// What a turn of the thread runs with as it is set now.
    fn setup_of(&self, t: &Thread) -> Setting {
        let codex = t.provider == ProviderKind::Codex;
        Setting {
            model: t.model.clone().filter(|id| !codex || id != catalog::CODEX_FALLBACK.id),
            effort: (t.effort.is_some() || codex).then(|| t.level().to_owned()),
            service_tier: codex.then(|| t.fast_tier().filter(|_| t.fast).map_or("default", |tier| tier.id).to_owned()),
            access: t.access,
            plan: polaris_core::plan::on(self.settings().plan_mode, t),
        }
    }

    /// The thread's settings, if its turn runs with others.
    fn reset(&self, thread_id: &str) -> Option<Setting> {
        let setup = self.setup_of(self.thread(thread_id)?);
        Some(setup).filter(|setup| self.live.get(thread_id).is_some_and(|l| l.setup != *setup))
    }

    /// Whether the turn that runs in a thread takes in what is said now, and goes on: its agent
    /// hears it, and it runs as the thread is set now, or takes that along. Any other turn is
    /// stopped for it, and started again (`decideSteeringExecution` in the Electron app).
    fn hears_now(&self, thread_id: &str) -> bool {
        let Some(t) = self.thread(thread_id).filter(|t| self.running.contains_key(&t.id)) else { return false };
        self.steer_tx.get(thread_id).is_some_and(|tx| !tx.is_closed())
            && self.live.get(thread_id).is_some_and(|l| l.who.same(&Who::of(t)) && provider::resets(t.provider, &l.setup, &self.setup_of(t)))
    }

    /// The other agents in a thread's project: running now, or active in the last two hours.
    pub fn teammates<'a>(&'a self, me: &Thread) -> Vec<polaris_core::team::Mate<'a>> {
        let now = now_secs();
        let mut mates: Vec<polaris_core::team::Mate<'a>> = self
            .store
            .state
            .threads
            .iter()
            .filter(|t| t.project_id == me.project_id && t.id != me.id && !t.messages.is_empty())
            .filter_map(|t| {
                let running = self.running.contains_key(&t.id);
                let crew = self.store.state.lead_of(&t.id) == self.store.state.lead_of(&me.id);
                let recent = crew || now.saturating_sub(t.updated_at) <= polaris_core::team::RECENT_SECS;
                (running || recent).then(|| {
                    let doing = self.live.get(&t.id).map(|l| if l.thinking { "thinking".to_owned() } else { l.tool.clone().unwrap_or_else(|| "working".into()) });
                    polaris_core::team::Mate { thread: t, running, doing: if running { doing } else { None } }
                })
            })
            .collect();
        mates.sort_by_key(|m| (!m.running, std::cmp::Reverse(m.thread.updated_at)));
        mates
    }

    /// Opens a new chat in the same project with the old context dropped.
    fn fresh_start(&mut self, mode: Fresh) -> Task<Msg> {
        self.fresh_open = false;
        let Some(old) = self.active_thread.as_deref().and_then(|id| self.thread(id)).cloned() else { return Task::none() };
        let id = match self.store.add_thread(&old.project_id, old.provider) {
            Ok(id) => id,
            Err(e) => {
                self.failed("Could not create thread", e);
                return Task::none();
            }
        };
        if let Some(t) = self.store.thread_mut(&id) {
            t.model = old.model.clone();
            t.effort = old.effort.clone();
            t.fast = old.fast;
            t.access = old.access;
            if mode == Fresh::Summary {
                t.seed = Some(polaris_core::context::compact(&old));
                t.base = t.seed.clone();
            }
        }
        self.persist();
        self.page = Page::Chat;
        self.active_thread = Some(id);
        self.editor = text_editor::Content::new();
        if mode == Fresh::Init {
            self.editor = text_editor::Content::with_text(polaris_core::context::INIT_PROMPT);
            // A thread just made: no turn runs in it, so how follow-ups go does not matter.
            return self.send(polaris_core::queue::Mode::Steer);
        }
        Task::none()
    }

    /// Re-reads the CLI transcripts and prices them.
    pub fn load_history(&mut self) -> Task<Msg> {
        if std::mem::replace(&mut self.history_loading, true) {
            return Task::none();
        }
        let projects = self.store.state.projects.iter().map(|p| (p.id.clone(), self.checkout_path(p).clone())).collect();
        Task::perform(polaris_core::history::load(projects), Msg::HistoryLoaded)
    }

    /// What charts and totals count: the CLIs' history, or this app's own log
    /// while that is still being read (or is empty).
    pub fn records(&self) -> &[UsageRecord] {
        match &self.history {
            Some(h) if !h.records.is_empty() => &h.records,
            _ => &self.store.state.usage_log,
        }
    }

    /// Whether the look was ever changed (a "First steps" item).
    pub fn look_changed(&self) -> bool {
        self.settings().theme != "polaris" || self.settings().background.is_some()
    }

    pub fn persist(&mut self) {
        self.bind_keys();
        let r = self.store.save();
        self.report(r);
    }

    /// The turn is over. `stopped`: by the user. An agent that is at rest from here on keeps what
    /// belongs to its program.
    pub(crate) fn finish_turn(&mut self, thread_id: &str, stopped: bool) {
        // Its agent can have pushed, or made a pull request.
        if let Some(dir) = self.thread_dir(thread_id) {
            self.ship.stale(&dir);
        }
        self.stream_end(thread_id);
        self.task_turn_ended(thread_id);
        // A turn that ends out of sight is news in the sidebar until its thread is opened.
        let lead = self.store.state.lead_of(thread_id).to_owned();
        let seen = self.in_sight(&lead);
        if !seen && let Some(t) = self.store.thread_mut(thread_id) {
            t.unread = true;
        }
        self.running.remove(thread_id);
        if let Some(t) = self.store.thread_mut(thread_id) {
            t.at_work = false;
        }
        let turn = self.live.remove(thread_id);
        if !self.resting.contains_key(thread_id) {
            self.turns.end(thread_id);
            self.forget_asks(thread_id);
            self.work.remove(thread_id);
        }
        let work = self.works(thread_id).to_vec();
        // A subagent still at work went with the turn, unless it goes on in the background, and so
        // did a compaction.
        let mut failed = false;
        let told = !self.untold_turns.contains(thread_id);
        if let Some(t) = self.store.thread_mut(thread_id) {
            t.subs_stop(now_secs(), &work);
            failed = matches!(t.messages.last(), Some(Message::Error { .. }));
            polaris_core::compaction::settle(t, !stopped && !failed, now_secs());
            // It may have come to its end without a word: room was made in the copy it was given.
            if !stopped && !failed {
                marks::copied(t, told);
            }
        }
        if let Some(start) = self.started.remove(thread_id) {
            let secs = start.elapsed().as_secs();
            if (secs >= 1 || stopped)
                && let Some(t) = self.store.thread_mut(thread_id)
            {
                t.messages.push(Message::Worked { secs, stopped });
                self.md.entry(thread_id.to_owned()).or_default().push(None);
            }
        }
        if let (Some(turn), Some(t)) = (turn, self.store.thread_mut(thread_id)) {
            takeover::turn_over(t, &turn.who, failed);
        }
        if seen {
            self.seen_so_far(thread_id);
        }
        self.persist();
    }

    /// The reply that is being written in the thread is all there: it shows whole.
    fn stream_end(&mut self, thread_id: &str) {
        let Some(at) = self.streams.writing(thread_id) else { return };
        let text = self.store.state.threads.iter().find(|t| t.id == thread_id).and_then(|t| t.messages.get(at));
        let Some(Message::Assistant { text, .. }) = text else { return self.streams.forget(thread_id) };
        let reply = self.md.get_mut(thread_id).and_then(|cache| cache.get_mut(at)).and_then(Option::as_mut);
        self.streams.end(thread_id, text, reply);
    }

    /// Looks at the replies being written while no text comes: a paragraph that was finished
    /// during the wait shows, a writer that stopped shows what it has, and a turn that is over
    /// leaves nothing out of sight.
    fn streams_look(&mut self) {
        let mode = self.settings().response_streaming;
        for id in self.streams.threads() {
            if !self.running.contains_key(&id) {
                self.stream_end(&id);
                continue;
            }
            let Some(at) = self.streams.writing(&id) else { continue };
            let text = self.store.state.threads.iter().find(|t| t.id == id).and_then(|t| t.messages.get(at));
            let Some(Message::Assistant { text, .. }) = text else {
                self.streams.forget(&id);
                continue;
            };
            let reply = self.md.get_mut(&id).and_then(|cache| cache.get_mut(at)).and_then(Option::as_mut);
            self.streams.look(&id, mode, text, reply, crate::streamed::now());
        }
    }

    /// A dialog is hidden for the frame the window is captured in, so its field can take the
    /// keys only now that it is in sight.
    fn dialog_focus(&self) -> Task<Msg> {
        if self.palette.is_some() {
            return iced::widget::operation::focus(crate::palette::INPUT_ID);
        }
        if self.plan_save.is_some() {
            return iced::widget::operation::focus(PLAN_PATH_ID).chain(iced::widget::operation::move_cursor_to_end(PLAN_PATH_ID));
        }
        if self.scripts.editing.is_some() {
            return crate::scripts::focus_name();
        }
        if matches!(self.ship.dialog, Some(crate::shipping::Dialog::Commit(_))) {
            return iced::widget::operation::focus(crate::shipping::MESSAGE);
        }
        Task::none()
    }

    /// A plan's card: its menu, copying, downloading, and saving into the workspace.
    fn plan_update(&mut self, msg: PlanMsg) -> Task<Msg> {
        use polaris_core::plan;
        match msg {
            PlanMsg::Menu(thread_id, plan_id) => {
                (self.menu, self.thread_menu, self.popup, self.filter_open) = (None, None, None, false);
                self.plan_menu = Some(PlanMenu { thread_id, plan_id, at: self.cursor });
            }
            PlanMsg::CloseMenu => self.plan_menu = None,
            PlanMsg::Copy => {
                let Some((_, _, markdown)) = self.plan_picked() else { return Task::none() };
                let words = plan::export(&markdown);
                return self.copy(words);
            }
            PlanMsg::Download => {
                let Some((_, _, markdown)) = self.plan_picked() else { return Task::none() };
                return Task::perform(download_plan(plan::file_name(&markdown), plan::export(&markdown)), |r| Msg::Plan(PlanMsg::Downloaded(r)));
            }
            PlanMsg::Downloaded(Ok(None)) => {}
            PlanMsg::Downloaded(Ok(Some(name))) => self.say(Tone::Good, "Plan saved", name),
            PlanMsg::Downloaded(Err(e)) => self.failed("Could not save plan", e),
            PlanMsg::SaveOpen => {
                let Some((thread_id, plan_id, markdown)) = self.plan_picked() else { return Task::none() };
                if self.thread_dir(&thread_id).is_none() {
                    self.say(Tone::Error, "Workspace path is unavailable", "This thread does not have a workspace path to save into.");
                    return Task::none();
                }
                // Its field takes the keys once the dialog is in sight (`dialog_focus`).
                self.plan_save = Some(PlanSave { thread_id, plan_id, path: plan::file_name(&markdown), busy: false, error: None });
            }
            PlanMsg::Mode(thread_id, plan) => {
                self.plan_mode(&thread_id, plan);
                return iced::widget::operation::focus(COMPOSER_ID);
            }
            PlanMsg::ToggleMode => {
                let Some(thread) = self.active_thread.as_deref().and_then(|id| self.thread(id)) else { return Task::none() };
                return self.plan_update(PlanMsg::Mode(thread.id.clone(), !thread.plan_mode));
            }
            PlanMsg::ImplementNew => {
                self.popup = None;
                return self.implement_in_new_thread();
            }
            PlanMsg::SavePath(path) => {
                if let Some(save) = self.plan_save.as_mut().filter(|s| !s.busy) {
                    save.path = path;
                    save.error = None;
                }
            }
            PlanMsg::Save => {
                let Some(save) = self.plan_save.as_ref().filter(|s| !s.busy) else { return Task::none() };
                let relative = save.path.trim().to_owned();
                let root = self.thread_dir(&save.thread_id);
                let words = self.thread(&save.thread_id).and_then(|t| t.plan(&save.plan_id)).map(|p| plan::export(&p.markdown));
                let file = match (&root, words) {
                    (Some(root), Some(words)) if !relative.is_empty() => plan::workspace_file(root, &relative).map(|file| (file, words)).ok_or_else(|| format!("Workspace file path must be relative to the project root: {relative}")),
                    (Some(_), Some(_)) => Err("Enter a workspace path".to_owned()),
                    _ => Err("This thread does not have a workspace path to save into.".to_owned()),
                };
                let Some(save) = self.plan_save.as_mut() else { return Task::none() };
                match file {
                    Ok((file, words)) => {
                        (save.busy, save.error) = (true, None);
                        return Task::perform(write_plan(file, words, relative), |r| Msg::Plan(PlanMsg::Saved(r)));
                    }
                    Err(why) => save.error = Some(why),
                }
            }
            PlanMsg::Saved(Ok(path)) => {
                self.plan_save = None;
                self.say(Tone::Good, "Plan saved to workspace", path);
            }
            PlanMsg::Saved(Err(e)) => {
                if let Some(save) = &mut self.plan_save {
                    (save.busy, save.error) = (false, Some(format!("Could not save plan: {e}")));
                }
            }
            PlanMsg::SaveClose => {
                if self.plan_save.as_ref().is_some_and(|s| !s.busy) {
                    self.plan_save = None;
                }
            }
        }
        Task::none()
    }

    /// The plan the open menu is of: its thread, its id and its words. The menu closes.
    fn plan_picked(&mut self) -> Option<(String, String, String)> {
        let menu = self.plan_menu.take()?;
        let markdown = self.thread(&menu.thread_id)?.plan(&menu.plan_id)?.markdown.clone();
        Some((menu.thread_id, menu.plan_id, markdown))
    }

    /// Folds one agent event into the thread's messages and markdown cache.
    fn apply_event(&mut self, thread_id: &str, ev: AgentEvent) {
        // The agent took its prompt in, and with it what that carried of the talk before. What it
        // says at rest, or in a turn that it began itself, answers no prompt.
        let told = !self.untold_turns.contains(thread_id);
        let rests = self.resting.contains_key(thread_id);
        if ev.heard()
            && !rests
            && let Some(t) = self.store.state.threads.iter_mut().find(|t| t.id == thread_id && !background::woke(&t.messages))
        {
            marks::copied(t, told);
            if told {
                t.seed = None;
                polaris_core::lineage::heard(t);
            }
            if self.live.get_mut(thread_id).is_some_and(|l| std::mem::take(&mut l.lost)) {
                t.background.clear();
            }
        }
        match &ev {
            // How far it came in its session is noted beside the conversation, for "Edit from here"
            // and for forks. Not where it was not told all: a copy that ends there would not know
            // it either.
            AgentEvent::Mark(point) => {
                let who = self.live.get(thread_id).map(|l| l.who.provider);
                if let Some(t) = self.store.thread_mut(thread_id) {
                    marks::copied(t, told);
                    if told {
                        marks::note(t, who.unwrap_or(t.provider), point.clone());
                    }
                }
                return;
            }
            // What the agent asks is not part of the conversation: it stands over the composer
            // until it is answered.
            AgentEvent::Ask(ask) => {
                self.stream_end(thread_id);
                let list = self.asks.entry(thread_id.to_owned()).or_default();
                if ask.later {
                    list.push(ask.clone());
                    if let Some(t) = self.store.thread_mut(thread_id) {
                        t.open_questions.push(polaris_core::questions::Open { id: ask.id.clone(), questions: ask.questions.clone() });
                        self.save_soon = true;
                    }
                } else {
                    // What the agent waits on comes before what it does not.
                    let at = list.iter().position(|a| a.later).unwrap_or(list.len());
                    list.insert(at, ask.clone());
                }
                self.sync_questions(thread_id);
                // What is asked takes the place of the list of steps, which comes back folded.
                self.fold_tasks(thread_id);
                return;
            }
            AgentEvent::Work(work) => return self.note_work(thread_id, work.clone()),
            // Neither is the agent's list of steps: the composer shows it while the turn runs.
            AgentEvent::Todo(op) => {
                self.stream_end(thread_id);
                self.todos.entry(thread_id.to_owned()).or_default().apply(op.clone(), now_ms());
                return;
            }
            // A task gets its number with the result of the call that made it. The result
            // itself goes on into the conversation.
            AgentEvent::ToolResult { id, output, is_error } => {
                if let Some(list) = self.todos.get_mut(thread_id) {
                    list.result(id, output, *is_error, now_ms());
                }
            }
            AgentEvent::AskGone(id) => {
                self.answered.retain(|(thread, ask)| thread != thread_id || ask != id);
                self.asks_kept(thread_id, |ask| ask.id != *id);
                self.sync_questions(thread_id);
                return;
            }
            AgentEvent::Allowed(rules) => {
                let list = self.allowed.entry(thread_id.to_owned()).or_default();
                for rule in rules {
                    if !list.contains(rule) {
                        list.push(rule.clone());
                    }
                }
                return;
            }
            AgentEvent::Model(m) => {
                if let Some(l) = self.live.get_mut(thread_id) {
                    l.model = Some(m.clone());
                }
                self.reported_model.insert(thread_id.to_owned(), m.clone());
                return;
            }
            AgentEvent::Commands(list) => {
                self.thread_told_commands(thread_id, list.clone());
                return;
            }
            AgentEvent::OpenCodeContext { used, window, cache_hit } => {
                self.note_context(thread_id, Some(*used), *window);
                self.panel.cache_hit.insert(thread_id.to_owned(), *cache_hit);
                return;
            }
            AgentEvent::Context { used, window } => {
                self.note_context(thread_id, *used, *window);
                return;
            }
            AgentEvent::Cost { model, cost_usd, input_tokens, output_tokens } => {
                if let Some((project_id, provider)) = self.thread(thread_id).map(|t| (t.project_id.clone(), self.live.get(thread_id).map_or(t.provider, |l| l.who.provider))) {
                    self.store.state.usage_log.push(UsageRecord {
                        at: now_secs(),
                        project_id,
                        provider,
                        model: model.clone(),
                        cost_usd: *cost_usd,
                        input_tokens: *input_tokens,
                        output_tokens: *output_tokens,
                        thread: Some(thread_id.to_owned()),
                    });
                    self.persist();
                }
                return;
            }
            _ => {}
        }
        // What a subagent does while its agent rests is no news of the thread.
        if !rests {
            self.touch_lead(thread_id, false);
        }
        self.track_live(thread_id, &ev);
        self.markdown_for(thread_id);
        // The agent thinks, does something, hands in a plan, fails or is done: whatever it was
        // writing is all there. (So is it when it asks or notes a step, above.) What a subagent
        // does, or a call's result, can come while it writes.
        let ends = matches!(ev, AgentEvent::Said | AgentEvent::ToolUse { .. } | AgentEvent::Plan { .. } | AgentEvent::PlanSoFar { .. } | AgentEvent::Compaction(_) | AgentEvent::Error(_) | AgentEvent::Done | AgentEvent::Rests);
        if ends || matches!(ev, AgentEvent::Thinking(_)) {
            self.stream_end(thread_id);
        }
        // So is what it was thinking, once it says something, too.
        if (ends || matches!(ev, AgentEvent::Text(_))) && let Some(l) = self.live.get_mut(thread_id) {
            l.thought = None;
        }
        let streaming = self.settings().response_streaming;
        let turn = self.live.get(thread_id).map(|l| l.who.clone());
        let Some(t) = self.store.state.threads.iter_mut().find(|t| t.id == thread_id) else { return };
        let cache = self.md.entry(thread_id.to_owned()).or_default();
        while cache.len() < t.messages.len() {
            cache.push(None);
        }
        if !rests {
            t.updated_at = now_secs();
        }
        match ev {
            AgentEvent::Session(id) => takeover::session(t, &turn.unwrap_or_else(|| Who::of(t)), id),
            AgentEvent::Text(s) => {
                let on = crate::turns::goes_on(&t.messages, self.streams.writing(thread_id), |m| matches!(m, Message::Assistant { .. }));
                // What sets a message apart from the one before it is nothing to begin one with.
                let s = if on.is_some() { &s } else { s.trim_start_matches('\n') };
                let at = on.unwrap_or(t.messages.len());
                if on.is_none() && !s.is_empty() {
                    t.messages.push(Message::Assistant { text: String::new(), at: Some(now_secs()) });
                    cache.push(Some(crate::chat::Reply::parse("")));
                }
                if let Some(Message::Assistant { text, .. }) = t.messages.get_mut(at) {
                    let before = text.len();
                    text.push_str(s);
                    // The thread has every word; how much of it is drawn is for `streams` to say.
                    self.streams.wrote(thread_id, at, before, streaming, text, cache.get_mut(at).and_then(Option::as_mut), crate::streamed::now());
                }
            }
            AgentEvent::Said => {}
            AgentEvent::Thinking(s) => {
                let live = self.live.get_mut(thread_id);
                let on = crate::turns::goes_on(&t.messages, live.as_ref().and_then(|l| l.thought), |m| matches!(m, Message::Thinking { .. }));
                let at = on.unwrap_or(t.messages.len());
                if let Some(live) = live {
                    live.thought = Some(at);
                }
                match t.messages.get_mut(at) {
                    Some(Message::Thinking { text }) => {
                        text.push_str(&s);
                        // It is open, or was.
                        if let Some(md) = cache.get_mut(at).and_then(Option::as_mut) {
                            md.push_str(&s, text);
                        }
                    }
                    _ => {
                        t.messages.push(Message::Thinking { text: s });
                        cache.push(None);
                    }
                }
            }
            // The step made for a question it asked, when it was answered.
            AgentEvent::ToolUse { id, .. } if polaris_core::questions::made(t, &id) => {}
            AgentEvent::ToolUse { id, name, summary } => {
                t.messages.push(Message::Tool { id, name, summary, output: None, is_error: false });
                cache.push(None);
            }
            AgentEvent::ToolAbout { id, summary: words } => {
                if let Some(Message::Tool { summary, .. }) = polaris_core::subagent::step(&mut t.messages, &id) {
                    *summary = words;
                }
            }
            AgentEvent::ToolResult { id, output, is_error } => {
                // A plan that was taken in is refused only so that the turn ends there: no failure.
                let is_error = is_error && t.plan(&id).is_none();
                if let Some(Message::Tool { output: o, is_error: e, .. }) = polaris_core::subagent::step(&mut t.messages, &id) {
                    (*o, *e) = (Some(output), is_error);
                }
                // The call that started a subagent: with its result a foreground agent is done.
                t.sub_result(&id, is_error, now_secs());
            }
            // What a subagent did is kept with the subagent (`subagent.rs`), not in the reply.
            AgentEvent::Sub { parent, event } => {
                t.sub_event(&parent, *event);
                let parent = t.sub_named(&parent).map(|s| s.id.as_str());
                if self.sub_open.as_ref().is_some_and(|(owner, id)| owner == thread_id && Some(id.as_str()) == parent) {
                    self.sub_md_refresh();
                }
            }
            AgentEvent::SubState { id, state } => t.sub_state(&id, state, now_secs()),
            // A plan stands at the step that handed it in (one is made for a plan without), and
            // from its first line on where it shows as it is written.
            AgentEvent::Plan { .. } | AgentEvent::PlanSoFar { .. } => {
                let whole = matches!(ev, AgentEvent::Plan { .. });
                let (AgentEvent::Plan { id, markdown } | AgentEvent::PlanSoFar { id, markdown }) = ev else { return };
                let id = if id.is_empty() { format!("plan-{}", t.plans.len() + 1) } else { id };
                // Every agent has a name of its own for it.
                let hands_in = "ExitPlanMode".to_owned();
                match t.messages.iter_mut().find(|m| matches!(m, Message::Tool { id: step, .. } if *step == id)) {
                    Some(Message::Tool { name, .. }) => *name = hands_in,
                    _ => {
                        t.messages.push(Message::Tool { id: id.clone(), name: hands_in, summary: String::new(), output: None, is_error: false });
                        cache.push(None);
                    }
                }
                if whole { t.propose(&id, markdown) } else { t.propose_so_far(&id, markdown) }
                // The other plans' words are as they were.
                let parsed = self.plan_md.entry(thread_id.to_owned()).or_default();
                parsed.truncate(t.plans.len());
                for (at, plan) in t.plans.iter().enumerate() {
                    match parsed.get_mut(at) {
                        Some(known) if plan.id == id => *known = crate::chat::PlanMd::parse(plan),
                        Some(_) => {}
                        None => parsed.push(crate::chat::PlanMd::parse(plan)),
                    }
                }
            }
            AgentEvent::Error(text) => {
                t.messages.push(Message::Error { text });
                cache.push(None);
            }
            AgentEvent::Compaction(news) => {
                if compaction::note(&mut t.messages, news) {
                    cache.push(None);
                }
                t.context = compaction::left(t.context, news, now_secs());
            }
            AgentEvent::Planning(planning) => t.planning = planning,
            AgentEvent::Done => self.finish_turn(thread_id, false),
            AgentEvent::Rests => self.rest(thread_id),
            AgentEvent::Work(_) | AgentEvent::Wakes(_) | AgentEvent::Model(_) | AgentEvent::Cost { .. } | AgentEvent::Context { .. } | AgentEvent::OpenCodeContext { .. } | AgentEvent::Ask(_) | AgentEvent::AskGone(_) | AgentEvent::Allowed(_) | AgentEvent::Todo(_) | AgentEvent::Commands(_) | AgentEvent::Mark(_) => {}
        }
    }

    /// What an agent said about its context window: how much is in it, or how large it is.
    fn note_context(&mut self, thread_id: &str, used: Option<u64>, window: Option<u64>) {
        let turn = self.live.get(thread_id).map(|l| l.who.clone());
        let Some(t) = self.store.thread_mut(thread_id).filter(|t| turn.is_none_or(|who| who.same(&Who::of(t)))) else { return };
        let known = t.context;
        t.context = match used {
            Some(used) => Some(ContextUse { used, window: window.or(known.and_then(|c| c.window)), at: now_secs() }),
            None => known.map(|c| ContextUse { window: window.or(c.window), ..c }),
        };
        self.save_soon = true;
    }

    /// Notes what a running turn is doing now (read by the Discord card).
    fn track_live(&mut self, thread_id: &str, ev: &AgentEvent) {
        let Some(l) = self.live.get_mut(thread_id) else { return };
        let tool = match ev {
            AgentEvent::ToolUse { name, .. } => Some(name.clone()),
            AgentEvent::Text(_) if l.tool.as_deref() != Some("Writing") => Some("Writing".into()),
            // The orb goes by the word "compact" (`orb_view::state_of`).
            AgentEvent::Compaction(polaris_core::compaction::Compaction::Running) => Some("Compacting context".into()),
            AgentEvent::Thinking(_) | AgentEvent::ToolResult { .. } | AgentEvent::Compaction(_) if !l.thinking => None,
            _ => return,
        };
        (l.thinking, l.tool, l.since) = (tool.is_none(), tool, now_secs());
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

/// The model the Discord card names: what the running turn's agent reported, else the
/// thread's pick, else what its agent last reported, else the provider's default. Never the
/// usage log: a Claude turn logs its side models (Haiku) too, so its newest entry is often not
/// the model in use. A model with a nickname goes by it here too.
fn card_model(st: &Settings, provider: ProviderKind, live: Option<&str>, picked: Option<&str>, reported: Option<&str>) -> String {
    st.model_label(provider, live.or(picked).or(reported))
}

/// Reads the agent CLIs' transcripts off the UI thread.
fn scan_sessions() -> Task<Msg> {
    Task::perform(async { tokio::task::spawn_blocking(polaris_core::import::scan_sessions).await.unwrap_or_default() }, Msg::SessionsScanned)
}

/// Listens for Polaris being started again while this window is open.
fn started_again() -> Task<Msg> {
    let stream = iced::stream::channel(1, async |mut out: iced::futures::channel::mpsc::Sender<Msg>| {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            if let Some(folder) = polaris_core::instance::asked() {
                let _ = out.send(Msg::Asked(folder)).await;
            }
        }
    });
    Task::run(stream, |m| m)
}

/// A composer's text as a stored draft: nothing when it is only blank lines.
/// (`text_editor` always ends its text with a line break.)
fn draft_of(text: &str) -> String {
    if text.trim().is_empty() { String::new() } else { text.strip_suffix('\n').unwrap_or(text).to_owned() }
}

/// Whether a Claude limit counts for `model`: one that names a model ("Weekly · Opus") only for
/// the models that go by that name.
fn limit_applies(label: &str, model: &str) -> bool {
    label.split_once(" · ").is_none_or(|(_, of)| model.contains(&of.to_ascii_lowercase().replace([' ', '.'], "-")))
}

/// An agent's error that means the plan's usage ran out (Claude, Codex and OpenCode word it differently).
pub fn is_limit_error(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    ["usage limit", "rate limit", "limit reached", "hit your limit", "out of usage", "quota", "limit will reset"].iter().any(|k| t.contains(k))
}

/// First line of the prompt, shortened, as the thread title.
/// Asks where a plan goes and writes it there: the file's name, or nothing when the dialog was
/// closed. Where the system has no dialog it goes to the downloads folder, under a free name.
async fn download_plan(name: String, words: String) -> Result<Option<String>, String> {
    use polaris_core::platform::{self, SaveAs};
    let file = match platform::save_as("Save plan", &name).await {
        SaveAs::Picked(file) => file,
        SaveAs::Cancelled => return Ok(None),
        SaveAs::NoDialog => platform::free_name(&platform::downloads(), &name),
    };
    std::fs::write(&file, words).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(Some(file.file_name().map_or_else(|| file.display().to_string(), |n| n.to_string_lossy().into_owned())))
}

/// Writes a plan into the workspace, making the folders on the way. Gives back the path as it
/// was typed.
async fn write_plan(file: PathBuf, words: String, relative: String) -> Result<String, String> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&file, words).map_err(|e| e.to_string())?;
    Ok(relative)
}

/// What a key means wherever focus is: a shortcut, Escape, the palette's and the tuner's keys.
/// One of the two listeners of the window (`App::subscription`); the screenshot puppet calls
/// both for the keys of its script, so a scripted key goes the way a real one does.
pub(crate) fn hear_keys(ev: event::Event, status: event::Status, _window: iced::window::Id) -> Option<Msg> {
    match ev {
        // A terminal with the focus owns all keys but a few.
        event::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, text, repeat, .. }) if crate::term_view::focused().is_some() => {
            let own = || crate::term_keys::own(&key, modifiers).map(|own| Msg::Term(TermMsg::Key(own)));
            crate::keys::everywhere(&key, modifiers, text.as_deref()).map(Msg::Shortcut).or_else(own).filter(|_| !repeat)
        }
        // So does a web page.
        event::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, text, repeat, .. }) if crate::page_view::focused().is_some() => {
            let own = || crate::page_keys::own(&key, modifiers).map(|own| Msg::Web(WebMsg::Key(own)));
            crate::keys::everywhere(&key, modifiers, text.as_deref()).map(Msg::Shortcut).or_else(own).filter(|_| !repeat)
        }
        event::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, text, repeat, .. }) => {
            use iced::keyboard::key::Named;
            // Held down it is one shortcut: a sentence put in twenty times, or a panel that opens
            // and closes as often, is nobody's wish.
            if let Some(keys) = crate::keys::combo(&key, modifiers, text.as_deref()) {
                return (!repeat).then_some(Msg::Combo(keys, status == event::Status::Ignored));
            }
            let iced::keyboard::Key::Named(named) = key else { return None };
            match named {
                Named::Enter if modifiers.is_empty() => (status == event::Status::Ignored && !repeat).then_some(Msg::Confirm),
                Named::Escape => Some(Msg::Escape),
                Named::ArrowDown => Some(Msg::Palette(crate::palette::PaletteMsg::Move(1))),
                Named::ArrowUp => Some(Msg::Palette(crate::palette::PaletteMsg::Move(-1))),
                Named::ArrowRight => Some(Msg::TuneStep(1)),
                Named::ArrowLeft => Some(Msg::TuneStep(-1)),
                Named::Home => Some(Msg::TuneEnd(false)),
                Named::End => Some(Msg::TuneEnd(true)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The other listener: the pointer, the keys no field took, and files dropped on the window.
pub(crate) fn hear_rest(ev: event::Event, status: event::Status, _window: iced::window::Id) -> Option<Msg> {
    match ev {
        event::Event::Mouse(mouse::Event::CursorMoved { position }) => Some(Msg::CursorMoved(position)),
        // Letting go ends a drag of the right panel's edge, wherever the pointer is.
        event::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => Some(Msg::Panel(crate::panel::PanelMsg::Drag(false))),
        // The thumb buttons of a mouse. Over a web page they are for that.
        event::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Back | mouse::Button::Forward)) if crate::page_view::pointed() => None,
        event::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Back)) => Some(Msg::NavBack),
        event::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Forward)) => Some(Msg::NavForward),
        // Printable keys no focused widget used: they belong in the composer.
        event::Event::Keyboard(iced::keyboard::Event::KeyPressed { text: Some(txt), modifiers, .. })
            if status == event::Status::Ignored
                && !modifiers.control()
                && !modifiers.alt()
                && !modifiers.logo()
                && txt.chars().all(|c| !c.is_control()) =>
        {
            Some(Msg::TypeAhead(txt.to_string()))
        }
        event::Event::Window(iced::window::Event::Focused) => Some(Msg::WindowFocus(true)),
        event::Event::Window(iced::window::Event::Unfocused) => {
            crate::keys::hold(iced::keyboard::Modifiers::empty());
            Some(Msg::WindowFocus(false))
        }
        event::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(held)) => crate::keys::hold(held).map(Msg::Leads),
        event::Event::Window(iced::window::Event::FileDropped(path)) => Some(Msg::AttachPaths(vec![path])),
        event::Event::Window(iced::window::Event::FileHovered(_)) => Some(Msg::DropHover(true)),
        event::Event::Window(iced::window::Event::FilesHoveredLeft) => Some(Msg::DropHover(false)),
        _ => None,
    }
}

/// What can be open over the window and closed with Escape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layer {
    /// A thread on its way from the sidebar to one side of the chat.
    Drag,
    /// Settings is listening for a shortcut: Escape is its "never mind".
    KeywordListen,
    Palette,
    /// A picture shown large.
    Viewer,
    Fresh,
    ModelMenu,
    Popup,
    /// "Edit from here?"
    Rewind,
    /// "Close terminal?"
    TermClose,
    /// "Connect Roblox Studio".
    Roblox,
    /// The dialog of a project's action is listening for its shortcut.
    ScriptListen,
    /// The dialog that adds or edits a project's action.
    Script,
    PlanSave,
    /// Commit, push or merge: a question before it.
    Ship,
    NewPull,
    Add,
    PlanMenu,
    Filter,
    /// The menu of a file.
    FileMenu,
    LinkMenu,
    /// That of a terminal.
    TermMenu,
    /// The list of a web page's field.
    PageList,
    ThreadMenu,
    ProjectMenu,
    /// The menu of a keyword's chip.
    KeywordMenu,
    /// The field for a comment on a quote.
    Comment,
    /// The list of stashed prompts over the composer.
    Stash,
    /// What a web page asks, while the keys are its own.
    PageAsk,
    /// The field in the place of a thread's title.
    Naming,
    /// Threads of the sidebar are picked: Escape lets go of them.
    Picked,
    /// Under everything: the keyword strip's own field.
    KeywordField,
}

/// The topmost of the layers that are open, in the order `view.rs` stacks them: the one Escape
/// closes.
fn topmost(open: impl Fn(Layer) -> bool) -> Option<Layer> {
    use Layer::*;
    [Drag, KeywordListen, ScriptListen, Palette, Viewer, Fresh, ModelMenu, Popup, Script, Roblox, TermClose, Rewind, PlanSave, Ship, NewPull, Add, PlanMenu, Filter, PageList, TermMenu, FileMenu, LinkMenu, ThreadMenu, ProjectMenu, KeywordMenu, Comment, Stash, PageAsk, Naming, Picked, KeywordField].into_iter().find(|layer| open(*layer))
}

#[cfg(test)]
mod frost_tests {
    use super::*;

    #[test]
    fn the_window_opens_at_the_size_it_had() {
        let size = |forced, saved| {
            let s = opening_size(forced, saved);
            (s.width, s.height)
        };
        assert_eq!(size(None, None), (1280.0, 820.0));
        assert_eq!(size(None, Some((1600.0, 900.0))), (1600.0, 900.0));
        assert_eq!(size(None, Some((200.0, 900.0))), (1280.0, 820.0), "too small to be right");
        assert_eq!(size(Some("1366x768"), Some((1600.0, 900.0))), (1366.0, 768.0));
        assert_eq!(size(Some("wide"), Some((1600.0, 900.0))), (1600.0, 900.0));
    }

    #[test]
    fn escape_closes_what_is_on_top() {
        assert_eq!(topmost(|_| false), None, "nothing open: Escape is nobody's");
        assert_eq!(topmost(|l| l == Layer::ProjectMenu), Some(Layer::ProjectMenu));
        // The field of the keyword strip is part of the page: Escape closes it last of all.
        assert_eq!(topmost(|l| matches!(l, Layer::KeywordField | Layer::KeywordMenu)), Some(Layer::KeywordMenu));
        assert_eq!(topmost(|l| matches!(l, Layer::KeywordField | Layer::ThreadMenu)), Some(Layer::ThreadMenu));
        // A model's menu is over the picker it was opened from.
        assert_eq!(topmost(|l| matches!(l, Layer::Popup | Layer::ModelMenu)), Some(Layer::ModelMenu));
        // A pop-up opened from a dialog goes before the dialog, and the palette before everything.
        assert_eq!(topmost(|l| matches!(l, Layer::Popup | Layer::NewPull | Layer::ThreadMenu)), Some(Layer::Popup));
        assert_eq!(topmost(|l| matches!(l, Layer::Add | Layer::Filter)), Some(Layer::Add));
        // A plan's menu is under the dialogs, and the dialog that saves a plan over them.
        assert_eq!(topmost(|l| matches!(l, Layer::PlanMenu | Layer::ThreadMenu)), Some(Layer::PlanMenu));
        assert_eq!(topmost(|l| matches!(l, Layer::PlanSave | Layer::Add | Layer::PlanMenu)), Some(Layer::PlanSave));
        // A thread on its way beside another one is let go of before anything else.
        assert_eq!(topmost(|_| true), Some(Layer::Drag));
        // While Settings listens for a shortcut, Escape ends that next.
        let open = |but: &'static [Layer]| topmost(move |l| !but.contains(&l));
        assert_eq!(open(&[Layer::Drag]), Some(Layer::KeywordListen));
        // So does the dialog of a project's action, which stays open after that.
        assert_eq!(open(&[Layer::Drag, Layer::KeywordListen]), Some(Layer::ScriptListen));
        assert_eq!(open(&[Layer::Drag, Layer::KeywordListen, Layer::ScriptListen]), Some(Layer::Palette));
        assert_eq!(topmost(|l| matches!(l, Layer::Script | Layer::ThreadMenu)), Some(Layer::Script));
        assert_eq!(topmost(|l| matches!(l, Layer::Viewer | Layer::Popup)), Some(Layer::Viewer));
        assert_eq!(topmost(|l| matches!(l, Layer::Stash | Layer::KeywordField)), Some(Layer::Stash));
        assert_eq!(topmost(|l| matches!(l, Layer::Comment | Layer::KeywordField)), Some(Layer::Comment));
        assert_eq!(topmost(|l| matches!(l, Layer::FileMenu | Layer::KeywordField)), Some(Layer::FileMenu));
        // So is the field in the place of a thread's title.
        assert_eq!(topmost(|l| matches!(l, Layer::Naming | Layer::ThreadMenu)), Some(Layer::ThreadMenu));
        assert_eq!(topmost(|l| l == Layer::Naming), Some(Layer::Naming));
        assert_eq!(topmost(|l| matches!(l, Layer::Picked | Layer::ThreadMenu)), Some(Layer::ThreadMenu));
        // What a web page asks is part of it: any menu goes first.
        assert_eq!(topmost(|l| matches!(l, Layer::PageAsk | Layer::ThreadMenu)), Some(Layer::ThreadMenu));
        assert_eq!(topmost(|l| matches!(l, Layer::PageAsk | Layer::PageList)), Some(Layer::PageList));
    }

    #[test]
    fn the_card_names_the_model_in_use() {
        let (c, st) = (ProviderKind::Claude, Settings::default());
        // A running turn: what the agent reported beats the pick.
        assert_eq!(card_model(&st, c, Some("claude-opus-5-6"), Some("claude-sonnet-5-6"), None), "Claude Opus 5.6");
        // Between turns: the pick, else what the agent last reported, else the default.
        assert_eq!(card_model(&st, c, None, Some("claude-fable-5-2"), Some("claude-opus-5-6")), "Claude Fable 5.2");
        assert_eq!(card_model(&st, c, None, None, Some("claude-opus-5-6")), "Claude Opus 5.6");
        assert_eq!(card_model(&st, c, None, None, None), catalog::model_name(c, None));
    }

    #[test]
    fn the_card_names_a_model_by_its_nickname() {
        use polaris_core::discord::{Snapshot, Status, render};
        let (c, mut st) = (ProviderKind::Claude, Settings::default());
        st.set_nickname("claude-opus-5-6", "Big O");
        // What the agent reports for the model (a context tag) is still the model with the nickname.
        assert_eq!(card_model(&st, c, Some("claude-opus-5-6[1m]"), None, None), "Big O");
        assert_eq!(card_model(&st, c, None, Some("claude-fable-5-2"), None), "Claude Fable 5.2");
        let card = render(&Snapshot { status: Some(Status::Working), model: card_model(&st, c, None, Some("claude-opus-5-6"), None), ..Default::default() });
        assert_eq!(card.details, "Working with Big O");
        // Taken away again, the card is back to the model's own name.
        st.set_nickname("claude-opus-5-6", "");
        assert_eq!(card_model(&st, c, None, Some("claude-opus-5-6"), None), "Claude Opus 5.6");
    }

    #[test]
    fn drafts_drop_blank_text() {
        assert_eq!(draft_of("  \n\n"), "");
        assert_eq!(draft_of("hello\nworld\n"), "hello\nworld");
    }

    #[test]
    fn limits_follow_the_model() {
        assert!(limit_applies("Weekly", "claude-sonnet-5-6"));
        assert!(limit_applies("Weekly · Sonnet", "claude-sonnet-5-6"));
        assert!(!limit_applies("Weekly · Opus", "claude-sonnet-5-6"));
        assert!(limit_applies("Weekly · Opus", "claude-opus-5-6"));
        assert!(limit_applies("Weekly · Fable", "claude-fable-5-2") && !limit_applies("Weekly · Fable", "claude-opus-5-6"), "a name this build never heard of");
        assert!(limit_applies("Weekly · Opus 5.6", "claude-opus-5-6"));
        assert!(is_limit_error("Claude AI usage limit reached|1765000000"));
        assert!(is_limit_error("You've hit your usage limit. Try again later."));
        assert!(!is_limit_error("command not found"));
    }

    #[test]
    fn frost_is_a_quarter_size() {
        assert!(frost_picture(8, 8, vec![0; 8 * 8 * 4]).is_some());
        assert!(frost_picture(8, 8, vec![0; 3]).is_none());
    }
}
