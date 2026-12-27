//! The command palette (Ctrl+K): every page, action, project and thread, by name; and its second
//! view, "New thread in…", which asks for the project (`CommandPalette.tsx`).

use crate::app::*;
use crate::fit::fit;
use crate::icons::icon;
use crate::keys::{Action, hint};
use crate::theme::Tokens;
use crate::ui::{self, fade};
use crate::uifont::{self, text};
use crate::view::*;
use iced::widget::{Column, Row, button, column, container, mouse_area, opaque, row, space, stack};
use iced::{Alignment, Background, Border, Length, Padding, Task};

pub const INPUT_ID: &str = "palette";
/// The dialog's width and greatest height (`max-w-xl max-h-105`).
const WIDTH: f32 = 576.0;
const HEIGHT: f32 = 420.0;
/// What the field over the list and the keys under it take of that height.
const FIELD: f32 = 48.0;
const FOOT: f32 = 41.0;
/// How many threads show before anything is typed (`RECENT_THREAD_LIMIT`).
const RECENT: usize = 12;

#[derive(Debug, Clone)]
pub enum PaletteMsg {
    Toggle,
    Close,
    /// Opens the list of projects a new thread can go to.
    NewThreadIn,
    /// From that list to the commands.
    Back,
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
}

#[derive(Default)]
pub struct Palette {
    pub view: View,
    pub query: String,
    pub at: usize,
    /// Counts the steps of the arrow keys: with each the list brings the lit row into sight.
    pub steps: u64,
}

struct Command {
    icon: &'static str,
    label: String,
    /// The end of the label that stands out: a project's name.
    strong: Option<String>,
    /// A quieter line under the label.
    note: Option<String>,
    /// How long ago, at the row's end.
    when: Option<String>,
    keys: Option<&'static str>,
    /// It opens another list.
    more: bool,
    /// What it is found by besides its label, the most telling first.
    terms: Vec<String>,
    msg: Msg,
}

impl Command {
    fn new(icon: &'static str, label: impl Into<String>, terms: &[&str], msg: Msg) -> Self {
        Self { icon, label: label.into(), strong: None, note: None, when: None, keys: None, more: false, terms: terms.iter().map(|w| (*w).to_owned()).collect(), msg }
    }

    fn strong(mut self, name: &str) -> Self {
        self.strong = Some(name.to_owned());
        self
    }

    fn note(mut self, note: impl Into<String>) -> Self {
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

/// What of `groups` the typed words leave, the best fits of each group first. Words after a `>`
/// look at the actions only.
fn found(groups: Vec<Group>, query: &str) -> Vec<Group> {
    let typed = query.to_lowercase();
    let only_actions = typed.starts_with('>');
    let typed = typed.trim_start_matches('>').split_whitespace().collect::<Vec<_>>().join(" ");
    let kept = groups.into_iter().filter(|g| !only_actions || g.label == "Actions");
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
        return Msg::Palette(PaletteMsg::NewThreadIn);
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

    fn root(&self) -> Vec<Group> {
        let c = Command::new;
        let mut actions = Vec::new();
        let several = self.thread_projects().nth(1).is_some();
        if let Some(p) = self.active_project_id().and_then(|id| self.project(&id)) {
            let keys = if several { Action::NewThreadHere } else { Action::NewThread };
            actions.push(c("square-pen", "New thread in ", &["chat", "create", "draft"], Msg::NewThread(p.id.clone())).strong(&p.name).keys(keys));
        }
        if several {
            actions.push(Command { more: true, ..c("square-pen", "New thread in…", &["project", "pick", "choose", "select"], Msg::Palette(PaletteMsg::NewThreadIn)).keys(Action::NewThread) });
        }
        actions.extend([
            c("monitor", "New computer thread", &["no project", "without project", "none", "chat"], Msg::NewComputerThread).keys(Action::NewComputerThread),
            c("folder-plus", "Add project", &["folder", "clone", "repository", "import"], Msg::OpenAdd),
            c("layout-dashboard", "Home", &["dashboard", "overview", "today", "activity", "page"], Msg::GoHome),
            c("git-pull-request", "Pull requests", &["pr", "review", "page"], Msg::GoPulls),
            c("gauge", "Usage", &["limits", "tokens", "cost", "page"], Msg::GoUsage).keys(Action::Usage),
            c("book-open", "Skills", &["skill.md", "agents", "prompts", "page"], Msg::GoSkills),
            c("archive", "Import", &["claude code", "codex", "sessions", "history", "page"], Msg::GoImport),
            c("notebook", "Workspace", &["docs", "boards", "notes", "page"], Msg::GoWorkspace),
            c("palette", "Switch between light and dark", &["theme", "appearance", "mode"], Msg::SetScheme(if self.tokens().dark { Scheme::Light } else { Scheme::Dark })),
        ]);
        // A project opens its latest thread, or a first one.
        let projects = self.thread_projects().map(|p| {
            let place = self.location(p);
            let msg = self.latest_thread_of(&p.id).map_or_else(|| Msg::NewThread(p.id.clone()), Msg::SelectThread);
            c("folder", &p.name, &[&place, "project"], msg).note(place)
        });
        let settings = Section::ALL.map(|s| c("settings", s.label(), &["settings"], Msg::GoSection(s)));
        let mut threads: Vec<_> = self.store.state.threads.iter().filter(|th| th.lead.is_none() && self.project(&th.project_id).is_some_and(|p| !p.hidden)).collect();
        threads.sort_by_key(|th| std::cmp::Reverse(th.updated_at));
        let recent = threads.into_iter().map(|th| {
            let project = self.project(&th.project_id).map_or("", |p| p.name.as_str());
            let here = self.active_thread.as_deref() == Some(th.id.as_str());
            let note = if here { format!("{project} · Current thread") } else { project.to_owned() };
            Command { when: Some(ago(th.updated_at)), ..c("message-square", &th.title, &[project], Msg::SelectThread(th.id.clone())).note(note) }
        });
        vec![
            Group { label: "Actions", rows: actions, searched: false },
            Group { label: "Projects", rows: projects.collect(), searched: true },
            Group { label: "Settings", rows: settings.into(), searched: true },
            Group { label: "Threads", rows: recent.collect(), searched: true },
        ]
    }

    /// The rows of the open list, under their headings.
    fn groups(&self, p: &Palette) -> Vec<Group> {
        if p.view == View::NewThreadIn {
            return found(self.new_thread_in(), &p.query);
        }
        let mut all = self.root();
        // Before anything is typed, the threads used last stand under the actions.
        if p.query.trim().is_empty()
            && let Some(threads) = all.last_mut()
        {
            threads.label = "Recent threads";
            threads.searched = false;
            threads.rows.truncate(RECENT);
        }
        found(all, &p.query)
    }

    fn commands(&self, p: &Palette) -> Vec<Command> {
        self.groups(p).into_iter().flat_map(|g| g.rows).collect()
    }

    pub fn palette_update(&mut self, msg: PaletteMsg) -> Task<Msg> {
        match msg {
            PaletteMsg::Toggle => {
                if self.palette.take().is_some() {
                    return Task::none();
                }
                self.palette = Some(Palette::default());
                if !self.store.state.settings.palette_opened {
                    self.store.state.settings.palette_opened = true;
                    self.persist();
                }
                return iced::widget::operation::focus(INPUT_ID);
            }
            PaletteMsg::NewThreadIn => {
                self.palette = Some(Palette { view: View::NewThreadIn, ..Default::default() });
                return iced::widget::operation::focus(INPUT_ID);
            }
            PaletteMsg::Back => {
                self.palette = Some(Palette::default());
                return iced::widget::operation::focus(INPUT_ID);
            }
            PaletteMsg::Close => self.palette = None,
            PaletteMsg::Query(q) => {
                let Some(p) = &mut self.palette else { return Task::none() };
                // The field tells of a Backspace even when there is nothing left to take away:
                // that one goes back to the commands.
                if q.is_empty() && p.query.is_empty() && p.view != View::Root {
                    return self.palette_update(PaletteMsg::Back);
                }
                (p.query, p.at) = (q, 0);
            }
            PaletteMsg::Move(by) => {
                let n = self.palette.as_ref().map_or(0, |p| self.commands(p).len());
                if let Some(p) = &mut self.palette
                    && n > 0
                {
                    p.at = (p.at as i32 + by).rem_euclid(n as i32) as usize;
                    p.steps += 1;
                }
            }
            PaletteMsg::Run => {
                let at = self.palette.as_ref().map_or(0, |p| p.at);
                return self.palette_update(PaletteMsg::Pick(at));
            }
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
        let sub = p.view != View::Root;
        let hint = if sub { "Search…" } else { "Search commands, projects, and threads…" };
        let field = crate::fields::input(hint, &p.query, |q| Msg::Palette(PaletteMsg::Query(q)), |i| {
            i.id(INPUT_ID).font(uifont::current()).on_submit(Msg::Palette(PaletteMsg::Run)).size(t.s(14.0)).padding(0).style(move |_, s| ui::bare_style(t, s)).width(Length::Fill)
        });
        let lead: El<'a> = if sub {
            mouse_area(icon("arrow-left", t.s(16.0), t.muted_foreground)).on_press(Msg::Palette(PaletteMsg::Back)).interaction(iced::mouse::Interaction::Pointer).into()
        } else {
            icon("search", t.s(16.0), t.muted_foreground).into()
        };
        let field = container(row![lead, field].spacing(10).align_y(Alignment::Center)).center_y(t.s(FIELD)).padding([0, 17]);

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
        let body: El<'a> = if i == 0 {
            container(text(if sub { "No matching projects." } else { "No matching commands, projects, or threads." }).size(t.s(14.0)).color(t.muted_foreground)).center_x(Length::Fill).padding([40, 16]).into()
        } else {
            // On a low window the list gives way, not the keys under it.
            let room = t.s(HEIGHT - FIELD - FOOT).min(self.window.height - self.top_gap() * 2.0 - t.s(FIELD + FOOT)).max(80.0);
            let bar = fade(t.muted_foreground, 0.5);
            container(crate::anim::smooth_scroll_fit_to(list, key_of(&(p.view, &p.query)), bar, (p.steps, lit))).max_height(room).into()
        };

        let word = |w: &'static str| text(w).size(t.s(14.0)).font(uifont::medium()).color(t.muted_foreground);
        let pair = |cap: &'static str, w: &'static str| row![cap_of(t, text(cap).size(t.s(12.0)).font(uifont::medium()).color(t.foreground).into()), word(w)].spacing(4).align_y(Alignment::Center);
        let arrow = |name: &'static str| cap_of(t, icon(name, t.s(12.0), t.foreground).into());
        let mut keys = Row::new().spacing(12).align_y(Alignment::Center).push(row![arrow("arrow-up"), arrow("arrow-down"), word("Navigate")].spacing(4).align_y(Alignment::Center)).push(pair("Enter", "Select"));
        if sub {
            keys = keys.push(pair("Backspace", "Back"));
        }
        let foot = container(keys.push(pair("Esc", "Close"))).center_y(t.s(FOOT)).padding([0, 16]).width(Length::Fill).style(move |_| container::Style {
            background: Some(Background::Color(fade(t.foreground, 0.025))),
            border: Border { radius: iced::border::bottom(15.0), ..Default::default() },
            ..Default::default()
        });

        let card = container(column![field, body, foot]).padding(1).width(t.s(WIDTH)).style(move |_| surface(t.card, t.input, 16.0));
        stack![
            // Nothing under it hears of the pointer: the button that opened this keeps no hint.
            opaque(mouse_area(container(space()).width(Length::Fill).height(Length::Fill)).on_press(Msg::Palette(PaletteMsg::Close))),
            container(crate::anim::reveal(crate::view::solid(card), t.card, 16.0).pop()).center_x(Length::Fill).padding(Padding { top: self.top_gap(), right: 16.0, bottom: 0.0, left: 16.0 })
        ]
        .into()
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
    let label = fit(c.label, t.s(14.0)).color(t.foreground);
    let label: El<'a> = match c.strong {
        Some(name) => row![label, fit(name, t.s(14.0)).font(uifont::semibold()).color(t.foreground)].into(),
        None => label.into(),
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
    button(line).on_press(Msg::Palette(PaletteMsg::Pick(i))).width(Length::Fill).padding([6, 8]).flat(lit.then_some(t.accent), fade(t.accent, 0.6), t.foreground, 6.0).into()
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
    fn several_projects_ask_where_a_thread_goes() {
        let (site, app) = (|| Some("site".to_owned()), || Some("app".to_owned()));
        assert!(matches!(start(None, app(), false, true), Msg::Palette(PaletteMsg::NewThreadIn)));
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
