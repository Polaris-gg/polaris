//! Tools → Usage and Tools → Import, laid out as in the Electron app
//! (`apps/web/src/components/usage/UsagePage.tsx`, `polaris/import`).

use crate::app::*;
use crate::icons::{icon, provider_logo};
use crate::popups::ago_long;
use crate::theme::Tokens;
use crate::ui::{self, IconBtn, Position};
use crate::uifont::{self, Wrapping, text};
use crate::view::*;
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke, Text};
use iced::widget::{Column, Row, button, checkbox, column, container, row, space};
use iced::{Alignment, Background, Border, Color, Length, Padding, Point, Rectangle, Renderer, Size, Theme, mouse};
use polaris_core::discord::{fmt_cost, fmt_tokens};
use polaris_core::model::{ProviderKind, UsageRecord, now_secs};
use polaris_core::usage::Window;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsageTab {
    Cost,
    Tokens,
    Limits,
}

impl UsageTab {
    /// The view that a letter stands for on the page (`usage.cost` and the like).
    pub fn of(letter: &str) -> Option<UsageTab> {
        match letter {
            "c" | "C" => Some(UsageTab::Cost),
            "t" | "T" => Some(UsageTab::Tokens),
            "l" | "L" => Some(UsageTab::Limits),
            _ => None,
        }
    }
}

/// How many days the usage is looked back on, and what that is called.
const SPANS: [(u32, &str); 5] = [(1, "Past 24h"), (7, "7 days"), (30, "30 days"), (90, "90 days"), (365, "1 year")];

/// The days that these keys stand for on the page: Ctrl+Shift+1 to 5 (`usage.period.day` and on).
pub fn span(keys: &polaris_core::keywords::Combo) -> Option<u32> {
    let nth = keys.key.parse::<usize>().ok().filter(|_| keys.command && keys.shift && !keys.alt)?;
    SPANS.get(nth.checked_sub(1)?).map(|(days, _)| *days)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportTab {
    Sessions,
    Apps,
}

pub(crate) const CLAUDE: Color = Color::from_rgb(0.851, 0.467, 0.341);

pub fn logo_id(p: ProviderKind) -> &'static str {
    match p {
        ProviderKind::Claude => "claude",
        ProviderKind::Codex => "codex",
        ProviderKind::OpenCode => "opencode",
        ProviderKind::Antigravity => "antigravity",
        ProviderKind::Cursor => "cursor",
        ProviderKind::Grok => "grok",
        ProviderKind::Pi => "pi",
        ProviderKind::Acp => "acp",
    }
}

/// Each agent's color in charts and bars (`components/usage/usageProviders.ts`).
pub fn provider_color(t: Tokens, p: ProviderKind) -> Color {
    let grey = |k: f32| crate::theme::mix_pub(t.background, t.foreground, k);
    match p {
        ProviderKind::Claude => CLAUDE,
        ProviderKind::Codex => t.foreground,
        ProviderKind::Grok => grey(0.72),
        ProviderKind::Cursor => Color::from_rgb8(0x8b, 0x8b, 0x8b),
        ProviderKind::OpenCode => Color::from_rgb8(0x5b, 0x9b, 0xbd),
        ProviderKind::Antigravity => Color::from_rgb8(0x8c, 0x7b, 0xd1),
        ProviderKind::Pi => grey(0.5),
        ProviderKind::Acp => t.info,
    }
}

/// A row of joined choices, one lit.
pub fn segmented<'a>(t: Tokens, items: Vec<(String, bool, Msg)>) -> El<'a> {
    ui::segments(t, items.into_iter().map(|(label, on, msg)| (label.into(), None, on, Some(msg))))
}

/// A section's name on a page.
fn h2<'a>(t: Tokens, label: impl Into<String>) -> El<'a> {
    text(label.into()).size(t.s(14.0)).font(uifont::medium()).into()
}

/// A figure under its name (`Metric` in `UsagePage.tsx`).
fn metric<'a>(t: Tokens, label: &str, value: String) -> El<'a> {
    column![text(label.to_owned()).size(t.s(12.0)).color(t.muted_foreground), text(value).size(t.s(16.0)).font(uifont::medium())].spacing(2).width(Length::FillPortion(1)).into()
}

/// A table's cell, at the right of its column.
fn cell<'a>(t: Tokens, s: String, width: f32, size: f32, ink: Color) -> El<'a> {
    container(text(s).size(t.s(size)).color(ink).wrapping(Wrapping::None)).align_right(t.s(width)).into()
}

/// A limit drawn as the web app draws it: what is left filled, the spent part hatched.
struct Meter {
    left: f32,
    reset: String,
    color: Color,
    t: Tokens,
}

impl canvas::Program<Msg> for Meter {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let t = self.t;
        let mut f = Frame::new(renderer, bounds.size());
        let (w, h) = (bounds.width, bounds.height);
        let full = Path::rounded_rectangle(Point::ORIGIN, Size::new(w, h), 8.0.into());
        f.fill(&full, Color { a: 0.07, ..self.color });
        let stripe = Stroke::default().with_width(1.0).with_color(Color { a: 0.28, ..self.color });
        let mut x = 6.0;
        while x < w + h - 6.0 {
            // Clipped by hand to the track.
            let (x0, y0) = if x <= w { (x, 0.0) } else { (w, x - w) };
            let (x1, y1) = if x >= h { (x - h, h) } else { (0.0, x) };
            f.stroke(&Path::line(Point::new(x0, y0), Point::new(x1, y1)), stripe);
            x += 7.0;
        }
        let filled = w * self.left / 100.0;
        if filled >= 1.0 {
            f.fill(&Path::rounded_rectangle(Point::ORIGIN, Size::new(filled.max(16.0), h), 8.0.into()), crate::theme::mix_pub(t.background, self.color, 0.45));
        }
        let label = |content: String, x: f32, color: Color, right: bool| Text {
            content,
            position: Point::new(x, h / 2.0),
            color,
            size: t.s(12.0).into(),
            font: crate::uifont::current(),
            align_x: if right { iced::alignment::Horizontal::Right.into() } else { iced::alignment::Horizontal::Left.into() },
            align_y: iced::alignment::Vertical::Center,
            ..Text::default()
        };
        f.fill_text(label(format!("{:.0}%", self.left), 9.0, t.foreground, false));
        if !self.reset.is_empty() {
            let wide = self.reset.chars().count() as f32 * t.s(12.0) * 0.52 + 16.0;
            f.fill(&Path::rounded_rectangle(Point::new(w - wide - 5.0, 5.0), Size::new(wide, h - 10.0), 6.0.into()), Color { a: 0.85, ..t.background });
            f.fill_text(label(self.reset.clone(), w - 14.0, t.foreground, true));
        }
        vec![f.into_geometry()]
    }
}

fn limit_card<'a>(t: Tokens, w: &Window, color: Color) -> El<'a> {
    let left = (100.0 - w.used).clamp(0.0, 100.0);
    let now = now_secs();
    let reset = w.resets_at.filter(|at| *at > now).map(|at| format!("resets {}", ago_long(at - now))).unwrap_or_default();
    let low = left < 20.0;
    let figures = column![
        text(w.label.clone()).size(t.s(14.0)).wrapping(Wrapping::None),
        row![text(format!("{left:.0}%")).size(t.s(30.0)).color(if low { t.error } else { t.foreground }), text("left").size(t.s(13.0)).color(t.muted_foreground)]
            .spacing(8)
            .align_y(Alignment::Center),
    ]
    .spacing(2)
    .width(t.s(190.0));
    let meter = iced::widget::canvas(Meter { left, reset, color: if low { t.error } else { color }, t }).width(Length::Fill).height(32);
    container(row![figures, meter].spacing(12).align_y(Alignment::Center))
        .padding([14, 16])
        .width(Length::Fill)
        .style(move |_| surface(Color::TRANSPARENT, t.border, 10.0))
        .into()
}

fn provider_block<'a>(t: Tokens, logo: &str, name: String, body: Vec<El<'a>>) -> El<'a> {
    let head = row![provider_logo(logo, t.s(17.0), t), text(name).size(t.s(14.0))].spacing(10).align_y(Alignment::Center);
    body.into_iter().fold(column![head].spacing(8), |c, b| c.push(b)).into()
}

fn note<'a>(t: Tokens, s: impl Into<String>) -> El<'a> {
    container(text(s.into()).size(t.s(13.0)).color(t.muted_foreground)).padding(16).width(Length::Fill).style(move |_| surface(Color::TRANSPARENT, t.border, 10.0)).into()
}

fn stat<'a>(t: Tokens, label: &str, value: String) -> El<'a> {
    container(column![text(label.to_owned()).size(t.s(12.0)).color(t.muted_foreground), text(value).size(t.s(26.0))].spacing(4))
        .padding(16)
        .width(Length::FillPortion(1))
        .style(move |_| surface(Color::TRANSPARENT, t.border, 10.0))
        .into()
}

fn page_column<'a>(t: Tokens, key: u64, body: El<'a>, width: f32) -> El<'a> {
    // `WorkspacePageContainer`: 24 px around, 48 under.
    let inner = container(body).padding(Padding { top: 24.0, right: 24.0, bottom: 48.0, left: 24.0 }).max_width(width);
    smooth(t, container(inner).center_x(Length::Fill), key, false)
}

impl App {
    /// Whether the title bar has room for the Usage page's controls. Under that they head the page.
    pub fn usage_bar_fits(&self, t: Tokens) -> bool {
        self.main_row() >= t.s(940.0)
    }

    /// What is counted, over how long, and "read again": the end of the Usage page's title bar.
    pub fn usage_controls(&self, t: Tokens) -> El<'_> {
        Row::with_children(self.usage_control_parts(t)).spacing(8).align_y(Alignment::Center).into()
    }

    fn usage_control_parts(&self, t: Tokens) -> [El<'_>; 3] {
        let limits = self.usage_tab == UsageTab::Limits;
        let metric = ui::segments(t, [(UsageTab::Cost, "Cost"), (UsageTab::Tokens, "Tokens"), (UsageTab::Limits, "Limits")].map(|(v, l)| (l.into(), None, v == self.usage_tab, Some(Msg::UsageTab(v)))));
        // The period does not apply to Limits: it keeps its place, switched off.
        let period = ui::segments(t, SPANS.map(|(d, l)| (l.into(), None, d == self.usage_days, (!limits).then_some(Msg::UsageDays(d)))));
        let busy = self.usage_loading || self.quota_pending > 0;
        let hint = if busy {
            "Refreshing…"
        } else if limits {
            "Refresh limits"
        } else {
            "Refresh usage"
        };
        let refresh = IconBtn::new("refresh-cw").small().on((!busy).then_some(Msg::RefreshUsage)).el(t, hint, None, Position::Bottom);
        [metric, period, refresh]
    }

    pub fn usage_page(&self, t: Tokens) -> El<'_> {
        let body = match self.usage_tab {
            UsageTab::Limits => self.usage_limits(t),
            tab => self.usage_history(t, tab == UsageTab::Cost),
        };
        let mut page = Column::new().spacing(24);
        if !self.usage_bar_fits(t) {
            // Too narrow for the bar: the controls head the page, on as many lines as they need.
            page = page.push(Row::with_children(self.usage_control_parts(t)).spacing(8).align_y(Alignment::Center).wrap().vertical_spacing(8));
        }
        page_column(t, 21, page.push(body).into(), 1024.0)
    }

    fn usage_limits(&self, t: Tokens) -> El<'_> {
        let cards = |list: &[Window], color: Color| list.iter().map(|w| limit_card(t, w, color)).collect::<Vec<_>>();
        let color = |p: ProviderKind| provider_color(t, p);
        let claude = match &self.usage {
            Some(u) => cards(&u.windows, color(ProviderKind::Claude)),
            None => vec![note(t, self.usage_error.clone().unwrap_or_else(|| "Reading usage…".into()))],
        };
        let plan = self.usage.as_ref().and_then(|u| u.plan.as_deref()).map(|p| format!("Claude · {}", p.to_uppercase()));
        let agy = match &self.antigravity {
            Some(Ok(w)) => cards(w, color(ProviderKind::Antigravity)),
            Some(Err(e)) => vec![note(t, e.clone())],
            None => vec![note(t, "Asking agy…")],
        };
        let codex = match &self.codex_limits {
            Some(Ok(w)) => cards(w, color(ProviderKind::Codex)),
            Some(Err(e)) => vec![note(t, e.clone())],
            None => vec![note(t, "Asking codex…")],
        };
        let opencode = match &self.opencode {
            Some(Ok(u)) => {
                let mut list = cards(&u.go, color(ProviderKind::OpenCode));
                list.push(
                    row![stat(t, "Tokens, 30 days", fmt_tokens(u.tokens)), stat(t, "Cached", fmt_tokens(u.cached)), stat(t, "Cost", fmt_cost(u.cost)), stat(t, "Sessions", u.sessions.to_string())]
                        .spacing(8)
                        .into(),
                );
                for (model, steps, tokens) in u.models.iter().take(6) {
                    list.push(row![text(model.clone()).size(t.s(12.0)).width(Length::Fill), text(format!("{} · {steps} steps", fmt_tokens(*tokens))).size(t.s(12.0)).color(t.muted_foreground)].padding([2, 16]).into());
                }
                list
            }
            Some(Err(e)) => vec![note(t, e.clone())],
            None => vec![note(t, "Asking opencode…")],
        };
        let mut all = column![
            provider_block(t, "claude", plan.unwrap_or_else(|| "Claude".into()), claude),
            provider_block(t, "codex", "Codex".into(), codex),
            provider_block(t, "antigravity", "Antigravity".into(), agy),
            provider_block(t, "opencode", "OpenCode".into(), opencode),
        ]
        .spacing(26);
        let updated = self.updated_line();
        if !updated.is_empty() {
            all = all.push(text(updated).size(t.s(12.0)).color(t.muted_foreground));
        }
        all.into()
    }

    /// Cost or tokens of the turns on record over the chosen range (`UsagePage.tsx`): the total
    /// and each agent beside their trend, the year of days, the totals, and a table by model or
    /// by day.
    fn usage_history(&self, t: Tokens, cost: bool) -> El<'_> {
        use crate::usage_charts as charts;
        let now = now_secs();
        let today = now / 86_400;
        let days = self.usage_days;
        let all = self.records();
        let since = charts::window_start(now, days);
        let log: Vec<&UsageRecord> = all.iter().filter(|r| r.at >= since).collect();
        let total_cost: f64 = log.iter().map(|r| r.cost_usd).sum();
        let total_in: u64 = log.iter().map(|r| r.input_tokens).sum();
        let total_out: u64 = log.iter().map(|r| r.output_tokens).sum();
        let total_tokens = total_in + total_out;
        let show = move |spent: f64, tokens: u64| if cost { fmt_cost(spent) } else { fmt_tokens(tokens) };
        let share_of = move |spent: f64, tokens: u64| {
            let (part, whole) = if cost { (spent, total_cost) } else { (tokens as f64, total_tokens as f64) };
            if whole > 0.0 { part / whole } else { 0.0 }
        };
        let muted = t.muted_foreground;
        let replies = |n: usize| format!("{n} {}", if n == 1 { "reply" } else { "replies" });
        let width = (self.main_row().min(t.s(1024.0)) - 48.0).max(320.0);

        // The total, and every agent's part of it.
        let mut agents: Vec<(ProviderKind, f64, u64, usize)> = vec![];
        for r in &log {
            let tokens = r.input_tokens + r.output_tokens;
            match agents.iter_mut().find(|a| a.0 == r.provider) {
                Some(a) => (a.1, a.2, a.3) = (a.1 + r.cost_usd, a.2 + tokens, a.3 + 1),
                None => agents.push((r.provider, r.cost_usd, tokens, 1)),
            }
        }
        agents.sort_by(|a, b| if cost { b.1.total_cmp(&a.1) } else { b.2.cmp(&a.2) });
        // Calm mode: the total, the agents and their trend. The rest waits behind a button.
        let calm = self.calm();
        let about = match (calm, cost) {
            (true, true) => Some("API estimate".to_owned()),
            (true, false) => None,
            (false, _) => Some(format!("{}{}", replies(log.len()), if cost { " · API estimate" } else { "" })),
        };
        let total = column![text(show(total_cost, total_tokens)).size(t.s(36.0)).font(uifont::semibold())].push(about.map(|words| text(words).size(t.s(12.0)).color(muted)));
        let mut summary = column![total.spacing(4)].spacing(20);
        for (p, spent, tokens, count) in agents {
            let color = provider_color(t, p);
            let name = row![text(p.label()).size(t.s(14.0)).wrapping(Wrapping::None)]
                .push((!calm).then(|| text(replies(count)).size(t.s(11.0)).color(muted).wrapping(Wrapping::None)))
                .spacing(6)
                .align_y(Alignment::End);
            let head = row![
                container(space()).width(8).height(8).style(move |_| surface(color, Color::TRANSPARENT, 4.0)),
                provider_logo(logo_id(p), t.s(16.0), t),
                container(name).width(Length::Fill).clip(true),
                text(show(spent, tokens)).size(t.s(14.0)).font(uifont::medium()),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            let share = share_of(spent, tokens) * 100.0;
            let part = if cost { format!("{share:.1}% of cost · {} tokens", fmt_tokens(tokens)) } else { format!("{share:.1}% of tokens · {}", fmt_cost(spent)) };
            summary = summary.push(column![head].push((!calm).then(|| text(part).size(t.s(12.0)).color(muted))).spacing(4));
        }

        // Each agent's line over the range.
        let (size, pieces) = charts::buckets(days);
        let first = since / size;
        let marks = [first, first + (pieces / 2) as u64, first + pieces as u64 - 1].map(|piece| charts::piece_label(days, piece));
        let lines = charts::series(all, now, days, cost).into_iter().map(|(p, values)| (provider_color(t, p), values)).collect();
        let trend = iced::widget::canvas(charts::Trend { series: lines, marks, cost, t }).width(Length::Fill).height(charts::Trend::HEIGHT);
        let trend = column![h2(t, format!("{} {}", if days <= 1 { "Hourly" } else { "Daily" }, if cost { "cost" } else { "processed tokens" })), trend].spacing(12);
        let top: El<'_> = if width >= t.s(640.0) { row![summary.width(t.s(288.0)), trend.width(Length::Fill)].spacing(24).into() } else { column![summary, trend].spacing(24).into() };

        let details = calm.then(|| ui::btn(if self.usage_details { "Hide details" } else { "Show details" }).on(Msg::UsageDetails(!self.usage_details)).el(t));
        if calm && !self.usage_details {
            return column![top].push(details).spacing(32).into();
        }

        // The year of days, whatever the range.
        let year_days = crate::activity::days(all, now, 365);
        let values: Vec<f64> = year_days.iter().map(|d| if cost { d.0 } else { d.1 as f64 }).collect();
        let year = charts::year(&values);
        let fact = |label: &'static str, value: String| -> El<'_> { row![text(label).size(t.s(12.0)).color(muted), text(value).size(t.s(12.0)).font(uifont::medium())].spacing(6).into() };
        let plural = |n: usize| format!("{n} day{}", if n == 1 { "" } else { "s" });
        let mut facts = vec![fact("Active days", format!("{}/{}", year.active, values.len())), fact("Longest streak", plural(year.longest)), fact("Current streak", plural(year.current))];
        if let Some(i) = year.busiest {
            let d = year_days[i];
            let most = if cost { fmt_cost(d.0) } else { format!("{} tokens", fmt_tokens(d.1)) };
            facts.push(fact("Busiest day", format!("{} · {most}", crate::activity::day_label(today + 1 + i as u64 - values.len() as u64))));
        }
        if cost && let Some((so_far, pace)) = charts::month_pace(&values, today) {
            facts.push(fact("This month", format!("{} so far · on pace for {}", fmt_cost(so_far), fmt_cost(pace))));
        }
        let heat = iced::widget::canvas(charts::Heat { days: year_days, today, cost, t }).width(Length::Fill).height(charts::heat_height(values.len(), today, width));
        let activity = column![
            row![h2(t, "Activity"), space::horizontal(), text("Last 365 days").size(t.s(12.0)).color(muted)].align_y(Alignment::End),
            Row::with_children(facts).spacing(24).wrap().vertical_spacing(8),
            heat,
        ]
        .spacing(12);

        let totals = column![
            h2(t, "Totals"),
            row![
                metric(t, "Processed tokens", fmt_tokens(total_tokens)),
                metric(t, "Input", fmt_tokens(total_in)),
                metric(t, "Output", fmt_tokens(total_out)),
                metric(t, "Replies", log.len().to_string()),
                metric(t, "Cost", fmt_cost(total_cost)),
            ]
            .spacing(24)
            .padding([4, 0]),
        ]
        .spacing(8);

        // By model, or by day (hour) with a column for each agent.
        let by_day = self.usage_by_day;
        let piece = if days <= 1 { "Hour" } else { "Day" };
        let th = |label: &str, width: f32| cell(t, label.to_owned(), width, 12.0, muted);
        let nothing = || -> El<'_> { container(text("No usage in this range.").size(t.s(14.0)).color(muted)).center_x(Length::Fill).padding([24, 0]).into() };
        let mut table = Column::new();
        if by_day {
            let spent = charts::series(all, now, days, true);
            let used = charts::series(all, now, days, false);
            let mut head = Row::new().padding([8, 0]).align_y(Alignment::Center).push(text(piece).size(t.s(12.0)).color(muted).width(Length::Fill));
            for (p, _) in &used {
                head = head.push(th(p.label(), 104.0));
            }
            table = table.push(head.push(th("Total", 88.0)).push(th("Tokens", 88.0))).push(ui::rule_of(t.border));
            let mut any = false;
            for i in (0..pieces).rev() {
                let tokens: f64 = used.iter().map(|s| s.1[i]).sum();
                let total: f64 = spent.iter().map(|s| s.1[i]).sum();
                if tokens <= 0.0 && total <= 0.0 {
                    continue;
                }
                any = true;
                let mut line = Row::new().padding([8, 0]).align_y(Alignment::Center).push(text(charts::piece_label(days, first + i as u64)).size(t.s(14.0)).width(Length::Fill).wrapping(Wrapping::None));
                for (p, _) in &used {
                    let part = spent.iter().find(|s| s.0 == *p).map_or(0.0, |s| s.1[i]);
                    line = line.push(cell(t, fmt_cost(part), 104.0, 14.0, muted));
                }
                table = table.push(line.push(cell(t, fmt_cost(total), 88.0, 14.0, t.foreground)).push(cell(t, fmt_tokens(tokens as u64), 88.0, 14.0, muted))).push(ui::rule_of(ui::fade(t.border, 0.5)));
            }
            if !any {
                table = table.push(nothing());
            }
        } else {
            let head = row![text("#").size(t.s(12.0)).color(muted).width(t.s(28.0)), text("Model").size(t.s(12.0)).color(muted).width(Length::Fill), th("Cost", 88.0), th("Share", 72.0), th("Tokens", 88.0)];
            table = table.push(head.padding([8, 0]).align_y(Alignment::Center)).push(ui::rule_of(t.border));
            let mut models: Vec<(ProviderKind, &str, f64, u64, usize)> = vec![];
            for r in &log {
                let tokens = r.input_tokens + r.output_tokens;
                match models.iter_mut().find(|m| m.0 == r.provider && m.1 == r.model) {
                    Some(m) => (m.2, m.3, m.4) = (m.2 + r.cost_usd, m.3 + tokens, m.4 + 1),
                    None => models.push((r.provider, &r.model, r.cost_usd, tokens, 1)),
                }
            }
            models.sort_by(|a, b| if cost { b.2.total_cmp(&a.2) } else { b.3.cmp(&a.3) });
            if models.is_empty() {
                table = table.push(nothing());
            }
            for (i, (p, model, spent, tokens, count)) in models.into_iter().enumerate() {
                let share = share_of(spent, tokens);
                let color = provider_color(t, p);
                let name = row![
                    provider_logo(logo_id(p), t.s(14.0), t),
                    text(polaris_core::catalog::model_name(p, Some(model))).size(t.s(14.0)).wrapping(Wrapping::None),
                    text(replies(count)).size(t.s(11.0)).color(muted).wrapping(Wrapping::None),
                ]
                .spacing(8)
                .align_y(Alignment::Center);
                // Its part of the whole, as a thin line under the name.
                let part = container(space()).width((t.s(192.0) * share as f32).max(2.0)).height(2).style(move |_| surface(color, Color::TRANSPARENT, 1.0));
                let line = row![
                    text((i + 1).to_string()).size(t.s(12.0)).color(muted).width(t.s(28.0)),
                    container(column![name, part].spacing(6)).width(Length::Fill).clip(true),
                    cell(t, fmt_cost(spent), 88.0, 14.0, t.foreground),
                    cell(t, format!("{:.1}%", share * 100.0), 72.0, 14.0, muted),
                    cell(t, fmt_tokens(tokens), 88.0, 14.0, muted),
                ];
                table = table.push(line.padding([10, 0]).align_y(Alignment::Center)).push(ui::rule_of(ui::fade(t.border, 0.5)));
            }
        }
        let breakdown = column![
            row![h2(t, "Breakdown"), space::horizontal(), segmented(t, vec![("Model".into(), !by_day, Msg::UsageBreakdown(false)), (piece.into(), by_day, Msg::UsageBreakdown(true))])].align_y(Alignment::Center),
            table,
        ]
        .spacing(12);

        let source = match &self.history {
            None => "Reading your CLI transcripts…".to_owned(),
            Some(h) if h.records.is_empty() => "Only turns run in this app: no CLI transcripts were found.".to_owned(),
            Some(h) => {
                let mut s = "From the Claude Code, Codex, Antigravity and OpenCode histories on this computer. Costs are estimates at API prices.".to_owned();
                if !h.unpriced.is_empty() {
                    s.push_str(&format!(" No price for: {}.", ellipsize(&h.unpriced.join(", "), 90)));
                }
                s
            }
        };
        column![top].push(details).push(activity).push(totals).push(breakdown).push(text(source).size(t.s(12.0)).color(muted)).spacing(32).into()
    }

    pub fn import_page(&self, t: Tokens) -> El<'_> {
        let tabs = segmented(t, vec![("Claude Code, Codex & OpenCode".into(), self.import_tab == ImportTab::Sessions, Msg::ImportTab(ImportTab::Sessions)), ("Polaris & T3 Code".into(), self.import_tab == ImportTab::Apps, Msg::ImportTab(ImportTab::Apps))]);
        let body = match self.import_tab {
            ImportTab::Sessions => self.import_sessions(t),
            ImportTab::Apps => self.import_apps(t),
        };
        page_column(t, 22, column![tabs, body].spacing(22).into(), 680.0)
    }

    fn import_sessions(&self, t: Tokens) -> El<'_> {
        let intro = column![
            text("Bring in Claude Code, Codex and OpenCode sessions").size(t.s(24.0)),
            text("Polaris reads the sessions those CLIs keep on this computer and turns each conversation into a thread under its project. Nothing leaves your machine. Run it again whenever you like: it never duplicates a thread. Conversations come in settled, so look for them under Settled in the sidebar.")
                .size(t.s(14.0))
                .color(t.muted_foreground),
        ]
        .spacing(10);
        let Some(folders) = &self.folders else {
            return column![intro, note(t, "Looking for sessions…")].spacing(22).into();
        };
        if folders.is_empty() {
            return column![intro, note(t, "No Claude Code, Codex or OpenCode sessions were found for folders that still exist.")].spacing(22).into();
        }
        let n = self.picked.len();
        let plain = |label: &'static str, msg: Msg| button(text(label).size(t.s(12.0))).on_press(msg).padding([4, 8]).flat(None, t.accent, t.foreground, 6.0);
        let bar = row![text(format!("{n} of {} selected", folders.len())).size(t.s(12.0)).color(t.muted_foreground).width(Length::Fill), plain("Select all", Msg::PickAll(true)), plain("Select none", Msg::PickAll(false))]
            .spacing(4)
            .align_y(Alignment::Center);
        let mut list = Column::new().spacing(1);
        for f in folders {
            let on = self.picked.contains(&f.path);
            let path = f.path.clone();
            let tick = checkbox(on).size(t.s(15.0)).on_toggle(move |_| Msg::PickFolder(path.clone()));
            let mut agents = Row::new().spacing(7).align_y(Alignment::Center);
            for p in f.agents() {
                agents = agents.push(provider_logo(logo_id(p), t.s(13.0), t));
            }
            let line = row![
                tick,
                text(f.name.clone()).size(t.s(14.0)).wrapping(Wrapping::None),
                text(ellipsize(&f.path.to_string_lossy(), 36)).size(t.s(11.0)).color(t.muted_foreground).font(crate::uifont::code_font()).width(Length::Fill).wrapping(Wrapping::None),
                agents,
                container(text(f.threads.len().to_string()).size(t.s(12.0)).color(t.muted_foreground)).align_right(t.s(32.0)),
                container(text(ago(f.updated_at)).size(t.s(12.0)).color(t.muted_foreground)).align_right(t.s(40.0)),
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            list = list.push(button(line).on_press(Msg::PickFolder(f.path.clone())).width(Length::Fill).padding([9, 14]).flat(None, t.accent, t.foreground, 8.0));
        }
        let go = button(text(format!("Import {n} folder{}", if n == 1 { "" } else { "s" })).size(t.s(14.0)).color(t.primary_foreground))
            .on_press_maybe((n > 0).then_some(Msg::ImportFolders))
            .padding([7, 14])
            .style(move |_, status| button::Style {
                background: Some(Background::Color(match status {
                    button::Status::Hovered => t.primary_hover,
                    button::Status::Disabled => Color { a: 0.55, ..t.primary },
                    _ => t.primary,
                })),
                text_color: t.primary_foreground,
                border: Border { radius: 8.0.into(), ..Default::default() },
                ..Default::default()
            });
        let list = container(list).padding(4).width(Length::Fill).style(move |_| surface(t.card, t.border, 12.0));
        column![intro, bar, list, row![space::horizontal(), go]].spacing(14).into()
    }

    fn import_apps(&self, t: Tokens) -> El<'_> {
        let intro = column![
            text("Bring in other Polaris and T3 Code data").size(t.s(24.0)),
            text("Projects and threads from other Polaris instances, T3 Code and OpenCode's database. Sources are only read; importing again only adds what is new.").size(t.s(14.0)).color(t.muted_foreground),
        ]
        .spacing(10);
        let small = |label: &'static str, msg: Option<Msg>| button(text(label).size(t.s(13.0))).on_press_maybe(msg).padding([6, 12]).flat(Some(t.accent), t.border, t.foreground, 8.0);
        let mut list = Column::new().spacing(8);
        for s in &self.sources {
            let logo: El<'_> = match s.kind {
                polaris_core::import::Kind::OpenCode => provider_logo("opencode", t.s(16.0), t),
                _ => crate::icons::logo(t.s(18.0), false).into(),
            };
            let kind = s.label.split(" · ").next().unwrap_or(&s.label).to_owned();
            list = list.push(
                container(
                    row![
                        logo,
                        column![text(kind).size(t.s(14.0)), text(s.path.display().to_string()).size(t.s(11.0)).color(t.muted_foreground).font(crate::uifont::code_font())].spacing(3).width(Length::Fill),
                        small("Import", (!self.importing).then(|| Msg::Import(vec![s.clone()]))),
                    ]
                    .spacing(14)
                    .align_y(Alignment::Center),
                )
                .padding([12, 16])
                .width(Length::Fill)
                .style(move |_| surface(t.card, t.border, 12.0)),
            );
        }
        if self.sources.is_empty() {
            list = list.push(note(t, "Nothing was found in the usual places. Choose a folder to look elsewhere."));
        }
        let actions = row![
            space::horizontal(),
            small("Choose folder…", (!self.importing).then_some(Msg::ImportPick)),
            small("Import all", (!self.importing && !self.sources.is_empty()).then(|| Msg::Import(self.sources.clone()))),
        ]
        .spacing(8);
        let _ = icon;
        column![intro, list, actions].spacing(14).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pages_of_the_usage_have_keys() {
        use polaris_core::keywords::Combo;
        assert_eq!(["c", "T", "l", "x"].map(UsageTab::of), [Some(UsageTab::Cost), Some(UsageTab::Tokens), Some(UsageTab::Limits), None]);
        let days = |key: &str, shift: bool| span(&Combo::of(key, true, false, shift));
        assert_eq!(["1", "2", "3", "4", "5", "6", "0", "a"].map(|key| days(key, true)), [Some(1), Some(7), Some(30), Some(90), Some(365), None, None, None]);
        assert_eq!(days("1", false), None);
    }
}
