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

/// The panel's width until it is dragged, the least it takes, the least it leaves the chat, and
/// the most of the window it takes (`usePreviewPanelInlineSize.ts`).
pub const WIDTH: f32 = 540.0;
pub const MIN_WIDTH: f32 = 360.0;
pub const CHAT_MIN: f32 = 360.0;
const MAX_SHARE: f32 = 0.7;
/// Commits read under the branch, and shown before "Show all".
const COMMITS: usize = 25;
const COMMITS_SHOWN: usize = 8;
/// Changed files listed under Git.
const CHANGED_SHOWN: usize = 40;
/// Entries shown per folder, and rows in the whole tree.
const PER_DIR: usize = 300;
const TREE_ROWS: usize = 800;
/// File search: results kept, and entries walked at most.
const FOUND: usize = 200;
const SEARCH_BUDGET: usize = 60_000;
/// Steps listed under Activity, newest first.
const STEPS: usize = 60;
/// Keeps Activity's "show output" toggles apart from other keys in `App::expanded`.
pub const STEP_KEY: usize = 2_000_000;
/// The file tree (`@pierre/trees` at its compact density): a row's height, the room on each
/// side of the rows, and how far a level steps in.
const TREE_ROW: f32 = 24.0;
const TREE_SIDE: f32 = 18.0;
const TREE_STEP: f32 = 19.0;

/// The strip of tabs, and the open one in it.
const STRIP: &str = "panel-tabs";
const OPEN_TAB: &str = "panel-tab";

/// Between surfaces under each other, and the height a long one keeps at least.
const STACK_GAP: f32 = 10.0;
const STACK_LEAST: f32 = 360.0;
/// The title a stacked card starts with, and the room around the card.
const CARD_HEAD: f32 = 38.0;
const CARD_AROUND: Padding = Padding { left: 8.0, right: 8.0, bottom: STACK_GAP, top: 0.0 };

/// What a tab of the panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Surface {
    /// The project itself: its folder, version control and threads (`details.rs`).
    Project,
    /// What changed, line by line (`diff_page.rs`).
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

/// What git says about a project, read in the background.
#[derive(Debug, Clone, Default)]
pub struct GitFacts {
    /// The folder it is about: the project's, or a worktree of it.
    pub dir: PathBuf,
    /// It is in a repository.
    pub repo: bool,
    /// How its branch stands with the remote.
    pub standing: polaris_core::ship::Standing,
    pub branches: Vec<String>,
    pub commits: Vec<Commit>,
    /// Each uncommitted file.
    pub changes: Vec<FileChange>,
    /// The repository's page on GitHub or a Forgejo server.
    pub web: Option<String>,
    /// The repositories in a folder that is none itself, by their paths from it.
    pub inside: Vec<String>,
}

/// What git knows about a folder. Blocking: each part of it starts git, some more than once.
/// `search`: a folder that is no repository may be searched for some.
fn read_facts(dir: PathBuf, search: bool) -> GitFacts {
    use polaris_core::{git, pulls, ship};
    if !dir.ancestors().any(|d| d.join(".git").exists()) {
        let found = if search { pulls::repos_in(&dir) } else { vec![] };
        return GitFacts { inside: found.iter().map(|d| crate::new_pull::repo_label(&dir, d)).collect(), dir, ..Default::default() };
    }
    let facts = std::thread::scope(|s| {
        let (branches, commits, changes, web) = (s.spawn(|| git::branches(&dir)), s.spawn(|| git::commits(&dir, COMMITS)), s.spawn(|| git::changes(&dir)), s.spawn(|| pulls::web_page(&dir)));
        GitFacts {
            repo: true,
            standing: ship::standing(&dir),
            branches: branches.join().unwrap_or_default(),
            commits: commits.join().unwrap_or_default(),
            changes: changes.join().unwrap_or_default(),
            web: web.join().unwrap_or_default(),
            ..Default::default()
        }
    });
    GitFacts { dir, ..facts }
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

/// Every folder from `root` down to `dir` (both included), for opening the tree to it.
fn chain(root: &std::path::Path, dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = dir.ancestors().take_while(|a| a.starts_with(root) && *a != root).map(|a| a.to_path_buf()).collect();
    out.reverse();
    out
}

/// A tool call. The lines of a compaction and of what woke the agent are kept as one, and are none.
fn is_step(m: &Message) -> bool {
    matches!(m, Message::Tool { .. }) && !polaris_core::compaction::is(m) && !polaris_core::background::is(m)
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

    /// How wide a surface is: the panel without its own line and the strip along the window's edge.
    /// A card of several has room around it.
    pub(crate) fn surface_room(&self) -> f32 {
        let whole = if self.panel.maximized { self.main_row() } else { self.panel_width() } - EDGE - 2.0;
        if self.panel.stacked() { whole - 18.0 } else { whole }
    }

    /// The panel is in sight, its launcher is what it shows, and nothing lies over the window:
    /// a surface's letter opens it.
    fn launcher_listens(&self) -> bool {
        let project = self.active_thread.as_deref().and_then(|id| self.thread(id)).and_then(|th| self.project(&th.project_id));
        let menu = self.popup.as_ref().is_some_and(|p| p.kind == PopupKind::Surfaces);
        let covered = self.modal_open() || self.menu.is_some() || self.thread_menu.is_some() || self.filter_open || (self.popup.is_some() && !menu);
        self.page == Page::Chat && project.is_some() && self.settings().show_right_panel && (self.panel.active.is_none() || menu) && !covered
    }

    /// The surface a key typed outside every field opens: its letter, while the list of surfaces
    /// (or the plus button's menu) is in sight.
    pub(crate) fn launcher_surface(&self, typed: &str) -> Option<Surface> {
        let project = self.active_thread.as_deref().and_then(|id| self.thread(id)).and_then(|th| self.project(&th.project_id))?;
        Surface::for_letter(typed).filter(|s| self.launcher_listens() && self.blocked(*s, project).is_none())
    }

    /// Why a surface cannot be opened for this project, if it cannot.
    fn blocked(&self, s: Surface, p: &Project) -> Option<&'static str> {
        match s {
            Surface::Diff if p.remote.is_some() => Some("Changes are not read on other machines."),
            Surface::Diff if !self.git.contains_key(&p.id) => Some("This project is not a git repository."),
            Surface::Files | Surface::Terminal(_) if p.remote.is_some() => Some("The folder is on another machine."),
            Surface::Git if p.remote.is_some() => Some("Git is not read on other machines."),
            _ => None,
        }
    }

    /// Shows a surface beside the chat, whatever is on screen now.
    pub(crate) fn show_surface(&mut self, s: Surface) {
        (self.page, self.popup) = (Page::Chat, None);
        if !self.settings().show_right_panel {
            self.store.state.settings.show_right_panel = true;
            self.save_soon = true;
        }
        self.panel.open(s);
    }

    /// Gives a new surface the tab next to another one's, also where that belongs to a thread that
    /// is not on screen. `shown`: it is in view.
    pub(crate) fn open_beside(&mut self, from: Surface, new: Surface, shown: bool) {
        if let Some(away) = self.terms.away_with(from) {
            return away.add_beside(from, new);
        }
        let at = self.panel.tabs.iter().position(|s| *s == from).map_or(self.panel.tabs.len(), |at| at + 1);
        self.panel.tabs.insert(at, new);
        if shown {
            self.panel.open(new);
        }
    }

    /// What was in this tab is gone, on whichever thread's screen it is.
    pub(crate) fn close_anywhere(&mut self, s: Surface) {
        if let Some(away) = self.terms.away_with(s) {
            away.forget(s);
        }
        self.close_tabs(vec![s], None);
    }

    /// Closes these tabs, and with the last one the panel. `then`: the tab in view after that.
    pub(crate) fn close_tabs(&mut self, closed: Vec<Surface>, then: Option<Surface>) {
        let before = self.panel.tabs.len();
        for s in closed {
            self.panel.close(s);
            match s {
                Surface::Diff => self.diffs.close(),
                Surface::File(id) => self.files.close(id),
                Surface::Terminal(group) => self.term_group_end(group),
                Surface::Browser(id) => self.web.close(id),
                _ => {}
            }
            if self.panel.tab_hover == Some(s) {
                self.panel.tab_hover = None;
            }
        }
        if let Some(s) = then {
            self.panel.open(s);
        }
        // One of another thread leaves the panel as it is.
        if self.panel.tabs.is_empty() && before > 0 {
            (self.panel.maximized, self.panel.dragging) = (false, false);
            self.store.state.settings.show_right_panel = false;
            self.save_soon = true;
        }
    }

    /// Opens the tree of the project's files down to one of them and brings it into sight.
    pub(crate) fn show_in_tree(&mut self, path: &Path) -> Task<Msg> {
        let Some(root) = self.active_thread.as_deref().and_then(|id| self.thread(id)).and_then(|t| self.project(&t.project_id)).map(|p| self.checkout_path(p).clone()) else {
            return Task::none();
        };
        self.panel.filter.clear();
        self.panel.found = Some(vec![]);
        let dirs = chain(&root, if path.is_dir() { path } else { path.parent().unwrap_or(path) });
        self.panel.open_dirs.extend(dirs.iter().cloned());
        let n = self.panel.seek.as_ref().map_or(0, |(n, _)| *n) + 1;
        self.panel.seek = Some((n, path.to_owned()));
        Task::batch(dirs.into_iter().map(list_task))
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
                // The same button lets go of the terminals' edge, and of a thread.
                if !held {
                    self.terms.let_go();
                    return self.split_drop();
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
        let (pid, dir) = (p.id.clone(), self.checkout_path(p).clone());
        Task::batch([
            self.panel_load(p),
            Task::perform(async move { tokio::task::spawn_blocking(move || polaris_core::git::info(&dir)).await.ok().flatten() }, move |g| Msg::GitLoaded(pid.clone(), g)),
        ])
    }

    /// Agents working in a project now (any thread).
    fn working_in(&self, project_id: &str) -> usize {
        self.running.keys().filter(|id| self.thread(id).is_some_and(|t| t.project_id == project_id)).count()
    }

    /// Runs after every message: another tab that opened comes into sight in the strip.
    pub(crate) fn strip_sync(&mut self) -> Task<Msg> {
        let there = self.page == Page::Chat && self.active_thread.is_some() && self.settings().show_right_panel;
        let open = self.panel.active.filter(|_| there);
        let other = open != std::mem::replace(&mut self.panel.sought, open);
        if other && open.is_some() { iced::advanced::widget::operate(ToOpenTab::default()) } else { Task::none() }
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

    /// The handle over the panel's left line: 8 px to grab, a line that lights up under the
    /// pointer and takes the primary color while it is held (`RightPanelResizeHandle.tsx`).
    pub(crate) fn panel_handle<'a>(&'a self, t: Tokens) -> El<'a> {
        let line = |ink: Color| container(container(space().width(1)).height(Length::Fill).style(move |_| surface(ink, Color::TRANSPARENT, 0.0))).center_x(8).height(Length::Fill);
        let grip: El<'a> = if self.panel.dragging { line(fade(t.primary, 0.6)).into() } else { iced::widget::hover(line(Color::TRANSPARENT), line(t.border)) };
        mouse_area(grip).on_press(Msg::Panel(PanelMsg::Drag(true))).interaction(iced::mouse::Interaction::ResizingHorizontally).into()
    }

    /// The row of tabs, where the title bar is: one chip per open surface and a plus for more.
    /// It drags the window like the rest of the title bar.
    fn tab_bar<'a>(&'a self, t: Tokens, p: &'a Project, thread: &'a Thread, controls: El<'a>) -> El<'a> {
        let mut tabs = Row::new().spacing(4).align_y(Alignment::Center);
        for s in &self.panel.tabs {
            let live = match s {
                Surface::Agents => self.working_in(&p.id) > 0,
                Surface::Activity => self.running.contains_key(&thread.id),
                Surface::Tests => self.tests_open(&thread.id),
                Surface::Subagent => self.sub_shown().is_some_and(|(_, sub)| sub.status == polaris_core::model::SubStatus::Running),
                _ => false,
            };
            let tab = container(self.tab(t, *s, live));
            tabs = tabs.push(if self.panel.active == Some(*s) { tab.id(OPEN_TAB) } else { tab });
        }
        let open = self.popup.as_ref().is_some_and(|p| p.kind == PopupKind::Surfaces);
        let plus = IconBtn::new("plus").small().active(open).on(Msg::OpenPopup(PopupKind::Surfaces)).el(t, "Add panel surface", None, Position::Bottom);
        let plus = crate::anim::probe(plus, |r| Msg::PillAt(PopupKind::Surfaces, r));
        // Several tabs could push the plus out of sight: it then stands beside the strip.
        let mut pinned = None;
        match self.panel.tabs.len() {
            0 => {}
            1 => tabs = tabs.push(plus),
            _ => pinned = Some(plus),
        }
        let line = Line { down: false, grip: f32::INFINITY, side: f32::INFINITY, inset: Padding::ZERO, radius: 8.0, ink: t.primary };
        let tabs = reorder(tabs, self.panel.tabs.clone(), line, |s, other, after| Msg::Panel(PanelMsg::Move(s, other, after)));
        let hidden = scrollable::Scrollbar::new().width(0).scroller_width(0);
        let strip = scrollable(container(tabs).center_y(t.s(BAR))).id(STRIP).direction(scrollable::Direction::Horizontal(hidden)).width(Length::Fill);
        let mut line = Row::new().align_y(Alignment::Center);
        line = if self.panel.maximized && self.sidebar_hidden() {
            // Alone in the window, the panel's bar also holds the sidebar's switch.
            line.push(container(IconBtn::new("panel-left").on(Msg::ToggleSidebar).el(t, "Toggle sidebar", crate::keys::hint(crate::keys::Action::Sidebar), Position::Bottom)).padding(Padding { left: 13.0, right: 11.0, ..Padding::ZERO }))
        } else {
            line.push(space().width(8))
        };
        let mut line = line.push(strip).push(space().width(8));
        if let Some(plus) = pinned {
            let on = self.panel.stacked();
            line = line.push(plus).push(space().width(4)).push(IconBtn::new("rows-3").active(on).on(Msg::Panel(PanelMsg::ToggleStack)).el(t, if on { "Show one tab at a time" } else { "Show all tabs under each other" }, None, Position::Bottom)).push(space().width(4));
        }
        let line = line.push(controls).push(space().width(12)).push(caption_buttons(t));
        mouse_area(container(line).center_y(t.s(BAR)).width(Length::Fill)).on_press(Msg::DragWindow).on_double_click(Msg::ToggleMaximize).into()
    }

    /// What stands for a surface: its icon, and its name. A file, an agent and a page have their
    /// own.
    fn face_of<'a>(&'a self, t: Tokens, s: Surface, size: f32, ink: Color) -> (El<'a>, Cow<'a, str>) {
        let name = match s {
            Surface::File(id) => self.files.get(id).map(|file| Cow::Owned(file.name())),
            Surface::Subagent => self.sub_shown().map(|(_, sub)| Cow::Borrowed(sub.title.as_str())),
            Surface::Terminal(group) => self.terms.title(group).map(Cow::Owned),
            Surface::Browser(id) => self.web.get(id).map(|tab| Cow::Borrowed(tab.title())),
            _ => None,
        };
        let sign = if let Surface::Browser(id) = s { self.web.get(id).and_then(|tab| self.web.sign_of(&tab.place.url)) } else { None };
        match (s, name) {
            (Surface::File(_), Some(name)) => (file_icon(t, &name, size).into(), name),
            (_, Some(name)) if sign.is_some() => (crate::browser_page::sign_view(t, sign, size, ink), name),
            (_, name) => (icon(s.icon(), size, ink).into(), name.unwrap_or(Cow::Borrowed(s.title()))),
        }
    }

    /// One tab: the surface's icon (its close mark under the pointer) and its name. A dot on the
    /// icon says something is going on in it.
    fn tab<'a>(&'a self, t: Tokens, s: Surface, live: bool) -> El<'a> {
        let active = self.panel.shown().contains(&s);
        let hovered = self.panel.tab_hover == Some(s);
        let ink = if active || hovered { t.foreground } else { t.muted_foreground };
        let (mark, name) = self.face_of(t, s, t.s(12.0), ink);
        let glyph: El<'a> = if hovered {
            container(icon("x", t.s(12.0), ink)).center(t.s(16.0)).into()
        } else if live {
            let dot = container(space().width(6).height(6)).style(move |_| surface(ink, Color::TRANSPARENT, 99.0));
            stack![container(mark).center(t.s(16.0)), container(dot).width(t.s(16.0)).height(t.s(16.0)).align_x(Alignment::End).align_y(Alignment::End)].into()
        } else {
            container(mark).center(t.s(16.0)).into()
        };
        let close = quiet(glyph, Msg::Panel(PanelMsg::Close(s)), t.muted, 6.0);
        let most = if matches!(s, Surface::File(_)) { 112.0 } else { 160.0 };
        let name = container(fit(name, t.s(12.0)).color(ink)).max_width(t.s(most));
        let face = row![close, name].spacing(2).align_y(Alignment::Center);
        let chip = quiet(container(face).center_y(t.s(24.0)).padding(Padding { left: 6.0, right: 8.0, ..Padding::ZERO }), Msg::Panel(PanelMsg::Open(s)), fade(t.accent, 0.6), 8.0).selected(active, t.accent, None);
        let chip = mouse_area(chip)
            .on_enter(Msg::Panel(PanelMsg::TabHover(s, true)))
            .on_exit(Msg::Panel(PanelMsg::TabHover(s, false)))
            .on_middle_press(Msg::Panel(PanelMsg::Close(s)))
            .on_right_press(Msg::Panel(PanelMsg::TabMenu(s)));
        // Its name may be cut, and be that of another file or page too.
        match self.place_of(s) {
            Some(place) => ui::tip(t, chip, place, None, Position::Bottom),
            None => chip.into(),
        }
    }

    /// Where a file is, or a page.
    fn place_of(&self, s: Surface) -> Option<String> {
        match s {
            Surface::File(id) => self.files.get(id).map(|file| file.place()),
            Surface::Browser(id) => self.web.get(id).filter(|tab| !tab.is_empty()).map(|tab| tab.place.url.clone()),
            _ => None,
        }
    }

    /// Right-click on a tab: show it under the others or alone, or close it and others.
    pub(crate) fn tab_menu_overlay<'a>(&'a self, t: Tokens, s: Surface, at: iced::Point) -> El<'a> {
        let (shown, tabs) = (self.panel.shown(), &self.panel.tabs);
        let it = |label: &'static str, msg: PanelMsg| ui::item(label).on(Msg::Panel(msg)).el(t);
        let mut rows = vec![];
        if let Some(place) = self.place_of(s) {
            rows.push(it(if matches!(s, Surface::File(_)) { "Copy path" } else { "Copy address" }, PanelMsg::CopyPath(place)));
        }
        if !shown.contains(&s) {
            rows.push(it("Open below", PanelMsg::OpenUnder(s)));
        }
        if self.panel.stacked() {
            rows.push(it("Show only this tab", PanelMsg::ShowAlone(s)));
            if shown.contains(&s) {
                rows.push(it("Hide, keep the tab", PanelMsg::Hide(s)));
            }
        }
        let mut height = 10.0;
        if !rows.is_empty() {
            rows.push(ui::menu_rule(t));
            height += 9.0 - ui::CONTROL;
        }
        // What there is nothing to do for stays in its place, but does nothing.
        rows.push(it("Close", PanelMsg::Close(s)));
        rows.push(ui::item("Close others").on((tabs.len() > 1).then_some(Msg::Panel(PanelMsg::CloseOthers(s)))).el(t));
        rows.push(ui::item("Close to the right").on((tabs.last() != Some(&s)).then_some(Msg::Panel(PanelMsg::CloseRight(s)))).el(t));
        rows.push(it("Close all", PanelMsg::CloseAll));
        height += rows.len() as f32 * ui::CONTROL;
        ui::floating(t, self.window, ui::menu(t, 200.0, rows), at, iced::Size::new(t.s(200.0), t.s(height)), Msg::Panel(PanelMsg::CloseTabMenu))
    }

    /// The surfaces under each other. With more than fit, the whole panel scrolls.
    fn stack_view<'a>(&'a self, t: Tokens, p: &'a Project, thread: &'a Thread) -> El<'a> {
        let shown = self.panel.shown();
        let at = shown.iter().position(|s| self.panel.active == Some(*s)).unwrap_or_default();
        let cards = shown.iter().map(|s| self.stacked_surface(t, *s, p, thread)).collect();
        let room = self.window.height - 2.0 - t.s(BAR) - STACK_GAP;
        let stack = crate::stacked::stacked(cards, room, t.s(STACK_LEAST));
        // A card is held by its title.
        let line = Line { down: true, grip: t.s(CARD_HEAD), side: f32::INFINITY, inset: CARD_AROUND, radius: ui::CARD_RADIUS, ink: t.primary };
        let stack = reorder(stack, shown, line, |s, other, after| Msg::Panel(PanelMsg::Move(s, other, after)));
        let bar = Color { a: 0.5, ..t.muted_foreground };
        container(crate::anim::smooth_scroll_to(stack, key_of(&("panel", "stack", &p.id)), bar, (self.panel.asked, at))).height(Length::Fill).into()
    }

    /// One of several surfaces under each other: a card that starts with its title, and a button
    /// that takes it out.
    fn stacked_surface<'a>(&'a self, t: Tokens, s: Surface, p: &'a Project, thread: &'a Thread) -> El<'a> {
        let (mark, name) = self.face_of(t, s, t.s(16.0), t.foreground);
        let title = row![mark, fit(name, t.s(14.0)).font(uifont::semibold()).color(t.foreground).width(Length::Fill)].spacing(8).align_y(Alignment::Center);
        let head = row![title, IconBtn::new("x").small().on(Msg::Panel(PanelMsg::Hide(s))).el(t, "Hide, keep the tab", None, Position::Left)].spacing(8).align_y(Alignment::Center);
        let band = ui::fade(t.foreground, 0.05);
        let head = container(head).center_y(t.s(CARD_HEAD)).padding(Padding { left: 12.0, right: 6.0, ..Padding::ZERO }).width(Length::Fill).style(move |_| container::Style {
            background: Some(Background::Color(band)),
            border: Border { radius: iced::border::top(ui::CARD_RADIUS - 1.0), ..Default::default() },
            ..Default::default()
        });
        let view = container(self.surface_view(t, s, p, thread, true)).padding(Padding { top: 4.0, bottom: 4.0, ..Padding::ZERO });
        let card = container(column![head, ui::rule_of(t.border), view]).padding(1).width(Length::Fill).style(move |_| surface(ui::fade(t.card, 0.4), t.border, ui::CARD_RADIUS));
        container(card).padding(CARD_AROUND).into()
    }

    /// The plus button's menu: every surface, with its letter.
    pub(crate) fn surfaces_popup<'a>(&'a self, t: Tokens, p: &'a Project) -> El<'a> {
        let mut list = Column::new().spacing(1);
        for s in Surface::listed() {
            let item = ui::item(s.title()).icon(s.icon()).hint(t, s.letter().to_string()).selected(self.panel.active == Some(s));
            list = list.push(match self.blocked(s, p) {
                Some(why) => ui::tip(t, item.el(t), why, None, Position::Left),
                None => item.on(Msg::Panel(PanelMsg::Open(s))).el(t),
            });
        }
        list.into()
    }

    /// With no surface open: the list of them, in the middle of the panel.
    fn launcher<'a>(&'a self, t: Tokens, p: &'a Project) -> El<'a> {
        let mut list = Column::new().spacing(2);
        for s in Surface::listed() {
            let blocked = self.blocked(s, p);
            let k = if blocked.is_some() { 0.5 } else { 1.0 };
            let key = container(text(s.letter().to_string()).size(t.s(12.0)).font(uifont::medium()).color(fade(t.muted_foreground, k)))
                .center(t.s(20.0))
                .style(move |_| surface(fade(t.muted, k), Color::TRANSPARENT, 4.0));
            let line = row![icon(s.icon(), t.s(16.0), fade(t.foreground, k)), text(s.title()).size(t.s(14.0)).color(fade(t.foreground, k)).width(Length::Fill).wrapping(Wrapping::None), key].spacing(10).align_y(Alignment::Center);
            let body = container(line).center_y(t.s(32.0)).padding([0, 10]).width(Length::Fill);
            list = list.push(match blocked {
                Some(why) => ui::tip(t, body, why, None, Position::Top),
                None => quiet(body, Msg::Panel(PanelMsg::Open(s)), fade(t.accent, 0.6), 8.0).into(),
            });
        }
        let title = container(text("Open a surface").size(t.s(14.0)).font(uifont::medium()).color(t.foreground)).center_x(Length::Fill).center_y(t.s(20.0));
        let block = container(column![title, list].spacing(12)).max_width(t.s(320.0)).padding([24, 0]);
        // Under it as much room as the tabs take over it, so it sits in the middle of the pane.
        container(block).center(Length::Fill).padding(Padding { left: 24.0, right: 24.0, bottom: t.s(BAR), top: 0.0 }).into()
    }

    /// `fits`: only as tall as its content, for several under each other.
    fn surface_view<'a>(&'a self, t: Tokens, s: Surface, p: &'a Project, thread: &'a Thread, fits: bool) -> El<'a> {
        let listed = |body: El<'a>| -> El<'a> { scrolled(t, container(body).padding(8).width(Length::Fill), key_of(&("panel", s.key(), &p.id)), fits) };
        match s {
            Surface::Diff => self.diff_page(t, p, thread, fits),
            Surface::Files => self.files_view(t, p, fits),
            Surface::Git => self.git_view(t, p, fits),
            Surface::Agents => listed(self.agents_view(t, thread)),
            Surface::Context => listed(self.context_view(t, thread)),
            Surface::Activity => listed(self.activity_view(t, thread)),
            Surface::Project => listed(self.project_view(t, p)),
            Surface::Subagent => listed(self.subagent_view(t, thread)),
            Surface::Tests => self.tests_view(t, thread),
            Surface::File(id) => self.file_page(t, id, p, fits),
            Surface::Terminal(group) => self.term_tab(t, group, fits),
            Surface::Browser(id) => self.web_page(t, id, fits),
        }
    }

    /// What one subagent did (the Electron app opens the agent's own thread there): what it
    /// was asked, its steps, and what it said.
    fn subagent_view<'a>(&'a self, t: Tokens, thread: &'a Thread) -> El<'a> {
        let Some((owner, sub)) = self.sub_shown().filter(|(owner, _)| owner.id == thread.id) else {
            return note(t, "Pick a subagent in the chat to see what it did.");
        };
        let small = |s: String, ink: Color| text(s).size(t.s(12.0)).color(ink);
        let spent = sub.ended_at.unwrap_or_else(polaris_core::model::now_secs).saturating_sub(sub.started_at);
        let mut facts = vec![polaris_core::subagent::status_label(sub.status).to_owned(), crate::popups::ago_long(spent)];
        if let Some(kind) = &sub.kind {
            facts.insert(0, kind.clone());
        }
        if let Some(tokens) = sub.tokens {
            facts.push(format!("{} tokens", tokens_short(tokens)));
        }
        let head = row![
            crate::chat::sub_mark(t, owner.provider, Some(sub.status)),
            column![text(sub.title.as_str()).size(t.s(13.0)).font(uifont::semibold()).color(t.foreground).wrapping(Wrapping::WordOrGlyph), small(facts.join(" · "), t.muted_foreground)].spacing(2).width(Length::Fill),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        let mut col = Column::new().spacing(8).push(container(head).padding([4, 4]));
        let boxed = |label: &'static str, body: El<'a>| -> El<'a> {
            let inner = column![small(label.to_owned(), t.muted_foreground), body].spacing(4);
            container(inner).padding(10).width(Length::Fill).style(move |_| surface(Color { a: t.card.a * 0.5, ..t.card }, fade(t.border, 0.6), 8.0)).into()
        };
        let words = |s: &'a str, ink: Color| -> El<'a> { text(s).size(t.s(13.0)).color(ink).wrapping(Wrapping::WordOrGlyph).into() };
        if !sub.prompt.is_empty() {
            col = col.push(boxed("Asked", words(sub.prompt.as_str(), fade(t.foreground, 0.8))));
        }
        if sub.steps.is_empty() {
            col = col.push(note(t, if sub.status == polaris_core::model::SubStatus::Running { "Nothing has come from it yet." } else { "It left no steps behind." }));
        }
        for (k, m) in sub.steps.iter().enumerate() {
            let step: El<'a> = match m {
                Message::Tool { name, summary, output, is_error, .. } => {
                    let (mark, ink) = match (output, is_error) {
                        (Some(_), true) => ("circle-alert", t.error_text),
                        (Some(_), false) => (crate::timeline::Action::of(name).icon(), t.muted_foreground),
                        (None, _) => ("loader", t.primary_text),
                    };
                    // A step that still runs is worded as the chat words it ("Running ls").
                    let said = if output.is_none() { crate::timeline::live_label(m) } else { crate::timeline::label(name, summary) };
                    let line = row![container(icon(mark, t.s(14.0), ink)).center(t.s(20.0)), text(said).size(t.s(12.0)).color(if *is_error { t.error_text } else { t.muted_foreground }).wrapping(Wrapping::WordOrGlyph).width(Length::Fill)]
                        .spacing(6);
                    container(line).padding([0, 4]).into()
                }
                Message::Thinking { text: thought } => container(words(thought.as_str(), fade(t.muted_foreground, 0.8))).padding([0, 8]).into(),
                Message::Assistant { text: said, .. } => {
                    let body: El<'a> = match self.sub_md.get(k).and_then(|c| c.as_ref()) {
                        Some(md) => iced::widget::markdown::view_with(md.items(), crate::chat::md_settings(t), &crate::chat::CopyViewer::new(t, self.copied.as_deref())),
                        None => words(said.as_str(), t.foreground),
                    };
                    container(body).padding([2, 8]).into()
                }
                Message::Error { text: why } => container(words(why.as_str(), t.error_text)).padding([2, 8]).into(),
                _ => space().height(0).into(),
            };
            col = col.push(step);
        }
        col.into()
    }

    // ----------------------------------------------------------- the surfaces

    /// The agents of this thread (each in its tab colour), the others in the project
    /// (working or recently active), adding one, and the briefing switch.
    fn agents_view<'a>(&'a self, t: Tokens, thread: &'a Thread) -> El<'a> {
        let mut col = Column::new().spacing(2);
        let line = |th: &'a Thread, title: String, dot: Color, running: bool, doing: Option<String>, me: bool, msg: Msg| -> El<'a> {
            let state = match (running, doing) {
                (true, Some(d)) => format!("working · {d}"),
                (true, None) => "working".to_owned(),
                (false, _) if me => "shown now".to_owned(),
                (false, _) => format!("idle · {}", ago(th.updated_at)),
            };
            let mark: El<'a> = if running {
                icon("loader-circle", t.s(12.0), dot).into()
            } else {
                container(space().width(7).height(7)).style(move |_| surface(dot, Color::TRANSPARENT, 99.0)).into()
            };
            let item = row![
                container(mark).center(t.s(16.0)),
                crate::popups::model_mark(t, th.provider, th.model.as_deref()),
                column![
                    fit(title, t.s(13.0)).font(uifont::medium()).color(fade(t.foreground, if me { 1.0 } else { 0.8 })).width(Length::Fill),
                    text(state).size(t.s(12.0)).color(if running { t.primary_text } else { fade(t.muted_foreground, 0.7) }).wrapping(Wrapping::WordOrGlyph),
                ]
                .spacing(2)
                .width(Length::Fill),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            quiet(container(item).padding([6, 10]).width(Length::Fill), (!me).then_some(msg), fade(t.accent, 0.6), 8.0).selected(me, t.accent, None).into()
        };
        let doing = |id: &str| self.live.get(id).map(|l| if l.thinking { "thinking".to_owned() } else { l.tool.clone().unwrap_or_else(|| "working".into()) });

        // This thread's agents.
        let crew = self.store.state.crew(&thread.id);
        col = col.push(sub(t, if crew.len() > 1 { "In this thread" } else { "This thread" }));
        for (i, a) in crew.iter().enumerate() {
            let running = self.running.contains_key(&a.id);
            let title = if crew.len() > 1 { crate::crew::agent_label(self.settings(), &crew, i) } else { a.provider.label().to_owned() };
            col = col.push(line(a, title, crate::theme::lane(t, i), running, doing(&a.id).filter(|_| running), a.id == thread.id, Msg::PickAgent(a.id.clone())));
        }
        col = col.push(sub(t, "Add to this thread"));
        col = col.push(container(self.add_agent_row(t, thread)).padding(Padding { top: 2.0, right: 8.0, bottom: 6.0, left: 8.0 }));

        // Other threads in the project.
        let others: Vec<_> = self.teammates(thread).into_iter().filter(|m| !crew.iter().any(|a| a.id == m.thread.id)).collect();
        if !others.is_empty() {
            col = col.push(sub(t, "Elsewhere in this project"));
            for m in others {
                // An added agent opens its own tab in its thread.
                let title = self.thread(self.store.state.lead_of(&m.thread.id)).map_or(m.thread.title.as_str(), |l| l.title.as_str());
                let title = if title.is_empty() { "New thread".to_owned() } else { title.to_owned() };
                let dot = if m.running { t.success } else { Color { a: 0.4, ..t.muted_foreground } };
                let msg = if m.thread.lead.is_some() { Msg::PickAgent(m.thread.id.clone()) } else { Msg::SelectThread(m.thread.id.clone()) };
                col = col.push(line(m.thread, title, dot, m.running, m.doing.clone(), false, msg));
            }
        }

        let st = self.settings();
        let briefing = row![
            container(icon(if st.team_briefing { "square-check" } else { "square" }, t.s(16.0), if st.team_briefing { t.primary_text } else { t.muted_foreground })).center(t.s(16.0)),
            text("Tell each agent what the others are doing").size(t.s(13.0)).color(fade(t.foreground, 0.8)).width(Length::Fill).wrapping(Wrapping::WordOrGlyph),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        col = col.push(container(ui::rule_of(fade(t.border, 0.6))).padding([6, 0]));
        col = col.push(quiet(container(briefing).padding([6, 10]).width(Length::Fill), Msg::Toggle(Flag::TeamBriefing), fade(t.accent, 0.6), 8.0));
        col.into()
    }

    /// The project's files (`FileBrowserPanel.tsx`): refresh, a search and folding in the bar,
    /// then the tree, or what the search found.
    pub(crate) fn files_view<'a>(&'a self, t: Tokens, p: &'a Project, fits: bool) -> El<'a> {
        if p.remote.is_some() {
            return note(t, "The folder is on another machine.");
        }
        let id = p.id.clone();
        let search = crate::fields::input("Search files", &self.panel.filter, move |q| Msg::Panel(PanelMsg::Filter(id.clone(), q)), |i| {
            i.font(uifont::current()).size(t.s(14.0)).padding([5, 9]).style(move |_, status| iced::widget::text_input::Style {
                background: Background::Color(match status {
                    iced::widget::text_input::Status::Hovered => fade(t.muted, 0.4),
                    _ => Color::TRANSPARENT,
                }),
                border: Border { color: if matches!(status, iced::widget::text_input::Status::Focused { .. }) { t.input } else { Color::TRANSPARENT }, width: 1.0, radius: 8.0.into() },
                icon: t.muted_foreground,
                placeholder: fade(t.muted_foreground, 0.72),
                value: t.foreground,
                selection: t.primary_subtle,
            })
        });
        let mut tools = row![IconBtn::new("refresh-cw").small().on(Msg::Panel(PanelMsg::Refresh(p.id.clone()))).el(t, "Refresh files", None, Position::Bottom), container(search).width(Length::Fill)];
        if !self.panel.open_dirs.is_empty() && self.panel.filter.is_empty() {
            tools = tools.push(IconBtn::new("chevrons-down-up").small().on(Msg::Panel(PanelMsg::CollapseDirs)).el(t, "Collapse all folders", None, Position::Bottom));
        }
        let body: El<'a> = if !self.panel.filter.trim().is_empty() {
            scrolled(t, self.found_view(t, p), key_of(&("panel", "found", &p.id)), fits)
        } else if !self.panel.listings.contains_key(self.checkout_path(p)) {
            note(t, "Loading files…")
        } else {
            let mut tree = TreeRows { on: self.file_in_view().map(|file| file.path.as_path()), ..TreeRows::default() };
            self.tree_rows(t, self.checkout_path(p), 0, &mut tree);
            if tree.rows.is_empty() {
                note(t, "The folder is empty.")
            } else {
                let show = self.panel.seek.as_ref().and_then(|(n, _)| Some(Show { n: *n, at: tree.sought?, within: None, to: To::Middle, at_once: true }));
                let rows = Column::with_children(tree.rows).padding(Padding { left: TREE_SIDE, right: TREE_SIDE, bottom: 8.0, top: 0.0 }).width(Length::Fill);
                let list = crate::anim::smooth_scroll_show(rows, key_of(&("panel", "files", &p.id)), Color { a: 0.5, ..t.muted_foreground }, show, fits);
                mouse_area(list).on_enter(Msg::Panel(PanelMsg::TreeHover(true))).on_exit(Msg::Panel(PanelMsg::TreeHover(false))).into()
            }
        };
        column![subheader(t, tools), body].into()
    }

    /// Search results: name, then the folder it is in. A file opens; a folder opens in the tree.
    fn found_view<'a>(&'a self, t: Tokens, p: &'a Project) -> El<'a> {
        let Some(found) = &self.panel.found else { return note(t, "Loading files…") };
        if found.is_empty() {
            return note(t, "No file or folder by that name.");
        }
        let mut col = Column::new().spacing(0);
        for rel in found {
            let path = self.checkout_path(p).join(rel);
            let is_dir = path.is_dir();
            let (name, dir) = split_path(rel);
            let on = self.file_in_view().is_some_and(|file| file.path == path);
            let msg = if is_dir { PanelMsg::Reveal(path.clone()) } else { PanelMsg::OpenFile(path.clone()) };
            let item = row![
                container(if is_dir { icon("folder", t.s(14.0), t.muted_foreground) } else { file_icon(t, name, t.s(16.0)) }).center(t.s(16.0)),
                column![
                    fit(name.to_owned(), t.s(12.0)).color(t.foreground).width(Length::Fill),
                    fit(if dir.is_empty() { "top folder".to_owned() } else { dir.to_owned() }, t.s(11.0)).color(fade(t.muted_foreground, 0.7)).width(Length::Fill),
                ]
                .spacing(1)
                .width(Length::Fill),
            ]
            .spacing(5)
            .align_y(Alignment::Center);
            let row = quiet(container(item).padding([3, 6]).width(Length::Fill), Msg::Panel(msg), fade(t.foreground, 0.07), 5.0).selected(on, fade(t.foreground, 0.12), None);
            col = col.push(mouse_area(row).on_right_press(Msg::File(FileMsg::Menu(path, Origin::Tree))));
        }
        let mut all = column![container(col).padding(Padding { left: TREE_SIDE, right: TREE_SIDE, bottom: 4.0, top: 0.0 })];
        if found.len() >= FOUND {
            all = all.push(note(t, "More matches available. Refine your search."));
        }
        all.into()
    }

    /// The tree's rows: a folder is a chevron and its name, a file an icon and its name. Under
    /// the pointer the tree shows a guide down each open folder.
    fn tree_rows<'a>(&'a self, t: Tokens, dir: &PathBuf, depth: usize, tree: &mut TreeRows<'a>) {
        let Some(entries) = self.panel.listings.get(dir) else { return };
        let guide = if self.panel.tree_hover { fade(t.muted_foreground, 0.19) } else { Color::TRANSPARENT };
        let stepped = |depth: usize| -> Row<'a, Msg> {
            let mut line = Row::new().align_y(Alignment::Center).height(t.s(TREE_ROW));
            for _ in 0..depth {
                // A level's guide runs under the middle of its folder's chevron.
                let rule = container(space().width(1)).height(Length::Fill).style(move |_| surface(guide, Color::TRANSPARENT, 0.0));
                line = line.push(container(rule).width(TREE_STEP).height(Length::Fill).padding(Padding { left: 7.0, ..Padding::ZERO }));
            }
            line
        };
        let aside = |depth: usize, words: String| -> El<'a> { stepped(depth).push(space().width(27)).push(text(words).size(t.s(12.0)).color(t.muted_foreground)).into() };
        for e in entries.iter().take(PER_DIR) {
            if tree.rows.len() >= TREE_ROWS {
                return;
            }
            if self.panel.seek.as_ref().is_some_and(|(_, path)| *path == e.path) {
                tree.sought = Some(tree.rows.len());
            }
            let open = e.is_dir && self.panel.open_dirs.contains(&e.path);
            let (mark, msg) = if e.is_dir {
                (icon(if open { "chevron-down" } else { "chevron-right" }, t.s(14.0), t.muted_foreground), PanelMsg::Dir(e.path.clone()))
            } else {
                (file_icon(t, &e.name, t.s(16.0)), PanelMsg::OpenFile(e.path.clone()))
            };
            let line = stepped(depth)
                .push(container(mark).center(t.s(16.0)))
                .push(space().width(5))
                .push(fit(e.name.as_str(), t.s(12.0)).color(t.foreground).width(Length::Fill));
            let on = tree.on == Some(e.path.as_path());
            let row = quiet(container(line).padding([0, 6]).width(Length::Fill), Msg::Panel(msg), fade(t.foreground, 0.07), 5.0).selected(on, fade(t.foreground, 0.12), None);
            tree.rows.push(mouse_area(row).on_right_press(Msg::File(FileMsg::Menu(e.path.clone(), Origin::Tree))).into());
            if open {
                if self.panel.listings.contains_key(&e.path) {
                    self.tree_rows(t, &e.path, depth + 1, tree);
                } else {
                    tree.rows.push(aside(depth + 1, "…".to_owned()));
                }
            }
        }
        if entries.len() > PER_DIR {
            tree.rows.push(aside(depth, format!("{} more not shown", entries.len() - PER_DIR)));
        }
    }

    /// Git: the branch (a click lists the others) and refresh in the bar, then each uncommitted
    /// file and the recent commits. A click on any of them shows its diff.
    fn git_view<'a>(&'a self, t: Tokens, p: &'a Project, fits: bool) -> El<'a> {
        if p.remote.is_some() {
            return note(t, "Git is not read on other machines.");
        }
        let Some(g) = self.git.get(&p.id) else { return note(t, "Not a git repository.") };
        let facts = self.panel.git.get(&p.id);
        let branch = g.branch.clone().unwrap_or_else(|| "detached".into());
        let label = if self.panel.switching { "Switching…".to_owned() } else { branch.clone() };
        let mut branch_row = row![icon("git-branch", t.s(14.0), t.muted_foreground), fit(label, t.s(13.0)).font(uifont::medium()).color(fade(t.foreground, 0.8)).width(Length::Fill)].spacing(8).align_y(Alignment::Center);
        if let Some(s) = facts.map(|f| &f.standing).filter(|s| s.copy.is_some() || s.ahead > 0) {
            let sync = crate::details::sync_words(s.ahead, s.behind);
            branch_row = branch_row.push(text(if sync.is_empty() { "in sync".to_owned() } else { sync }).size(t.s(12.0)).color(fade(t.muted_foreground, 0.7)).wrapping(Wrapping::None));
        }
        branch_row = branch_row.push(icon(if self.panel.picking { "chevron-up" } else { "chevron-down" }, t.s(14.0), t.muted_foreground));
        let branch_btn = quiet(container(branch_row).center_y(t.s(28.0)).padding([0, 9]).width(Length::Fill), (!self.panel.switching).then_some(Msg::Panel(PanelMsg::PickBranch)), t.accent, 8.0).selected(self.panel.picking, t.accent, None);
        let tools = row![IconBtn::new("refresh-cw").small().on(Msg::Panel(PanelMsg::Refresh(p.id.clone()))).el(t, "Refresh", None, Position::Bottom), container(branch_btn).width(Length::Fill)];

        let mut col = Column::new().spacing(2);
        if self.panel.picking {
            let mut list = Column::new().spacing(1);
            let branches = facts.map(|f| f.branches.as_slice()).unwrap_or_default();
            if branches.is_empty() {
                list = list.push(note(t, "No local branches."));
            }
            for b in branches {
                let current = *b == branch;
                let face = row![
                    container(icon("check", t.s(14.0), if current { t.primary_text } else { Color::TRANSPARENT })).center(t.s(16.0)),
                    fit(b.as_str(), t.s(13.0)).color(t.foreground).width(Length::Fill),
                ]
                .spacing(8)
                .align_y(Alignment::Center);
                list = list.push(quiet(container(face).center_y(t.s(28.0)).padding([0, 8]).width(Length::Fill), (!current).then(|| Msg::Panel(PanelMsg::Switch(p.id.clone(), b.clone()))), t.accent, 6.0).selected(current, fade(t.foreground, 0.08), None));
            }
            col = col.push(container(list).padding(ui::MENU_PAD).width(Length::Fill).style(ui::popover(t, ui::MENU_RADIUS)));
            col = col.push(space().height(4));
        }

        // Uncommitted changes: the total (a click shows the whole diff), then each file.
        let stat = |sign: char, n: usize, ink: Color| text(format!("{sign}{n}")).size(t.s(11.0)).font(uifont::code_font()).color(ink).wrapping(Wrapping::None);
        let total = row![
            text(if g.files == 0 { "No uncommitted changes".to_owned() } else { format!("{} changed file{}", g.files, if g.files == 1 { "" } else { "s" }) }).size(t.s(12.0)).font(uifont::medium()).color(t.muted_foreground).width(Length::Fill),
            stat('+', g.added, t.success),
            stat('-', g.removed, t.error),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        col = col.push(quiet(container(total).center_y(t.s(28.0)).padding([0, 8]).width(Length::Fill), (g.files > 0).then(|| Msg::Diff(DiffMsg::Show(Scope::Uncommitted, None))), fade(t.accent, 0.6), 8.0));
        let files = facts.map(|f| f.changes.as_slice()).unwrap_or_default();
        for f in files.iter().take(CHANGED_SHOWN) {
            let (name, dir) = split_path(&f.path);
            let mut names = row![fit(name.to_owned(), t.s(12.0)).color(t.foreground)].spacing(6).align_y(Alignment::Center).width(Length::Fill);
            if !dir.is_empty() {
                names = names.push(fit(dir.to_owned(), t.s(11.0)).color(fade(t.muted_foreground, 0.7)).width(Length::Fill));
            }
            let item = row![file_icon(t, name, t.s(16.0)), names, stat('+', f.added, t.success), stat('-', f.removed, t.error)].spacing(6).align_y(Alignment::Center);
            col = col.push(quiet(container(item).center_y(t.s(TREE_ROW)).padding([0, 8]).width(Length::Fill), Msg::Diff(DiffMsg::Show(Scope::Uncommitted, Some(f.path.clone()))), fade(t.foreground, 0.07), 5.0));
        }
        if files.len() > CHANGED_SHOWN {
            col = col.push(note(t, &format!("{} more in the full diff.", files.len() - CHANGED_SHOWN)));
        }

        col = col.push(sub(t, "Recent commits"));
        let commits = facts.map(|f| f.commits.as_slice()).unwrap_or_default();
        if commits.is_empty() {
            col = col.push(note(t, "No commits yet."));
        }
        let shown = if self.panel.all_commits { commits.len() } else { COMMITS_SHOWN };
        for c in commits.iter().take(shown) {
            let item = row![
                container(icon("git-commit-horizontal", t.s(14.0), t.muted_foreground)).center(t.s(16.0)),
                column![
                    text(c.subject.as_str()).size(t.s(13.0)).color(fade(t.foreground, 0.8)).wrapping(Wrapping::WordOrGlyph),
                    row![
                        text(c.hash.as_str()).size(t.s(11.0)).font(uifont::code_font()).color(t.primary_text),
                        text(format!("{} · {}", c.author, c.when)).size(t.s(12.0)).color(fade(t.muted_foreground, 0.7)).wrapping(Wrapping::WordOrGlyph),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                ]
                .spacing(2)
                .width(Length::Fill),
            ]
            .spacing(8);
            col = col.push(quiet(container(item).padding([6, 8]).width(Length::Fill), Msg::Diff(DiffMsg::Show(Scope::Commit { hash: c.hash.clone(), subject: c.subject.clone() }, None)), fade(t.accent, 0.6), 8.0));
        }
        if commits.len() > COMMITS_SHOWN {
            let label = if self.panel.all_commits { "Show fewer".to_owned() } else { format!("Show all {}", commits.len()) };
            col = col.push(container(ui::btn(label).ghost().small().on(Msg::Panel(PanelMsg::MoreCommits)).el(t)).padding([4, 0]));
        }
        let body = container(col).padding(Padding { top: 4.0, right: 8.0, bottom: 8.0, left: 8.0 }).width(Length::Fill);
        column![subheader(t, tools), scrolled(t, body, key_of(&("panel", "git", &p.id)), fits)].into()
    }

    fn context_view<'a>(&'a self, t: Tokens, thread: &'a Thread) -> El<'a> {
        let mut col = Column::new().spacing(10).padding([4, 8]);
        let (used, window) = thread.context.map(|c| (c.used, c.window)).unzip();
        let window = window.flatten();
        match used {
            Some(u) => {
                let (big, line) = match window {
                    Some(w) if w > 0 => (format!("{:.1}%", (100.0 * u as f64 / w as f64).min(100.0)), format!("{u} / {w} tokens")),
                    _ => (tokens_short(u), "tokens in context".to_owned()),
                };
                col = col.push(row![text(big).size(t.s(20.0)).font(uifont::semibold()), text(line).size(t.s(12.0)).color(t.muted_foreground)].spacing(8).align_y(Alignment::Center));
                if let Some(w) = window.filter(|w| *w > 0) {
                    let share = (u as f64 / w as f64).clamp(0.0, 1.0);
                    let ink = if share > 0.85 { t.error } else if share > 0.6 { t.warning } else { t.primary };
                    let filled = ((share * 1000.0) as u16).max(1);
                    let bar = row![
                        container(space().height(6)).width(Length::FillPortion(filled)).style(move |_| surface(ink, Color::TRANSPARENT, 3.0)),
                        container(space().height(6)).width(Length::FillPortion((1000 - filled).max(1))).style(move |_| surface(t.muted, Color::TRANSPARENT, 3.0)),
                    ]
                    .spacing(2);
                    col = col.push(bar);
                }
            }
            None => {
                // Every agent but this one says so, or can.
                let why = if thread.provider == polaris_core::model::ProviderKind::Antigravity {
                    "This agent does not report how full its context is."
                } else {
                    "Shown once the agent has said how full it is, with its next reply."
                };
                col = col.push(text(why).size(t.s(12.0)).color(t.muted_foreground).wrapping(Wrapping::WordOrGlyph));
            }
        }
        let fact = |k: &'static str, v: String| -> El<'a> {
            row![text(k).size(t.s(13.0)).color(t.muted_foreground).width(Length::Fill), text(v).size(t.s(13.0)).font(uifont::medium()).color(fade(t.foreground, 0.8)).wrapping(Wrapping::WordOrGlyph)].spacing(8).into()
        };
        if let Some(Some(rate)) = self.panel.cache_hit.get(&thread.id) {
            col = col.push(fact("Prompt cache hit rate", format!("{rate:.1}%")));
        }
        let users = thread.messages.iter().filter(|m| matches!(m, Message::User { .. })).count();
        let tools = thread.messages.iter().filter(|m| is_step(m)).count();
        let attachments: usize = thread.messages.iter().map(|m| if let Message::User { attachments, .. } = m { attachments.len() } else { 0 }).sum();
        let mut changed: Vec<&str> = thread.messages.iter().flat_map(|m| if let Message::Changes { files } = m { files.iter().map(|f| f.path.as_str()).collect() } else { vec![] }).collect();
        changed.sort_unstable();
        changed.dedup();
        // Counts as small tiles, two per row.
        let tile = |k: &'static str, v: String| -> El<'a> {
            container(column![text(v).size(t.s(14.0)).font(uifont::medium()), text(k).size(t.s(12.0)).color(t.muted_foreground).wrapping(Wrapping::None)].spacing(2))
                .padding([8, 10])
                .width(Length::FillPortion(1))
                .style(move |_| surface(t.muted, t.border, 10.0))
                .into()
        };
        col = col.push(ui::rule_of(fade(t.border, 0.6)));
        // By its nickname when it has one, with its own name after it.
        let (model, own) = (self.settings().model_label(thread.provider, thread.model.as_deref()), polaris_core::catalog::model_name(thread.provider, thread.model.as_deref()));
        col = col.push(fact("Model", if model == own { own } else { format!("{model} ({own})") }));
        col = col.push(fact("Reasoning", thread.reasoning_label()));
        let back = polaris_core::marks::start(thread).is_some();
        col = col.push(fact("Session", if back { "from an earlier point".into() } else if thread.session_id.is_some() { "continues".into() } else { "new".into() }));
        if thread.seed.is_some() && !back {
            col = col.push(fact("Summary carried", "yes".into()));
        }
        col = col.push(row![tile("Your messages", users.to_string()), tile("Tool calls", tools.to_string())].spacing(8));
        let mut last = row![tile("Files changed", changed.len().to_string())].spacing(8);
        last = last.push(if attachments > 0 { tile("Attachments", attachments.to_string()) } else { space().width(Length::FillPortion(1)).into() });
        col = col.push(last);
        let running = self.running.contains_key(&thread.id);
        col = col.push(ui::btn("New chat with fresh context").icon("refresh-cw").small().on_maybe((!running).then_some(Msg::FreshOpen)).el(t));
        col.into()
    }

    /// Every command and tool call of the thread, newest first, updating as the agent works.
    fn activity_view<'a>(&'a self, t: Tokens, thread: &'a Thread) -> El<'a> {
        let steps: Vec<(usize, &Message)> = thread.messages.iter().enumerate().filter(|(_, m)| is_step(m)).collect();
        if steps.is_empty() {
            return note(t, "Commands the agent runs show up here as they happen.");
        }
        let running = self.running.contains_key(&thread.id);
        let is_failed = |m: &Message| matches!(m, Message::Tool { is_error: true, output: Some(_), .. });
        let failed = steps.iter().filter(|(_, m)| is_failed(m)).count();
        let done = steps.iter().filter(|(_, m)| matches!(m, Message::Tool { is_error: false, output: Some(_), .. })).count();
        let mut col = Column::new().spacing(2);
        // A summary line, with a switch to only the failures when there are any.
        let count = |words: String, ink: Color| text(words).size(t.s(12.0)).font(uifont::medium()).color(ink).wrapping(Wrapping::None);
        let mut summary = row![count(format!("{done} done"), t.muted_foreground)].spacing(8).align_y(Alignment::Center);
        if failed > 0 {
            summary = summary.push(count(format!("{failed} failed"), t.error_text));
        }
        let pending = steps.len() - done - failed;
        if pending > 0 && running {
            summary = summary.push(count(format!("{pending} running"), t.primary_text));
        }
        summary = summary.push(space::horizontal());
        if failed > 0 {
            let on = self.panel.failed_only;
            let face = row![icon("filter", t.s(12.0), if on { t.error_text } else { t.muted_foreground }), text("Failed only").size(t.s(12.0)).color(if on { t.foreground } else { t.muted_foreground })].spacing(4).align_y(Alignment::Center);
            summary = summary.push(quiet(container(face).center_y(t.s(24.0)).padding([0, 8]), Msg::Panel(PanelMsg::FailedOnly), fade(t.accent, 0.6), 8.0).selected(on, t.accent, None));
        }
        col = col.push(container(summary).center_y(t.s(28.0)).padding([0, 8]));
        let failed_only = self.panel.failed_only && failed > 0;
        for (i, m) in steps.iter().rev().filter(|(_, m)| !failed_only || is_failed(m)).take(STEPS) {
            let Message::Tool { name, summary, output, is_error, .. } = m else { continue };
            let (ic, ink) = match (output, is_error) {
                (None, _) if running => ("loader-circle", t.primary_text),
                (None, _) => ("circle-dashed", t.muted_foreground),
                (Some(_), true) => ("circle-x", t.error),
                (Some(_), false) => ("circle-check", t.success),
            };
            let key = (thread.id.clone(), STEP_KEY + i);
            let open = self.expanded.contains(&key);
            // Opened, it says all that the tool was given.
            let given = if open { crate::timeline::given(summary) } else { polaris_core::unseen::line(summary, 160) };
            let mut words = column![
                row![fit(name.as_str(), t.s(13.0)).font(uifont::medium()).color(fade(t.foreground, 0.8)).width(Length::Fill), icon(ic, t.s(14.0), ink)].spacing(6).align_y(Alignment::Center),
                text(given).size(t.s(12.0)).font(uifont::code_font()).color(fade(t.muted_foreground, 0.8)).wrapping(Wrapping::WordOrGlyph),
            ]
            .spacing(2)
            .width(Length::Fill);
            if open {
                let out = output.as_deref().unwrap_or("Still running.");
                let shown: String = out.chars().take(1500).collect();
                let more = if out.chars().count() > 1500 { "\n…" } else { "" };
                words = words.push(
                    container(text(format!("{}{more}", shown.trim_end())).size(t.s(12.0)).font(uifont::code_font()).color(t.muted_foreground).wrapping(Wrapping::WordOrGlyph))
                        .padding(8)
                        .width(Length::Fill)
                        .style(move |_| surface(t.muted, t.border, 8.0)),
                );
            }
            let item = row![container(icon(crate::view::tool_icon(name), t.s(14.0), t.muted_foreground)).center_x(t.s(16.0)).padding(Padding { top: 2.0, ..Padding::ZERO }), words].spacing(8);
            col = col.push(quiet(container(item).padding([6, 8]).width(Length::Fill), Msg::ToggleWork(thread.id.clone(), STEP_KEY + i), fade(t.accent, 0.6), 8.0));
        }
        if steps.len() > STEPS && !failed_only {
            col = col.push(note(t, &format!("{} earlier steps are in the chat.", steps.len() - STEPS)));
        }
        col.into()
    }
}

/// The rows of the file tree while they are made.
#[derive(Default)]
struct TreeRows<'a> {
    rows: Vec<El<'a>>,
    /// The file in view.
    on: Option<&'a Path>,
    /// The place of the row that was looked for ([`Panel::seek`]).
    sought: Option<usize>,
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

/// Scrolls the strip as little as it takes until the open tab is in sight (`scrollIntoView` with
/// "nearest").
#[derive(Default)]
struct ToOpenTab {
    /// Where the strip is, and how far it is scrolled.
    strip: Option<(Rectangle, Vector)>,
    tab: Option<Rectangle>,
}

/// How far a strip that is `room` wide and scrolled by `now` has to be scrolled to show what goes
/// `from` here `to` there in it, unless it does.
fn nearest(now: f32, room: f32, (from, to): (f32, f32)) -> Option<f32> {
    let by = now.max(to - room).min(from);
    (by != now).then_some(by)
}

impl<T: 'static> Operation<T> for ToOpenTab {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
        operate(self);
    }

    fn scrollable(&mut self, id: Option<&Id>, bounds: Rectangle, _: Rectangle, by: Vector, _: &mut dyn operation::Scrollable) {
        if id == Some(&Id::new(STRIP)) {
            self.strip = Some((bounds, by));
        }
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if id == Some(&Id::new(OPEN_TAB)) {
            self.tab = Some(bounds);
        }
    }

    fn finish(&self) -> Outcome<T> {
        let to = self.strip.zip(self.tab).and_then(|((strip, by), tab)| nearest(by.x, strip.width, (tab.x - strip.x, tab.x + tab.width - strip.x)));
        match to {
            Some(x) => Outcome::Chain(Box::new(operation::scrollable::scroll_to(Id::new(STRIP), operation::scrollable::AbsoluteOffset { x: Some(x), y: None }))),
            None => Outcome::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strip_moves_as_little_as_it_takes_to_show_a_tab() {
        assert_eq!(nearest(0.0, 200.0, (50.0, 150.0)), None, "it is in sight");
        assert_eq!(nearest(0.0, 200.0, (180.0, 280.0)), Some(80.0), "until its end shows");
        assert_eq!(nearest(80.0, 200.0, (0.0, 60.0)), Some(0.0), "back until its start shows");
        assert_eq!(nearest(0.0, 100.0, (300.0, 460.0)), Some(300.0), "of one that is wider than the strip the start");
    }

    #[test]
    fn a_folder_of_repositories_is_told_from_an_empty_one() {
        let dir = std::env::temp_dir().join(format!("polaris-facts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("notes")).unwrap();
        let bare = read_facts(dir.clone(), true);
        assert!(!bare.repo && bare.inside.is_empty() && bare.dir == dir);
        let deeper = PathBuf::from("shore").join("buoy");
        for repo in [Path::new("anchor"), &deeper] {
            std::fs::create_dir_all(dir.join(repo).join(".git")).unwrap();
        }
        let several = read_facts(dir.clone(), true);
        assert!(!several.repo);
        assert_eq!(several.inside, ["anchor".to_owned(), deeper.display().to_string()]);
        assert!(read_facts(dir.clone(), false).inside.is_empty(), "nobody looks through a whole home folder");
        let one = read_facts(dir.join("anchor"), true);
        assert!(one.repo && one.inside.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn token_counts_read_short() {
        assert_eq!(tokens_short(950), "950");
        assert_eq!(tokens_short(41_234), "41.2k");
        assert_eq!(tokens_short(200_000), "200k");
        assert_eq!(tokens_short(1_000_000), "1M");
    }

    #[test]
    fn paths_split_and_chain() {
        assert_eq!(split_path("src/app/main.rs"), ("main.rs", "src/app"));
        assert_eq!(split_path("README.md"), ("README.md", ""));
        let root = std::path::Path::new("/p");
        assert_eq!(chain(root, std::path::Path::new("/p/a/b")), [PathBuf::from("/p/a"), PathBuf::from("/p/a/b")]);
        assert!(chain(root, root).is_empty());
    }

    #[test]
    fn the_panel_keeps_to_its_widths() {
        // The Electron app's own numbers: 540 until dragged, never under 360.
        assert_eq!(fitted_width(0.0, 1920.0, 1658.0, CHAT_MIN), 540.0);
        assert_eq!(fitted_width(200.0, 1920.0, 1658.0, CHAT_MIN), 360.0);
        // 70 % of the window at the most.
        assert_eq!(fitted_width(5000.0, 1920.0, 1658.0, CHAT_MIN), 1298.0);
        // The chat beside it keeps 360: in a 1100 px window the row is 838 and the panel 478.
        assert_eq!(fitted_width(0.0, 1100.0, 838.0, CHAT_MIN), 478.0);
        // A window too small for both leaves the panel its least width.
        assert_eq!(fitted_width(0.0, 900.0, 638.0, CHAT_MIN), 360.0);
        // Two threads keep that each, and the line between them.
        assert_eq!(fitted_width(0.0, 1366.0, 1104.0, 721.0), 383.0);
    }

    #[test]
    fn closing_a_tab_shows_its_neighbor() {
        use Surface::*;
        let mut tabs = vec![Files, Git, Agents];
        assert_eq!(close_tab(&mut tabs, Some(Git), Git), Some(Agents), "the tab that took its place");
        assert_eq!(tabs, [Files, Agents]);
        assert_eq!(close_tab(&mut tabs, Some(Agents), Agents), Some(Files), "the one before the last");
        assert_eq!(close_tab(&mut tabs, Some(Files), Context), Some(Files), "a tab that is not open changes nothing");
        assert_eq!(close_tab(&mut tabs, Some(Files), Files), None);
        assert!(tabs.is_empty());
        let mut tabs = vec![Files, Git];
        assert_eq!(close_tab(&mut tabs, Some(Files), Git), Some(Files), "closing another tab keeps the one in view");
    }

    #[test]
    fn tabs_can_show_under_each_other() {
        use Surface::*;
        let mut p = Panel::default();
        assert!(p.shown().is_empty());
        p.open(Files);
        p.open(Git);
        assert_eq!(p.shown(), [Git], "one at a time until asked");
        p.open_under(Context);
        assert_eq!((p.shown(), p.active), (vec![Git, Context], Some(Context)));
        assert_eq!(p.tabs, [Files, Git, Context]);
        p.open(Files);
        assert_eq!(p.shown(), [Git, Context, Files], "a tab opened now joins them");
        p.open(Git);
        assert_eq!((p.shown().len(), p.active), (3, Some(Git)), "one in sight already stays where it is");
        p.hide(Git);
        assert_eq!((p.shown(), p.active), (vec![Context, Files], Some(Context)));
        assert_eq!(p.tabs.len(), 3, "its tab stays");
        p.close(Context);
        assert_eq!((p.shown(), p.stacked()), (vec![Files], false));
        assert_eq!(p.tabs, [Files, Git]);
        p.toggle_stack();
        assert_eq!(p.shown(), [Files, Git]);
        p.show_alone(Git);
        assert_eq!(p.shown(), [Git]);
        p.close(Git);
        p.close(Files);
        assert!(p.shown().is_empty() && p.tabs.is_empty());
    }

    #[test]
    fn a_dragged_surface_moves_in_the_tabs_and_in_the_stack() {
        use Surface::*;
        let mut p = Panel { tabs: vec![Files, Git, Context], active: Some(Git), ..Default::default() };
        p.move_past(Files, Git, true);
        assert_eq!((p.tabs.clone(), p.active, p.stacked()), (vec![Git, Files, Context], Some(Git), false));
        p.toggle_stack();
        p.move_past(Context, Git, false);
        assert_eq!((p.shown(), p.active), (vec![Context, Git, Files], Some(Git)));
        assert_eq!(p.tabs, [Context, Git, Files], "both keep the same order");
        // A tab that is not in sight moves among the tabs only.
        p.hide(Files);
        p.move_past(Files, Context, false);
        assert_eq!((p.tabs.clone(), p.shown()), (vec![Files, Context, Git], vec![Context, Git]));
        // Opened in another order, they end on the side they were dragged to.
        p.stack = vec![Git, Context];
        p.move_past(Context, Git, true);
        assert_eq!((p.tabs.clone(), p.shown()), (vec![Files, Git, Context], vec![Git, Context]));
    }

    #[test]
    fn every_surface_has_its_own_key_and_letter() {
        for s in Surface::ALL {
            assert_eq!(Surface::from_key(s.key()), Some(s));
            assert_eq!(Surface::for_letter(&s.letter().to_string()), Some(s));
            assert_eq!(Surface::for_letter(&s.letter().to_ascii_lowercase().to_string()), Some(s));
        }
        let letters: HashSet<char> = Surface::ALL.iter().map(|s| s.letter()).collect();
        assert_eq!(letters.len(), Surface::ALL.len());
        assert_eq!(Surface::for_letter("x"), None);
        assert_eq!(Surface::for_letter("fg"), None, "one key at a time");
        assert_eq!(Surface::from_key("overview"), None);
        // A subagent's tab is opened from the chat only: the launcher does not list it, and a
        // layout that was kept does not bring it back.
        assert!(!Surface::ALL.contains(&Surface::Subagent));
        assert_eq!(Surface::from_key(Surface::Subagent.key()), None);
        assert_eq!(Surface::for_letter(&Surface::Subagent.letter().to_string()), None);
        // Neither is a file's, which is kept with its file.
        assert_eq!((Surface::from_key(Surface::File(1).key()), Surface::for_letter(&Surface::File(1).letter().to_string())), (None, None));
        // A new terminal and a new page have their letters; an open one ends with Polaris, so it is
        // not kept.
        assert_eq!([Surface::for_letter("t"), Surface::for_letter("b")], [Some(Surface::Terminal(0)), Some(Surface::Browser(0))]);
        assert_eq!([Surface::Terminal(0), Surface::Browser(0)].map(|s| Surface::from_key(s.key())), [None; 2]);
        // The test windows are listed, on Linux, and not kept either.
        assert_eq!(Surface::for_letter("w"), cfg!(target_os = "linux").then_some(Surface::Tests));
        assert!([Surface::Terminal(0), Surface::Browser(0), Surface::Tests].iter().all(|s| !letters.contains(&s.letter())));
        assert_eq!(Surface::from_key(Surface::Tests.key()), None);
    }
}
