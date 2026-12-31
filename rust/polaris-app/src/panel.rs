//! The right panel of a chat, laid out as in the Electron app (`RightPanelTabs.tsx`): a pane
//! docked at the window's right, as tall as the window, with a row of tabs on top, one per open
//! surface. With none open it lists the surfaces to open, each with its letter key.
//!
//! The surfaces are what changed (`diff_tab.rs`), the files that are open (`file_tab.rs`),
//! terminals (`terminals.rs`), web pages (`browser_tab.rs`), and this app's own: the project's files
//! (a tree and a search), git (switch branch, each uncommitted file, recent commits), the agents of
//! the thread and of the project, the thread's context and, live, every command the agent runs.

use crate::anim::{Show, To};
use crate::app::*;
use crate::chat::{EDGE, quiet};
use crate::diff_tab::{DiffMsg, Scope};
use crate::file_icons::file_icon;
use crate::file_menu::{FileMsg, Origin};
use crate::fit::fit;
use crate::icons::icon;
use crate::theme::Tokens;
use crate::reorder::{Line, reorder};
use crate::ui::{self, IconBtn, Position, fade};
use crate::uifont::{self, Wrapping, text};
use crate::view::*;
use iced::advanced::widget::operation::{self, Operation, Outcome};
use iced::widget::{Column, Id, Row, column, container, mouse_area, row, scrollable, space, stack};
use iced::{Alignment, Background, Border, Color, Length, Padding, Rectangle, Task, Vector};
use polaris_core::files::Entry;
use polaris_core::git::Commit;
use polaris_core::model::{FileChange, Message, Project, Thread};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

mod agents;
mod files;
mod git;
mod tabs;

use files::*;
pub use git::*;

/// The panel's width until it is dragged, the least it takes, the least it leaves the chat, and
/// the most of the window it takes (`usePreviewPanelInlineSize.ts`).
pub const WIDTH: f32 = 540.0;
pub const MIN_WIDTH: f32 = 360.0;
pub const CHAT_MIN: f32 = 360.0;
const MAX_SHARE: f32 = 0.7;
/// Keeps Activity's "show output" toggles apart from other keys in `App::expanded`.
pub const STEP_KEY: usize = 2_000_000;

/// What a tab of the panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Surface {
    /// The project itself: its folder, version control and threads (`details.rs`).
    Project,
    /// What changed, line by line (`diff_tab.rs`).
    Diff,
    Files,
    Git,
    Agents,
    Context,
    Activity,
    /// What one subagent did. Opened from its row in the timeline, not from the launcher, and
    /// not kept with the layout: which agent it shows is not.
    Subagent,
    /// The windows an agent opened while testing (`testwin.rs`). Not kept with the layout
    /// either: they are gone when the app closes.
    Tests,
    /// A file, by its number (`file_tab.rs`). It is opened from where files are listed.
    File(u32),
    /// Terminals that stand together, by the number of their group (`terminals.rs`); 0 is one
    /// more. They end with the app, so their tabs are not kept either.
    Terminal(u32),
    /// A web page, by the number of its tab (`browser_tab.rs`); 0 is one more. The pages end with
    /// the app too.
    Browser(u32),
}

impl Surface {
    /// In the order the launcher lists them.
    pub const ALL: [Surface; 7] = [Surface::Project, Surface::Diff, Surface::Files, Surface::Git, Surface::Agents, Surface::Context, Surface::Activity];

    /// What the launcher lists: all of them with a new terminal and a new page after the files, and
    /// the test windows where there can be any.
    fn listed() -> impl Iterator<Item = Surface> {
        let (first, rest) = Self::ALL.split_at(3);
        first.iter().copied().chain([Surface::Terminal(0), Surface::Browser(0)]).chain(rest.iter().copied()).chain(cfg!(target_os = "linux").then_some(Surface::Tests))
    }

    /// The name kept in the saved layout.
    pub fn key(self) -> &'static str {
        match self {
            Surface::Project => "project",
            Surface::Diff => "diff",
            Surface::Files => "files",
            Surface::Git => "git",
            Surface::Agents => "agents",
            Surface::Context => "context",
            Surface::Activity => "activity",
            Surface::Subagent => "subagent",
            Surface::Tests => "tests",
            Surface::File(_) => "file",
            Surface::Terminal(_) => "terminal",
            Surface::Browser(_) => "browser",
        }
    }

    pub fn from_key(key: &str) -> Option<Surface> {
        Self::ALL.into_iter().find(|s| s.key() == key)
    }

    pub fn title(self) -> &'static str {
        match self {
            Surface::Project => "Project",
            Surface::Diff => "Diff",
            Surface::Files => "Files",
            Surface::Git => "Git",
            Surface::Agents => "Agents",
            Surface::Context => "Context",
            Surface::Activity => "Activity",
            Surface::Subagent => "Subagent",
            Surface::Tests => "Tests",
            Surface::File(_) => "File",
            Surface::Terminal(_) => "Terminal",
            Surface::Browser(_) => "Browser",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Surface::Project => "info",
            Surface::Diff => "file-diff",
            Surface::Files => "files",
            Surface::Git => "git-branch",
            Surface::Agents => "bot",
            Surface::Context => "gauge",
            Surface::Activity => "activity",
            Surface::Subagent => "bot",
            Surface::Tests => "app-window",
            Surface::File(_) => "file",
            Surface::Terminal(_) => "square-terminal",
            Surface::Browser(_) => "globe",
        }
    }

    /// The key that opens it while the launcher is in sight.
    pub fn letter(self) -> char {
        match self {
            Surface::Project => 'P',
            Surface::Diff => 'D',
            Surface::Files => 'F',
            Surface::Git => 'G',
            Surface::Agents => 'A',
            Surface::Context => 'C',
            Surface::Activity => 'V',
            // Not in the launcher: no key opens them.
            Surface::Subagent | Surface::File(_) => ' ',
            Surface::Terminal(_) => 'T',
            Surface::Browser(_) => 'B',
            Surface::Tests => 'W',
        }
    }

    /// The surface a typed key stands for.
    pub fn for_letter(typed: &str) -> Option<Surface> {
        let mut chars = typed.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else { return None };
        Self::listed().find(|s| s.letter().eq_ignore_ascii_case(&c))
    }
}

/// The widest the panel gets in a window `window` wide whose main area is `row` wide: 70 % of
/// the window, and what leaves the chat its least width `chat`, but never under its own least.
pub fn max_width(window: f32, row: f32, chat: f32) -> f32 {
    MIN_WIDTH.max((window * MAX_SHARE).floor().min(row.floor() - chat))
}

/// The width the panel takes when `wanted` was asked for (0: never dragged).
pub fn fitted_width(wanted: f32, window: f32, row: f32, chat: f32) -> f32 {
    let wanted = if wanted > 0.0 { wanted } else { WIDTH };
    wanted.clamp(MIN_WIDTH, max_width(window, row, chat))
}

/// Takes `closed` out of the tabs, and says which tab is in view after that: the one that took
/// its place, else the one before it.
fn close_tab(tabs: &mut Vec<Surface>, active: Option<Surface>, closed: Surface) -> Option<Surface> {
    let Some(i) = tabs.iter().position(|s| *s == closed) else { return active };
    tabs.remove(i);
    if active == Some(closed) { tabs.get(i).or(tabs.last()).copied() } else { active }
}

#[derive(Debug, Clone)]
pub enum PanelMsg {
    /// Show a surface, in a new tab when it has none.
    Open(Surface),
    Close(Surface),
    /// Close every other tab, those to the right of this one, or all.
    CloseOthers(Surface),
    CloseRight(Surface),
    CloseAll,
    /// Copy where a file or a page is.
    CopyPath(String),
    /// Show a surface under those in sight.
    OpenUnder(Surface),
    /// Show only this surface.
    ShowAlone(Surface),
    /// Take a surface out of those under each other; its tab stays.
    Hide(Surface),
    /// All open tabs under each other, or one at a time.
    ToggleStack,
    /// A surface was dragged to the place of another: (it, the other, that is further on).
    Move(Surface, Surface, bool),
    /// A tab's menu, at the pointer.
    TabMenu(Surface),
    CloseTabMenu,
    /// The panel takes the whole main area, or goes back beside the chat.
    Maximize,
    /// The panel's left edge was grabbed, or let go.
    Drag(bool),
    /// The pointer is at this x of the window while the edge is held.
    DragTo(f32),
    /// The pointer came over a tab, or left it.
    TabHover(Surface, bool),
    /// The pointer came over the file tree, or left it.
    TreeHover(bool),
    /// Open or close a folder in the tree.
    Dir(PathBuf),
    /// Close every open folder of the tree.
    CollapseDirs,
    Listed(PathBuf, Vec<Entry>),
    OpenFile(PathBuf),
    Opened(Result<(), String>),
    /// File search: (project id, text).
    Filter(String, String),
    /// Search results for this text.
    Found(String, Vec<String>),
    /// Open the tree down to this folder and leave the search.
    Reveal(PathBuf),
    /// Branches, commits and changes of a project.
    Loaded(String, GitFacts),
    PickBranch,
    Switch(String, String),
    Switched(String, Result<(), String>),
    MoreCommits,
    /// Activity lists only failed steps.
    FailedOnly,
    Refresh(String),
    /// Another agent in this thread (a tab beside the others): (thread id, agent).
    AddAgent(String, polaris_core::model::ProviderKind),
    /// Add a configured ACP agent as a tab in this thread.
    AddAcpAgent(String, String),
}

#[derive(Default)]
pub struct Panel {
    /// The open surfaces in the order of their tabs, and the one in view.
    pub tabs: Vec<Surface>,
    pub active: Option<Surface>,
    /// The surfaces shown under each other, from the top. Read it through [`Panel::shown`].
    pub stack: Vec<Surface>,
    /// Counts the times a surface of the stack was asked for: each scrolls it into sight.
    pub asked: u64,
    /// The menu of a tab, open at a point of the window.
    pub tab_menu: Option<(Surface, iced::Point)>,
    /// The width it was dragged to (0: never, it takes its usual width).
    pub width: f32,
    /// It fills the main area; the chat is out of sight.
    pub maximized: bool,
    /// Its left edge is held.
    pub dragging: bool,
    /// The tab under the pointer shows its close mark.
    pub tab_hover: Option<Surface>,
    /// The pointer is over the file tree: its guides show.
    pub tree_hover: bool,
    /// The tab that the strip was last scrolled to.
    pub sought: Option<Surface>,
    /// What was looked for in the tree, with another number for each time.
    pub seek: Option<(u64, PathBuf)>,
    pub open_dirs: HashSet<PathBuf>,
    pub listings: HashMap<PathBuf, Vec<Entry>>,
    pub git: HashMap<String, GitFacts>,
    /// The branch list is open.
    pub picking: bool,
    pub switching: bool,
    /// A short result line (text, is an error).
    pub note: Option<(String, bool)>,
    pub cache_hit: HashMap<String, Option<f64>>,
    /// The file search's text, and what it found (`None` while searching).
    pub filter: String,
    pub found: Option<Vec<String>>,
    pub all_commits: bool,
    pub failed_only: bool,
}

impl Panel {
    /// The surfaces in sight, from the top: the tab in view, or several under each other.
    pub fn shown(&self) -> Vec<Surface> {
        match self.active {
            Some(a) if self.stack.len() > 1 && self.stack.contains(&a) => self.stack.clone(),
            active => active.into_iter().collect(),
        }
    }

    pub fn stacked(&self) -> bool {
        self.shown().len() > 1
    }

    /// Shows a surface, in a new tab when it has none: under the others while several are in
    /// sight, else in place of the one in view.
    pub(crate) fn open(&mut self, s: Surface) {
        if self.stacked() {
            return self.open_under(s);
        }
        self.show_alone(s);
    }

    /// Shows a surface under those in sight.
    fn open_under(&mut self, s: Surface) {
        let mut shown = self.shown();
        if !shown.contains(&s) {
            shown.push(s);
        }
        self.show_alone(s);
        self.stack = shown;
        self.asked += 1;
    }

    fn show_alone(&mut self, s: Surface) {
        if !self.tabs.contains(&s) {
            self.tabs.push(s);
        }
        self.stack.clear();
        self.active = Some(s);
    }

    /// Takes a surface out of those in sight; its tab stays.
    fn hide(&mut self, s: Surface) {
        let mut shown = self.shown();
        if shown.len() > 1 {
            self.active = close_tab(&mut shown, self.active, s);
            self.stack = shown;
        }
    }

    pub(crate) fn close(&mut self, s: Surface) {
        self.hide(s);
        self.active = close_tab(&mut self.tabs, self.active, s);
    }

    /// Puts a surface where another is, among the tabs and among those under each other.
    fn move_past(&mut self, s: Surface, other: Surface, after: bool) {
        for list in [&mut self.tabs, &mut self.stack] {
            crate::reorder::move_past(list, &s, &other, after);
        }
    }

    /// Every open tab under each other, or only the one in view again.
    fn toggle_stack(&mut self) {
        self.stack = if self.stacked() { vec![] } else { self.tabs.clone() };
    }
}

fn list_task(dir: PathBuf) -> Task<Msg> {
    let d = dir.clone();
    Task::perform(
        async move { tokio::task::spawn_blocking(move || polaris_core::files::list_dir(&d)).await.unwrap_or_default() },
        move |entries| Msg::Panel(PanelMsg::Listed(dir.clone(), entries)),
    )
}

/// "41.2k" for token counts.
pub fn tokens_short(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{:.1}k", n as f64 / 1_000.0).replace(".0k", "k"),
        _ => format!("{:.2}M", n as f64 / 1_000_000.0).replace(".00M", "M"),
    }
}

/// A file's name and the folder it is in, for two-tone rows.
pub(crate) fn split_path(p: &str) -> (&str, &str) {
    match p.rfind(['/', '\\']) {
        Some(i) => (&p[i + 1..], &p[..i]),
        None => (p, ""),
    }
}

impl App {
    /// Branches, commits, changes and the top folder of a project, read in the background.
    pub fn panel_load(&self, p: &Project) -> Task<Msg> {
        if p.remote.is_some() {
            return Task::none();
        }
        let (id, dir) = (p.id.clone(), self.checkout_path(p).clone());
        // The Computer project is the whole home folder.
        let (d, search) = (dir.clone(), !p.computer);
        let git = Task::perform(
            async move { tokio::task::spawn_blocking(move || read_facts(d, search)).await.unwrap_or_default() },
            move |facts| Msg::Panel(PanelMsg::Loaded(id.clone(), facts)),
        );
        // Open folders are read again too, so the tree follows the agent's edits.
        let mut tasks = vec![git, list_task(dir.clone())];
        tasks.extend(self.panel.open_dirs.iter().filter(|d| d.starts_with(&dir)).cloned().map(list_task));
        Task::batch(tasks)
    }

    /// Opens a folder or file with the system's default program, and says so when that fails.
    pub fn open_in_system(&self, path: PathBuf) -> Task<Msg> {
        Task::perform(polaris_core::platform::open_path_checked(path), |r| Msg::Panel(PanelMsg::Opened(r)))
    }

    pub(crate) fn project_busy(&self, project_id: &str) -> bool {
        self.at_work().any(|tid| self.thread(tid).is_some_and(|t| t.project_id == project_id))
    }

    /// The main area's width as the Electron app counts it: beside the sidebar, up to the strip
    /// along the window's right edge.
    pub(crate) fn main_row(&self) -> f32 {
        let side = if self.sidebar_hidden() { 0.0 } else { SIDEBAR_WIDTH + 1.0 };
        (self.window.width - 2.0 - side - EDGE).max(0.0)
    }

    /// How wide the panel is in this window, its left line included.
    pub(crate) fn panel_width(&self) -> f32 {
        fitted_width(self.panel.width, self.window.width, self.main_row(), self.chat_least())
    }

    /// What the panel leaves the chat at least: room for two threads, where there are two and the
    /// window has it.
    fn chat_least(&self) -> f32 {
        let two = 2.0 * CHAT_MIN + 1.0;
        if self.beside.is_some() && self.main_row() - MIN_WIDTH >= two { two } else { CHAT_MIN }
    }

    /// It can open without taking that from the chat.
    pub(crate) fn panel_has_room(&self) -> bool {
        self.main_row() - self.panel_width() >= self.chat_least()
    }

    /// How wide a surface is: the panel without its own line and the strip along the window's edge.
    /// A card of several has room around it.
    pub(crate) fn surface_room(&self) -> f32 {
        let whole = if self.panel.maximized { self.main_row() } else { self.panel_width() } - EDGE - 2.0;
        if self.panel.stacked() { whole - 18.0 } else { whole }
    }

    pub fn panel_update(&mut self, msg: PanelMsg) -> Task<Msg> {
        use PanelMsg::*;
        if matches!(msg, Close(_) | CloseOthers(_) | CloseRight(_) | CloseAll | CopyPath(_) | OpenUnder(_) | ShowAlone(_) | Hide(_)) {
            self.panel.tab_menu = None;
        }
        match msg {
            PanelMsg::OpenUnder(s) => self.panel.open_under(s),
            PanelMsg::ShowAlone(s) => self.panel.show_alone(s),
            PanelMsg::Hide(s) => self.panel.hide(s),
            PanelMsg::ToggleStack => self.panel.toggle_stack(),
            PanelMsg::Move(s, other, after) => self.panel.move_past(s, other, after),
            PanelMsg::TabMenu(s) => self.panel.tab_menu = Some((s, self.cursor)),
            PanelMsg::CloseTabMenu => self.panel.tab_menu = None,
            PanelMsg::Open(s) => {
                if s == Surface::Diff && !self.panel.tabs.contains(&s) {
                    self.diff_opened();
                }
                if self.popup.as_ref().is_some_and(|p| p.kind == PopupKind::Surfaces) {
                    self.popup = None;
                }
                match s {
                    Surface::Terminal(group) => return self.term_open(group),
                    Surface::Browser(0) => return self.web_new(None),
                    _ => self.panel.open(s),
                }
            }
            PanelMsg::Close(s) => return self.close_asking(vec![s], None),
            PanelMsg::CloseOthers(s) => return self.close_asking(self.panel.tabs.iter().copied().filter(|o| *o != s).collect(), Some(s)),
            PanelMsg::CloseRight(s) => {
                let active = self.panel.active;
                let closed: Vec<Surface> = self.panel.tabs.iter().copied().skip_while(|o| *o != s).skip(1).collect();
                let in_view = active.is_some_and(|a| closed.contains(&a));
                return self.close_asking(closed, in_view.then_some(s));
            }
            PanelMsg::CloseAll => return self.close_asking(self.panel.tabs.clone(), None),
            PanelMsg::CopyPath(path) => return self.copy(path),
            PanelMsg::Maximize => self.panel.maximized = !self.panel.maximized,
            PanelMsg::Drag(held) => {
                self.panel.dragging = held;
                // The same button lets go of the terminals' edge, of a thread, and of the microphone.
                if !held {
                    self.terms.let_go();
                    self.board_drop();
                    return Task::batch([self.voice_let_go(), self.split_drop()]);
                }
            }
            PanelMsg::DragTo(x) => {
                if self.panel.dragging {
                    self.panel.width = fitted_width(self.window.width - 2.0 - EDGE - x, self.window.width, self.main_row(), self.chat_least());
                }
            }
            PanelMsg::TabHover(s, true) => self.panel.tab_hover = Some(s),
            PanelMsg::TabHover(s, false) => {
                if self.panel.tab_hover == Some(s) {
                    self.panel.tab_hover = None;
                }
            }
            PanelMsg::TreeHover(over) => self.panel.tree_hover = over,
            PanelMsg::Dir(dir) => {
                if !self.panel.open_dirs.remove(&dir) {
                    self.panel.open_dirs.insert(dir.clone());
                    return list_task(dir);
                }
            }
            PanelMsg::CollapseDirs => self.panel.open_dirs.clear(),
            PanelMsg::Listed(dir, entries) => {
                self.panel.listings.insert(dir, entries);
            }
            PanelMsg::OpenFile(path) => return self.open_file(path, None, false),
            PanelMsg::Opened(r) => self.panel.note = r.err().map(|e| (format!("Could not open it: {e}"), true)),
            PanelMsg::Filter(id, q) => {
                self.panel.filter = q.clone();
                if q.trim().is_empty() {
                    self.panel.found = Some(vec![]);
                    return Task::none();
                }
                let Some(dir) = self.project(&id).filter(|p| p.remote.is_none()).map(|p| self.checkout_path(p).clone()) else { return Task::none() };
                self.panel.found = None;
                let query = q.clone();
                return Task::perform(
                    async move { tokio::task::spawn_blocking(move || polaris_core::files::search(&dir, &query, FOUND, SEARCH_BUDGET)).await.unwrap_or_default() },
                    move |found| Msg::Panel(PanelMsg::Found(q.clone(), found)),
                );
            }
            // A search typed past keeps only the newest answer.
            PanelMsg::Found(q, found) => {
                if q == self.panel.filter {
                    self.panel.found = Some(found);
                }
            }
            PanelMsg::Reveal(dir) => return self.show_in_tree(&dir),
            PanelMsg::Loaded(id, facts) => {
                self.panel.git.insert(id.clone(), facts);
                return self.pull_facts(&id);
            }
            PanelMsg::PickBranch => self.panel.picking = !self.panel.picking,
            PanelMsg::Switch(id, branch) => {
                self.panel.picking = false;
                self.popup = None;
                if self.project_busy(&id) {
                    self.panel.note = Some(("Wait for the agent to finish before switching branches.".into(), true));
                    return Task::none();
                }
                let Some(dir) = self.project(&id).map(|p| self.checkout_path(p).clone()) else { return Task::none() };
                self.panel.switching = true;
                return Task::perform(
                    async move { tokio::task::spawn_blocking(move || polaris_core::git::switch(&dir, &branch).map(|()| branch)).await.unwrap_or_else(|e| Err(e.to_string())) },
                    move |r| Msg::Panel(PanelMsg::Switched(id.clone(), r.map(|_| ()))),
                );
            }
            PanelMsg::Switched(id, r) => {
                self.panel.switching = false;
                self.panel.note = match &r {
                    Ok(()) => None,
                    Err(e) => Some((if e.is_empty() { "Git could not switch branches.".into() } else { e.clone() }, true)),
                };
                return self.panel_refresh(&id);
            }
            PanelMsg::MoreCommits => self.panel.all_commits = !self.panel.all_commits,
            PanelMsg::FailedOnly => self.panel.failed_only = !self.panel.failed_only,
            PanelMsg::AddAgent(thread_id, provider) => match self.store.add_agent(&thread_id, provider) {
                Ok(tid) => {
                    self.adding_agent = false;
                    self.crew_tab.insert(self.store.state.lead_of(&tid).to_owned(), tid.clone());
                    self.markdown_for(&tid);
                    self.active_thread = Some(tid);
                    self.page = Page::Chat;
                }
                Err(e) => self.panel.note = Some((format!("{e:#}"), true)),
            },
            PanelMsg::AddAcpAgent(id, agent) => match self.store.add_agent(&id, polaris_core::model::ProviderKind::Acp) {
                Ok(tid) => {
                    if let Some(t) = self.store.thread_mut(&tid) {
                        t.model = Some(format!("acp:{agent}"));
                    }
                    self.adding_agent = false;
                    self.crew_tab.insert(self.store.state.lead_of(&tid).to_owned(), tid.clone());
                    self.persist();
                    self.markdown_for(&tid);
                    self.active_thread = Some(tid);
                    self.page = Page::Chat;
                }
                Err(e) => self.panel.note = Some((format!("{e:#}"), true)),
            },
            PanelMsg::Refresh(id) => {
                self.panel.note = None;
                return self.panel_refresh(&id);
            }
        }
        Task::none()
    }

    pub(crate) fn panel_refresh(&self, id: &str) -> Task<Msg> {
        let Some(p) = self.project(id) else { return Task::none() };
        Task::batch([self.panel_load(p), self.read_git(p)])
    }

    /// Agents working in a project now (any thread).
    fn working_in(&self, project_id: &str) -> usize {
        self.running.keys().filter(|id| self.thread(id).is_some_and(|t| t.project_id == project_id)).count()
    }

    // ------------------------------------------------------------- the frame

    /// The panel: a line along its left, the tabs in the title bar's place (with `controls` and
    /// the window's buttons at their end), and under them the surface in view.
    pub(crate) fn right_panel<'a>(&'a self, t: Tokens, p: &'a Project, thread: &'a Thread, controls: El<'a>) -> El<'a> {
        let content: El<'a> = match self.panel.active {
            Some(_) if self.panel.stacked() => self.stack_view(t, p, thread),
            Some(s) => self.surface_view(t, s, p, thread, false),
            None => self.launcher(t, p),
        };
        let mut body = Column::new().push(self.tab_bar(t, p, thread, controls));
        if let Some((note, true)) = &self.panel.note {
            let alert = row![icon("circle-alert", t.s(14.0), t.error_text), text(note.as_str()).size(t.s(12.0)).color(t.error_text).wrapping(Wrapping::WordOrGlyph).width(Length::Fill)].spacing(8);
            body = body.push(container(container(alert).padding([8, 10]).width(Length::Fill).style(move |_| surface(t.error_surface, Color::TRANSPARENT, 8.0))).padding(Padding { top: 0.0, right: 8.0 + EDGE + 1.0, bottom: 8.0, left: 8.0 }));
        }
        // The Electron window keeps a strip along its right edge clear; the surfaces end there too.
        let body = body.push(container(content).width(Length::Fill).height(Length::Fill).padding(Padding { right: EDGE + 1.0, ..Padding::ZERO }));
        let edge = container(space().width(1)).height(Length::Fill).style(move |_| surface(t.border, Color::TRANSPARENT, 0.0));
        row![edge, body].into()
    }

    // ----------------------------------------------------------- the surfaces
}

/// A surface's own bar under the tabs (the Electron app's `data-surface-subheader`): 36 px over a
/// hairline.
pub(crate) fn bar<'a>(t: Tokens, tools: Row<'a, Msg>) -> Column<'a, Msg> {
    column![container(tools.spacing(4).align_y(Alignment::Center)).center_y(t.s(36.0)).padding([0, 8]).width(Length::Fill), ui::rule_of(fade(t.border, 0.6))]
}

/// The same with some room to the list under it.
pub(crate) fn subheader<'a>(t: Tokens, tools: Row<'a, Msg>) -> El<'a> {
    bar(t, tools).push(space().height(4)).into()
}

/// A surface's list: over the height there is, or (`fits`) only as tall as its content.
pub(crate) fn scrolled<'a>(t: Tokens, body: impl Into<El<'a>>, key: u64, fits: bool) -> El<'a> {
    if fits { smooth_fit(t, body, key) } else { container(smooth(t, body, key, false)).height(Length::Fill).into() }
}

/// A quiet line that says how things stand ("Loading files…").
fn note<'a>(t: Tokens, s: &str) -> El<'a> {
    container(text(s.to_owned()).size(t.s(12.0)).color(t.muted_foreground).wrapping(Wrapping::WordOrGlyph)).padding([4, 12]).into()
}

/// The quiet name of a part of a surface, as over a part of a menu.
pub(crate) fn sub<'a>(t: Tokens, s: &'static str) -> El<'a> {
    container(text(s).size(t.s(12.0)).font(uifont::medium()).color(t.muted_foreground)).padding(Padding { top: 6.0, right: 8.0, bottom: 4.0, left: 8.0 }).into()
}

#[cfg(test)]
mod tests;
