//! Everything that can happen in the window, and the small choices it is made of.

use super::*;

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

/// A setting that is picked from a list.
#[derive(Clone, Debug)]
pub enum Set {
    StartPage(StartPage),
    UsageLow(u32),
    DiffColors(DiffColors),
    Contrast(u32),
    PanelMotion(u32),
    Submodules(Submodules),
    /// Nothing: the font of code.
    TerminalFont(Option<String>),
    TerminalSize(u32),
    /// Nothing: the interface font.
    PromptFont(Option<String>),
    PromptSize(u32),
}

#[derive(Clone, Copy, Debug)]
pub enum Flag {
    IsolateNew,
    SidebarArtwork,
    ConfirmDelete,
    ConfirmDeleteThread,
    ConfirmUnpin,
    ConfirmArchive,
    WriteTitles,
    SettleMerged,
    WorktreeFromRemote,
    ProactivePanels,
    WordWrap,
    AutoResume,
    SnoozeLimited,
    LookForUpdates,
    ContinueAfterRestart,
    RightPanel,
    Details,
    Calm,
    FontSmoothing,
    ComposerBeam,
    IdleBeam,
    FoldComposer,
    LiquidMenu,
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
    pub(super) n: u64,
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
    pub(super) draft: (String, Vec<polaris_core::attachment::Attachment>, Vec<Quote>),
}

#[derive(Debug, Clone)]
pub enum Msg {
    Star(crate::companion::Control),
    SelectThread(String),
    Sweep(crate::sweep::SweepMsg),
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
    /// The dashboard is arranged, or something is written on it.
    Board(crate::dashboard::BoardMsg),
    /// A thread gets an icon of its own.
    Icon(crate::own_icons::IconMsg),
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
    /// Calm mode's "Show details" on the page Usage.
    UsageDetails(bool),
    /// Switches line wrap in the code block with this key.
    ToggleWrap(u64),
    /// Cuts the cells of the table with this key to one line, or shows them whole again.
    ToggleCells(u64),
    /// The list a word in the composer asks for (`@`, `/`, `$`).
    Mention(crate::mention::MentionMsg),
    Keyword(crate::keywords::KeywordMsg),
    /// A list of the composer opens (`plus.rs`).
    PutSign(crate::plus::Put),
    /// Talking into the composer, and its settings.
    Voice(crate::voice::VoiceMsg),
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
    Skill(crate::skills_view::SkillMsg),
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
    /// Also the branch of the project's own folder.
    GitLoaded(String, Option<(GitInfo, Option<String>)>),
    ProvidersLoaded(ProviderInfo),
    WindowResized(iced::Size),
    /// Whether the window fills the screen (a Mac tells).
    FullScreen(bool),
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
    /// The pull requests of these worktrees of a project.
    RowPulls(String, Vec<PathBuf>, Result<crate::row_pulls::Marks, String>),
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
    Doc(crate::workspace::DocMsg),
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
    Set(Set),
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
