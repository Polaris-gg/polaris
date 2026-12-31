//! The terminals of a thread (`ThreadTerminalDrawer.tsx` and `terminalUiStateStore.ts` in the
//! Electron app): under the chat in a drawer, or as tabs of the right panel. Up to four stand
//! beside or under each other, which is a group; the drawer shows one group at a time and lists
//! them once there is more than one terminal.
//!
//! The shells and what they write are `polaris_core::terminal`; how one is drawn and typed into is
//! `term_view.rs`. A terminal ends with its shell, with its thread and with Polaris. One stands
//! alone, without a thread: an agent's sign-in in the settings (`providers_view.rs`).

use crate::app::*;
use crate::browser_tab::is_page;
use crate::chat::quiet;
use crate::file_tab::Away;
use crate::fit::fit;
use crate::icons::icon;
use crate::notes::Tone;
use crate::pace::paced;
use crate::panel::{Panel, Surface};
use crate::providers_view::SetupMsg;
use crate::term_keys::{self, Own};
use crate::term_view::{self, Act};
use crate::theme::Tokens;
use crate::ui::{self, Position, fade};
use crate::uifont::{self, text};
use crate::view::*;
use iced::widget::operation::focus;
use iced::widget::{Column, Row, column, container, mouse_area, row, space, stack};
use iced::{Alignment, Border, Color, Length, Padding, Point, Shadow, Size, Task, Vector, mouse};
use polaris_core::model::Thread;
use polaris_core::scripts::moves;
use polaris_core::terminal::{News, Palette, Program, Target, Terminal};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// So many stand beside each other at the most (`MAX_TERMINALS_PER_GROUP`).
const MOST: usize = 4;
/// The drawer's height until it is dragged, the least it takes, and the most of the window
/// (`DEFAULT_THREAD_TERMINAL_HEIGHT`, `MIN_DRAWER_HEIGHT`, `MAX_DRAWER_HEIGHT_RATIO`).
const HEIGHT: f32 = 280.0;
const LEAST: f32 = 180.0;
const SHARE: f32 = 0.75;
/// So much of its upper edge can be grabbed.
const GRIP: f32 = 6.0;
/// The list of the terminals, and what is between it and the one in sight.
const LIST: f32 = 144.0;
/// The height of the one in the settings (`h-64`).
const ALONE: f32 = 256.0;
const GAP: f32 = 6.0;
/// The rows of the list's bar and of its heads.
const HEAD: f32 = 22.0;
/// A shell that ends within this did not start as it should.
const SOON: Duration = Duration::from_secs(1);
/// The same command within this is the second click of a double one.
const TWICE: Duration = Duration::from_millis(600);

/// What is to be closed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Closing {
    Terminal(u32),
    /// Tabs of the panel, with terminals among them, and the tab to be in view after that.
    Tabs(Vec<Surface>, Option<Surface>),
}

/// The entries of a terminal's menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    AddToChat,
    Copy,
    Paste,
}

#[derive(Clone, Debug)]
pub enum TermMsg {
    /// Something runs in these terminals, and in no other.
    Busy(HashSet<u32>),
    /// Shows the drawer, or hides it.
    Flip,
    /// One more terminal: a tab of the panel, or in the drawer.
    New(bool),
    /// One more beside this one, or under it.
    Split(u32, bool),
    /// Runs a command of a reply.
    Run(String),
    /// This is the one in use.
    Pick(u32),
    /// Asks whether to close it.
    Close(Closing),
    /// What was asked is answered.
    Answer(bool),
    News(u32, News),
    Act(u32, Act),
    /// One of the app's own keys, in the terminal that has the focus.
    Key(Own),
    Choose(Choice),
    CloseMenu,
    Pasted(u32, Option<String>),
    /// The drawer's upper edge was grabbed.
    Hold,
    /// The pointer is at this height of the window while the edge is held.
    Drag(f32),
}

// --------------------------------------------------------------- which there are

/// A terminal: its number, and its number in its thread, which is its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pane {
    id: u32,
    nth: u32,
}

/// Terminals that are in sight together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    id: u32,
    /// The thread they are of: the first one, where several agents work together.
    thread: String,
    /// It is a tab of the panel.
    docked: bool,
    panes: Vec<Pane>,
    /// The one in use.
    active: u32,
    /// They stand under each other, not side by side.
    stacked: bool,
}

/// Where a new terminal goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum To {
    Drawer,
    Panel,
    /// Beside this one, or under it.
    Beside(u32, bool),
}

/// The drawer of a thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Drawer {
    open: bool,
    /// The group it shows.
    group: u32,
}

/// All terminals by their places.
#[derive(Debug, Default)]
struct Places {
    /// Numbers terminals and groups.
    count: u32,
    groups: Vec<Group>,
    drawers: HashMap<String, Drawer>,
    /// The project's action that a terminal was opened for.
    actions: HashMap<u32, String>,
}

impl Places {
    fn group(&self, id: u32) -> Option<&Group> {
        self.groups.iter().find(|g| g.id == id)
    }

    /// The group that this terminal is in.
    fn of(&self, terminal: u32) -> Option<&Group> {
        self.groups.iter().find(|g| g.panes.iter().any(|p| p.id == terminal))
    }

    fn in_drawer<'a>(&'a self, thread: &'a str) -> impl Iterator<Item = &'a Group> {
        self.groups.iter().filter(move |g| !g.docked && g.thread == thread)
    }

    /// What the drawer of this thread shows, if it is open.
    fn shown(&self, thread: &str) -> Option<&Group> {
        self.last(thread).filter(|_| self.drawers[thread].open)
    }

    /// What the drawer showed, if it is shut.
    fn last(&self, thread: &str) -> Option<&Group> {
        self.group(self.drawers.get(thread)?.group)
    }

    fn name(&self, terminal: u32) -> String {
        if let Some(action) = self.actions.get(&terminal) {
            return action.clone();
        }
        let nth = self.groups.iter().flat_map(|g| &g.panes).find(|p| p.id == terminal).map_or(0, |p| p.nth);
        format!("Terminal {nth}")
    }

    /// A place for one more terminal of this thread, which is in use from now on. `None`: there is
    /// no room for it.
    fn add(&mut self, thread: &str, to: To) -> Option<u32> {
        let taken: Vec<u32> = self.groups.iter().filter(|g| g.thread == thread).flat_map(|g| &g.panes).map(|p| p.nth).collect();
        let pane = Pane { id: self.count + 1, nth: (1..).find(|n| !taken.contains(n))? };
        if let To::Beside(other, stacked) = to {
            let group = self.groups.iter_mut().find(|g| g.panes.iter().any(|p| p.id == other)).filter(|g| g.panes.len() < MOST)?;
            let at = group.panes.iter().position(|p| p.id == other)?;
            group.panes.insert(at + 1, pane);
            (group.active, group.stacked) = (pane.id, stacked);
            self.count += 1;
        } else {
            let group = self.count + 2;
            self.groups.push(Group { id: group, thread: thread.to_owned(), docked: to == To::Panel, panes: vec![pane], active: pane.id, stacked: false });
            if to == To::Drawer {
                self.drawers.insert(thread.to_owned(), Drawer { open: true, group });
            }
            self.count += 2;
        }
        Some(pane.id)
    }

    /// This terminal is an action's, and has its name.
    fn call(&mut self, terminal: u32, action: &str) {
        if let Some(pane) = self.groups.iter_mut().flat_map(|g| &mut g.panes).find(|p| p.id == terminal) {
            pane.nth = 0;
            self.actions.insert(terminal, action.to_owned());
        }
    }

    /// Takes a terminal away. Gives the one in use where it was; `None`: there is none any more.
    fn remove(&mut self, terminal: u32) -> Option<u32> {
        self.actions.remove(&terminal);
        let g = self.groups.iter().position(|g| g.panes.iter().any(|p| p.id == terminal))?;
        let group = &mut self.groups[g];
        let at = group.panes.iter().position(|p| p.id == terminal)?;
        group.panes.remove(at);
        if let Some(next) = group.panes.get(at).or(group.panes.last()) {
            if group.active == terminal {
                group.active = next.id;
            }
            return Some(group.active);
        }
        let gone = self.groups.remove(g);
        let drawer = self.drawers.get(&gone.thread).filter(|_| !gone.docked)?;
        if drawer.group == gone.id {
            // The one that took its place, else the one before it.
            let after = self.groups[g..].iter().find(|other| !other.docked && other.thread == gone.thread);
            match after.or(self.in_drawer(&gone.thread).last()).map(|next| next.id) {
                Some(next) => self.drawers.get_mut(&gone.thread)?.group = next,
                None => drop(self.drawers.remove(&gone.thread)),
            }
        }
        Some(self.group(self.drawers.get(&gone.thread)?.group)?.active)
    }

    /// This one is in use, and in sight where it is.
    fn pick(&mut self, terminal: u32) {
        let Some(group) = self.groups.iter_mut().find(|g| g.panes.iter().any(|p| p.id == terminal)) else { return };
        group.active = terminal;
        if let Some(drawer) = self.drawers.get_mut(&group.thread).filter(|_| !group.docked) {
            drawer.group = group.id;
        }
    }

    /// The one in use in a thread's drawer, also while that is closed.
    fn in_use(&self, thread: &str) -> Option<u32> {
        Some(self.group(self.drawers.get(thread)?.group)?.active)
    }

    /// Opens a thread's drawer, or closes it. Gives the terminal in use there; `None`: there is
    /// none, so one has to be made.
    fn open(&mut self, thread: &str, open: bool) -> Option<u32> {
        self.drawers.get_mut(thread)?.open = open;
        self.in_use(thread)
    }
}

/// The drawer's height when `wanted` was asked for (0: never dragged).
fn fitted(wanted: f32, window: f32) -> f32 {
    let wanted = if wanted > 0.0 { wanted } else { HEIGHT };
    wanted.round().min((window * SHARE).floor()).max(LEAST)
}

// ------------------------------------------------------------------- the shells

struct Shell {
    terminal: Terminal,
    /// It is in sight. Else there is nothing to draw.
    seen: Arc<AtomicBool>,
    began: Instant,
}

/// Brings what a shell has to tell to the window. The first of the three: whether it is in sight.
fn feed(id: u32) -> (Arc<AtomicBool>, impl Fn(News) + Send + Sync + 'static, Task<Msg>) {
    let (pace, news) = paced(|what| *what == News::Fresh, move |what| Msg::Term(TermMsg::News(id, what)));
    let seen = Arc::new(AtomicBool::new(false));
    let ours = seen.clone();
    let tell = move |what: News| {
        if what != News::Fresh || ours.load(Ordering::Relaxed) {
            pace.say(what);
        }
    };
    (seen, tell, news)
}

/// The menu of a terminal, at a point of the window.
struct Menu {
    id: u32,
    at: Point,
    /// It was asked for; otherwise it came with a selection.
    whole: bool,
}

#[derive(Default)]
pub struct Terms {
    places: Places,
    shells: HashMap<u32, Shell>,
    /// Those in which something ran at the last look.
    busy: HashSet<u32>,
    /// The thread whose terminals have their tabs in the panel, and the tabs of the others.
    thread: Option<String>,
    away: HashMap<String, Away>,
    /// The colors they have now.
    palette: Option<Palette>,
    /// It gets the keys back once nothing covers the window any more.
    back: Option<u32>,
    pub asked: Option<Closing>,
    menu: Option<Menu>,
    /// The drawer's upper edge is held, this far below its line.
    held: Option<f32>,
    /// The height it was dragged to (0: never).
    pub height: f32,
    /// The command that was run last with a click.
    ran: Option<(String, Instant)>,
    /// The one that is in the settings.
    alone: Option<u32>,
}

impl Terms {
    /// Something runs in a terminal of this thread.
    pub(crate) fn at_work(&self, lead: &str) -> bool {
        self.places.groups.iter().any(|g| g.thread == lead && g.panes.iter().any(|p| self.busy.contains(&p.id)))
    }

    pub fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    pub fn held(&self) -> bool {
        self.held.is_some()
    }

    pub fn let_go(&mut self) {
        self.held = None;
    }

    /// The name of a tab of the panel: that of the terminal in use there.
    pub fn title(&self, group: u32) -> Option<String> {
        self.places.group(group).map(|g| self.places.name(g.active))
    }

    /// The tabs of terminals and of web pages are to be this thread's: those of the one before are
    /// put away. Says whether it is another one. `active`: the tab that was in view.
    pub(crate) fn leave(&mut self, thread: Option<&str>, panel: &mut Panel, active: Option<Surface>) -> bool {
        if self.thread.as_deref() == thread {
            return false;
        }
        let put_away = Away::take(panel, |s| is_terminal(s) || is_page(s), active);
        if let Some(before) = std::mem::replace(&mut self.thread, thread.map(str::to_owned)).filter(|_| !put_away.is_empty()) {
            self.away.insert(before, put_away);
        }
        true
    }

    /// Puts back what was put away of the thread it is now.
    pub(crate) fn arrive(&mut self, panel: &mut Panel) {
        if let Some(back) = self.thread.as_ref().and_then(|thread| self.away.remove(thread)) {
            back.put_back(panel);
        }
    }

    /// The tabs put away among which this one is, with those of a thread that is not on screen.
    pub(crate) fn away_with(&mut self, tab: Surface) -> Option<&mut Away> {
        self.away.values_mut().find(|away| away.has(tab))
    }
}

fn is_terminal(s: &Surface) -> bool {
    matches!(s, Surface::Terminal(_))
}

/// Takes the keys from whatever has them: nothing has this name.
pub(crate) fn nowhere() -> Task<Msg> {
    focus("nowhere")
}

impl App {
    /// The first of the agents that work together in the thread on screen: the terminals are its,
    /// and so are the web pages.
    pub(crate) fn term_thread(&self) -> Option<&str> {
        self.active_lead().filter(|_| self.page == Page::Chat)
    }

    /// The folders that the terminals began in.
    pub(crate) fn term_dirs(&self) -> impl Iterator<Item = PathBuf> + '_ {
        self.terms.shells.values().map(|shell| shell.terminal.dir().to_owned())
    }

    /// The drawer of a thread is open, under its chat.
    pub fn drawer_open(&self, lead: &str) -> bool {
        self.page == Page::Chat && self.terms.places.shown(lead).is_some()
    }

    fn drawer_height(&self) -> f32 {
        fitted(self.terms.height, self.window.height)
    }

    /// So much of the chat's height the drawer takes.
    pub(crate) fn drawer_room(&self, lead: &str) -> f32 {
        if self.drawer_open(lead) { self.drawer_height() } else { 0.0 }
    }

    /// The room a terminal has where it is now.
    fn term_room(&self, t: Tokens, id: u32) -> Size {
        let places = &self.terms.places;
        let Some(group) = places.of(id) else { return Size::ZERO };
        let mut room = if group.docked { Size::new(self.surface_room(), self.window.height - t.s(BAR) - 2.0) } else { Size::new(self.chat_room(), self.drawer_height() - 1.0) };
        let count = if group.docked { group.panes.len() } else { places.in_drawer(&group.thread).map(|g| g.panes.len()).sum() };
        if count > 1 {
            room.width -= t.s(LIST) + GAP;
        }
        let part = group.panes.len() as f32;
        if group.stacked { Size::new(room.width, room.height / part) } else { Size::new(room.width / part, room.height) }
    }

    /// Starts a shell in the folder of the thread on screen. `run`: a command for it, and the name
    /// of the action it is, if it is one.
    fn term_start(&mut self, to: To, run: Option<(&str, Option<&str>)>) -> Task<Msg> {
        let Some((thread, project)) = self.term_thread().map(str::to_owned).zip(self.active_project_id()) else { return Task::none() };
        let Some(p) = self.project(&project) else { return Task::none() };
        if p.remote.is_some() {
            self.elsewhere(self.location(p));
            return Task::none();
        }
        let place = self.script_place(p);
        let Some(id) = self.terms.places.add(&thread, to) else { return Task::none() };
        let t = self.tokens();
        let (seen, tell, news) = feed(id);
        match Terminal::start(place.dir(), &place.env(), term_view::fits(t, self.term_room(t, id)), term_view::palette(t), tell) {
            Ok(terminal) => {
                if let Some((command, action)) = run {
                    terminal.enter(command);
                    if let Some(action) = action {
                        self.terms.places.call(id, action);
                    }
                }
                self.terms.shells.insert(id, Shell { terminal, seen, began: Instant::now() });
            }
            Err(why) => {
                self.terms.places.remove(id);
                self.failed("Could not open a terminal", why);
                return Task::none();
            }
        }
        match to {
            To::Panel => {
                if let Some(group) = self.terms.places.of(id) {
                    self.panel.open(Surface::Terminal(group.id));
                }
            }
            // The drawer is under the chat, which has to be there.
            _ => self.panel.maximized &= !matches!(to, To::Drawer),
        }
        Task::batch([news, focus(term_view::id(id))])
    }

    /// The folder of the thread on screen, if it has terminals: not on another machine.
    fn term_dir(&self) -> Option<PathBuf> {
        self.term_thread()?;
        let p = self.project(&self.active_project_id()?).filter(|p| p.remote.is_none())?;
        Some(self.script_place(p).dir().to_owned())
    }

    /// Every few seconds: in which terminals something runs, for the rows of their threads.
    pub(crate) fn term_beat(&mut self) -> Task<Msg> {
        if self.terms.shells.is_empty() {
            self.terms.busy.clear();
            return Task::none();
        }
        let asked: Vec<(u32, _)> = self.terms.shells.iter().map(|(id, s)| (*id, s.terminal.whether_it_runs())).collect();
        let look = async move { tokio::task::spawn_blocking(move || asked.into_iter().filter_map(|(id, runs)| runs().then_some(id)).collect()).await.unwrap_or_default() };
        Task::perform(look, |busy| Msg::Term(TermMsg::Busy(busy)))
    }

    /// Whether a click runs the commands in a thread's replies. An isolated agent's are for where
    /// it is: the terminals are outside. So are those of an agent on another machine.
    pub(crate) fn term_takes(&self, thread: &Thread) -> bool {
        self.page == Page::Chat && self.project(&thread.project_id).is_some_and(|p| p.remote.is_none() && !p.isolated)
    }

    /// Runs a command in the drawer (`runProjectScript`). One of a reply goes into the terminal in
    /// use there. An action has one of its own, which it gets again as long as the user does not
    /// type into it. Where something runs, another one is opened. `None`: no thread is on screen
    /// that has terminals.
    pub(crate) fn term_run(&mut self, command: &str, action: Option<&str>) -> Option<Task<Msg>> {
        let (thread, dir) = (self.term_thread()?.to_owned(), self.term_dir()?);
        let now = Instant::now();
        let before = self.terms.ran.replace((command.to_owned(), now));
        if before.is_some_and(|(it, at)| it == command && now - at < TWICE) {
            return Some(Task::none());
        }
        let Terms { places, shells, .. } = &self.terms;
        let free = |id: &u32| {
            let ours = places.actions.get(id).map(String::as_str) == action;
            ours && shells.get(id).is_some_and(|s| s.terminal.dir() == dir && (action.is_none() || !s.terminal.typed()) && s.terminal.waits())
        };
        let there = match action {
            None => places.in_use(&thread).filter(free),
            Some(_) => places.in_drawer(&thread).flat_map(|g| &g.panes).map(|p| p.id).find(free),
        };
        let run = Some((command, action));
        Some(match there {
            None => self.term_start(To::Drawer, run),
            // It is in another folder since the last time, so a new one takes over.
            Some(id) if action.is_some() && moves(command) => Task::batch([self.term_end(id), self.term_start(To::Drawer, run)]),
            Some(id) => {
                shells[&id].terminal.enter(command);
                self.terms.places.pick(id);
                self.terms.places.open(&thread, true);
                self.panel.maximized = false;
                focus(term_view::id(id))
            }
        })
    }

    /// Starts a program in the terminal that is in the settings, in place of the one before.
    pub(crate) fn term_alone(&mut self, program: Program) -> Result<Task<Msg>, String> {
        let ended = self.term_alone_end();
        let t = self.tokens();
        self.terms.places.count += 1;
        let id = self.terms.places.count;
        let (seen, tell, news) = feed(id);
        let path = polaris_core::sandbox::path_for(&program.0);
        let size = term_view::fits(t, Size::new(t.s(600.0), t.s(ALONE)));
        let terminal = Terminal::of(vec![program], &polaris_core::platform::home(), &[("PATH", Path::new(&path))], size, term_view::palette(t), tell)?;
        self.terms.shells.insert(id, Shell { terminal, seen, began: Instant::now() });
        self.terms.alone = Some(id);
        Ok(Task::batch([ended, news, focus(term_view::id(id))]))
    }

    /// Ends what runs in the settings' terminal, and takes it away.
    pub(crate) fn term_alone_end(&mut self) -> Task<Msg> {
        self.terms.alone.take().map_or_else(Task::none, |id| self.term_end(id))
    }

    /// The terminal that is in the settings.
    pub(crate) fn term_alone_view<'a>(&'a self, t: Tokens) -> Option<El<'a>> {
        let id = self.terms.alone?;
        let view = term_view::view(t, id, &self.terms.shells.get(&id)?.terminal, move |act| Msg::Term(TermMsg::Act(id, act)));
        Some(container(view).width(Length::Fill).height(t.s(ALONE)).padding(1).style(move |_| surface(t.background, t.border, 6.0)).into())
    }

    /// Takes a terminal away, with what runs in it.
    fn term_end(&mut self, id: u32) -> Task<Msg> {
        let had = term_view::focused().or(self.terms.back.take());
        self.terms.shells.remove(&id);
        if self.terms.menu.as_ref().is_some_and(|menu| menu.id == id) {
            self.terms.menu = None;
        }
        let Some(group) = self.terms.places.of(id).map(|g| (g.id, g.docked)) else { return Task::none() };
        let next = self.terms.places.remove(id);
        if let ((group, true), None) = (group, next) {
            self.close_anywhere(Surface::Terminal(group));
        }
        // The rest stands in another place now, and what stood there had the keys.
        match (had, next) {
            (None, _) => Task::none(),
            (Some(had), Some(next)) if had == id => focus(term_view::id(next)),
            (Some(had), None) if had == id => focus(COMPOSER_ID),
            (Some(had), _) => focus(term_view::id(had)),
        }
    }

    /// The panel's tab of a group was closed.
    pub(crate) fn term_group_end(&mut self, group: u32) {
        let gone: Vec<u32> = self.terms.places.group(group).map(|g| g.panes.iter().map(|p| p.id).collect()).unwrap_or_default();
        for id in gone {
            self.terms.shells.remove(&id);
            self.terms.places.remove(id);
        }
    }

    /// Closes tabs of the panel, after asking where a terminal is one of them. `then`: the tab to
    /// be in view after that.
    pub(crate) fn close_asking(&mut self, closed: Vec<Surface>, then: Option<Surface>) -> Task<Msg> {
        if closed.iter().any(is_terminal) {
            return self.term_update(TermMsg::Close(Closing::Tabs(closed, then)));
        }
        self.close_tabs(closed, then);
        Task::none()
    }

    /// A tab of terminals was picked, or a new one is wanted (0).
    pub(crate) fn term_open(&mut self, group: u32) -> Task<Msg> {
        let Some(id) = self.terms.places.group(group).map(|g| g.active) else { return self.term_start(To::Panel, None) };
        self.panel.open(Surface::Terminal(group));
        focus(term_view::id(id))
    }

    pub(crate) fn term_update(&mut self, msg: TermMsg) -> Task<Msg> {
        match msg {
            TermMsg::Flip => {
                let Some(thread) = self.term_thread().map(str::to_owned) else { return Task::none() };
                let open = !self.drawer_open(&thread) || self.panel_alone();
                let there = self.terms.places.open(&thread, open);
                self.panel.maximized &= !open;
                return match there {
                    _ if !open => focus(COMPOSER_ID),
                    Some(id) => focus(term_view::id(id)),
                    None => self.term_start(To::Drawer, None),
                };
            }
            TermMsg::New(docked) => return self.term_start(if docked { To::Panel } else { To::Drawer }, None),
            TermMsg::Split(id, under) => return self.term_start(To::Beside(id, under), None),
            TermMsg::Run(command) => return self.term_run(&command, None).unwrap_or_else(Task::none),
            TermMsg::Pick(id) => {
                self.terms.places.pick(id);
                return focus(term_view::id(id));
            }
            TermMsg::Close(closing) => {
                self.terms.asked = Some(closing);
                // Enter is its answer.
                return nowhere();
            }
            TermMsg::Answer(yes) => match self.terms.asked.take().filter(|_| yes) {
                Some(Closing::Terminal(id)) => return self.term_end(id),
                Some(Closing::Tabs(tabs, then)) => self.close_tabs(tabs, then),
                None => {}
            },
            // The window is drawn anew after this, and that is all there is to do.
            TermMsg::News(_, News::Fresh) => {}
            TermMsg::Busy(busy) => self.terms.busy = busy,
            // What it said last can still be read.
            TermMsg::News(id, News::Ended) if self.terms.alone == Some(id) => return self.setup_update(SetupMsg::SignInEnded),
            TermMsg::News(id, News::Ended) => {
                let Some(shell) = self.terms.shells.get(&id) else { return Task::none() };
                if shell.began.elapsed() < SOON {
                    self.say(Tone::Warn, format!("{} closed", self.terms.places.name(id)), "Its shell ended as soon as it had started.");
                }
                return self.term_end(id);
            }
            TermMsg::Act(id, act) => return self.term_act(id, act),
            TermMsg::Key(own) => {
                let Some(id) = term_view::focused().filter(|id| self.terms.alone != Some(*id)) else { return Task::none() };
                let docked = self.terms.places.of(id).is_some_and(|g| g.docked);
                return self.term_update(match own {
                    Own::New => TermMsg::New(docked),
                    Own::Split | Own::Stack => TermMsg::Split(id, own == Own::Stack),
                    Own::Close => TermMsg::Close(Closing::Terminal(id)),
                });
            }
            TermMsg::Choose(choice) => {
                let Some(id) = self.terms.menu.take().map(|menu| menu.id) else { return Task::none() };
                return self.term_choose(id, choice);
            }
            TermMsg::CloseMenu => self.terms.menu = None,
            TermMsg::Pasted(id, words) => {
                if let Some((shell, words)) = self.terms.shells.get(&id).zip(words) {
                    shell.terminal.paste(&words);
                }
            }
            TermMsg::Hold => self.terms.held = Some(self.cursor.y - (self.window.height - self.drawer_height())),
            TermMsg::Drag(y) => {
                if let Some(below) = self.terms.held {
                    self.terms.height = fitted(self.window.height - (y - below), self.window.height);
                }
            }
        }
        Task::none()
    }

    fn term_act(&mut self, id: u32, act: Act) -> Task<Msg> {
        match act {
            Act::Press => self.terms.places.pick(id),
            Act::Selected(at) => self.terms.menu = Some(Menu { id, at, whole: false }),
            Act::Menu(at) => self.terms.menu = Some(Menu { id, at, whole: true }),
            // The key that is held says that it is to be opened at all, not where.
            Act::Open(Target::Web(link)) => return self.open_link(link, false),
            // There is no panel for a file beside the settings.
            Act::Open(Target::Path(_)) if self.terms.alone == Some(id) => {}
            Act::Open(Target::Path(path)) => {
                use polaris_core::file_links::{of_code, of_link};
                let Some(shell) = self.terms.shells.get(&id) else { return Task::none() };
                match of_link(&path).or_else(|| of_code(&path)) {
                    Some(named) => return self.update_inner(Msg::Named(crate::named::NamedMsg::Press(crate::chips::Press::Click, named, shell.terminal.dir().to_owned()))),
                    None => self.say(Tone::Warn, "File not found", path),
                }
            }
        }
        Task::none()
    }

    fn term_choose(&mut self, id: u32, choice: Choice) -> Task<Msg> {
        let Some(shell) = self.terms.shells.get(&id) else { return Task::none() };
        match choice {
            Choice::Paste => iced::clipboard::read().map(move |words| Msg::Term(TermMsg::Pasted(id, words))),
            Choice::Copy => {
                let words = shell.terminal.screen().selection_to_string();
                words.map_or_else(Task::none, iced::clipboard::write)
            }
            Choice::AddToChat => {
                if let Some(picked) = shell.terminal.picked() {
                    shell.terminal.screen().selection = None;
                    self.quotes.push(polaris_core::remark::on_terminal(&self.terms.places.name(id), &picked.text, picked.lines));
                }
                Task::none()
            }
        }
    }

    /// The panel has the whole main area, and the chat with its drawer is out of sight.
    pub(crate) fn panel_alone(&self) -> bool {
        self.panel.maximized && self.settings().show_right_panel
    }

    /// Runs after every message: terminals whose thread is gone end, those in sight are drawn as
    /// programs write in them, and they wear the colors of the window.
    pub(crate) fn terms_sync(&mut self) -> Task<Msg> {
        if self.terms.shells.is_empty() {
            return if self.terms.back.take().is_some() { focus(COMPOSER_ID) } else { Task::none() };
        }
        let gone: Vec<u32> = self.terms.places.groups.iter().filter(|g| self.thread(&g.thread).is_none()).flat_map(|g| &g.panes).map(|p| p.id).collect();
        let mut tasks: Vec<Task<Msg>> = gone.into_iter().map(|id| self.term_end(id)).collect();
        let thread = self.term_thread();
        let panel = if thread.is_some() && self.settings().show_right_panel { self.panel.shown() } else { vec![] };
        let sight = if self.panel_alone() { vec![] } else { self.sight() };
        let drawers: Vec<u32> = sight.iter().filter_map(|id| self.terms.places.shown(self.store.state.lead_of(id))).map(|g| g.id).collect();
        for group in &self.terms.places.groups {
            let seen = if group.docked { panel.contains(&Surface::Terminal(group.id)) } else { drawers.contains(&group.id) };
            for shell in group.panes.iter().filter_map(|pane| self.terms.shells.get(&pane.id)) {
                shell.seen.store(seen, Ordering::Relaxed);
            }
        }
        if let Some(shell) = self.terms.alone.and_then(|id| self.terms.shells.get(&id)) {
            shell.seen.store(self.page == Page::Settings(Section::Providers), Ordering::Relaxed);
        }
        let palette = term_view::palette(self.tokens());
        if self.terms.palette.replace(palette) != Some(palette) {
            for shell in self.terms.shells.values() {
                shell.terminal.wear(palette);
            }
        }
        // A menu or a dialog gets the keys, and the terminal has them again after it.
        if self.keys_taken() {
            if let Some(id) = term_view::focused() {
                self.terms.back = Some(id);
                tasks.push(nowhere());
            }
        } else if let Some(id) = self.terms.back.take() {
            tasks.push(if self.terms.shells.contains_key(&id) { focus(term_view::id(id)) } else { focus(COMPOSER_ID) });
        }
        Task::batch(tasks)
    }

    // ------------------------------------------------------------------ the looks

    /// The drawer of a thread on screen, if it is open.
    /// `shut`: as it was before.
    pub(crate) fn drawer<'a>(&'a self, t: Tokens, lead: &str, shut: bool) -> Option<El<'a>> {
        let group = if shut { self.terms.places.last(lead) } else { self.terms.places.shown(lead) }?;
        let mates: Vec<&Group> = self.terms.places.in_drawer(&group.thread).collect();
        let body = column![ui::rule_of(fade(t.border, 0.8)), self.term_group(t, group, mates)];
        let grip = mouse_area(container(space()).width(Length::Fill).height(GRIP)).on_press(Msg::Term(TermMsg::Hold)).interaction(mouse::Interaction::ResizingVertically);
        Some(container(stack![body, grip]).width(Length::Fill).height(self.drawer_height()).into())
    }

    /// A tab of the panel. `fits`: it is one of several under each other.
    pub(crate) fn term_tab<'a>(&'a self, t: Tokens, group: u32, fits: bool) -> El<'a> {
        let Some(group) = self.terms.places.group(group) else { return space().into() };
        let view = self.term_group(t, group, vec![group]);
        if fits { container(view).height(t.s(HEIGHT)).into() } else { view }
    }

    /// The terminals of a group; over a single one its buttons, else the list of all `mates`.
    fn term_group<'a>(&'a self, t: Tokens, group: &'a Group, mates: Vec<&'a Group>) -> El<'a> {
        let mut panes: Vec<El<'a>> = vec![];
        for (n, pane) in group.panes.iter().enumerate() {
            if n > 0 {
                // The line belongs to the one after it.
                let ink = if pane.id == group.active { t.border } else { fade(t.border, 0.7) };
                let line = container(space().width(1).height(1)).style(move |_| surface(ink, Color::TRANSPARENT, 0.0));
                panes.push(if group.stacked { line.width(Length::Fill).into() } else { line.height(Length::Fill).into() });
            }
            let id = pane.id;
            panes.push(match self.terms.shells.get(&id) {
                Some(shell) => term_view::view(t, id, &shell.terminal, move |act| Msg::Term(TermMsg::Act(id, act))),
                None => space().width(Length::Fill).height(Length::Fill).into(),
            });
        }
        let panes: El<'a> = if group.stacked { Column::with_children(panes).into() } else { Row::with_children(panes).into() };
        let panes = container(panes).width(Length::Fill).height(Length::Fill);
        if mates.iter().map(|g| g.panes.len()).sum::<usize>() > 1 {
            return stack![row![panes, self.term_list(t, group, mates)].spacing(GAP)].into();
        }
        let edge = fade(t.border, 0.8);
        let tools = container(self.term_tools(t, group, true)).padding(1).style(move |_| container::Style {
            background: Some(t.background.into()),
            border: Border { color: edge, width: 1.0, radius: 6.0.into() },
            shadow: Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.05), offset: Vector::new(0.0, 1.0), blur_radius: 2.0 },
            ..Default::default()
        });
        let tools = container(tools).width(Length::Fill).align_x(Alignment::End).padding(Padding { top: 8.0, right: 8.0, ..Padding::ZERO });
        stack![row![panes].spacing(GAP), tools].into()
    }

    /// The four buttons for the terminal in use: in a box of their own, or on top of the list.
    fn term_tools<'a>(&'a self, t: Tokens, group: &'a Group, boxed: bool) -> El<'a> {
        let (line, lit) = if boxed { (fade(t.border, 0.8), t.accent) } else { (fade(t.border, 0.7), fade(t.accent, 0.7)) };
        let (id, full) = (group.active, group.panes.len() >= MOST);
        let hint = |what: &str, own: Own| format!("{what} ({})", term_keys::hint(own));
        let split = |what: &str, own: Own| if full { format!("{what} (max {MOST} per group)") } else { hint(what, own) };
        let tools = [
            ("square-split-horizontal", split("Split Terminal Horizontally", Own::Split), (!full).then_some(TermMsg::Split(id, false))),
            ("square-split-vertical", split("Split Terminal Vertically", Own::Stack), (!full).then_some(TermMsg::Split(id, true))),
            ("plus", hint("New Terminal", Own::New), Some(TermMsg::New(group.docked))),
            ("trash-2", hint("Close Terminal", Own::Close), Some(TermMsg::Close(Closing::Terminal(id)))),
        ];
        let last = tools.len() - 1;
        let mut bar = Row::new().align_y(Alignment::Center);
        for (n, (name, hint, msg)) in tools.into_iter().enumerate() {
            if n > 0 {
                bar = bar.push(container(space().width(1)).height(if boxed { t.s(16.0) } else { t.s(HEAD) - 1.0 }).style(move |_| surface(line, Color::TRANSPARENT, 0.0)));
            }
            let ink = fade(t.foreground, if msg.is_some() { 0.9 } else { 0.9 * 0.64 });
            let face = container(icon(name, t.s(13.0), ink)).center_x(t.s(21.0)).center_y(t.s(21.0));
            let round = if boxed && (n == 0 || n == last) { 5.0 } else { 0.0 };
            bar = bar.push(ui::tip(t, quiet(face, msg.map(Msg::Term), lit, round), hint, None, Position::Bottom));
        }
        bar.into()
    }

    /// All terminals of the drawer or of the tab, by their groups.
    fn term_list<'a>(&'a self, t: Tokens, shown: &'a Group, mates: Vec<&'a Group>) -> El<'a> {
        let headed = mates.len() > 1 || shown.panes.len() > 1;
        let mut list = Column::new();
        for group in mates {
            let here = group.id == shown.id;
            let mut rows = Column::new();
            if headed {
                let (mark, words) = match (group.panes.len(), group.stacked) {
                    (1, _) => ("square", "Single"),
                    (_, true) => ("square-split-vertical", "Stacked"),
                    _ => ("square-split-horizontal", "Side by side"),
                };
                let ink = if here { t.foreground } else { t.muted_foreground };
                let count = text(group.panes.len().to_string()).size(t.s(10.0)).color(fade(t.muted_foreground, 0.7));
                let head = row![icon(mark, t.s(12.0), ink), fit(words, t.s(11.0)).color(ink).width(Length::Fill), count].spacing(4).align_y(Alignment::Center);
                let head = container(head).center_y(t.s(HEAD)).padding([0, 6]).width(Length::Fill);
                let first = if here { shown.active } else { group.panes[0].id };
                rows = rows.push(quiet(head, Msg::Term(TermMsg::Pick(first)), fade(t.accent, 0.4), 4.0).selected(here, fade(t.accent, 0.5), None));
            }
            let mut names = Column::new().spacing(2);
            for pane in &group.panes {
                let active = here && pane.id == shown.active;
                let ink = if active { t.foreground } else { t.muted_foreground };
                let name = self.terms.places.name(pane.id);
                let hint = if active { format!("Close {name} ({})", term_keys::hint(Own::Close)) } else { format!("Close {name}") };
                let mark = |name: &str| container(icon(name, t.s(12.0), ink)).center(t.s(16.0));
                // Under the pointer the mark is the cross that closes it.
                let cross = mark("x").style(move |_| surface(t.muted, Color::TRANSPARENT, 6.0));
                let close = quiet(iced::widget::hover(mark("square-terminal"), cross), Msg::Term(TermMsg::Close(Closing::Terminal(pane.id))), Color::TRANSPARENT, 6.0);
                let line = row![ui::tip(t, close, hint, None, Position::Bottom), fit(name, t.s(12.0)).color(ink).width(Length::Fill)].spacing(2).align_y(Alignment::Center);
                let line = container(line).center_y(t.s(24.0)).padding(Padding { left: 6.0, right: 8.0, ..Padding::ZERO }).width(Length::Fill);
                names = names.push(quiet(line, Msg::Term(TermMsg::Pick(pane.id)), fade(t.accent, 0.6), 6.0).selected(active, t.accent, None));
            }
            list = list.push(container(rows.push(names)).padding(Padding { bottom: 2.0, ..Padding::ZERO }));
        }
        let (edge, back) = (fade(t.border, 0.7), fade(t.muted, 0.1));
        let bar = container(self.term_tools(t, shown, false)).width(Length::Fill).height(t.s(HEAD) - 1.0).align_x(Alignment::End);
        let list = container(smooth(t, container(list).padding(4), key_of(&("terminals", shown.docked, &shown.thread)), false)).height(Length::Fill);
        container(column![bar, ui::rule_of(edge), list]).padding(1).width(t.s(LIST)).height(Length::Fill).style(move |_| surface(back, edge, 0.0)).into()
    }

    /// The menu of a terminal, if it is open.
    pub(crate) fn term_menu_layer<'a>(&'a self, t: Tokens) -> Option<El<'a>> {
        let menu = self.terms.menu.as_ref()?;
        let picked = self.terms.shells.get(&menu.id)?.terminal.picked().is_some();
        let it = |label: &'static str, choice: Choice, on: bool| ui::item(label).on(on.then_some(Msg::Term(TermMsg::Choose(choice)))).el(t);
        let mut rows = vec![it("Copy", Choice::Copy, picked)];
        if self.terms.alone != Some(menu.id) {
            rows.insert(0, it("Add to chat", Choice::AddToChat, picked));
        }
        if menu.whole {
            rows.push(it("Paste", Choice::Paste, true));
        }
        let size = Size::new(t.s(140.0), t.s(rows.len() as f32 * ui::CONTROL + 10.0));
        Some(ui::floating(t, self.window, ui::menu(t, 140.0, rows), menu.at, size, Msg::Term(TermMsg::CloseMenu)))
    }

    /// "Close terminal?" (`terminalCloseConfirm.ts`).
    pub(crate) fn term_close_overlay<'a>(&'a self, t: Tokens, closing: &Closing) -> El<'a> {
        let places = &self.terms.places;
        let names: Vec<String> = match closing {
            Closing::Terminal(id) => vec![places.name(*id)],
            Closing::Tabs(tabs, _) => {
                let groups = tabs.iter().filter_map(|s| if let Surface::Terminal(group) = s { places.group(*group) } else { None });
                groups.flat_map(|g| &g.panes).map(|p| places.name(p.id)).collect()
            }
        };
        let (title, note, yes) = match &names[..] {
            [name] => (format!("Close terminal \u{201c}{name}\u{201d}?"), "This stops the running process and clears its history.", "Close terminal"),
            names => (format!("Close {} terminals?", names.len()), "This stops the running processes and clears their history.", "Close terminals"),
        };
        let head = column![
            text(title).size(t.s(20.0)).line_height(1.2).font(uifont::semibold()).color(t.foreground),
            text(note).size(t.s(14.0)).line_height(20.0 / 14.0).color(t.muted_foreground)
        ]
        .spacing(6);
        let buttons = row![
            ui::btn("Cancel").large().on(Msg::Term(TermMsg::Answer(false))).el(t),
            ui::btn(yes).danger().large().on(Msg::Term(TermMsg::Answer(true))).el(t),
        ]
        .spacing(8);
        ui::alert(t, self.window, head, buttons)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(places: &Places) -> Vec<Vec<u32>> {
        places.groups.iter().map(|g| g.panes.iter().map(|p| p.id).collect()).collect()
    }

    #[test]
    fn terminals_have_places_and_names() {
        let mut places = Places::default();
        assert_eq!(places.open("a", true), None, "there is none yet");
        let one = places.add("a", To::Drawer).unwrap();
        let two = places.add("a", To::Beside(one, false)).unwrap();
        let three = places.add("a", To::Beside(one, true)).unwrap();
        // The newest is next to the one it was split from, and in use.
        assert_eq!(ids(&places), [[one, three, two]]);
        let group = places.shown("a").unwrap();
        assert_eq!((group.active, group.stacked), (three, true));
        assert_eq!([one, two, three].map(|id| places.name(id)), ["Terminal 1", "Terminal 2", "Terminal 3"]);
        // Another thread counts for itself, and has a drawer of its own.
        let other = places.add("b", To::Panel).unwrap();
        assert_eq!((places.name(other).as_str(), places.shown("b")), ("Terminal 1", None));
        let docked = places.of(other).unwrap().id;
        assert!(places.group(docked).unwrap().docked);

        assert!(places.add("a", To::Beside(two, false)).is_some());
        assert_eq!(places.add("a", To::Beside(two, false)), None, "four are the most");
        let count = places.count;
        assert_eq!(places.remove(two), Some(places.of(one).unwrap().active));
        // A name that is free again is given again.
        let new = places.add("a", To::Drawer).unwrap();
        assert!(new > count, "but never the number");
        assert_eq!(places.name(new), "Terminal 2");
    }

    #[test]
    fn what_is_closed_leaves_its_place_to_the_next() {
        let mut places = Places::default();
        let [a, b, c] = [(); 3].map(|()| places.add("t", To::Drawer).unwrap());
        let split = places.add("t", To::Beside(b, false)).unwrap();
        assert_eq!(places.shown("t").unwrap().active, c, "the split one is not the one in sight");
        places.pick(b);
        assert_eq!(places.shown("t").unwrap().active, b);
        assert_eq!(places.remove(b), Some(split));
        assert_eq!(places.remove(split), Some(c), "the group after it");
        assert_eq!(places.remove(c), Some(a), "or the one before");
        assert_eq!(places.remove(a), None);
        assert!(places.drawers.is_empty() && places.groups.is_empty(), "the drawer closes with the last");
        assert_eq!(places.remove(a), None);
    }

    #[test]
    fn a_drawer_opens_with_what_it_had() {
        let mut places = Places::default();
        let one = places.add("t", To::Drawer).unwrap();
        let docked = places.add("t", To::Panel).unwrap();
        assert_eq!(places.open("t", false), Some(one));
        assert_eq!(places.shown("t"), None);
        // One in the panel has nothing to do with the drawer.
        places.pick(docked);
        assert_eq!(places.remove(docked), None);
        assert_eq!(places.shown("t"), None);
        assert_eq!(places.open("t", true), Some(one));
        assert_eq!(places.shown("t").unwrap().active, one);
    }

    #[test]
    fn an_actions_terminal_has_its_name() {
        let mut places = Places::default();
        let [one, lint] = [(); 2].map(|()| places.add("t", To::Drawer).unwrap());
        places.call(lint, "Lint");
        assert_eq!((places.name(one).as_str(), places.name(lint).as_str()), ("Terminal 1", "Lint"));
        // It takes no number from the others.
        let two = places.add("t", To::Drawer).unwrap();
        assert_eq!(places.name(two), "Terminal 2");
        places.open("t", false);
        assert_eq!((places.in_use("t"), places.shown("t")), (Some(two), None));
        places.remove(lint);
        assert!(places.actions.is_empty());
    }

    #[test]
    fn the_drawer_leaves_room_for_the_chat() {
        assert_eq!(fitted(0.0, 768.0), HEIGHT);
        assert_eq!(fitted(100.0, 768.0), LEAST);
        assert_eq!(fitted(2000.0, 768.0), 576.0);
        assert_eq!(fitted(2000.0, 200.0), LEAST);
    }

    #[test]
    fn a_shell_out_of_sight_only_tells_of_its_end() {
        use iced::futures::StreamExt;
        let told = |in_sight: bool| {
            let (seen, tell, task) = feed(7);
            seen.store(in_sight, Ordering::Relaxed);
            tell(News::Fresh);
            tell(News::Ended);
            drop(tell);
            let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
            runtime.block_on(iced_runtime::task::into_stream(task).unwrap().collect::<Vec<_>>()).into_iter().filter_map(|action| if let iced_runtime::Action::Output(Msg::Term(TermMsg::News(7, what))) = action { Some(what) } else { None }).collect::<Vec<_>>()
        };
        assert_eq!((told(true), told(false)), (vec![News::Fresh, News::Ended], vec![News::Ended]));
    }

    #[test]
    fn a_thread_is_marked_while_one_of_its_terminals_is_at_work() {
        let mut terms = Terms::default();
        let mut open = |thread: &str| terms.places.add(thread, To::Drawer).unwrap();
        let (first, second, other) = (open("a"), open("a"), open("b"));
        assert!(!terms.at_work("a") && !terms.at_work("b"));
        terms.busy = [second].into();
        assert!(terms.at_work("a") && !terms.at_work("b"));
        terms.busy = [other].into();
        assert!(!terms.at_work("a") && terms.at_work("b") && first != second);
    }

    #[test]
    fn tabs_of_terminals_go_with_their_thread() {
        let (mut terms, mut panel) = (Terms::default(), Panel::default());
        let [diff, one, two] = [Surface::Diff, Surface::Terminal(1), Surface::Terminal(2)];
        // `active`: the files of the thread's folder may have left before.
        fn go(terms: &mut Terms, panel: &mut Panel, thread: Option<&str>, active: Surface) -> bool {
            let other = terms.leave(thread, panel, Some(active));
            if other {
                terms.arrive(panel);
            }
            other
        }
        go(&mut terms, &mut panel, Some("a"), diff);
        for s in [one, diff, one] {
            panel.open(s);
        }
        assert!(go(&mut terms, &mut panel, Some("b"), one));
        assert_eq!((panel.tabs.clone(), panel.active), (vec![diff], Some(diff)));
        panel.open(two);
        assert!(!go(&mut terms, &mut panel, Some("b"), two));
        assert!(go(&mut terms, &mut panel, Some("a"), two));
        assert_eq!((panel.tabs.clone(), panel.active), (vec![one, diff], Some(one)));
        panel.open(diff);
        go(&mut terms, &mut panel, None, diff);
        go(&mut terms, &mut panel, Some("a"), diff);
        assert_eq!((panel.tabs, panel.active), (vec![one, diff], Some(diff)), "it was not in view");
    }
}
