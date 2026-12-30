//! The dashboard (`polaris/dashboard/DashboardPage.tsx` in the Electron app): the greeting, the
//! first steps, then its tiles. They come in that app's default arrangement: Start and Today beside
//! Threads, pull requests and activity, and after them what only this app has: the models used,
//! overall and per project. The user can arrange them otherwise ([`board`]).

mod board;

pub use board::{Bench, BoardMsg};

use crate::app::*;
use crate::bento::{Cell, Tall, bento};
use crate::chat::quiet;
use crate::diff_tab::combined::CombinedMsg;
use crate::fit::fit;
use crate::icons::icon;
use crate::sidebar::Status;
use crate::theme::Tokens;
use crate::ui;
use crate::uifont::{self, Wrapping, text};
use crate::view::*;
use iced::widget::tooltip::Position;
use iced::widget::{Column, column, container, row, space};
use iced::{Alignment, Color, Length, Padding};
use polaris_core::board::Kind;
use polaris_core::model::*;
use std::collections::HashMap;

pub fn greeting_for(hour: u32) -> &'static str {
    match hour {
        0..=4 => "Up late",
        5..=11 => "Good morning",
        12..=17 => "Good afternoon",
        _ => "Good evening",
    }
}

/// The threads the dashboard lists (`dashboardThreads.ts`): up to `active` of those with something
/// to tell, what went wrong first, then up to `recent` of the others. Give them newest first.
pub fn pick_threads<T: Copy>(threads: &[(T, Option<Status>)], active: usize, recent: usize) -> (Vec<(T, Status)>, Vec<T>) {
    let mut told: Vec<(usize, T, Status)> = threads.iter().enumerate().filter_map(|(i, (th, s))| s.map(|s| (i, *th, s))).collect();
    told.sort_by_key(|(i, _, s)| (rank(*s), *i));
    told.truncate(active);
    let shown: Vec<usize> = told.iter().map(|x| x.0).collect();
    let rest = threads.iter().enumerate().filter(|(i, _)| !shown.contains(i)).map(|(_, (th, _))| *th).take(recent).collect();
    (told.into_iter().map(|(_, th, s)| (th, s)).collect(), rest)
}

/// The place of a state in that list: 0 comes first.
pub fn rank(status: Status) -> u8 {
    match status {
        Status::Approval => 0,
        Status::Input => 1,
        Status::PlanReady => 2,
        Status::Failed => 3,
        Status::Limited => 4,
        Status::Working => 5,
        Status::Waiting => 6,
        Status::Done => 7,
    }
}

/// What a state is called, and in which color.
pub fn in_words(t: Tokens, status: Status) -> (&'static str, Color) {
    match status {
        Status::Approval => ("Pending Approval", t.warning_text),
        Status::Input => ("Awaiting Input", t.attention),
        Status::PlanReady => ("Plan Ready", t.plan),
        Status::Working => ("Working", t.info_text),
        Status::Waiting => ("Waiting", t.muted_foreground),
        Status::Failed => ("Failed", t.error_text),
        Status::Limited => ("Limited", t.warning_text),
        Status::Done => ("Done", t.success_text),
    }
}

/// A state that waits for the user (`NEEDS_YOU` in `DashboardGreeting.tsx`).
pub fn needs_you(status: Status) -> bool {
    matches!(status, Status::Approval | Status::Input | Status::PlanReady)
}

/// How many threads wait for the user and how many are at work (`dashboardPulse`). A thread
/// that waits does not count as working too.
pub fn pulse(states: impl IntoIterator<Item = Status>) -> (usize, usize) {
    states.into_iter().fold((0, 0), |(needs, working), s| (needs + usize::from(needs_you(s)), working + usize::from(s == Status::Working)))
}

/// The greeting's line about what goes on (`pulseSentence`).
pub fn pulse_sentence(needs: usize, working: usize) -> String {
    let mut parts = Vec::new();
    if needs > 0 {
        parts.push(format!("{needs} {} you", if needs == 1 { "thread needs" } else { "threads need" }));
    }
    if working > 0 {
        parts.push(format!("{working} {} working", if working == 1 { "thread is" } else { "threads are" }));
    }
    if parts.is_empty() { "All quiet. Start something new below.".into() } else { format!("{}.", parts.join(", ")) }
}

/// Spend and model use, summed from the usage log.
#[derive(Debug, Default, PartialEq)]
pub struct Stats {
    pub total: f64,
    pub today: f64,
    pub week: f64,
    pub tokens: u64,
    pub turns: usize,
    /// (model id, provider, turns, cost), most turns first.
    pub models: Vec<(String, ProviderKind, usize, f64)>,
    /// (project id, cost, [(model id, turns)] most turns first), most spent first.
    pub projects: Vec<(String, f64, Vec<(String, usize)>)>,
}

impl Stats {
    pub fn compute(log: &[UsageRecord], now: u64) -> Stats {
        let day = now - now % 86_400;
        let mut st = Stats::default();
        let mut models: HashMap<&str, (ProviderKind, usize, f64)> = HashMap::new();
        let mut projects: HashMap<&str, (f64, HashMap<&str, usize>)> = HashMap::new();
        for r in log {
            st.total += r.cost_usd;
            if r.at >= day {
                st.today += r.cost_usd;
            }
            if r.at + 7 * 86_400 > now {
                st.week += r.cost_usd;
            }
            st.tokens += r.input_tokens + r.output_tokens;
            st.turns += 1;
            let m = models.entry(&r.model).or_insert((r.provider, 0, 0.0));
            m.1 += 1;
            m.2 += r.cost_usd;
            let p = projects.entry(&r.project_id).or_default();
            p.0 += r.cost_usd;
            *p.1.entry(&r.model).or_default() += 1;
        }
        st.models = models.into_iter().map(|(k, (p, n, c))| (k.to_owned(), p, n, c)).collect();
        st.models.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
        st.projects = projects
            .into_iter()
            .map(|(k, (c, m))| {
                let mut m: Vec<(String, usize)> = m.into_iter().map(|(k, n)| (k.to_owned(), n)).collect();
                m.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                (k.to_owned(), c, m)
            })
            .collect();
        st.projects.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.2.len().cmp(&a.2.len())).then(a.0.cmp(&b.0)));
        st
    }
}

/// The least height of a row (`minmax(11rem, auto)`), and those whose content does not set it.
const ROW: f32 = 176.0;
const ROW_LOW: f32 = 250.0;
const ROW_ACTIVITY: f32 = 192.0;
const ROW_THREADS: f32 = 480.0;
const TILE_RADIUS: f32 = 18.0;
/// The page's column (`WorkspacePageContainer` "wide") and the space around it.
const PAGE: f32 = 1024.0;
const PAGE_PAD: f32 = 24.0;
/// From this many thread rows on, Threads stands two rows high beside Start and Today.
const THREADS_TALL_FROM: usize = 5;

/// What one of its tiles shows, before it has its frame.
struct Part<'a> {
    title: String,
    /// Where its header leads.
    action: Option<El<'a>>,
    body: El<'a>,
    tall: Tall,
}

/// How many columns and rows a tile takes when nobody chose a width. `tall`: there are enough
/// threads for two rows. `calm`: Calm mode left out the charts.
fn shape(kind: Kind, tall: bool, calm: bool) -> (usize, usize) {
    match kind {
        Kind::Threads => (4, if tall { 2 } else { 1 }),
        Kind::Pulls if tall && calm => (6, 1),
        Kind::Pulls | Kind::Activity if tall => (3, 1),
        Kind::Pulls => (4, 1),
        Kind::Activity => (6, 1),
        Kind::Models | Kind::Projects => (3, 1),
        Kind::Start | Kind::Usage | Kind::Note | Kind::Links => (2, 1),
    }
}

/// A titled card (`DashboardTile.tsx`): a 44 px header with its name and where it leads, then
/// its body. With a set `height` every card of a row ends on the same line.
fn tile<'a>(t: Tokens, title: &str, action: Option<El<'a>>, body: El<'a>, height: Length) -> El<'a> {
    let mut head = row![fit(title.to_owned(), t.s(12.0)).font(uifont::medium()).color(t.muted_foreground).width(Length::Fill)].spacing(8).align_y(Alignment::Center);
    if let Some(action) = action {
        head = head.push(action);
    }
    let inner = if height == Length::Shrink { Length::Shrink } else { Length::Fill };
    let body = container(body).padding(Padding { top: 0.0, right: 16.0, bottom: 16.0, left: 16.0 }).width(Length::Fill).height(inner);
    let tile = container(column![container(head).center_y(t.s(44.0)).padding([0, 16]).width(Length::Fill), body])
        .width(Length::Fill)
        .height(height)
        .clip(true)
        .style(ui::tile_style(t, TILE_RADIUS));
    crate::winter::frost(tile, TILE_RADIUS).snow(7.0).el()
}

/// Where a tile's header leads ("Open Usage").
fn tile_link<'a>(t: Tokens, label: &'static str, msg: Msg) -> El<'a> {
    quiet(container(text(label).size(t.s(12.0)).font(uifont::medium()).color(t.muted_foreground)).padding([2, 6]), msg, t.accent, 6.0).into()
}

/// A quiet row of the Start tile (`ROW_CLASS`).
fn start_row<'a>(t: Tokens, glyph: &'static str, label: String, msg: Msg) -> El<'a> {
    let line = row![icon(glyph, t.s(16.0), t.muted_foreground), fit(label, t.s(14.0)).color(t.muted_foreground).width(Length::Fill)].spacing(8).align_y(Alignment::Center);
    quiet(container(line).center_y(t.s(32.0)).padding([0, 8]).width(Length::Fill), msg, ui::fade(t.accent, 0.6), 10.0).into()
}

/// The small capital name over a part of a list.
fn list_label<'a>(t: Tokens, label: &'static str) -> El<'a> {
    container(text(label).size(t.s(11.0)).font(uifont::medium()).color(ui::fade(t.muted_foreground, 0.8))).padding(Padding { top: 0.0, right: 8.0, bottom: 4.0, left: 8.0 }).into()
}

/// What a tile says when it has nothing to list.
fn tile_note<'a>(t: Tokens, words: impl Into<String>) -> El<'a> {
    container(container(text(words.into()).size(t.s(14.0)).color(t.muted_foreground).align_x(Alignment::Center)).max_width(t.s(240.0))).center(Length::Fill).into()
}

/// A thin bar `frac` (0..=1) full.
pub fn bar<'a>(t: Tokens, frac: f32, color: Color, height: f32) -> El<'a> {
    let filled = ((frac.clamp(0.0, 1.0)) * 100.0).round() as u16;
    container(row![
        container(space()).width(Length::FillPortion(filled.max(1))).height(height).style(move |_| surface(color, Color::TRANSPARENT, height / 2.0)),
        space().width(Length::FillPortion((100 - filled.min(99)).max(1))),
    ])
    .width(Length::Fill)
    .style(move |_| surface(if t.dark { Color::from_rgba(1.0, 1.0, 1.0, 0.08) } else { t.accent }, Color::TRANSPARENT, height / 2.0))
    .into()
}

fn model_label(provider: ProviderKind, id: &str) -> String {
    polaris_core::catalog::model_name(provider, Some(id))
}

impl App {
    /// "Today": spend and tokens, then each agent's limits (`UsageTile.tsx`).
    fn usage_part(&self, t: Tokens, today: (f64, u64), tall: Tall) -> Part<'_> {
        let tokens = || container(text(format!("{} tokens today", polaris_core::discord::fmt_tokens(today.1))).size(t.s(12.0)).color(t.muted_foreground)).padding(Padding { bottom: 5.0, ..Padding::ZERO });
        let head = row![
            text(polaris_core::discord::fmt_cost(today.0)).size(t.s(30.0)).font(uifont::semibold()),
        ]
        .push((!self.calm()).then(tokens))
        .spacing(12)
        .align_y(Alignment::End);
        let body = column![head, self.limit_grid(t)].spacing(16);
        Part { title: "Today".into(), action: Some(tile_link(t, "Open Usage", Msg::GoUsage)), body: body.into(), tall }
    }

    fn models_part(&self, t: Tokens, stats: &Stats) -> Part<'_> {
        let mut col = Column::new().spacing(11);
        let max = stats.models.first().map(|m| m.2).unwrap_or(1).max(1);
        for (id, provider, turns, cost) in &stats.models {
            let name = model_label(*provider, id);
            let right = if *cost > 0.0 { format!("{turns} replies · {}", polaris_core::discord::fmt_cost(*cost)) } else { format!("{turns} replies") };
            col = col.push(
                column![
                    row![text(name).size(t.s(12.0)), space::horizontal(), text(right).size(t.s(11.0)).color(t.muted_foreground)],
                    bar(t, *turns as f32 / max as f32, t.primary, 4.0),
                ]
                .spacing(4),
            );
        }
        if stats.models.is_empty() {
            col = col.push(text("Nothing recorded yet. Models show up after your next turn.").size(t.s(12.0)).color(t.muted_foreground));
        }
        Part { title: "Models used".into(), action: None, body: smooth(t, col, 12, false), tall: Tall::Set(ROW_LOW) }
    }

    fn projects_part(&self, t: Tokens, stats: &Stats) -> Part<'_> {
        let mut col = Column::new().spacing(6);
        for (pid, cost, models) in &stats.projects {
            let Some(p) = self.project(pid) else { continue };
            let mut chips = row![].spacing(5).align_y(Alignment::Center);
            for (id, n) in models.iter().take(3) {
                let provider = self.records().iter().find(|r| &r.model == id).map(|r| r.provider).unwrap_or(ProviderKind::Claude);
                chips = chips.push(
                    container(text(format!("{} ×{n}", model_label(provider, id))).size(t.s(11.0)).color(t.muted_foreground).wrapping(Wrapping::None))
                        .padding([2, 8])
                        .style(move |_| surface(t.accent, Color::TRANSPARENT, 99.0)),
                );
            }
            // As many as fit: the others are on a second line, which does not show.
            let chips = container(chips.wrap().vertical_spacing(4)).width(Length::FillPortion(5)).height(t.s(11.0) * 1.3 + 4.0).clip(true);
            col = col.push(
                container(
                    row![
                        project_bot(t, p, t.s(18.0), crate::bot::Mood::Idle, false),
                        text(p.name.clone()).size(t.s(13.0)).width(Length::FillPortion(3)).wrapping(Wrapping::None),
                        chips,
                        text(if *cost > 0.0 { polaris_core::discord::fmt_cost(*cost) } else { "–".into() }).size(t.s(12.0)).color(t.muted_foreground),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .padding([6, 4]),
            );
        }
        if stats.projects.is_empty() {
            col = col.push(text("No projects with recorded turns yet.").size(t.s(12.0)).color(t.muted_foreground));
        }
        Part { title: "Models by project".into(), action: None, body: smooth(t, col, 13, false), tall: Tall::Set(ROW_LOW) }
    }

    /// The newest open pull requests (`PullRequestsTile.tsx`).
    fn pulls_part(&self, t: Tokens) -> Part<'_> {
        let calm = self.calm();
        let rows = if calm { 3 } else { 6 };
        let body: El<'_> = match &self.prs.open {
            None => tile_note(t, "Reading pull requests…"),
            Some(l) if l.pulls.is_empty() => tile_note(t, l.errors.first().cloned().unwrap_or_else(|| "No open pull requests.".into())),
            Some(l) => {
                let mut col = Column::new();
                for p in l.pulls.iter().take(rows) {
                    let glyph = icon(if p.draft { "git-pull-request-draft" } else { "git-pull-request" }, t.s(16.0), if p.draft { t.muted_foreground } else { t.primary_text });
                    let place = || fit(format!("{} #{}{}", p.repository, p.number, if p.draft { " · Draft" } else { "" }), t.s(12.0)).color(t.muted_foreground);
                    let words = column![fit(&p.title, t.s(14.0)).color(t.foreground)].push((!calm).then(place)).width(Length::Fill);
                    let line = row![glyph, words].spacing(12).align_y(Alignment::Center);
                    col = col.push(quiet(container(line).padding(8).width(Length::Fill), Msg::Pr(crate::pulls_view::PrMsg::Open(p.url.clone())), ui::fade(t.accent, 0.6), 14.0));
                }
                smooth(t, col, 16, false)
            }
        };
        Part { title: "Pull requests".into(), action: Some(tile_link(t, "View all", Msg::GoPulls)), body, tall: Tall::Set(ROW_ACTIVITY) }
    }

    /// Onboarding checked from real state, never ticked by hand. Gone once
    /// everything is done, or hidden.
    fn first_steps(&self) -> Option<[(&'static str, &'static str, String, bool, Msg); 5]> {
        let st = self.settings();
        let agent = self.providers.is_empty() || self.providers.iter().any(|(_, found)| found.is_some());
        let palette = crate::keys::hint(crate::keys::Action::Palette).map_or("Open".to_owned(), |k| format!("Open ({k})"));
        let steps = [
            ("Set up an agent", "Install Claude Code, Codex or OpenCode and sign in.", "Providers".into(), agent, Msg::GoSection(Section::Providers)),
            ("Add a project", "Point Polaris at a folder you work in.", "Add project".into(), !self.store.state.projects.is_empty(), Msg::OpenAdd),
            ("Start a thread", "Ask an agent for something small first.", "New thread".into(), self.store.state.threads.iter().any(|th| !th.messages.is_empty()), self.active_project_id().map_or(Msg::OpenAdd, Msg::NewThread)),
            ("Open the command palette", "Every action, one shortcut away.", palette, st.palette_opened, Msg::Palette(crate::palette::PaletteMsg::Toggle)),
            ("Pick a look", "A theme, a background, or fonts.", "Appearance".into(), self.look_changed(), Msg::GoSection(Section::Appearance)),
        ];
        (!st.first_steps_hidden && steps.iter().any(|s| !s.3)).then_some(steps)
    }

    /// The first steps in one card (`FirstSteps.tsx`): how far along, then each step with its
    /// button; the next one's is the filled one.
    fn first_steps_tile<'a>(&self, t: Tokens, steps: [(&'static str, &'static str, String, bool, Msg); 5]) -> El<'a> {
        let done = steps.iter().filter(|s| s.3).count();
        let next = steps.iter().position(|s| !s.3);
        let calm = self.calm();
        let mut grid = iced::widget::Row::new().spacing(if calm { 24 } else { 16 });
        for (i, (title, hint, action, ok, msg)) in steps.into_iter().enumerate() {
            if calm && ok {
                continue;
            }
            let current = next == Some(i);
            let mark = icon(if ok { "circle-check" } else if current { "circle" } else { "circle-dashed" }, t.s(16.0), if ok { t.primary_text } else if current { t.foreground } else { ui::fade(t.muted_foreground, 0.6) });
            if calm {
                // Only what is left to do, each in a line of its own words and its button.
                let face = ui::btn(action).small().on(msg);
                grid = grid.push(row![mark, text(title).size(t.s(14.0)).color(t.foreground), if current { face.primary().el(t) } else { face.el(t) }].spacing(10).align_y(Alignment::Center));
                continue;
            }
            let mut words = Column::new().spacing(4).width(Length::Fill);
            if ok {
                words = words.push(iced::widget::rich_text::<(), Msg, iced::Theme, iced::Renderer>([iced::widget::span(title).strikethrough(true).color(t.muted_foreground).size(t.s(14.0)).font(uifont::current())]));
            } else {
                let face = ui::btn(action).small().on(msg);
                words = words.push(text(title).size(t.s(14.0)).color(t.foreground)).push(text(hint).size(t.s(12.0)).color(t.muted_foreground)).push(container(if current { face.primary().el(t) } else { face.el(t) }).padding(Padding { top: 2.0, ..Padding::ZERO }));
            }
            grid = grid.push(row![container(mark).padding(Padding { top: 2.0, ..Padding::ZERO }), words].spacing(8).width(Length::FillPortion(1)));
        }
        let head = row![
            text("First steps").size(t.s(12.0)).font(uifont::medium()).color(t.muted_foreground),
            container(bar(t, done as f32 / 5.0, t.primary, 4.0)).width(Length::Fill).max_width(t.s(160.0)),
            text(format!("{done} of 5")).size(t.s(12.0)).color(t.muted_foreground),
            space::horizontal(),
            ui::btn("Hide").ghost().small().on(Msg::HideFirstSteps).el(t),
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        let grid: El<'a> = if calm { grid.wrap().vertical_spacing(8).into() } else { grid.into() };
        let tile = container(column![head, grid].spacing(10)).padding([12, 16]).width(Length::Fill).style(ui::tile_style(t, TILE_RADIUS));
        crate::winter::frost(tile, TILE_RADIUS).snow(7.0).el()
    }

    /// "Start": a new thread in the project used last, the other projects, a thread on the
    /// computer itself, and the import (`StartTile.tsx`).
    fn start_part(&self, t: Tokens) -> Part<'_> {
        let mut projects: Vec<&Project> = self.store.state.projects.iter().filter(|p| !p.hidden && !p.computer).collect();
        // The project worked in last comes first, as the sidebar sorts them.
        let last = |p: &Project| self.store.state.threads.iter().filter(|th| th.project_id == p.id).map(|th| th.updated_at).max().unwrap_or(0);
        projects.sort_by_key(|p| std::cmp::Reverse(last(p)));
        let import = start_row(t, "download", "Import past sessions".into(), Msg::GoImport);
        let Some((first, rest)) = projects.split_first() else {
            let words = column![text("Add a project from the sidebar to start a thread.").size(t.s(14.0)).color(t.muted_foreground).align_x(Alignment::Center), import].spacing(8).align_x(Alignment::Center).max_width(t.s(256.0));
            return Part { title: "Start".into(), action: None, body: container(words).center_x(Length::Fill).padding([24, 0]).into(), tall: Tall::Fits };
        };
        let mut body = Column::new().spacing(12);
        body = body.push(ui::btn(format!("New thread in {}", first.name)).primary().large().icon("plus").start().width(Length::Fill).on(Msg::NewThread(first.id.clone())).el(t));
        if !rest.is_empty() {
            body = body.push(Column::with_children(rest.iter().take(3).map(|p| start_row(t, "plus", p.name.clone(), Msg::NewThread(p.id.clone())))));
        }
        body = body.push(start_row(t, "text-align-start", "Start without a project".into(), Msg::NewComputerThread)).push(import);
        if !self.calm()
            && let Some(keys) = crate::keys::hint_of("chat.newToo").or_else(|| crate::keys::hint(crate::keys::Action::NewThread).map(str::to_owned))
        {
            let cap = container(text(keys).size(t.s(11.0)).color(t.foreground)).padding([1, 4]).style(move |_| surface(ui::fade(t.muted, 0.6), ui::fade(t.border, 0.8), 4.0));
            body = body.push(row![cap, text("starts a thread from anywhere.").size(t.s(12.0)).color(t.muted_foreground)].spacing(4).align_y(Alignment::Center));
        }
        Part { title: "Start".into(), action: None, body: body.into(), tall: Tall::Fits }
    }

    /// One thread of the Threads tile: its title over its project and state, then its age.
    fn dash_thread<'a>(&'a self, t: Tokens, th: &'a Thread, status: Option<Status>, lead: bool) -> El<'a> {
        let pname = self.project(&th.project_id).map_or("Project", |p| p.name.as_str());
        let told = status.map(|s| in_words(t, s));
        let mut sub = row![text(pname).size(t.s(12.0)).color(t.muted_foreground).wrapping(Wrapping::None)];
        if let Some((word, ink)) = told {
            sub = sub.push(text(" · ").size(t.s(12.0)).color(t.muted_foreground)).push(text(word).size(t.s(12.0)).color(ink));
        }
        let title = if th.title.is_empty() { "Untitled" } else { th.title.as_str() };
        let words = column![fit(title, t.s(14.0)).color(t.foreground), sub].width(Length::Fill);
        let words = crate::own_icons::before(t, th, words.into(), t.s(16.0), 10.0);
        let age = ago(th.updated_at);
        let age = if age == "now" { age } else { format!("{age} ago") };
        let mut line = iced::widget::Row::new().spacing(12).align_y(Alignment::Center);
        if lead {
            // The state as a dot; a thread with nothing to tell keeps the slot so titles line up.
            let dot: El<'a> = match told {
                Some((_, ink)) => container(space().width(6).height(6)).style(move |_| surface(ink, Color::TRANSPARENT, 3.0)).into(),
                None => space().into(),
            };
            line = line.push(container(dot).center(t.s(16.0)));
        }
        let line = line.push(words).push(text(age).size(t.s(12.0)).color(t.muted_foreground).wrapping(Wrapping::None));
        quiet(container(line).padding(8).width(Length::Fill), Msg::SelectThread(th.id.clone()), ui::fade(t.accent, 0.6), 14.0).into()
    }

    /// "Threads": what is in motion, then the most recent (`ThreadsTile.tsx`).
    fn threads_part<'a>(&'a self, t: Tokens, active: &[(&'a Thread, Status)], recent: &[&'a Thread]) -> Part<'a> {
        // The tiles beside it say how tall it is; alone it shows the whole list, or most of it.
        let labels = [active.is_empty(), recent.is_empty()].iter().filter(|none| !**none).count();
        let whole = 60.0 + 54.0 * (active.len() + recent.len()) as f32 + 34.0 * labels as f32;
        let part = |action, body| Part { title: "Threads".into(), action, body, tall: Tall::Gives(t.s(whole.min(ROW_THREADS))) };
        if active.is_empty() && recent.is_empty() {
            return part(None, tile_note(t, "No threads yet. Start one and it shows up here."));
        }
        let lead = !active.is_empty();
        let mut body = Column::new().spacing(12);
        if !active.is_empty() {
            let rows = Column::with_children(active.iter().map(|(th, s)| self.dash_thread(t, th, Some(*s), lead)));
            body = body.push(column![list_label(t, "IN MOTION"), rows]);
        }
        if !recent.is_empty() {
            let rows = Column::with_children(recent.iter().map(|th| self.dash_thread(t, th, None, lead)));
            body = body.push(column![list_label(t, "RECENT"), rows]);
        }
        // What they changed, all in one list. (This app's own.)
        let changed = active.iter().map(|(th, _)| *th).chain(recent.iter().copied()).any(|th| th.messages.iter().any(|m| matches!(m, Message::Changes { files } if !files.is_empty())));
        let review = changed.then(|| tile_link(t, "Review changes", Msg::Combined(CombinedMsg::Open(None))));
        part(review, smooth(t, body, 15, false))
    }

    /// What was used each day. Half the page has room for two weeks.
    fn activity_part<'a>(&self, t: Tokens, days: &[(f64, u64)], today: u64, wide: bool) -> Part<'a> {
        let (title, count) = if wide { ("Last 30 days", days.len()) } else { ("Last two weeks", 14) };
        let days = days[days.len().saturating_sub(count)..].to_vec();
        let chart = iced::widget::canvas(crate::activity::Activity { days, today, t }).width(Length::Fill).height(crate::activity::Activity::HEIGHT);
        Part { title: title.into(), action: None, body: chart.into(), tall: Tall::Set(ROW_ACTIVITY) }
    }

    pub fn dashboard_page(&self, t: Tokens) -> El<'_> {
        // Threads: what has something to tell, then the most recent.
        let told: Vec<(&Thread, Option<Status>)> = self.threads_in_sight().into_iter().map(|th| (th, self.told(th))).collect();
        let (active, recent) = pick_threads(&told, 5, 6);
        let tall = active.len() + recent.len() >= THREADS_TALL_FROM;

        // The Electron app counts the five threads it lists; all of them are counted here.
        let (needs, working) = pulse(told.iter().filter_map(|(_, s)| *s));
        // Calm mode has the still star instead of Orbie, and a friendlier line when all is quiet.
        let calm = self.calm();
        let face: El<'_> = if calm {
            crate::icons::sparkle(t.s(32.0), Color { a: 1.0, ..t.primary_subtle }).into()
        } else {
            crate::view::orbie(t, t.s(44.0), if working > 0 { crate::bot::Mood::Working } else { crate::bot::Mood::Idle }, true)
        };
        let line = if calm && needs + working == 0 { crate::calm::QUIET.into() } else { pulse_sentence(needs, working) };
        let mut greeting = row![
            face,
            column![text(greeting_for(self.hour)).size(t.s(18.0)).font(uifont::semibold()), text(line).size(t.s(14.0)).color(t.muted_foreground)],
        ]
        .spacing(14)
        .align_y(Alignment::Center);
        // "Review next" opens the thread that wants the user most (`nextForReview`). The button is
        // the Electron app's `sm`, 28 px; the shortcut is ours.
        if needs > 0 {
            let keys = crate::keys::hint(crate::keys::Action::ReviewNext);
            greeting = greeting.push(space::horizontal()).push(ui::tip(t, ui::btn("Review next").primary().on(Msg::ReviewNext).el(t), "Open the next thread that needs you", keys, Position::Bottom));
        }

        let now = now_secs();
        let activity = crate::activity::days(self.records(), now, crate::activity::DAYS);
        let today = activity.last().copied().unwrap_or_default();

        // Calm mode leaves out every chart, but not while the dashboard is arranged.
        let editing = self.bench.editing;
        let bare = calm && !editing;
        let shown: Vec<_> = self.bench.board.shown().filter(|(kind, _)| !bare || !matches!(kind, Kind::Activity | Kind::Models | Kind::Projects)).collect();
        let stats = if shown.iter().any(|(kind, _)| matches!(kind, Kind::Models | Kind::Projects)) { Stats::compute(self.records(), now) } else { Stats::default() };
        let last = shown.len().saturating_sub(1);
        let cells = shown.iter().enumerate().map(|(n, &(kind, own))| {
            let (columns, rows) = shape(kind, tall, bare);
            let (columns, rows) = match own.width().columns() {
                0 => (columns, rows),
                6 => (6, 1),
                chosen => (chosen.into(), rows),
            };
            let mut part = match kind {
                Kind::Start => self.start_part(t),
                Kind::Threads => self.threads_part(t, &active, &recent),
                Kind::Usage => self.usage_part(t, today, if tall { Tall::Fits } else { Tall::Set(self.limit_height(t)) }),
                Kind::Pulls => self.pulls_part(t),
                Kind::Activity => self.activity_part(t, &activity, now / 86_400, columns > 3),
                Kind::Models => self.models_part(t, &stats),
                Kind::Projects => self.projects_part(t, &stats),
                Kind::Note => self.note_part(t, own),
                Kind::Links => self.links_part(t, own),
            };
            if let (true, Tall::Set(height)) = (editing, &mut part.tall) {
                *height += t.s(board::TOOLS);
            }
            let tall = part.tall;
            let content = if editing {
                self.loose_tile(t, kind, own, part, n == 0, n == last)
            } else {
                tile(t, &part.title, part.action, part.body, if tall == Tall::Fits { Length::Shrink } else { Length::Fill })
            };
            Cell { key: key_of(&own.id), columns, rows, tall, content }
        });
        let grid = bento(ROW, cells);

        let mut page = Column::new().spacing(24);
        if editing {
            page = page.push(self.board_help(t));
        } else {
            page = page.push(greeting);
            if let Some(steps) = self.first_steps() {
                page = page.push(self.first_steps_tile(t, steps));
            }
        }
        page = if shown.is_empty() { page.push(container(text("No widgets left. Choose Customize, then add one.").size(t.s(14.0)).color(t.muted_foreground)).center_x(Length::Fill).padding([48, 0])) } else { page.push(grid) };
        let page = page.padding(Padding { top: PAGE_PAD, right: PAGE_PAD, bottom: 48.0, left: PAGE_PAD });
        smooth_pulled(t, container(container(page).max_width(PAGE)).center_x(Length::Fill), 3, false, self.bench.dragging(), self.bench.sought(self.settings().calm))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(at: u64, project: &str, model: &str, cost: f64) -> UsageRecord {
        UsageRecord { at, project_id: project.into(), provider: ProviderKind::Claude, model: model.into(), cost_usd: cost, input_tokens: 10, output_tokens: 5, thread: None }
    }

    #[test]
    fn the_dashboard_lists_what_needs_you_first() {
        use Status::*;
        // Newest first, as the dashboard hands them over.
        let threads = [("a", None), ("b", Some(Working)), ("c", Some(Done)), ("d", Some(Failed)), ("e", None), ("f", None)];
        let (active, recent) = pick_threads(&threads, 2, 2);
        assert_eq!(active, vec![("d", Failed), ("b", Working)], "what failed comes before what works; the third waits");
        // What waits for the user comes before all of that: leave, answers, then a plan.
        let waiting = [("a", Some(Working)), ("b", Some(PlanReady)), ("c", Some(Failed)), ("d", Some(Input)), ("e", Some(Approval))];
        assert_eq!(pick_threads(&waiting, 5, 0).0, vec![("e", Approval), ("d", Input), ("b", PlanReady), ("c", Failed), ("a", Working)]);
        // What did not fit above is listed with the rest, in its place by age.
        assert_eq!(recent, vec!["a", "c"]);
        let (active, recent) = pick_threads(&threads[..1], 5, 6);
        assert!(active.is_empty());
        assert_eq!(recent, vec!["a"]);
    }

    #[test]
    fn the_greeting_counts_who_waits_and_who_works() {
        use Status::*;
        assert_eq!(pulse_sentence(0, 0), "All quiet. Start something new below.");
        assert_eq!(pulse_sentence(1, 0), "1 thread needs you.");
        assert_eq!(pulse_sentence(0, 1), "1 thread is working.");
        assert_eq!(pulse_sentence(2, 3), "2 threads need you, 3 threads are working.");
        // A thread that waits for the user is not at work too; what failed, ran into a limit
        // or is done is neither.
        assert_eq!(pulse([Approval, Input, PlanReady, Working, Working, Failed, Limited, Done]), (3, 2));
        assert!(needs_you(Approval) && needs_you(Input) && needs_you(PlanReady));
        assert!(!needs_you(Working) && !needs_you(Failed) && !needs_you(Limited) && !needs_you(Done));
    }

    #[test]
    fn sums_spend_and_groups_models() {
        let now = 10 * 86_400 + 100;
        let log = vec![
            rec(now - 10, "a", "opus", 1.0),
            rec(now - 3 * 86_400, "a", "sonnet", 0.5),
            rec(now - 9 * 86_400, "b", "sonnet", 0.25),
            rec(now - 20, "a", "opus", 2.0),
        ];
        let s = Stats::compute(&log, now);
        assert_eq!((s.total, s.today, s.week, s.turns, s.tokens), (3.75, 3.0, 3.5, 4, 60));
        assert_eq!(s.models[0].0, "opus");
        assert_eq!(s.models[0].2, 2);
        assert_eq!(s.projects[0].0, "a");
        assert_eq!(s.projects[0].2, vec![("opus".to_owned(), 2), ("sonnet".to_owned(), 1)]);
    }
}
