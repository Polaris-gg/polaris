//! The command palette (Ctrl+K): every page, action, project and thread, by name, what can be done
//! with the thread on screen, and what was said in the threads (`said.rs`); and its other views
//! (`CommandPalette.tsx`): the lists that some commands open, as "New thread in…" does, and the two
//! that look through the project's files (`finder.rs`).

use crate::app::*;
use crate::diff_tab::combined::CombinedMsg;
use crate::finder::{Finder, FinderMsg};
use crate::fit::fit;
use crate::icons::icon;
use crate::keys::{Action, hint};
use crate::naming::NameMsg;
use crate::theme::Tokens;
use crate::thread_menu::MenuMsg;
use crate::ui::{self, fade};
use crate::uifont::{self, text};
use crate::view::*;
use iced::widget::{Column, Row, button, column, container, mouse_area, row, stack};
use iced::{Alignment, Background, Border, Length, Padding, Task};
use polaris_core::catalog;
use polaris_core::find_said::Search;
use polaris_core::model::{Message, Thread};
use polaris_core::settle::{self, Place};
use std::ops::Range;

pub const INPUT_ID: &str = "palette";
/// The dialog's width and greatest height (`max-w-xl max-h-105`).
const WIDTH: f32 = 576.0;
const HEIGHT: f32 = 420.0;
/// What the field over the list and the keys under it take of that height.
const FIELD: f32 = 48.0;
const FOOT: f32 = 41.0;
/// How many threads show before anything is typed (`RECENT_THREAD_LIMIT`).
const RECENT: usize = 12;
/// The heading over what can be done with the thread on screen.
const HERE: &str = "This thread";
/// The most models that typed words offer outside of their own list.
const MODELS: usize = 5;

#[derive(Debug, Clone)]
pub enum PaletteMsg {
    Toggle,
    Close,
    /// Escape: closes it, or goes back to the commands.
    Escape,
    /// Opens the view that looks through the project's files for names or for text, or closes it.
    Find(View),
    Finder(FinderMsg),
    /// Opens a list that has more to pick from: the projects a new thread can go to.
    List(View),
    /// From such a list to the commands.
    Back,
    /// The look with this number at what was said has more threads to go through.
    LookOn(u64),
    Query(String),
    Move(i32),
    Run,
    Pick(usize),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum View {
    #[default]
    Root,
    NewThreadIn,
    /// Until when the thread on screen is out of the way.
    Snooze,
    /// Which model it goes on with.
    Model,
    Themes,
    /// Light, dark, or as the system has it.
    Schemes,
    /// "Go to file".
    Files,
    /// "Search project contents".
    Text,
}

impl View {
    /// It looks through the project's files.
    pub fn finds(self) -> bool {
        matches!(self, View::Files | View::Text)
    }

    /// It is a list that a command opened.
    fn picks(self) -> bool {
        matches!(self, View::NewThreadIn | View::Snooze | View::Model | View::Themes | View::Schemes)
    }
}

#[derive(Default)]
pub struct Palette {
    pub view: View,
    pub query: String,
    pub at: usize,
    /// Counts the steps of the arrow keys: with each the list brings the lit row into sight.
    pub steps: u64,
    /// What the views that look through files hold. `None` there: there is no project.
    pub finder: Option<Finder>,
    /// What was said in the threads that has the typed words, and how many looks there were at it.
    pub said: Option<Search>,
    pub looks: u64,
}

impl Palette {
    /// What letters mean that came before the field could take them.
    pub fn typed(&self, letters: &str) -> PaletteMsg {
        PaletteMsg::Query(format!("{}{letters}", self.query))
    }
}

pub(crate) struct Command {
    pub icon: &'static str,
    pub label: String,
    /// The end of the label that stands out: a project's name.
    pub strong: Option<String>,
    /// The parts of the label that stand out: the typed words in a message.
    pub marks: Vec<Range<usize>>,
    /// A quieter line under the label.
    pub note: Option<String>,
    /// How long ago, at the row's end.
    pub when: Option<String>,
    pub keys: Option<&'static str>,
    /// It opens another list.
    pub more: bool,
    /// What it is found by besides its label, the most telling first.
    pub terms: Vec<String>,
    pub msg: Msg,
}

impl Command {
    pub fn new(icon: &'static str, label: impl Into<String>, terms: &[&str], msg: Msg) -> Self {
        Self { icon, label: label.into(), strong: None, marks: vec![], note: None, when: None, keys: None, more: false, terms: terms.iter().map(|w| (*w).to_owned()).collect(), msg }
    }

    fn strong(mut self, name: &str) -> Self {
        self.strong = Some(name.to_owned());
        self
    }

    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    fn keys(mut self, action: Action) -> Self {
        self.keys = hint(action);
        self
    }

    /// How well the typed words fit, the best highest; `None` when one of them is nowhere
    /// (`rankCommandPaletteItemMatch`).
    fn rank(&self, query: &str) -> Option<i32> {
        let label = format!("{}{}", self.label, self.strong.as_deref().unwrap_or(""));
        let fields: Vec<String> = std::iter::once(&label).chain(&self.terms).map(|f| f.to_lowercase()).collect();
        let words: Vec<&str> = query.split_whitespace().collect();
        let all = fields.join(" ");
        if !words.iter().all(|w| all.contains(w)) {
            return None;
        }
        let fits = fields.iter().enumerate().find(|(_, f)| words.iter().all(|w| f.contains(w)));
        Some(fits.map_or(0, |(i, f)| {
            let how = if f == query { 3 } else if f.starts_with(query) { 2 } else if f.contains(query) { 1 } else { 0 };
            1000 - 100 * (i as i32).min(9) + how
        }))
    }
}

struct Group {
    label: &'static str,
    rows: Vec<Command>,
    /// Only shown while something is typed.
    searched: bool,
}

/// The words that were typed, and whether they look at the actions only: those after a `>` do.
pub(crate) fn typed(query: &str) -> (String, bool) {
    let query = query.trim_start();
    (query.trim_start_matches('>').split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase(), query.starts_with('>'))
}

/// What of `groups` the typed words leave, the best fits of each group first.
fn found(groups: Vec<Group>, query: &str) -> Vec<Group> {
    let (typed, only_actions) = typed(query);
    let kept = groups.into_iter().filter(|g| !only_actions || matches!(g.label, "Actions" | HERE));
    if typed.is_empty() {
        return kept.filter(|g| !g.searched && !g.rows.is_empty()).collect();
    }
    kept.filter_map(|g| {
        let mut rows: Vec<(i32, Command)> = g.rows.into_iter().filter_map(|c| Some((c.rank(&typed)?, c))).collect();
        rows.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
        (!rows.is_empty()).then(|| Group { rows: rows.into_iter().map(|(_, c)| c).collect(), ..g })
    })
    .collect()
}

/// Where a new thread goes: to the project the list is narrowed to, to the one in use, or where
/// the picker says.
fn start(narrowed: Option<String>, current: Option<String>, here: bool, several: bool) -> Msg {
    if narrowed.is_none() && !here && several {
        return Msg::Palette(PaletteMsg::List(View::NewThreadIn));
    }
    narrowed.or(current).map_or(Msg::OpenAdd, Msg::NewThread)
}

impl App {
    /// The projects a new thread can go to: neither the hidden ones nor the computer's own.
    fn thread_projects(&self) -> impl Iterator<Item = &polaris_core::model::Project> {
        self.store.state.projects.iter().filter(|p| !p.hidden && !p.computer)
    }

    /// What "New thread" does (`handleNewThreadClick`): with several projects it asks for one,
    /// and with `here` or a single project the thread starts at once in the project in use. A
    /// thread list narrowed to a project has answered already: elsewhere the thread would not
    /// show in it.
    pub fn new_thread_msg(&self, here: bool) -> Msg {
        let shown = self.project_filter.as_deref().and_then(|id| self.project(id)).filter(|p| !p.hidden).map(|p| p.id.clone());
        start(shown, self.active_project_id(), here, self.thread_projects().nth(1).is_some())
    }

    fn new_thread_in(&self) -> Vec<Group> {
        let now = self.active_project_id();
        let mut projects: Vec<_> = self.thread_projects().collect();
        // The project in use comes first, the others as they are.
        projects.sort_by_key(|p| now.as_deref() != Some(p.id.as_str()));
        let mut rows: Vec<Command> = projects
            .into_iter()
            .map(|p| {
                let place = self.location(p);
                Command::new("folder", &p.name, &[&place], Msg::NewThread(p.id.clone())).note(place)
            })
            .collect();
        rows.push(Command::new("monitor", "No project", &["without project", "none", "computer"], Msg::NewComputerThread).note("A thread on your computer, in your home folder").keys(Action::NewComputerThread));
        vec![Group { label: "Projects", rows, searched: false }]
    }

    /// The thread on screen.
    fn thread_here(&self) -> Option<&Thread> {
        self.active_thread.as_deref().filter(|_| self.page == Page::Chat).and_then(|id| self.thread(id))
    }

    /// What can be done with it. Once words are typed, also what the lists behind these have for
    /// them: "snooze tomorrow", "switch opus".
    fn this_thread(&self, typed: &str) -> Vec<Command> {
        let Some(thread) = self.thread_here() else { return vec![] };
        let c = Command::new;
        let mut rows = vec![];
        // A turn that runs has no whole reply yet.
        let end = if self.running.contains_key(&thread.id) { thread.messages.iter().rposition(Message::starts_turn).unwrap_or(0) } else { thread.messages.len() };
        if let Some(at) = thread.messages[..end].iter().rposition(|m| matches!(m, Message::Assistant { .. })) {
            rows.push(c("git-fork", "Fork thread", &["branch off", "copy", "duplicate"], Msg::ForkFrom(thread.id.clone(), at)).note("Go on from the last reply in a thread of its own"));
        }
        let snoozes = self.snoozes(typed.trim_start_matches("snooze").trim_start_matches(" thread").trim_start());
        let lead = self.store.state.lead_of(&thread.id);
        match self.thread(lead).filter(|th| !th.messages.is_empty()).map(|th| self.place(th, polaris_core::model::now_secs())) {
            Some(Place::Snoozed) => rows.push(c("alarm-clock-off", "Wake thread", &["snooze", "un-snooze"], Msg::Wake(lead.to_owned()))),
            Some(place) => {
                if !snoozes.is_empty() {
                    rows.push(Command { more: true, ..c("alarm-clock", "Snooze thread…", &["later", "remind", "put off", "hide"], Msg::Palette(PaletteMsg::List(View::Snooze))) });
                }
                let settled = place == Place::Settled;
                let (icon, label) = if settled { ("undo-2", "Un-settle thread") } else { ("check", "Settle thread") };
                rows.push(c(icon, label, &["done", "finish", "put away"], Msg::Settle(lead.to_owned(), !settled)));
                if !typed.is_empty() {
                    let pinned = self.store.state.is_pinned(lead);
                    let (icon, label) = if pinned { ("pin-off", "Unpin thread") } else { ("pin", "Pin thread") };
                    rows.push(c(icon, label, &["keep", "top", "favorite"], Msg::ThreadMenu(MenuMsg::Pin(lead.to_owned(), !pinned))));
                }
            }
            None => {}
        }
        if !typed.is_empty() && self.unsent(thread) && self.draft_says(thread).is_some() {
            rows.push(c("trash", "Discard draft", &["delete", "remove", "clear"], Msg::ThreadMenu(MenuMsg::Discard(thread.id.clone()))));
        }
        rows.push(Command { more: true, ..c("sparkles", "Switch model…", &["agent", "provider", "change", "pick"], Msg::Palette(PaletteMsg::List(View::Model))) });
        if let Some((label, words, said)) = self.reference(thread) {
            rows.push(c("link", label, &["copy", "pull request", "session", "id", "address", "reference"], Msg::CopySaying(words, said)).keys(Action::CopyThread));
        }
        // The rest of its menu is there for who looks for it.
        if !typed.is_empty() && self.thread(lead).is_some_and(|th| !th.messages.is_empty()) {
            rows.push(c("pencil", "Rename thread", &["title", "name", "call"], Msg::Name(NameMsg::Begin { thread: lead.to_owned(), over_chat: true })));
            if !self.names.wanted(lead) {
                rows.push(c("refresh-cw", "Regenerate title", &["rename", "name", "generate"], Msg::Name(NameMsg::Ask(lead.to_owned()))));
            }
            if !self.store.state.crew(lead).iter().any(|agent| self.running.contains_key(&agent.id)) {
                rows.push(c("archive", "Archive thread", &["hide", "put away", "remove"], Msg::ThreadMenu(MenuMsg::Archive(lead.to_owned(), true))));
            }
        }
        if !typed.is_empty() {
            rows.extend(snoozes.into_iter().map(|row| Command { label: format!("Snooze thread: {}", row.label), ..row }));
            // Only those that are named: "model" alone is none of them.
            let named = |row: &Command| typed.split(' ').any(|word| word.len() > 1 && std::iter::once(&row.label).chain(&row.terms[..2]).any(|name| name.to_lowercase().contains(word)));
            rows.extend(self.models().into_iter().filter(|row| named(row) && row.rank(typed.trim_start_matches("switch ").trim_start_matches("to ")).is_some()).take(MODELS).map(|row| Command { label: format!("Switch to {}", row.label), ..row }));
        }
        rows
    }

    /// Until when it can be out of the way: not while it waits for the user. `typed` can say a time
    /// of its own.
    fn snoozes(&self, typed: &str) -> Vec<Command> {
        let Some(thread) = self.thread_here().filter(|th| !self.store.state.crew(&th.id).iter().any(|agent| self.waits_for(&agent.id).is_some())) else { return vec![] };
        let (now, lead) = (polaris_core::model::now_secs(), self.store.state.lead_of(&thread.id));
        if self.thread(lead).is_none_or(|th| th.messages.is_empty() || self.place(th, now) == Place::Snoozed) {
            return vec![];
        }
        let row = |p: settle::Preset| Command { when: Some(settle::when_label(p.until, now, self.utc_offset)), ..Command::new("clock", p.label, &["later"], Msg::Snooze(lead.to_owned(), p.until)) };
        let presets = settle::presets(now, self.utc_offset);
        let own = settle::until(typed, now, self.utc_offset).filter(|until| presets.iter().all(|p| p.until != *until)).map(|until| {
            let when = settle::when_label(until, now, self.utc_offset);
            Command::new("clock", format!("Until {when}"), &[typed], Msg::Snooze(lead.to_owned(), until))
        });
        presets.into_iter().map(row).chain(own).collect()
    }

    /// The models it can go on with, the starred ones first, as in the picker under the message.
    fn models(&self) -> Vec<Command> {
        let Some(thread) = self.thread_here() else { return vec![] };
        let settings = self.settings();
        let mut all = catalog::models();
        all.retain(|m| self.provider_available(m.provider));
        all.sort_by_key(|m| !settings.favorites.iter().any(|id| id == m.id));
        let row = |m: catalog::ModelInfo| {
            let (nick, by) = (settings.nickname(m.id), m.provider.label());
            let note = if nick.is_some() { format!("{by} · {}", m.name) } else { by.to_owned() };
            let when = crate::popups::in_use(thread, &m).then(|| "In use".to_owned());
            Command { when, ..Command::new("sparkles", nick.unwrap_or(m.name), &[m.name, by, "switch model"], Msg::PickModel(m.id.to_owned())).note(note) }
        };
        all.into_iter().map(row).collect()
    }

    /// The looks there are, by name.
    fn theme_rows(&self) -> Vec<Command> {
        let row = |(id, name): (&str, &str)| {
            let when = (self.settings().theme == id).then(|| "Current".to_owned());
            Command { when, ..Command::new("palette", name, &["theme", "appearance"], Msg::SetTheme(id.to_owned())) }
        };
        self.theme_names().into_iter().map(row).collect()
    }

    fn scheme_rows(&self) -> Vec<Command> {
        let row = |(scheme, name, icon)| {
            let when = (self.scheme() == scheme).then(|| "Current".to_owned());
            Command { when, ..Command::new(icon, name, &["appearance", "mode"], Msg::SetScheme(scheme)) }
        };
        [(Scheme::Light, "Light", "sun"), (Scheme::Dark, "Dark", "moon"), (Scheme::System, "System", "monitor")].into_iter().map(row).collect()
    }

    fn root(&self, typed: &str) -> Vec<Group> {
        let c = Command::new;
        let mut actions = Vec::new();
        let several = self.thread_projects().nth(1).is_some();
        if let Some(p) = self.active_project_id().and_then(|id| self.project(&id)) {
            let keys = if several { Action::NewThreadHere } else { Action::NewThread };
            actions.push(c("square-pen", "New thread in ", &["chat", "create", "draft"], Msg::NewThread(p.id.clone())).strong(&p.name).keys(keys));
        }
        if several {
            actions.push(Command { more: true, ..c("square-pen", "New thread in…", &["project", "pick", "choose", "select"], Msg::Palette(PaletteMsg::List(View::NewThreadIn))).keys(Action::NewThread) });
        }
        actions.push(c("monitor", "New computer thread", &["no project", "without project", "none", "chat"], Msg::NewComputerThread).keys(Action::NewComputerThread));
        if self.waits() {
            actions.push(c("shield-question-mark", "Review next", &["thread", "needs you", "waiting", "approval", "question", "plan", "attention"], Msg::ReviewNext).keys(Action::ReviewNext));
        }
        actions.extend([
            c("file-search", "Go to file", &["open file", "file picker", "find file", "quick open"], Msg::Palette(PaletteMsg::Find(View::Files))).keys(Action::GoToFile),
            c("text-search", "Search project contents", &["search project", "find in files", "grep", "content search", "text search"], Msg::Palette(PaletteMsg::Find(View::Text))).keys(Action::FindText),
            c("folder-plus", "Add project", &["folder", "clone", "repository", "repositories", "organization", "import"], Msg::OpenAdd),
            c("layout-dashboard", "Home", &["dashboard", "overview", "today", "activity", "page"], Msg::GoHome),
            c("git-pull-request", "Pull requests", &["pr", "review", "page"], Msg::GoPulls),
            c("git-compare", "Combined review", &["changes", "diff", "several threads", "features", "page"], Msg::Combined(CombinedMsg::Open(self.active_project_id().filter(|_| self.page == Page::Chat)))),
            c("gauge", "Usage", &["limits", "tokens", "cost", "page"], Msg::GoUsage).keys(Action::Usage),
            c("book-open", "Skills", &["skill.md", "agents", "prompts", "page"], Msg::GoSkills),
            c("archive", "Import", &["claude code", "codex", "sessions", "history", "page"], Msg::GoImport),
            c("notebook", "Workspace", &["docs", "notes", "page"], Msg::GoWorkspace),
            c("pen-line", "New doc", &["document", "note", "write", "plan", "page"], Msg::NewDoc),
            Command { more: true, ..c("palette", "Change theme…", &["colors", "look", "appearance"], Msg::Palette(PaletteMsg::List(View::Themes))) }.keys(Action::Themes),
            Command { more: true, ..c("sun-moon", "Change appearance…", &["theme", "mode", "light", "dark", "system"], Msg::Palette(PaletteMsg::List(View::Schemes))) }.keys(Action::Appearance),
            c("leaf", if self.settings().calm { "Turn calm mode off" } else { "Turn calm mode on" }, &["quiet", "focus", "minimal", "plain", "effects", "distraction"], Msg::Toggle(Flag::Calm)),
        ]);
        // A project opens its latest thread, or a first one.
        let projects = self.thread_projects().map(|p| {
            let place = self.location(p);
            let msg = self.latest_thread_of(&p.id).map_or_else(|| Msg::NewThread(p.id.clone()), Msg::SelectThread);
            c("folder", &p.name, &[&place, "project"], msg).note(place)
        });
        // The pages, then each setting on them.
        let pages: Vec<Section> = Section::ALL.into_iter().chain([Section::Diagnostics, Section::Licenses]).collect();
        let rows = crate::settings_view::SEARCHABLE.iter().filter(|(title, _)| pages.iter().all(|s| s.label() != *title));
        let rows = rows.map(|(title, s)| c("settings", title, &["settings", s.label()], Msg::GoSetting(title, *s)).note(s.label()));
        let settings = pages.iter().map(|s| c("settings", s.label(), &["settings"], Msg::GoSection(*s))).chain(rows);
        let recent = self.threads_in_sight().into_iter().map(|th| {
            let project = self.project(&th.project_id).map_or("", |p| p.name.as_str());
            let here = self.active_thread.as_deref() == Some(th.id.as_str());
            let note = if here { format!("{project} · Current thread") } else { project.to_owned() };
            Command { when: Some(ago(th.updated_at)), ..c("message-square", &th.title, &[project], Msg::SelectThread(th.id.clone())).note(note) }
        });
        vec![
            Group { label: "Actions", rows: actions, searched: false },
            Group { label: HERE, rows: self.this_thread(typed), searched: false },
            Group { label: "Projects", rows: projects.collect(), searched: true },
            Group { label: "Settings", rows: settings.collect(), searched: true },
            Group { label: "Threads", rows: recent.collect(), searched: true },
        ]
    }

    /// The rows of the open list, under their headings.
    fn groups(&self, p: &Palette) -> Vec<Group> {
        let list = |label, rows| found(vec![Group { label, rows, searched: false }], &p.query);
        match p.view {
            View::NewThreadIn => return found(self.new_thread_in(), &p.query),
            View::Snooze => return list("Snooze thread", self.snoozes(&typed(&p.query).0)),
            View::Model => return list("Models", self.models()),
            View::Themes => return list("Change theme", self.theme_rows()),
            View::Schemes => return list("Change appearance", self.scheme_rows()),
            _ => {}
        }
        let mut all = self.root(&typed(&p.query).0);
        // Before anything is typed, the threads used last stand under the actions.
        if p.query.trim().is_empty()
            && let Some(threads) = all.last_mut()
        {
            threads.label = "Recent threads";
            threads.searched = false;
            threads.rows.truncate(RECENT);
        }
        let mut all = found(all, &p.query);
        // These have the words already, and stand in an order of their own.
        let said = p.said.as_ref().map(|search| self.said_rows(search)).filter(|rows| !rows.is_empty());
        all.extend(said.map(|rows| Group { label: "Messages", rows, searched: true }));
        all
    }

    fn commands(&self, p: &Palette) -> Vec<Command> {
        self.groups(p).into_iter().flat_map(|g| g.rows).collect()
    }

    /// How many rows the open list has.
    fn rows(&self, p: &Palette) -> usize {
        if p.view.finds() { p.finder.as_ref().map_or(0, |finder| finder.count(p.view)) } else { self.commands(p).len() }
    }

    pub fn palette_update(&mut self, msg: PaletteMsg) -> Task<Msg> {
        match msg {
            PaletteMsg::Toggle => {
                if self.palette.take_if(|p| !p.view.finds()).is_some() {
                    return Task::none();
                }
                self.palette = Some(Palette::default());
                self.utc_offset = settle::local_offset();
                if !self.store.state.settings.palette_opened {
                    self.store.state.settings.palette_opened = true;
                    self.persist();
                }
                return iced::widget::operation::focus(INPUT_ID);
            }
            PaletteMsg::List(view) => {
                self.palette = Some(Palette { view, ..Default::default() });
                return iced::widget::operation::focus(INPUT_ID);
            }
            PaletteMsg::LookOn(look) => return self.look_on(look),
            PaletteMsg::Back => {
                self.palette = Some(Palette::default());
                return iced::widget::operation::focus(INPUT_ID);
            }
            PaletteMsg::Close => self.palette = None,
            PaletteMsg::Escape => {
                let back = self.palette.as_ref().is_some_and(|p| p.view.finds());
                return self.palette_update(if back { PaletteMsg::Back } else { PaletteMsg::Close });
            }
            PaletteMsg::Find(view) => return self.find_in_project(view),
            PaletteMsg::Finder(msg) => return self.finder_update(msg),
            PaletteMsg::Query(q) => {
                let Some(p) = &mut self.palette else { return Task::none() };
                // The field tells of a Backspace even when there is nothing left to take away:
                // that one goes back to the commands.
                if q.is_empty() && p.query.is_empty() {
                    return if p.view.picks() { self.palette_update(PaletteMsg::Back) } else { Task::none() };
                }
                p.query = q;
                if let Some(finder) = &mut p.finder {
                    // The row that is lit stays until the new ones come.
                    return finder.ask(p.view, &p.query, true);
                }
                p.at = 0;
                return self.look_for_said();
            }
            PaletteMsg::Move(by) => {
                let n = self.palette.as_ref().map_or(0, |p| self.rows(p));
                if let Some(p) = &mut self.palette
                    && n > 0
                {
                    p.at = (p.at as i32 + by).rem_euclid(n as i32) as usize;
                    p.steps += 1;
                    if let Some(finder) = &mut p.finder {
                        finder.reach(p.at);
                    }
                }
            }
            PaletteMsg::Run => {
                let Some(p) = &mut self.palette else { return Task::none() };
                let at = p.at;
                if p.finder.as_mut().is_some_and(|finder| !finder.enter(p.view)) {
                    return Task::none();
                }
                return self.palette_update(PaletteMsg::Pick(at));
            }
            PaletteMsg::Pick(i) if self.palette.as_ref().is_some_and(|p| p.view.finds()) => return self.finder_pick(i),
            PaletteMsg::Pick(i) => {
                let Some(c) = self.palette.as_ref().and_then(|p| self.commands(p).into_iter().nth(i)) else { return Task::none() };
                // Another list takes this one's place; anything else closes it.
                if let Msg::Palette(next) = c.msg {
                    return self.palette_update(next);
                }
                self.palette = None;
                return Task::done(c.msg);
            }
        }
        Task::none()
    }

    pub fn palette_overlay<'a>(&'a self, t: Tokens, p: &'a Palette) -> El<'a> {
        let sub = p.view.picks();
        let hint = match p.view {
            View::Root => "Search commands, projects, threads, and messages…".into(),
            View::Snooze => "Search, or type a time: 90m, 14:30, fri 9:00".into(),
            View::NewThreadIn | View::Model | View::Themes | View::Schemes => "Search…".into(),
            View::Files | View::Text => self.finder_hint(p),
        };
        let field = crate::fields::input(&hint, &p.query, |q| Msg::Palette(PaletteMsg::Query(q)), |i| {
            i.id(INPUT_ID).font(uifont::current()).on_submit(Msg::Palette(PaletteMsg::Run)).size(t.s(14.0)).padding(0).style(move |_, s| ui::bare_style(t, s)).width(Length::Fill)
        });
        let lead: El<'a> = if sub {
            mouse_area(icon("arrow-left", t.s(16.0), t.muted_foreground)).on_press(Msg::Palette(PaletteMsg::Back)).interaction(iced::mouse::Interaction::Pointer).into()
        } else {
            icon("search", t.s(16.0), t.muted_foreground).into()
        };
        let switches = p.finder.as_ref().filter(|_| p.view == View::Text).map(|finder| crate::finder::switches(t, finder));
        let end = if switches.is_some() { 9.0 } else { 17.0 };
        let field = container(row![lead, field].push(switches).spacing(10).align_y(Alignment::Center)).center_y(t.s(FIELD)).padding(Padding { top: 0.0, right: end, bottom: 0.0, left: 17.0 });
        // On a low window the list gives way, not the keys under it.
        let room = t.s(HEIGHT - FIELD - FOOT).min(self.window.height - self.top_gap() * 2.0 - t.s(FIELD + FOOT)).max(80.0);
        let body = if p.view.finds() { self.finder_body(t, p, room) } else { self.list_of_commands(t, p, room) };

        let word = |w: &'static str| text(w).size(t.s(14.0)).font(uifont::medium()).color(t.muted_foreground);
        let pair = |cap: &'static str, w: &'static str| row![cap_of(t, text(cap).size(t.s(12.0)).font(uifont::medium()).color(t.foreground).into()), word(w)].spacing(4).align_y(Alignment::Center);
        let arrow = |name: &'static str| cap_of(t, icon(name, t.s(12.0), t.foreground).into());
        let enter = if p.view.finds() { "Open file" } else { "Select" };
        let mut keys = Row::new().spacing(12).align_y(Alignment::Center).push(row![arrow("arrow-up"), arrow("arrow-down"), word("Navigate")].spacing(4).align_y(Alignment::Center)).push(pair("Enter", enter));
        if sub {
            keys = keys.push(pair("Backspace", "Back"));
        }
        let foot = container(keys.push(pair("Esc", if p.view.finds() { "Back" } else { "Close" }))).center_y(t.s(FOOT)).padding([0, 16]).width(Length::Fill).style(move |_| container::Style {
            background: Some(Background::Color(fade(t.foreground, 0.025))),
            border: Border { radius: iced::border::bottom(15.0), ..Default::default() },
            ..Default::default()
        });

        let card = container(column![field, body, foot]).padding(1).width(t.s(WIDTH)).style(move |_| surface(t.card, t.input, 16.0));
        stack![
            crate::ui::behind(Msg::Palette(PaletteMsg::Close)),
            container(crate::anim::reveal(crate::view::solid(card), t.card, 16.0).pop()).center_x(Length::Fill).padding(Padding { top: self.top_gap(), right: 16.0, bottom: 0.0, left: 16.0 })
        ]
        .into()
    }

    fn list_of_commands<'a>(&'a self, t: Tokens, p: &'a Palette, room: f32) -> El<'a> {
        let groups = self.groups(p);
        let mut list = Column::new().width(Length::Fill).padding(8);
        // The place of the lit row among the list's rows and headings, for the scrolling.
        let (mut i, mut line, mut lit) = (0, 0, 0);
        for (n, g) in groups.into_iter().enumerate() {
            let top = if n > 0 { 12.0 } else { 6.0 };
            list = list.push(container(text(g.label).size(t.s(12.0)).font(uifont::medium()).color(t.muted_foreground)).padding(Padding { top, right: 8.0, bottom: 6.0, left: 8.0 }));
            line += 1;
            for c in g.rows {
                if i == p.at {
                    // Its heading comes along with the first row.
                    lit = if i == 0 { 0 } else { line };
                }
                list = list.push(command_row(t, c, i, i == p.at));
                (i, line) = (i + 1, line + 1);
            }
        }
        if i == 0 {
            let words = match p.view {
                View::NewThreadIn => "No matching projects.",
                View::Model => "No matching models.",
                View::Themes => "No matching themes.",
                _ if p.said.as_ref().is_some_and(|search| !search.ended()) => "Searching…",
                _ => "No matching commands, projects, threads, or messages.",
            };
            return container(text(words).size(t.s(14.0)).color(t.muted_foreground)).center_x(Length::Fill).padding([40, 16]).into();
        }
        let bar = fade(t.muted_foreground, 0.5);
        container(crate::anim::smooth_scroll_fit_to(list, key_of(&(p.view, &p.query)), bar, (p.steps, lit))).max_height(room).into()
    }

    /// The dialog hangs a tenth of the window from its top (`py-[10vh]`).
    fn top_gap(&self) -> f32 {
        (self.window.height * 0.1).round()
    }
}

/// A key's cap in the line of keys.
fn cap_of<'a>(t: Tokens, face: El<'a>) -> El<'a> {
    let side = t.s(20.0);
    container(container(face).center_y(side).padding([0, 4]))
        .style(move |_| container::Style { background: Some(Background::Color(fade(t.foreground, 0.08))), border: Border { radius: 4.0.into(), ..Default::default() }, ..Default::default() })
        .into()
}

fn command_row<'a>(t: Tokens, c: Command, i: usize, lit: bool) -> El<'a> {
    let label = |words| fit(words, t.s(14.0)).color(t.foreground);
    let label: El<'a> = match c.strong {
        _ if !c.marks.is_empty() => crate::finder::marked(c.label, &c.marks, t.s(14.0), t.muted_foreground, t.foreground),
        Some(name) => row![label(c.label), fit(name, t.s(14.0)).font(uifont::semibold()).color(t.foreground)].into(),
        None => label(c.label).into(),
    };
    let mut words = Column::new().push(container(label).center_y(t.s(20.0))).width(Length::Fill).clip(true);
    if let Some(note) = c.note {
        words = words.push(container(fit(note, t.s(12.0)).color(fade(t.muted_foreground, 0.7))).center_y(t.s(16.0)));
    }
    let mut line = row![icon(c.icon, t.s(16.0), t.muted_foreground), words].spacing(8).align_y(Alignment::Center);
    if let Some(when) = c.when {
        line = line.push(text(when).size(t.s(12.0)).color(fade(t.muted_foreground, 0.7)));
    }
    if let Some(keys) = c.keys {
        line = line.push(text(keys).size(t.s(12.0)).font(uifont::medium()).color(t.muted_foreground));
    }
    if c.more {
        line = line.push(icon("chevron-right", t.s(16.0), fade(t.muted_foreground, 0.7)));
    }
    button(line).on_press(Msg::Palette(PaletteMsg::Pick(i))).width(Length::Fill).padding([6, 8]).flat(lit.then_some(t.accent), fade(t.accent, 0.6), t.foreground, 6.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(groups: &[Group]) -> Vec<(&str, Vec<&str>)> {
        groups.iter().map(|g| (g.label, g.rows.iter().map(|c| c.label.as_str()).collect())).collect()
    }

    fn sample() -> Vec<Group> {
        let c = |label: &str, terms: &[&str]| Command::new("folder", label, terms, Msg::Nothing);
        vec![
            Group { label: "Actions", rows: vec![c("New thread in ", &["chat"]).strong("polaris"), c("Usage", &["limits"]), c("Import", &["codex"])], searched: false },
            Group { label: "Projects", rows: vec![c("site", &["C:/work/polaris-site"]), c("Polaris", &["C:/work/polaris"])], searched: true },
        ]
    }

    #[test]
    fn typed_words_leave_the_rows_that_have_them_all() {
        assert_eq!(labels(&found(sample(), " ")), [("Actions", vec!["New thread in ", "Usage", "Import"])], "projects only show once something is typed");
        // By name, in any case; the name itself before a path that has it.
        assert_eq!(labels(&found(sample(), "POLARIS")), [("Actions", vec!["New thread in "]), ("Projects", vec!["Polaris", "site"])]);
        // Several words, in any order, over name and terms.
        assert_eq!(labels(&found(sample(), "chat new")), [("Actions", vec!["New thread in "])]);
        assert_eq!(labels(&found(sample(), "site work")), [("Projects", vec!["site"])]);
        // After a `>` the actions only.
        assert_eq!(labels(&found(sample(), "> polaris")), [("Actions", vec!["New thread in "])]);
        assert!(found(sample(), "nowhere").is_empty());
    }

    #[test]
    fn the_thread_on_screen_has_its_actions() {
        crate::alone::run("palette::tests::in_the_app");
    }

    #[ignore = "the_thread_on_screen_has_its_actions runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        use polaris_core::model::ProviderKind;
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        let project = app.store.add_project(&work).unwrap();
        let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        let rows = |app: &mut App, view: View, words: &str| {
            app.palette = Some(Palette { view, ..Default::default() });
            drop(app.update(Msg::Palette(PaletteMsg::Query(words.into()))));
            let groups = app.groups(app.palette.as_ref().unwrap());
            let of = |label: &str| groups.iter().find(|g| g.label == label).map(|g| g.rows.iter().map(|c| c.label.clone()).collect::<Vec<_>>()).unwrap_or_default();
            if view == View::Root { of(HERE) } else { groups.iter().flat_map(|g| g.rows.iter().map(|c| c.label.clone())).collect() }
        };
        let pick = |app: &mut App, view: View, words: &str| {
            rows(app, view, words);
            let row = app.commands(app.palette.as_ref().unwrap()).remove(0);
            app.palette = None;
            drop(app.update(row.msg));
        };

        // Nothing was said in it yet.
        drop(app.update(Msg::SelectThread(id.clone())));
        assert_eq!(rows(&mut app, View::Root, "thread"), [""; 0]);
        assert_eq!(rows(&mut app, View::Root, "switch"), ["Switch model…"]);
        let said = |text: &str| [Message::User { text: text.into(), attachments: vec![], at: Some(1), steer: false }, Message::Assistant { text: "Done.".into(), at: None }];
        *app.store.thread_mut(&id).unwrap().messages = [said("one"), said("two")].concat();
        assert_eq!(rows(&mut app, View::Root, ""), ["Fork thread", "Snooze thread…", "Settle thread", "Switch model…"]);
        assert_eq!(rows(&mut app, View::Root, "> fork"), ["Fork thread"]);
        // What the lists hold is found without opening them.
        assert_eq!(rows(&mut app, View::Root, "snooze tomorrow"), ["Snooze thread: Tomorrow"]);
        assert_eq!(rows(&mut app, View::Snooze, "tom"), ["Tomorrow"]);
        // The looks, with the one in use named.
        let current = |app: &mut App, view: View| {
            rows(app, view, " ");
            app.commands(app.palette.as_ref().unwrap()).into_iter().filter(|c| c.when.is_some()).map(|c| c.label).collect::<Vec<_>>()
        };
        app.dark = app.settings().dark;
        assert_eq!((current(&mut app, View::Themes), rows(&mut app, View::Schemes, " ")), (vec!["Polaris".to_owned()], ["Light", "Dark", "System"].map(str::to_owned).to_vec()));
        pick(&mut app, View::Schemes, "dark");
        pick(&mut app, View::Themes, "ocean");
        assert_eq!((current(&mut app, View::Schemes), app.settings().theme.as_str()), (vec!["Dark".to_owned()], "ocean"));
        // What names the thread elsewhere.
        assert_eq!(rows(&mut app, View::Root, "copy session"), [""; 0]);
        app.store.thread_mut(&id).unwrap().session_id = Some("piers".into());
        assert_eq!(rows(&mut app, View::Root, "copy session"), ["Copy session ID"]);
        app.store.thread_mut(&id).unwrap().session_id = None;
        // Any other time is typed.
        let own = |found: Vec<String>, start: &str| assert!(found.len() == 1 && found[0].starts_with(start), "{found:?}");
        own(rows(&mut app, View::Snooze, "90m"), "Until ");
        own(rows(&mut app, View::Root, "snooze 90m"), "Snooze thread: Until ");
        // The rest of its menu shows once it is looked for.
        for (words, label) in [("rename", "Rename thread"), ("regenerate", "Regenerate title"), ("archive", "Archive thread")] {
            assert_eq!(rows(&mut app, View::Root, words)[0], label);
        }
        let opus = catalog::MODELS[0].name;
        for words in ["switch to opus", "opus", "claude opus", "switch opus"] {
            assert_eq!(rows(&mut app, View::Root, words), [format!("Switch to {opus}")], "{words}");
        }
        assert_eq!(rows(&mut app, View::Root, "claude").len(), 4.min(MODELS));
        assert_eq!(rows(&mut app, View::Model, "opus"), [opus]);
        pick(&mut app, View::Root, "switch opus");
        assert_eq!(app.thread(&id).unwrap().model.as_deref(), Some(catalog::MODELS[0].id));

        pick(&mut app, View::Root, "snooze tomorrow");
        let snoozed = app.thread(&id).unwrap().snoozed_until.expect("it is out of the way");
        assert!(snoozed > polaris_core::model::now_secs());
        // It made room for the next one.
        assert_ne!(app.active_thread.as_deref(), Some(id.as_str()));
        drop(app.update(Msg::SelectThread(id.clone())));
        assert_eq!(rows(&mut app, View::Root, ""), ["Fork thread", "Wake thread", "Switch model…"]);
        pick(&mut app, View::Root, "wake thread");
        assert_eq!(app.thread(&id).unwrap().snoozed_until, None);
        pick(&mut app, View::Root, "settle");
        drop(app.update(Msg::SelectThread(id.clone())));
        assert_eq!((app.thread(&id).unwrap().settled, rows(&mut app, View::Root, "settle")), (Some(true), vec!["Un-settle thread".to_owned()]));

        // The fork has all that was said, and is on screen.
        pick(&mut app, View::Root, "fork");
        let fork = app.thread_here().unwrap();
        assert_ne!(fork.id, id);
        assert_eq!((fork.messages.len(), fork.fork.as_ref().map(|f| f.from.clone())), (4, Some(id)));
        // On another page there is no thread.
        drop(app.update(Msg::GoHome));
        assert_eq!(rows(&mut app, View::Root, ""), [""; 0]);
        // A document can be begun from there, too.
        pick(&mut app, View::Root, "new doc");
        assert!(app.page == Page::Workspace);
        assert_eq!(app.workspace.open.as_ref().map(|open| &open.id), app.store.state.docs.first().map(|d| &d.id));
        assert_eq!(app.store.state.docs.len(), 1);
    }

    #[test]
    fn letters_typed_too_early_are_not_lost() {
        let mut p = Palette::default();
        for letter in ["n", "e", "w"] {
            let PaletteMsg::Query(query) = p.typed(letter) else { panic!("not what is searched for") };
            p.query = query;
        }
        assert_eq!(p.query, "new");
    }

    #[test]
    fn several_projects_ask_where_a_thread_goes() {
        let (site, app) = (|| Some("site".to_owned()), || Some("app".to_owned()));
        assert!(matches!(start(None, app(), false, true), Msg::Palette(PaletteMsg::List(View::NewThreadIn))));
        // With Shift, or with a single project, in the project in use.
        assert!(matches!(start(None, app(), true, true), Msg::NewThread(id) if id == "app"));
        assert!(matches!(start(None, app(), false, false), Msg::NewThread(id) if id == "app"));
        // The list shows one project's threads only: there, whatever is held.
        assert!(matches!(start(site(), app(), false, true), Msg::NewThread(id) if id == "site"));
        assert!(matches!(start(site(), app(), true, true), Msg::NewThread(id) if id == "site"));
        // No project yet: one is added first.
        assert!(matches!(start(None, None, false, false), Msg::OpenAdd));
    }
}
