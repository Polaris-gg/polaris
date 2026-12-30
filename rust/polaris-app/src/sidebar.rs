//! The sidebar: header artwork, the search row, the inbox of threads with what each is doing, and
//! the Working, Snoozed and Settled shelves over the footer.

use crate::app::*;
use crate::checkpoints::CheckpointMsg;
use crate::fit::fit;
use crate::icons::icon;
use crate::theme::Tokens;
use crate::ui::{self, IconBtn, Position};
use crate::uifont::{self, text};
use crate::view::*;
use iced::widget::{Column, button, column, container, mouse_area, row, space, stack, text_input};
use iced::{Alignment, Background, Color, Length, Padding, Point};
use polaris_core::model::*;
use polaris_core::settle::{self, Place};

/// A project's bot in rows and cards (the web draws its 24 px canvas over a 16 px slot).
const BOT: f32 = 16.0;

/// The blueprint header, captured from the Electron app for every theme.
fn header_art(theme: &str, dark: bool) -> &'static [u8] {
    macro_rules! art {
        ($($name:literal),*) => {{
            const ALL: &[(&str, &[u8])] = &[$(($name, include_bytes!(concat!("../assets/header/", $name, ".webp")).as_slice())),*];
            ALL
        }};
    }
    let all = art!("polaris-dark", "polaris-light", "t3-chat-dark", "t3-chat-light", "grove-dark", "grove-light", "ocean-dark", "ocean-light", "ember-dark", "ember-light", "iris-dark", "iris-light");
    let want = format!("{theme}-{}", if dark { "dark" } else { "light" });
    all.iter().find(|(n, _)| *n == want).unwrap_or(&all[if dark { 0 } else { 1 }]).1
}

/// What a thread's row says in place of its age.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    /// A turn finished while the thread was not on screen.
    Done,
    /// A plan waits for the user's word (the Electron app's "Plan Ready"). The dashboard tells
    /// it; the sidebar's rows do not, as the Electron app's do not.
    PlanReady,
    /// The turn is over, and the agent goes on by itself when something that it started ends.
    Waiting,
    /// The usage limit cut the last turn short.
    Limited,
    Failed,
    Working,
    /// The agent has questions for the user: "Input" in a row here, "Awaiting Input" on the
    /// dashboard, as in the Electron app.
    Input,
    /// The agent waits for leave to go on: "Approval" here, "Pending Approval" there.
    Approval,
}

/// A state's icon and word in a row of the sidebar (`topStatus` in the Electron app's
/// `Sidebar.tsx`). The dashboard has longer words of its own. Waiting is no progress to watch: it
/// has its word only.
pub fn status_face(status: Status) -> (Option<&'static str>, &'static str) {
    match status {
        Status::Approval => (Some("shield-question-mark"), "Approval"),
        Status::Input => (Some("message-circle-question-mark"), "Input"),
        Status::Working => (Some("circle-dashed"), "Working"),
        Status::Waiting => (None, "Waiting"),
        Status::Failed => (Some("circle-alert"), "Failed"),
        Status::Limited => (Some("circle-alert"), "Limited"),
        Status::Done => (Some("circle-check"), "Done"),
        Status::PlanReady => (Some("pencil-ruler"), "Plan Ready"),
    }
}

/// The state of one agent's thread. `now`: what goes on in it, if anything does, or what its agent
/// waits for from the user ([`App::status_now`]). `None`: nothing to tell, the row shows its age.
pub fn status_of(th: &Thread, now: Option<Status>) -> Option<Status> {
    if now.is_some_and(|now| now != Status::Waiting) {
        return now;
    }
    match th.ended_on() {
        Some(Message::Error { text }) if is_limit_error(text) => Some(Status::Limited),
        Some(Message::Error { .. }) => Some(Status::Failed),
        // It is not done yet.
        _ => now.or_else(|| th.unread.then_some(Status::Done)),
    }
}

const LIMIT_WORDS: &str = "Usage limit reached";

/// How a thread's card words a turn that did not end well, the worse the higher.
fn trouble_words(status: Status) -> Option<(Status, &'static str)> {
    match status {
        Status::Limited => Some((status, LIMIT_WORDS)),
        Status::Failed => Some((status, "Error occurred")),
        _ => None,
    }
}

/// The same for the dashboard (`resolveThreadStatusPill`), which also tells that a plan waits
/// for the user's word: before "Done", and before what the agent waits for, which the user need
/// not (`isThreadWorking`).
pub fn status_with_plan(th: &Thread, now: Option<Status>, plan_waits: bool) -> Option<Status> {
    match status_of(th, now) {
        None | Some(Status::Done | Status::Waiting) if plan_waits => Some(Status::PlanReady),
        other => other,
    }
}

/// What the list says when it has no thread to show (`Sidebar.tsx`). `scoped`: the one project
/// the list is narrowed to.
pub fn empty_words(scoped: Option<&str>) -> String {
    match scoped {
        Some(project) => format!("No threads in {project} yet"),
        None => "No threads yet".to_owned(),
    }
}

/// How long a turn has run, once that is worth telling: "4m", "2h 1m".
pub fn elapsed(secs: u64) -> String {
    match secs {
        0..=59 => String::new(),
        60..=3599 => format!("{}m", secs / 60),
        _ => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
    }
}

/// The header of a part of a list that folds: its name, a hairline, what there is to say of it
/// (`accessory`), and which way it opens (`collapsible-section-header.tsx`). `info`: in blue.
pub(crate) fn section_head<'a>(t: Tokens, label: impl iced::widget::text::IntoFragment<'a>, info: bool, accessory: Option<El<'a>>, open: bool, msg: Msg) -> El<'a> {
    let (ink, rule) = if info { (t.info_text, ui::fade(t.info_text, 0.15)) } else { (ui::fade(t.sidebar_muted, 0.6), ui::fade(t.sidebar_line, 0.6)) };
    let line = row![
        text(label).size(t.s(12.0)).font(uifont::medium()).color(ink).wrapping(uifont::Wrapping::None),
        container(space().height(1)).width(Length::Fill).style(move |_| surface(rule, Color::TRANSPARENT, 0.0)),
    ]
    .push(accessory)
    .push(icon(if open { "chevron-up" } else { "chevron-down" }, t.s(12.0), ink))
    .spacing(8)
    .align_y(Alignment::Center);
    button(container(line).center_y(t.s(32.0)).padding([0, 8]).width(Length::Fill)).padding(0).width(Length::Fill).on_press(msg).style(|_, _| button::Style::default()).into()
}

/// The header of a shelf of the sidebar. The snoozed one is the blue one.
fn shelf<'a>(t: Tokens, label: &'static str, snoozed: bool, open: bool, msg: Msg) -> El<'a> {
    container(section_head(t, label, snoozed, None, open, msg)).padding([0, 2]).into()
}

impl App {
    pub fn sidebar(&self, t: Tokens) -> El<'_> {
        let head = self.sidebar_head(t);

        let shown = self.project_filter.as_deref().and_then(|id| self.project(id)).filter(|p| !p.hidden);
        // The second line of the button's hint, when a click asks for the project.
        let at_once = matches!(self.new_thread_msg(false), Msg::Palette(_)).then(|| {
            let keys = crate::keys::hint(crate::keys::Action::NewThreadHere).map_or(String::new(), |k| format!(" ({k})"));
            format!("New thread in current project: Shift+click{keys}")
        });
        let filter_hint = shown.map_or("Filter threads by project".to_owned(), |p| format!("Showing {}", p.name));
        let side_btn = |name: &'static str, hint: String, on: bool, msg: Msg| IconBtn::new(name).ink(if on { t.sidebar_foreground } else { t.sidebar_icon }).active(on).on(msg).el(t, hint, None, Position::Bottom);
        let field = row![
            icon("search", t.s(16.0), t.sidebar_icon),
            crate::fields::input("Search", &self.search, Msg::Search, |i| i.font(uifont::medium()).size(t.s(14.0)).padding(0).style(move |_, s| text_input::Style { placeholder: t.sidebar_foreground, value: t.sidebar_foreground, ..ui::bare_style(t, s) }).width(Length::Fill)),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let search = row![
            container(field).center_y(t.s(32.0)).padding([0, 8]).width(Length::Fill),
            side_btn("folder", filter_hint, shown.is_some(), Msg::FilterMenu(true)),
            side_btn("folder-plus", "Add project".to_owned(), false, Msg::OpenAdd),
            IconBtn::new("square-pen").ink(t.sidebar_icon).on(Msg::StartThread).note(at_once).el(t, "New thread", crate::keys::hint(crate::keys::Action::NewThread), Position::Bottom),
        ]
        .spacing(4)
        .align_y(Alignment::Center);
        let search = container(search).padding(8);

        let now = now_secs();
        let q = self.search.trim().to_lowercase();
        let searching = !q.is_empty();
        let mut threads: Vec<&Thread> = self
            .store
            .state
            .threads
            .iter()
            // Agents added to a thread show as its tabs, not as threads of their own.
            .filter(|th| th.lead.is_none() && self.project(&th.project_id).is_some_and(|p| !p.hidden))
            .filter(|th| shown.is_none_or(|p| p.id == th.project_id))
            .filter(|th| !searching || th.title.to_lowercase().contains(&q) || self.project(&th.project_id).is_some_and(|p| p.name.to_lowercase().contains(&q)))
            .collect();
        threads.sort_by_key(|th| std::cmp::Reverse(th.updated_at));
        let (mut inbox, mut working, mut snoozed, mut settled) = (vec![], vec![], vec![], vec![]);
        for th in threads {
            match self.place(th, now) {
                // What runs waits on its own shelf and comes back up when it has something to say.
                Place::Active if !searching && self.busy(th) => working.push(th),
                Place::Active => inbox.push(th),
                Place::Snoozed => snoozed.push(th),
                Place::Settled => settled.push(th),
            }
        }
        snoozed.sort_by_key(|th| th.snoozed_until);

        // Cards are 2 px apart from each other and 1 px from what follows, as the web's list.
        let mut list = Column::new().spacing(1).padding(Padding { top: 0.0, right: 8.0, bottom: 8.0, left: 8.0 });
        if self.path_open {
            list = list.push(crate::fields::input("Project folder path, then Enter", &self.path_input, Msg::PathInput, |i| {
                i.font(uifont::current()).on_submit(Msg::AddProject).size(t.s(13.0)).padding(8).style(move |_, s| input_style(t, s))
            }));
        }
        for th in &inbox {
            list = list.push(self.thread_row(t, th));
        }
        // A search looks through everything.
        if searching {
            for th in &snoozed {
                list = list.push(self.thread_line(t, th, Place::Snoozed, now));
            }
            for th in &settled {
                list = list.push(self.thread_line(t, th, Place::Settled, now));
            }
            if inbox.is_empty() && snoozed.is_empty() && settled.is_empty() {
                list = list.push(container(text("No thread matches.").size(t.s(13.0)).color(t.sidebar_muted)).padding([10, 10]));
            }
        }
        let visible = || self.store.state.projects.iter().filter(|p| !p.hidden);
        if visible().next().is_none() && !searching {
            list = list.push(
                container(
                    column![
                        text("No projects yet").size(t.s(13.0)).color(t.sidebar_muted),
                        ui::btn("Add project").icon("folder-plus").on(Msg::OpenAdd).el(t),
                    ]
                    .spacing(10)
                    .align_x(Alignment::Center),
                )
                .center_x(Length::Fill)
                .padding([28, 0]),
            );
        } else if !searching && inbox.is_empty() && working.is_empty() && snoozed.is_empty() && settled.is_empty() {
            // A project with no thread has no row of its own, as on the web: the folder button
            // lists every project, and the list says that it is empty (`Sidebar.tsx`).
            let words = text(empty_words(shown.map(|p| p.name.as_str()))).size(t.s(12.0)).color(ui::fade(t.muted_foreground, 0.6)).align_x(Alignment::Center).width(Length::Fill);
            list = list.push(container(words).padding([24, 8]));
        }

        let mut shelves = Column::new().spacing(1).padding(Padding { top: 0.0, right: 8.0, bottom: 8.0, left: 8.0 });
        if !searching {
            if !working.is_empty() {
                shelves = shelves.push(shelf(t, "Working", false, !self.hide_working, Msg::ToggleWorking));
                if !self.hide_working {
                    for th in &working {
                        shelves = shelves.push(self.thread_row(t, th));
                    }
                }
            }
            if !snoozed.is_empty() {
                shelves = shelves.push(shelf(t, "Snoozed", true, self.show_snoozed, Msg::ToggleSnoozed));
                if self.show_snoozed {
                    for th in &snoozed {
                        shelves = shelves.push(self.thread_line(t, th, Place::Snoozed, now));
                    }
                }
            }
            if !settled.is_empty() {
                shelves = shelves.push(shelf(t, "Settled", false, self.show_settled, Msg::ToggleSettled));
                if self.show_settled {
                    for th in &settled {
                        shelves = shelves.push(self.thread_line(t, th, Place::Settled, now));
                    }
                }
            }
        }
        let hidden: Vec<&Project> = self.store.state.projects.iter().filter(|p| p.hidden).collect();
        if !hidden.is_empty() {
            shelves = shelves.push(shelf(t, "Hidden projects", false, self.show_hidden, Msg::ToggleHiddenSection));
            if self.show_hidden {
                for p in hidden {
                    let line = row![faded_bot(&p.name, t.s(BOT)), fit(&p.name, t.s(14.0)).color(ui::fade(t.muted_foreground, 0.7)).width(Length::Fill)].spacing(10).align_y(Alignment::Center);
                    shelves = shelves.push(mouse_area(container(line).center_y(t.s(36.0)).padding([0, 10]).width(Length::Fill)).on_right_press(Msg::OpenMenu(p.id.clone())));
                }
            }
        }

        let mut bottom = Column::new();
        let foot = |name: &'static str, hint: &'static str, msg: Msg, on: bool| {
            let ink = if on { t.sidebar_foreground } else { t.sidebar_icon };
            let face = button(container(icon(name, t.s(16.0), ink)).center(t.s(32.0))).padding(0).on_press(msg).style(|_, _| button::Style::default());
            ui::tip(t, crate::anim::hover(face, t.row_hover, 8.0).selected(on, t.row_hover, None), hint, None, Position::Top)
        };
        // Round and quiet, as the web's refresh button in this corner.
        let refresh = {
            let face = button(container(icon("refresh-cw", t.s(16.0), ui::fade(t.sidebar_icon, 0.6))).center(t.s(32.0))).padding(0).on_press(Msg::RefreshGit).style(|_, _| button::Style::default());
            ui::tip(t, crate::anim::hover(face, t.row_hover, 16.0), "Read branches and changes again", None, Position::Top)
        };
        // On a tool's page the way back stands where the four buttons are (`SidebarChrome.tsx`).
        let footer = if crate::view::TOOLS.iter().any(|x| x.0 == self.page) {
            row![container(back_button(t, Msg::CloseSettings)).width(Length::Fill), refresh]
        } else {
            row![
                foot("settings", "Settings", Msg::OpenSettings, false),
                foot("home-tiles", "Home", Msg::GoHome, self.page == Page::Dashboard),
                foot("notebook-tabs", "Workspace: docs and boards", Msg::GoWorkspace, self.page == Page::Workspace),
                foot("wrench", "Tools: skills, import, usage, pull requests", Msg::GoTools, false),
                space::horizontal(),
                refresh,
            ]
        };
        bottom = bottom.push(container(footer.spacing(4).align_y(Alignment::Center)).padding([4, 8]));

        // The shelves keep to the lower half, so the inbox always has room.
        let room = (self.window.height * 0.5).max(180.0);
        let body = column![container(smooth(t, list, 7, false)).height(Length::Fill), container(smooth_fit(t, shelves, 8)).max_height(room), bottom];
        sidebar_frame(self, t, head, column![search, body].into())
    }

    /// The top of a sidebar: its switch and the wordmark, which leads home. Drags the window.
    pub(crate) fn sidebar_head<'a>(&self, t: Tokens) -> El<'a> {
        let st = self.settings();
        let art = st.sidebar_artwork && !st.calm;
        // Over the artwork the header is white whatever the theme.
        let star = if art { Color::WHITE } else { t.sidebar_foreground };
        let ink = ui::fade(star, 0.9);
        let wordmark = row![crate::icons::sparkle(t.s(13.7), star), text("Polaris").size(t.s(14.0)).font(uifont::medium()).color(ink)].spacing(4).align_y(Alignment::Center);
        mouse_area(
            container(
                row![
                    IconBtn::new("panel-left-close").ink(ink).on(Msg::ToggleSidebar).el(t, "Toggle sidebar", crate::keys::hint(crate::keys::Action::Sidebar), Position::Bottom),
                    button(wordmark).padding([4, 0]).on_press(Msg::GoHome).style(|_, _| button::Style::default()),
                ]
                .spacing(11)
                .align_y(Alignment::Center),
            )
            .center_y(t.s(BAR))
            .padding(Padding { left: 13.0, right: 12.0, ..Padding::ZERO })
            .width(Length::Fill),
        )
        .on_press(Msg::DragWindow)
        .into()
    }

    /// The thread on screen, as the sidebar lists it (an added agent's lead).
    pub fn active_lead(&self) -> Option<&str> {
        self.active_thread.as_deref().map(|id| self.store.state.lead_of(id))
    }

    /// What goes on in one agent's thread, or what its agent waits for from the user.
    fn status_now(&self, thread_id: &str) -> Option<Status> {
        let works = self.running.contains_key(thread_id).then_some(Status::Working);
        self.waits_for(thread_id).or(works).or_else(|| self.awaits(thread_id).then_some(Status::Waiting))
    }

    /// The state of one agent's thread, as the dashboard and other devices tell it.
    pub(crate) fn status_told(&self, th: &Thread) -> Option<Status> {
        status_with_plan(th, self.status_now(&th.id), self.plan_waiting(th).is_some())
    }

    /// The thread is busy with something that does not need the user (`isThreadWorking`): a turn
    /// runs, or its agent waits for what it started. What asks for the user stays in the inbox.
    fn busy(&self, th: &Thread) -> bool {
        let crew = self.store.state.crew(&th.id);
        let told = crew.iter().filter_map(|a| self.status_told(a));
        !crew.iter().any(|a| self.plan_waiting(a).is_some()) && matches!(told.max(), Some(Status::Working | Status::Waiting))
    }

    /// The agents of a thread as small marks, one per kind, with a count past one agent.
    fn crew_glyphs<'a>(&'a self, t: Tokens, crew: &[&'a Thread]) -> El<'a> {
        let mut kinds: Vec<ProviderKind> = vec![];
        for a in crew {
            if !kinds.contains(&a.provider) {
                kinds.push(a.provider);
            }
        }
        let mut r = iced::widget::Row::new().spacing(4).align_y(Alignment::Center);
        if crew.len() > 1 {
            r = r.push(text(format!("{}", crew.len())).size(t.s(11.0)).color(t.meta));
        }
        for k in kinds {
            r = r.push(provider_glyph(t, k));
        }
        r.into()
    }

    pub fn active_project_id(&self) -> Option<String> {
        self.active_thread
            .as_deref()
            .and_then(|id| self.thread(id))
            .map(|t| t.project_id.clone())
            .or_else(|| self.store.state.projects.iter().find(|p| !p.hidden).map(|p| p.id.clone()))
    }

    /// "Working 4m" and its kin, in the state's color.
    fn status_label<'a>(&self, t: Tokens, status: Status, crew: &[&Thread]) -> El<'a> {
        let (name, word) = status_face(status);
        // `text-warning-foreground` for leave, indigo for answers, `text-info` for work.
        let ink = match status {
            Status::Approval => t.warning_text,
            Status::Input => t.attention,
            Status::Working => t.info,
            Status::Waiting => t.muted_foreground,
            Status::Failed => t.error,
            Status::Limited => t.warning,
            Status::Done => t.success,
            Status::PlanReady => t.plan,
        };
        let since = crew.iter().filter_map(|a| self.started.get(&a.id)).map(|at| at.elapsed().as_secs()).max();
        let label = match since.map(elapsed).filter(|e| status == Status::Working && !e.is_empty()) {
            Some(e) => format!("{word} {e}"),
            None => word.to_owned(),
        };
        let turning = status == Status::Working && !self.settings().calm;
        let mark = name.map(|name| crate::icons::spinner(name, t.s(16.0), ink, turning));
        row![].push(mark).push(text(label).size(t.s(12.0)).font(uifont::medium()).color(ink).wrapping(uifont::Wrapping::None))
            .spacing(4)
            .align_y(Alignment::Center)
            .into()
    }

    /// A thread in the inbox or on the Working shelf: project and state, title, branch and agents
    /// (the web's `sidebar-row-card`, 78 px).
    fn thread_row<'a>(&'a self, t: Tokens, th: &'a Thread) -> El<'a> {
        let pname = self.project(&th.project_id).map(|p| p.name.as_str()).unwrap_or("?");
        let active = self.page == Page::Chat && self.active_lead() == Some(th.id.as_str());
        let beside = self.beside_lead() == Some(th.id.as_str());
        let crew = self.store.state.crew(&th.id);
        let status = crew.iter().filter_map(|a| status_of(a, self.status_now(&a.id))).max();
        let busy = status == Some(Status::Working);
        let hovered = self.hover_thread.as_deref() == Some(th.id.as_str());
        // A word button of the hover actions: gray, and the text's own color under the pointer.
        let act = |label: &'static str, name: &'static str, size: f32, hint: &'static str, msg: Msg| -> El<'a> {
            let mut line = row![icon(name, t.s(size), t.sidebar_muted)].spacing(4).align_y(Alignment::Center);
            if !label.is_empty() {
                line = line.push(text(label).size(t.s(12.0)).color(t.sidebar_muted).wrapping(uifont::Wrapping::None));
            }
            let face = button(container(line).center_y(t.s(20.0)).padding([0, 6])).padding(0).on_press(msg).style(|_, _| button::Style::default());
            ui::tip(t, crate::anim::hover(face, t.row_hover, 8.0), hint, None, Position::Top)
        };
        let corner: El<'a> = if hovered && !busy {
            // What waits for the user is not put off (`canSnooze`).
            let waits = matches!(status, Some(Status::Input | Status::Approval));
            let snooze = (!waits).then(|| act("", "clock", 12.0, "Snooze thread", Msg::SnoozeMenu(th.id.clone())));
            row![].push(snooze).push(act("Settle", "check", 14.0, "Settle thread", Msg::Settle(th.id.clone(), true))).align_y(Alignment::Center).into()
        } else if let Some(status) = status {
            self.status_label(t, status, &crew)
        } else {
            text(ago(th.updated_at)).size(t.s(12.0)).color(t.meta).wrapping(uifont::Wrapping::None).into()
        };
        let branch = self.branch_of(th);
        let faint = ui::fade(t.muted_foreground, 0.4);
        let under: El<'a> = match branch {
            Some(branch) => row![icon(if th.worktree.is_some() { "git-fork" } else { "git-branch" }, t.s(12.0), faint), fit(branch, t.s(12.0)).color(faint).width(Length::Fill)].spacing(6).align_y(Alignment::Center).into(),
            None => space::horizontal().into(),
        };
        // What is open, new or needs a look stands out; what was read steps back.
        let recedes = !active && !beside && status.is_none_or(|s| matches!(s, Status::Working | Status::Waiting));
        let weight = if recedes { uifont::current() } else { uifont::medium() };
        let title = fit(&th.title, t.s(14.0)).line(t.s(20.0)).font(weight).color(if recedes { t.meta } else { ui::fade(t.sidebar_foreground, 0.9) });
        let body = column![
            row![
                project_bot(t, pname, t.s(BOT), mood_for(busy, th.updated_at), busy && !self.settings().calm),
                fit(pname, t.s(12.0)).font(weight).color(t.meta).width(Length::Fill),
                corner,
            ]
            .spacing(6)
            .height(t.s(20.0))
            .align_y(Alignment::Center),
            space().height(t.s(4.0)),
            title,
            space().height(t.s(2.0)),
            row![under, self.crew_glyphs(t, &crew)].spacing(6).height(t.s(14.0)).align_y(Alignment::Center),
        ];
        let face = button(body).on_press(Msg::SelectThread(th.id.clone())).width(Length::Fill).padding([8, 10]).style(|_, _| button::Style::default());
        let card = mouse_area(row_face(t, face, active, beside))
            .on_enter(Msg::Hover(th.id.clone()))
            .on_exit(Msg::Unhover(th.id.clone()))
            .on_right_press(Msg::OpenThreadMenu(th.id.clone()));
        // Only the open thread's row has a face for frost and snow to hold on to.
        let hold = if active { 1.0 } else { 0.0 };
        let card = crate::winter::frost(card, 8.0).ice(0.9 * hold).snow(5.0 * hold).key(crate::view::key_of(&("row", &th.id)));
        let row = container(crate::peek::peek(card, self.window, !self.covered(), move || self.thread_card(t, th))).padding([2, 0]);
        crate::split::draggable(row, &th.id, self.takes_beside())
    }

    /// A one-line row for a snoozed or settled thread (36 px): a grayed bot, the title, its age.
    fn thread_line<'a>(&'a self, t: Tokens, th: &'a Thread, place: Place, now: u64) -> El<'a> {
        let pname = self.project(&th.project_id).map(|p| p.name.as_str()).unwrap_or("?");
        let hovered = self.hover_thread.as_deref() == Some(th.id.as_str());
        let snoozed = place == Place::Snoozed;
        let active = self.page == Page::Chat && self.active_lead() == Some(th.id.as_str());
        let beside = self.beside_lead() == Some(th.id.as_str());
        let lit = hovered || active || beside;
        let quiet = ui::fade(t.muted_foreground, 0.7);
        let corner: El<'a> = if hovered {
            let (name, hint, msg) = if snoozed { ("alarm-clock-off", "Wake now", Msg::Wake(th.id.clone())) } else { ("undo-2", "Un-settle thread", Msg::Settle(th.id.clone(), false)) };
            let face = button(container(icon(name, t.s(14.0), t.sidebar_muted)).center_x(t.s(26.0)).center_y(t.s(24.0))).padding(0).on_press(msg).style(|_, _| button::Style::default());
            ui::tip(t, crate::anim::hover(face, t.row_hover, 8.0), hint, None, Position::Top)
        } else {
            let label = match (snoozed, th.snoozed_until) {
                (true, Some(until)) => settle::wake_label(until, now),
                _ => ago(th.updated_at),
            };
            text(label).size(t.s(12.0)).color(quiet).wrapping(uifont::Wrapping::None).into()
        };
        let bot: El<'a> = if lit { project_bot(t, pname, t.s(BOT), mood_for(false, th.updated_at), false) } else { faded_bot(pname, t.s(BOT)) };
        let line = row![bot, fit(&th.title, t.s(14.0)).line(t.s(20.0)).color(if lit { ui::fade(t.sidebar_foreground, 0.9) } else { quiet }).width(Length::Fill), corner].spacing(10).align_y(Alignment::Center);
        let face = button(container(line).center_y(t.s(36.0)).padding(Padding { left: 10.0, right: if hovered { 4.0 } else { 10.0 }, ..Padding::ZERO }).width(Length::Fill)).padding(0).on_press(Msg::SelectThread(th.id.clone())).width(Length::Fill).style(|_, _| button::Style::default());
        let line = mouse_area(row_face(t, face, active, beside))
            .on_enter(Msg::Hover(th.id.clone()))
            .on_exit(Msg::Unhover(th.id.clone()))
            .on_right_press(Msg::OpenThreadMenu(th.id.clone()));
        crate::split::draggable(crate::peek::peek(line, self.window, !self.covered(), move || self.thread_card(t, th)), &th.id, self.takes_beside())
    }

    /// What the card beside a thread's row tells (`SidebarThreadTooltip` in `Sidebar.tsx`): the
    /// whole title, the project, the branch, the model of each of its agents, and what went wrong.
    fn thread_card<'a>(&'a self, t: Tokens, th: &'a Thread) -> El<'a> {
        let quiet = ui::fade(t.foreground, 0.75);
        let slot = |mark: El<'a>| container(mark).center(t.s(12.0));
        let line = |mark: El<'a>, words: String, ink: Color| row![slot(mark), fit(words, t.s(12.0)).color(ink)].spacing(8).align_y(Alignment::Center);
        let mut facts = Column::new().spacing(6).padding(Padding { left: 2.0, ..Padding::ZERO });
        if let Some(p) = self.project(&th.project_id) {
            facts = facts.push(line(project_bot(t, &p.name, t.s(12.0), crate::bot::Mood::Idle, false), p.name.clone(), quiet));
        }
        if let Some(branch) = self.branch_of(th) {
            let mark = if th.worktree.is_some() { "git-fork" } else { "git-branch" };
            facts = facts.push(line(icon(mark, t.s(12.0), t.muted_foreground).into(), branch, t.muted_foreground));
        }
        let crew = self.store.state.crew(&th.id);
        for a in &crew {
            facts = facts.push(line(provider_glyph(t, a.provider), self.settings().model_label(a.provider, a.model.as_deref()), quiet));
        }
        // The row has a word for one thing only; the card still tells what went wrong.
        let trouble = crew.iter().filter_map(|a| status_of(a, self.status_now(&a.id))).filter_map(trouble_words).max();
        if let Some((_, words)) = trouble {
            let ink = if words == LIMIT_WORDS { t.warning_text } else { t.error_text };
            facts = facts.push(line(icon("circle-alert", t.s(12.0), ink).into(), words.to_owned(), ink));
        }
        let title = fit(&th.title, t.s(12.0)).font(uifont::medium()).color(t.foreground);
        container(column![title, facts].spacing(8)).padding([12, 12]).max_width(t.s(320.0)).style(ui::popover(t, 6.0)).into()
    }

    /// The branch a thread works on: its worktree's, or the one its project's folder is on.
    fn branch_of(&self, th: &Thread) -> Option<String> {
        th.worktree.as_ref().map(|w| w.branch.clone()).or_else(|| self.git.get(&th.project_id).and_then(|g| g.branch.clone()))
    }

    /// The folder button's list: every project, or one (the web's project filter).
    pub fn filter_overlay<'a>(&'a self, t: Tokens) -> El<'a> {
        let mut rows: Vec<El<'a>> = vec![ui::item("All projects").icon("folder").selected(self.project_filter.is_none()).on(Msg::FilterProject(None)).el(t)];
        let projects: Vec<&Project> = self.store.state.projects.iter().filter(|p| !p.hidden).collect();
        for p in &projects {
            rows.push(
                ui::item(p.name.as_str())
                    .lead(project_bot(t, &p.name, t.s(BOT), crate::bot::Mood::Idle, false))
                    .trail(ui::icon_btn_small(t, "settings", "Project settings", Msg::ProjectMenuFromThread(p.id.clone())))
                    .selected(self.project_filter.as_deref() == Some(p.id.as_str()))
                    .on(Msg::FilterProject(Some(p.id.clone())))
                    .el(t),
            );
        }
        let height = 8.0 + (projects.len() + 1) as f32 * 33.0;
        ui::floating(t, self.window, ui::menu(t, 224.0, rows), Point::new(8.0, t.s(82.0)), iced::Size::new(t.s(224.0), t.s(height)), Msg::FilterMenu(false))
    }

    /// Right-click on a thread: settle, snooze, and the rest.
    pub fn thread_menu_overlay<'a>(&'a self, t: Tokens, menu: &'a ThreadMenu) -> El<'a> {
        let Some(th) = self.thread(&menu.thread_id) else { return space().into() };
        let id = th.id.clone();
        let now = now_secs();
        let place = self.place(th, now);
        let it = |name: &'static str, label: &'static str, msg: Msg| ui::item(label).icon(name).on(msg);
        let mut rows: Vec<El<'a>> = vec![match place {
            Place::Settled => it("undo-2", "Un-settle", Msg::Settle(id.clone(), false)).el(t),
            _ => it("check", "Settle", Msg::Settle(id.clone(), true)).el(t),
        }];
        if place == Place::Snoozed {
            rows.push(it("alarm-clock-off", "Wake now", Msg::Wake(id.clone())).el(t));
        } else {
            let waits = self.store.state.crew(&id).iter().any(|a| self.waits_for(&a.id).is_some());
            let snooze = ui::item("Snooze").icon("alarm-clock").on((!waits).then_some(Msg::ThreadSnoozeList));
            rows.push(snooze.trail(icon(if menu.snoozing { "chevron-up" } else { "chevron-down" }, t.s(12.0), t.muted_foreground)).el(t));
            if menu.snoozing && !waits {
                for p in settle::presets(now, self.utc_offset) {
                    rows.push(ui::item(p.label).icon("clock").hint(t, settle::when_label(p.until, now, self.utc_offset)).on(Msg::Snooze(id.clone(), p.until)).el(t));
                }
            }
        }
        rows.push(ui::menu_rule(t));
        if self.takes_beside() && !self.in_sight(self.store.state.lead_of(&id)) {
            rows.push(it("columns-2", "Open beside", Msg::Split(crate::split::SplitMsg::Open(id.clone()))).el(t));
        }
        if !menu.snoozing && self.project(&th.project_id).is_some_and(|p| p.remote.is_none()) {
            rows.push(it("terminal", "Open terminal", Msg::Terminal(id.clone())).el(t));
            if self.movable(&id) {
                rows.push(it("git-fork", "Create worktree", Msg::CreateWorktree(id.clone())).el(t));
            }
            if menu.restoring {
                rows.push(it("undo-2", "Replace files and index?", Msg::Checkpoint(CheckpointMsg::Restore(id.clone()))).danger().el(t));
                rows.push(it("x", "Cancel", Msg::CloseThreadMenu).el(t));
            } else {
                rows.push(it("check-check", "Save checkpoint", Msg::Checkpoint(CheckpointMsg::Save(id.clone()))).el(t));
                rows.push(it("history", "Restore checkpoint…", Msg::Checkpoint(CheckpointMsg::Ask)).el(t));
            }
            rows.push(ui::menu_rule(t));
        }
        if self.active_lead() == Some(self.store.state.lead_of(&id)) && self.page == Page::Chat {
            rows.push(it("bot", "Add agent", Msg::ToggleAddAgent).el(t));
            if !self.running.contains_key(&id) {
                rows.push(it("refresh-cw", "New chat in this project…", Msg::FreshOpen).el(t));
            }
            rows.push(ui::menu_rule(t));
        }
        rows.push(it("square-pen", "New thread here", Msg::NewThread(th.project_id.clone())).el(t));
        rows.push(it("folder", "Project…", Msg::ProjectMenuFromThread(th.project_id.clone())).el(t));
        rows.push(it("trash", "Delete thread", Msg::DeleteThread(id)).danger().el(t));
        let height = rows.len() as f32 * 28.0 + 16.0;
        ui::floating(t, self.window, ui::menu(t, 248.0, rows), menu.at, iced::Size::new(t.s(248.0), t.s(height)), Msg::CloseThreadMenu)
    }
}

/// The face of a thread's row: lit while the thread is open, and quieter while it is only beside
/// the one with the focus.
fn row_face<'a>(t: Tokens, face: impl Into<El<'a>>, active: bool, beside: bool) -> El<'a> {
    let ring = (t.row_ring.a > 0.0 && active).then_some(t.row_ring);
    crate::anim::hover(face, t.row_hover, 8.0).selected(active || beside, if active { t.row_active } else { t.row_hover }, ring).into()
}

/// "Back" at the foot of the settings sidebar: a row of the sidebar's own menu (32 px, medium).
pub fn back_button<'a>(t: Tokens, msg: Msg) -> El<'a> {
    side_row(t, "arrow-left", "Back", false, msg)
}

/// A row of a sidebar's menu (`sidebarMenuButtonVariants`): 32 px high with 8 px corners, quiet
/// until it is the page in view or under the pointer.
pub fn side_row<'a>(t: Tokens, glyph: &str, label: &str, active: bool, msg: Msg) -> El<'a> {
    let ink = if active { t.sidebar_foreground } else { ui::fade(t.sidebar_muted, 0.8) };
    let line = row![icon(glyph, t.s(16.0), if active { t.sidebar_foreground } else { t.sidebar_icon }), fit(label.to_owned(), t.s(14.0)).font(uifont::medium()).color(ink).width(Length::Fill)].spacing(8).align_y(Alignment::Center);
    let face = button(container(line).center_y(t.s(32.0)).padding([0, 8]).width(Length::Fill)).padding(0).width(Length::Fill).on_press(msg).style(|_, _| button::Style::default());
    let row = crate::anim::hover(face, t.row_hover, 8.0).selected(active, t.row_active, None);
    crate::winter::frost(row, 8.0).ice(if active { 0.9 } else { 0.0 }).el()
}

/// How tall the header artwork is (the web's 80 px stage); its lower part thins out.
const BANNER: f32 = 80.0;

/// Header over body, with the artwork behind the header and the search row.
pub fn sidebar_frame<'a>(app: &App, t: Tokens, head: El<'a>, body: El<'a>) -> El<'a> {
    let st = app.settings();
    let col = column![container(head).height(t.s(BAR)), body];
    if !st.sidebar_artwork || st.calm {
        return col.into();
    }
    let own = app.banner_path();
    let fades = own.is_some();
    let source = match own {
        Some(path) => crate::cover::Source::File(path),
        None => crate::cover::Source::Bytes(header_art(&st.theme, t.dark)),
    };
    // Rounded in its pixels to follow the window's corner, 1 px inside its border.
    let picture = crate::cover::cover(source, BANNER, crate::cover::WINDOW_RADIUS - 1.0);
    if app.glass().is_some() {
        // No solid color to fade into: the picture itself thins out.
        return stack![col].push_under(column![picture.fading()].width(Length::Fill).height(Length::Fill)).into();
    }
    // The artwork's file thins out by itself; your own picture is made to.
    let picture: El<'a> = if fades { picture.fading().into() } else { picture.into() };
    // The web darkens the picture toward its lower edge (`sidebar-stage-backdrop`) and thins both
    // out with a mask; the picture file carries the mask, these stops are the darkening times it.
    let bg = t.sidebar_stage;
    let mut fade = iced::gradient::Linear::new(iced::Radians(std::f32::consts::PI));
    for (at, a) in [(0.0, 0.0), (0.28, 0.0), (0.4, 0.1), (0.52, 0.3), (0.64, 0.44), (0.75, 0.38), (0.85, 0.18), (0.92, 0.0)] {
        fade = fade.add_stop(at, Color { a, ..bg });
    }
    let veil = container(space()).width(Length::Fill).height(Length::Fixed(BANNER)).style(move |_| container::Style { background: Some(Background::Gradient(fade.into())), ..Default::default() });
    // The column is the base layer so it sets the size; the art sits under it.
    stack![col].push_under(column![stack![picture, veil]].width(Length::Fill).height(Length::Fill)).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(messages: Vec<Message>) -> Thread {
        let mut t = Thread::new("t".into(), "p".into(), ProviderKind::Claude, "Title".into(), 0);
        t.messages = messages;
        t
    }

    #[test]
    fn an_empty_list_says_so_and_names_the_project_it_is_narrowed_to() {
        assert_eq!(empty_words(None), "No threads yet");
        assert_eq!(empty_words(Some("Sims")), "No threads in Sims yet");
    }

    #[test]
    fn a_running_thread_is_working_whatever_came_before() {
        let t = thread(vec![Message::Error { text: "boom".into() }]);
        assert_eq!(status_of(&t, Some(Status::Working)), Some(Status::Working));
        assert_eq!(status_of(&t, None), Some(Status::Failed));
        // Waiting for the user says more than working, and counts for more among a thread's
        // agents: for leave most of all, then for answers.
        assert_eq!(status_of(&t, Some(Status::Approval)), Some(Status::Approval));
        assert_eq!(status_of(&t, Some(Status::Input)), Some(Status::Input));
        assert!(Status::Approval > Status::Input && Status::Input > Status::Working);
    }

    #[test]
    fn a_thread_that_waits_for_its_own_work_is_not_done_yet() {
        let mut t = thread(vec![Message::Assistant { text: "The build runs.".into(), at: None }, Message::Worked { secs: 40, stopped: false }]);
        t.unread = true;
        assert_eq!(status_of(&t, Some(Status::Waiting)), Some(Status::Waiting));
        // It is no progress to watch, so it stands under everything that goes on or went wrong.
        assert!(Status::Waiting > Status::Done && Status::Waiting < Status::Limited);
        t.messages.push(Message::Error { text: "boom".into() });
        assert_eq!(status_of(&t, Some(Status::Waiting)), Some(Status::Failed));
    }

    #[test]
    fn a_row_says_its_state_in_the_electron_apps_short_words() {
        assert_eq!(status_face(Status::Approval), (Some("shield-question-mark"), "Approval"));
        assert_eq!(status_face(Status::Input), (Some("message-circle-question-mark"), "Input"));
        assert_eq!(status_face(Status::Working).1, "Working");
        assert_eq!(status_face(Status::Waiting), (None, "Waiting"));
        // Each other has an icon of its own that the list knows: a misspelt name would show as a dot.
        for status in [Status::Done, Status::PlanReady, Status::Limited, Status::Failed, Status::Working, Status::Input, Status::Approval] {
            let (icon, word) = status_face(status);
            assert!(icon.is_some_and(crate::icons::known), "{word}: no icon named {icon:?}");
        }
    }

    #[test]
    fn a_limit_is_not_a_failure() {
        let t = thread(vec![Message::Error { text: "You've hit your limit, it resets at 5pm".into() }, Message::Worked { secs: 3, stopped: false }]);
        assert_eq!(status_of(&t, None), Some(Status::Limited));
    }

    #[test]
    fn done_shows_only_until_the_thread_is_opened() {
        let mut t = thread(vec![Message::Assistant { text: "Finished.".into(), at: None }, Message::Worked { secs: 40, stopped: false }]);
        assert_eq!(status_of(&t, None), None);
        t.unread = true;
        assert_eq!(status_of(&t, None), Some(Status::Done));
    }

    #[test]
    fn a_plan_that_waits_is_told_before_done_and_after_the_rest() {
        let mut t = thread(vec![Message::Assistant { text: "Here is the plan.".into(), at: None }, Message::Worked { secs: 40, stopped: false }]);
        assert_eq!(status_with_plan(&t, None, true), Some(Status::PlanReady));
        assert_eq!(status_with_plan(&t, None, false), None);
        t.unread = true;
        assert_eq!(status_with_plan(&t, None, true), Some(Status::PlanReady), "it says more than Done");
        assert_eq!(status_with_plan(&t, None, false), Some(Status::Done));
        assert_eq!(status_with_plan(&t, Some(Status::Waiting), true), Some(Status::PlanReady), "the user is needed for it");
        assert_eq!(status_with_plan(&t, Some(Status::Waiting), false), Some(Status::Waiting));
        // What goes on, and what went wrong, is told first.
        assert_eq!(status_with_plan(&t, Some(Status::Working), true), Some(Status::Working));
        assert_eq!(status_with_plan(&t, Some(Status::Input), true), Some(Status::Input));
        t.messages.push(Message::Error { text: "boom".into() });
        assert_eq!(status_with_plan(&t, None, true), Some(Status::Failed));
        // Among a thread's agents it counts for a little more than Done (`THREAD_STATUS_PRIORITY`).
        assert!(Status::PlanReady > Status::Done && Status::PlanReady < Status::Limited);
    }

    #[test]
    fn the_most_urgent_state_of_several_agents_wins() {
        let states = [Some(Status::Done), None, Some(Status::Failed), Some(Status::Limited)];
        assert_eq!(states.into_iter().flatten().max(), Some(Status::Failed));
        assert!(Status::Working > Status::Failed);
    }

    #[test]
    fn elapsed_time_reads_like_a_clock() {
        assert_eq!([elapsed(20), elapsed(60), elapsed(21 * 60 + 5), elapsed(2 * 3600 + 70)], ["", "1m", "21m", "2h 1m"]);
    }
}
