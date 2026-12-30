//! The meters beside the composer's send button and the cards that open from them: what is left
//! of the agent's limits (`ComposerUsageMeter.tsx`), how full its context window is
//! (`ContextWindowMeter.tsx`), and what the thread used so far (`ThreadUsageSection.tsx`).

use crate::app::*;
use crate::fit::fit;
use crate::icons::{self, icon};
use crate::theme::Tokens;
use crate::ui::{self, Position, fade};
use crate::uifont::{self, Wrapping, text};
use crate::view::*;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, renderer};
use iced::widget::canvas::{Frame, Geometry, Path};
use iced::widget::{Column, Row, column, container, mouse_area, row, space};
use iced::{Alignment, Background, Border, Color, Length, Point, Rectangle, Size, Task, mouse, window};
use polaris_core::compaction;
use polaris_core::model::{ContextUse, ProviderKind, Thread, now_secs};
use polaris_core::usage::{Pace, Window};
use std::time::{Duration, Instant};

/// How long the pointer rests on a meter before its card opens, and is gone before it closes.
const REST: Duration = Duration::from_millis(150);
/// A card that is asked for reads limits older than this again, in seconds; one that only
/// follows the pointer leaves them be for longer.
const STALE: u64 = 60;
const STALE_HOVERED: u64 = 5 * 60;
/// The card of limits and the one of the context window, and the space inside their edge.
pub const USAGE_W: f32 = 344.0;
pub const CONTEXT_W: f32 = 256.0;
pub const CARD_PAD: f32 = 12.0;
pub const CARD_RADIUS: f32 = 8.0;
/// The latest runs that get a bar; older ones count in the totals.
const RUNS: usize = 24;

#[derive(Clone, Copy, Debug)]
pub enum MeterMsg {
    /// The pointer came onto a meter or its card, or left them.
    Over(PopupKind),
    Away(PopupKind),
    /// It has rested there, or been gone, for long enough. The number says which of its moves
    /// the wait began with: once it has moved again, that wait comes to nothing.
    Rested(PopupKind, u64),
    Gone(u64),
    Press(PopupKind),
    /// "Compact context", and "Compact" over the composer.
    Compact,
    /// "Keep full history": this talk is not offered to be compacted again.
    KeepHistory,
}

/// What the usage meter has to say about a thread's agent.
enum Limits<'a> {
    /// Its limits: those its model runs into first, then all of them.
    Known(Vec<&'a Window>, &'a [Window]),
    /// Not read, and why.
    Unknown(String),
    /// It has none, but tells what it used (OpenCode).
    Statistics,
}

/// The colour of a limit that runs out (`--quota-low`).
fn quota_low(t: Tokens) -> Color {
    if t.dark { Color::from_rgb8(0xff, 0x7a, 0x6b) } else { Color::from_rgb8(0xb8, 0x35, 0x2b) }
}

/// Whether so much left is little, which is where the composer's edge flashes too. At a line of 0
/// it never is.
fn low(left: u32, line: u32) -> bool {
    line > 0 && left <= line
}

/// The limit with the least left.
fn tightest<'a>(list: &[&'a Window]) -> Option<&'a Window> {
    list.iter().copied().min_by_key(|w| w.left())
}

/// A number of tokens as the context window's card writes it (`formatContextWindowTokens`). Halves
/// round up here and in [`percent`], as they do there.
fn tokens(n: u64) -> String {
    let short = |v: f64, unit: char| format!("{}{unit}", format!("{:.1}", (v * 10.0).round() / 10.0).trim_end_matches(".0"));
    match n {
        0..1_000 => n.to_string(),
        1_000..10_000 => short(n as f64 / 1e3, 'k'),
        10_000..1_000_000 => format!("{}k", (n as f64 / 1e3).round()),
        _ => short(n as f64 / 1e6, 'm'),
    }
}

/// How full a window is, in percent: a decimal while it is little (`formatPercentage`).
fn percent(share: f32) -> String {
    let p = share * 100.0;
    if p < 10.0 { format!("{}%", format!("{:.1}", (p * 10.0).round() / 10.0).trim_end_matches(".0")) } else { format!("{:.0}%", p.round()) }
}

fn runs(n: usize) -> String {
    format!("{n} {}", if n == 1 { "run" } else { "runs" })
}

/// When a limit starts anew, as its hint says it (`formatUpcomingTimestamp`): the time of day,
/// and the day where that is not today.
fn upcoming(at: u64, now: u64, offset: i64) -> String {
    let time = crate::chat::clock(at, offset);
    let day = |secs: u64| secs.saturating_add_signed(offset) / 86_400;
    match day(at).saturating_sub(day(now)) {
        0 => time,
        1 => format!("tomorrow at {time}"),
        _ => {
            let (_, month, d) = polaris_core::calendar::civil(day(at));
            format!("{month}/{d} {time}")
        }
    }
}

// ------------------------------------------------------------------------ Drawing

/// A meter's rings. They turn to a new value (`transition-[stroke-dasharray] duration-500`).
struct Rings {
    size: f32,
    /// The box that the radii and the stroke are measured in.
    side: f32,
    stroke: f32,
    /// From the outside in: how far out each lies, and how much of it is drawn, 0 to 1,
    /// clockwise from the top.
    rings: Vec<(f32, f32)>,
    track: Color,
    ink: Color,
}

const TURN: f32 = 0.5;

/// How far the rings have turned.
#[derive(Default)]
struct Turning {
    from: Vec<f32>,
    to: Vec<f32>,
    since: Option<Instant>,
}

impl Turning {
    fn shares(&self, now: Instant) -> Vec<f32> {
        let k = self.since.map_or(1.0, |at| crate::anim::ease_out_css((now.saturating_duration_since(at).as_secs_f32() / TURN).min(1.0)));
        self.from.iter().zip(&self.to).map(|(a, b)| a + (b - a) * k).collect()
    }

    /// Turns to `want`; the first time, and when there are more or fewer rings, it is there at
    /// once. `true`: still on the way.
    fn step(&mut self, want: Vec<f32>, now: Instant) -> bool {
        if self.to != want {
            let same = self.to.len() == want.len();
            self.from = if same { self.shares(now) } else { want.clone() };
            self.since = same.then_some(now);
            self.to = want;
        }
        if self.since.is_some_and(|at| now.saturating_duration_since(at).as_secs_f32() >= TURN) {
            self.since = None;
        }
        self.since.is_some()
    }
}

/// `share` of a circle around the middle of a box `side` wide, from its top on.
fn arc(side: f32, radius: f32, share: f32) -> String {
    let c = side / 2.0;
    if share >= 0.999 {
        return format!(r#"<circle cx="{c}" cy="{c}" r="{radius}"/>"#);
    }
    let turn = share.max(0.0) * std::f32::consts::TAU;
    let (x, y) = (c + radius * turn.sin(), c - radius * turn.cos());
    format!(r#"<path d="M{c} {}A{radius} {radius} 0 {} 1 {x:.3} {y:.3}"/>"#, c - radius, u8::from(share > 0.5))
}

impl Rings {
    fn sheet(&self, body: String) -> String {
        let side = self.side;
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{side}" height="{side}" viewBox="0 0 {side} {side}" fill="none" stroke="currentColor" stroke-width="{}" stroke-linecap="round">{body}</svg>"#, self.stroke)
    }

    fn picture(&self, shares: &[f32]) -> icons::Vector {
        let track = self.rings.iter().map(|(r, _)| arc(self.side, *r, 1.0)).collect();
        let drawn: String = self.rings.iter().zip(shares).filter(|(_, share)| **share > 0.0).map(|((r, _), share)| arc(self.side, *r, *share)).collect();
        let mut layers = vec![(self.sheet(track), self.track)];
        if !drawn.is_empty() {
            layers.push((self.sheet(drawn), self.ink));
        }
        icons::drawn(layers, self.size)
    }
}

impl Widget<Msg, iced::Theme, iced::Renderer> for Rings {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Turning>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Turning::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.size), Length::Fixed(self.size))
    }

    fn layout(&mut self, _: &mut Tree, _: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, self.size, self.size)
    }

    fn update(&mut self, tree: &mut Tree, event: &iced::Event, _: Layout<'_>, _: mouse::Cursor, _: &iced::Renderer, _: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>, _: &Rectangle) {
        if let iced::Event::Window(window::Event::RedrawRequested(now)) = event
            && tree.state.downcast_mut::<Turning>().step(self.rings.iter().map(|r| r.1).collect(), *now)
        {
            shell.request_redraw();
        }
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let turning = tree.state.downcast_ref::<Turning>();
        // Before its first frame a meter shows what it is given.
        let shares = if turning.to.is_empty() { self.rings.iter().map(|r| r.1).collect() } else { turning.shares(Instant::now()) };
        Widget::<Msg, iced::Theme, iced::Renderer>::draw(&self.picture(&shares), &Tree::empty(), renderer, theme, style, layout, cursor, viewport);
    }
}

/// One limit (`WindowBar`): the bar is what is left of it, and the line across is the time left
/// of its window, which is where the bar would end if it were spent evenly.
struct LimitBar {
    left: f32,
    time_left: Option<f32>,
    ink: Color,
    track: Color,
    line: Color,
}

impl iced::widget::canvas::Program<Msg> for LimitBar {
    type State = ();

    fn draw(&self, _: &(), renderer: &iced::Renderer, _: &iced::Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let mut f = Frame::new(renderer, bounds.size());
        let (w, unit) = (bounds.width, bounds.height / 24.0);
        let mut pill = |width: f32, ink: Color| {
            let (h, width) = (12.0 * unit, width.max(1.0));
            f.fill(&Path::rounded_rectangle(Point::new(0.0, 6.0 * unit), Size::new(width, h), (h.min(width) / 2.0).into()), ink);
        };
        pill(w, self.track);
        if self.left > 0.0 {
            pill(w * self.left.min(1.0), self.ink);
        }
        if let Some(share) = self.time_left {
            f.fill_rectangle(Point::new((w * share - 0.5).clamp(0.0, w - 1.0), 2.0 * unit), Size::new(1.0, 20.0 * unit), self.line);
        }
        vec![f.into_geometry()]
    }
}

/// A limit's pace, and its words on hover (`PaceIcon`).
fn pace_icon<'a>(t: Tokens, pace: Pace) -> El<'a> {
    let (name, words) = match pace {
        Pace::Ahead => ("trending-up", "Ahead of pace: spending faster than the window elapses"),
        Pace::On => ("gauge", "On pace with the window"),
        Pace::Under => ("trending-down", "Under pace: headroom left for the rest of the window"),
    };
    ui::tip(t, icon(name, t.s(14.0), t.muted_foreground), words, None, Position::Top)
}

/// The limits of an account as rows (`LimitWindows`): the name and what is left, the bar, and
/// the pace and when it starts anew.
fn limit_rows<'a>(t: Tokens, windows: &'a [Window], ink: Color, now: u64, offset: i64) -> El<'a> {
    let resets = windows.iter().any(|w| w.resets_in(now).is_some());
    Column::with_children(windows.iter().map(|w| {
        let left = w.left();
        let time_left = w.elapsed(now).map(|gone| 1.0 - gone);
        let words = row![
            fit(w.label.as_str(), t.s(12.0)).color(t.muted_foreground).width(Length::Fill),
            text(format!("{left}% left")).size(t.s(12.0)).font(uifont::medium()).color(t.foreground).wrapping(Wrapping::None),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(if resets { Length::Fill } else { Length::Fixed(t.s(144.0)) });
        let bar = iced::widget::canvas(LimitBar { left: left as f32 / 100.0, time_left, ink, track: t.muted, line: fade(t.foreground, 0.6) }).height(t.s(24.0)).width(if resets { Length::Fixed(t.s(48.0)) } else { Length::Fill });
        let said = match time_left {
            Some(share) => format!("{left}% left · {:.0}% of the window left", share * 100.0),
            None => format!("{left}% left"),
        };
        let mut more = vec![];
        if time_left.is_some() {
            more.push("The line is where even spending would be.".to_owned());
        }
        if let (Some(at), Some(in_)) = (w.resets_at, w.resets_in(now)) {
            more.push(format!("Resets {} · {in_}", upcoming(at, now, offset)));
        }
        let mut line = row![words, ui::tip_noted(t, bar, said, None, (!more.is_empty()).then(|| more.join("\n")), Position::Top)].spacing(12).align_y(Alignment::Center);
        if resets {
            let when = text(w.resets_in(now).unwrap_or_default()).size(t.s(12.0)).color(t.muted_foreground).wrapping(Wrapping::None);
            let pace = w.pace(now).map_or_else(|| space().into(), |p| pace_icon(t, p));
            line = line.push(row![pace, space::horizontal(), when].align_y(Alignment::Center).width(t.s(108.0)));
        }
        line.into()
    }))
    .spacing(2)
    .into()
}

/// A dial with its needle at the low end (`QuotaLowGlyph`).
fn low_glyph<'a>(t: Tokens, ink: Color) -> El<'a> {
    let doc = r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><g fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><path d="M2.75 11.25a5.25 5.25 0 0 1 10.5 0"/><path d="M8 11.25 4.6 8.1"/></g><circle cx="8" cy="11.25" r="1.25" fill="currentColor"/></svg>"#;
    icons::drawn(vec![(doc.to_owned(), ink)], t.s(12.0)).into()
}

/// The percent left beside the rings, once it is little or where it is always to be seen.
fn left_badge<'a>(t: Tokens, left: u32, low: bool) -> El<'a> {
    let ink = if low { quota_low(t) } else { t.muted_foreground };
    let words = row![low_glyph(t, ink), text(format!("{left}%")).size(t.s(11.0)).font(uifont::medium()).color(ink).wrapping(Wrapping::None)].spacing(4).align_y(Alignment::Center);
    container(words)
        .center_y(t.s(20.0))
        .padding([0, 6])
        .style(move |_| container::Style {
            background: Some(Background::Color(Color { a: 0.12, ..ink })),
            border: Border { color: Color { a: 0.25, ..ink }, width: 1.0, radius: 999.0.into() },
            ..Default::default()
        })
        .into()
}

/// The title of a card and what stands at the other end of its line.
fn card_head<'a>(t: Tokens, title: &'a str, end: impl Into<El<'a>>) -> El<'a> {
    row![text(title).size(t.s(12.0)).font(uifont::medium()).color(t.muted_foreground), space::horizontal(), end.into()].align_y(Alignment::Center).height(t.s(20.0)).into()
}

/// The small print of the cards.
fn print<'a>(t: Tokens, words: impl iced::widget::text::IntoFragment<'a>) -> iced::widget::Text<'a> {
    text(words).size(t.s(11.0)).line_height(1.45).color(t.muted_foreground)
}

/// A name and its figure, in small print.
fn fact<'a>(t: Tokens, name: &'a str, figure: String) -> El<'a> {
    row![print(t, name).width(Length::Fill), print(t, figure).font(uifont::medium()).wrapping(Wrapping::None)].spacing(12).into()
}

// --------------------------------------------------------------------- The composer

impl App {
    /// The meters of a thread, from the left. Each is there only where it has something to say.
    pub(crate) fn meters<'a>(&'a self, t: Tokens, thread: &'a Thread) -> Vec<El<'a>> {
        [self.usage_meter(t, thread), self.context_meter(t, thread)].into_iter().flatten().collect()
    }

    /// The context window's meter is among them, and takes its room from the labels.
    pub(crate) fn context_metered(&self, thread: &Thread) -> bool {
        self.settings().context_meter && thread.context.is_some()
    }

    fn limits(&self, thread: &Thread) -> Option<Limits<'_>> {
        let known = |all: &'_ [Window]| -> Option<()> { (!all.is_empty()).then_some(()) };
        let first = || self.limits_for(thread.provider, thread.model.as_deref());
        let of = |read: &'_ Option<Result<Vec<Window>, String>>, agent: &str| -> Option<Result<(), String>> {
            match read {
                Some(Ok(all)) => known(all).map(Ok),
                Some(Err(why)) => Some(Err(why.clone())),
                None => Some(Err(format!("Asking {agent}…"))),
            }
        };
        match thread.provider {
            ProviderKind::Claude => match &self.usage {
                Some(u) => known(&u.windows).map(|()| Limits::Known(first(), &u.windows)),
                None => Some(Limits::Unknown(self.usage_error.clone().unwrap_or_else(|| "Reading usage…".into()))),
            },
            ProviderKind::Codex => of(&self.codex_limits, "Codex").map(|r| r.map_or_else(Limits::Unknown, |()| Limits::Known(first(), self.codex_limits.iter().flatten().next().map_or(&[], Vec::as_slice)))),
            ProviderKind::Antigravity => of(&self.antigravity, "Antigravity").map(|r| r.map_or_else(Limits::Unknown, |()| Limits::Known(first(), self.antigravity.iter().flatten().next().map_or(&[], Vec::as_slice)))),
            ProviderKind::OpenCode => {
                let go = first();
                match self.opencode.iter().flatten().next() {
                    Some(o) if !go.is_empty() => Some(Limits::Known(go, &o.go)),
                    _ => Some(Limits::Statistics),
                }
            }
            // They do not say what their limits are.
            ProviderKind::Cursor | ProviderKind::Grok | ProviderKind::Pi | ProviderKind::Acp => None,
        }
    }

    /// A meter's button. Its card opens under a resting pointer and stays after a click.
    fn meter<'a>(&self, t: Tokens, kind: PopupKind, face: El<'a>) -> El<'a> {
        let open = self.popup.as_ref().is_some_and(|p| p.kind == kind);
        let button = crate::chat::quiet(container(face).center(t.s(28.0)), Msg::Meter(MeterMsg::Press(kind)), t.accent, 8.0).selected(open, t.accent, None);
        mouse_area(crate::anim::probe(button, move |r| Msg::PillAt(kind, r))).on_enter(Msg::Meter(MeterMsg::Over(kind))).on_exit(Msg::Meter(MeterMsg::Away(kind))).into()
    }

    fn usage_meter<'a>(&'a self, t: Tokens, thread: &'a Thread) -> Option<El<'a>> {
        if !self.settings().usage_meter {
            return None;
        }
        let (track, ink) = (fade(t.muted_foreground, 0.2), fade(t.muted_foreground, 0.72));
        let rings = |shares: Vec<f32>| -> El<'a> {
            // The first limit, usually that of five hours, goes around the second.
            let radii: &[f32] = if shares.len() == 1 { &[6.0] } else { &[7.25, 3.75] };
            iced::Element::new(Rings { size: t.s(20.0), side: 20.0, stroke: 2.0, rings: radii.iter().copied().zip(shares).collect(), track, ink })
        };
        let (face, left) = match self.limits(thread)? {
            Limits::Known(first, _) => (rings(first.iter().take(2).map(|w| w.left() as f32 / 100.0).collect()), tightest(&first).map(Window::left)),
            Limits::Unknown(_) => (rings(vec![0.0, 0.0]), None),
            Limits::Statistics => (icon("gauge", t.s(16.0), t.muted_foreground).into(), None),
        };
        let button = self.meter(t, PopupKind::Usage, face);
        let st = self.settings();
        Some(match left.map(|l| (l, low(l, st.usage_low))).filter(|(_, low)| *low || st.usage_always_show) {
            Some((left, low)) => row![left_badge(t, left, low), button].spacing(4).align_y(Alignment::Center).into(),
            None => button,
        })
    }

    fn context_meter<'a>(&'a self, t: Tokens, thread: &'a Thread) -> Option<El<'a>> {
        let context = thread.context.filter(|_| self.settings().context_meter)?;
        let share = context.share().unwrap_or(0.0);
        let ink = if share > 0.9 { t.error } else { fade(t.muted_foreground, 0.72) };
        let ring = Rings { size: t.s(20.0), side: 24.0, stroke: 3.0, rings: vec![(9.75, share)], track: fade(t.muted_foreground, 0.24), ink };
        Some(self.meter(t, PopupKind::Context, iced::Element::new(ring)))
    }

    /// "Resume with less context" on the composer's edge: a long talk that was left alone is read
    /// anew with the next message, and costs less when it is summed up before that.
    pub(crate) fn resume_banner<'a>(&'a self, t: Tokens, thread: &'a Thread) -> Option<El<'a>> {
        let context = thread.context?;
        if !compaction::advised(thread, now_secs()) || self.full_history.get(&thread.id) == Some(&context.at) || self.compact_off(thread).is_some() {
            return None;
        }
        let keep = ui::IconBtn::new("x").small().on(Msg::Meter(MeterMsg::KeepHistory)).el(t, "Keep full history", None, Position::Top);
        let actions = row![ui::btn("Compact").ghost().small().on(Msg::Meter(MeterMsg::Compact)).el(t), keep].spacing(2).align_y(Alignment::Center);
        Some(self.banner(t, "minimize-2", t.muted_foreground, "Resume with less context".into(), format!("{} tokens from earlier", compaction::tokens(context.used)), Some(actions.into())))
    }

    /// Why the talk of a thread cannot be summed up now; `None`: it can.
    pub(crate) fn compact_off(&self, thread: &Thread) -> Option<&'static str> {
        if !compaction::offered(thread.provider) {
            return Some("Compaction is unavailable for this provider");
        }
        let id = thread.id.as_str();
        let busy = self.running.contains_key(id)
            || self.asks.get(id).is_some_and(|asks| !asks.is_empty())
            || self.queue_edit.as_ref().is_some_and(|e| e.thread_id == id)
            || self.plan_waiting(thread).is_some()
            || self.scripts.holds(id)
            || self.rewinding(id);
        (busy || !compaction::possible(thread)).then_some("Compacting is unavailable right now")
    }

    // ------------------------------------------------------------------ The cards

    /// The card of the usage meter.
    pub(crate) fn usage_card<'a>(&'a self, t: Tokens, thread: &'a Thread) -> El<'a> {
        let (now, limits) = (now_secs(), self.limits(thread));
        let busy = self.usage_loading || self.quota_pending > 0;
        let glyph = container(icon("refresh-cw", t.s(12.0), fade(t.muted_foreground, if busy { 0.5 } else { 1.0 }))).center(t.s(20.0));
        let again = crate::chat::quiet(glyph, (!busy).then_some(Msg::RefreshUsage), if busy { Color::TRANSPARENT } else { t.accent }, 6.0);
        let read = self.usage.as_ref().filter(|_| thread.provider == ProviderKind::Claude).map(|u| match now.saturating_sub(u.fetched_at) {
            0..5 => "Updated just now".to_owned(),
            ago => format!("Updated {} ago", crate::popups::ago_long(ago)),
        });
        let again = ui::tip_noted(t, again, if busy { "Refreshing…" } else { "Refresh" }, None, read, Position::Top);
        let page = iced::widget::button(text("Open Usage").size(t.s(11.0))).padding(0).on_press(Msg::GoUsage).style(move |_, status| iced::widget::button::Style {
            text_color: if matches!(status, iced::widget::button::Status::Hovered | iced::widget::button::Status::Pressed) { t.foreground } else { t.muted_foreground },
            ..Default::default()
        });
        let title = if matches!(limits, Some(Limits::Known(..) | Limits::Unknown(_))) { "Usage limits" } else { "Usage" };
        let mut card = column![card_head(t, title, row![again, page].spacing(6).align_y(Alignment::Center))].spacing(8);
        match limits {
            Some(Limits::Known(first, all)) => {
                card = card.push(limit_rows(t, all, crate::pages::provider_color(t, thread.provider), now, self.utc_offset));
                let line = self.settings().usage_low;
                if let Some(w) = tightest(&first).filter(|w| low(w.left(), line)) {
                    card = card.push(print(t, format!("{} is at {}% left, at or below your {line}% warning.", w.label, w.left())).font(uifont::medium()).color(quota_low(t)));
                }
                // Read before, and not again since.
                if let Some(why) = self.usage_error.as_ref().filter(|_| thread.provider == ProviderKind::Claude) {
                    card = card.push(print(t, why.as_str()));
                }
            }
            Some(Limits::Unknown(why)) => card = card.push(text(why).size(t.s(12.0)).color(t.muted_foreground)),
            Some(Limits::Statistics) | None => {}
        }
        if thread.provider == ProviderKind::OpenCode {
            card = card.push(self.opencode_statistics(t));
        }
        card.push(self.thread_usage(t, thread)).into()
    }

    /// What OpenCode counted on this computer in the last 30 days.
    fn opencode_statistics(&self, t: Tokens) -> El<'_> {
        use polaris_core::discord::{fmt_cost, fmt_tokens};
        let used = match &self.opencode {
            Some(Ok(used)) => used,
            Some(Err(why)) => return print(t, why.as_str()).into(),
            None => return print(t, "Asking OpenCode…").into(),
        };
        let mut list = column![
            row![text("OpenCode, 30 days").size(t.s(12.0)).font(uifont::medium()).color(t.muted_foreground), space::horizontal(), print(t, format!("{} session{}", used.sessions, if used.sessions == 1 { "" } else { "s" }))].align_y(Alignment::Center),
            fact(t, "Tokens", fmt_tokens(used.tokens)),
            fact(t, "Cached", fmt_tokens(used.cached)),
            fact(t, "Cost", fmt_cost(used.cost)),
        ]
        .spacing(4);
        for (model, steps, tokens) in used.models.iter().take(4) {
            let figure = print(t, format!("{} · {steps} steps", fmt_tokens(*tokens))).wrapping(Wrapping::None);
            list = list.push(row![fit(model.as_str(), t.s(11.0)).color(t.muted_foreground).width(Length::Fill), figure].spacing(12).align_y(Alignment::Center));
        }
        list.into()
    }

    /// "This thread": its totals, and a bar for each of its latest runs, as high as the tokens it
    /// took and lit where it used tools. Nothing before the first run.
    fn thread_usage<'a>(&self, t: Tokens, thread: &Thread) -> Option<El<'a>> {
        let all = polaris_core::thread_usage::turns(thread, &self.store.state.usage_log);
        let told = all.iter().filter(|r| r.told).count();
        let latest = &all[all.len().saturating_sub(RUNS)..];
        let peak = latest.iter().map(|r| r.input + r.output).max().filter(|_| !all.is_empty())?;
        let mut section = column![row![text("This thread").size(t.s(12.0)).font(uifont::medium()).color(t.muted_foreground), space::horizontal(), print(t, runs(all.len()))].align_y(Alignment::Center)].spacing(8);
        if peak > 0 {
            let bars = latest.iter().map(|r| -> El<'a> {
                let share = ((r.input + r.output) as f32 / peak as f32).max(0.08);
                let ink = if r.tools > 0 { fade(t.primary, 0.7) } else { fade(t.muted_foreground, 0.4) };
                container(space()).width(Length::Fill).height(t.s(24.0) * share).style(move |_| surface(ink, Color::TRANSPARENT, 2.0)).into()
            });
            section = section.push(Row::with_children(bars).spacing(2).height(t.s(24.0)).align_y(Alignment::End));
        }
        let sum = |of: fn(&polaris_core::thread_usage::Turn) -> u64| all.iter().map(of).sum::<u64>();
        let used = if told == 0 { "Not reported".to_owned() } else { format!("{} / {}", tokens(sum(|r| r.input)), tokens(sum(|r| r.output))) };
        section = section.push(column![fact(t, "Tokens in / out", used), fact(t, "Tool calls", sum(|r| r.tools as u64).to_string())].spacing(4));
        if told > 0 && told < all.len() {
            section = section.push(print(t, format!("{} of {} did not report tokens.", all.len() - told, runs(all.len()))));
        }
        let rule = container(space()).width(Length::Fill).height(1).style(move |_| container::Style { background: Some(Background::Color(crate::theme::edge(t.popover, fade(t.border, 0.6)))), ..Default::default() });
        Some(column![space().height(2), rule, section].spacing(8).into())
    }

    /// The card of the context window's meter.
    pub(crate) fn context_card<'a>(&'a self, t: Tokens, thread: &'a Thread) -> El<'a> {
        let context = thread.context.unwrap_or(ContextUse { used: 0, window: None, at: 0 });
        let figure = match (context.share(), context.window) {
            (Some(share), Some(window)) => format!("{} · {}/{}", percent(share), tokens(context.used), tokens(window)),
            _ => tokens(context.used),
        };
        let mut card = column![card_head(t, "Context Window", print(t, figure).wrapping(Wrapping::None))].spacing(8);
        if let Some(share) = context.share() {
            let ink = if share > 0.9 { t.error } else { fade(t.muted_foreground, 0.72) };
            let filled = ((share * 1000.0).round() as u16).clamp(1, 1000);
            let mut bar = row![container(space()).width(Length::FillPortion(filled)).height(6).style(move |_| surface(ink, Color::TRANSPARENT, 3.0))];
            if filled < 1000 {
                bar = bar.push(space().width(Length::FillPortion(1000 - filled)));
            }
            card = card.push(container(bar).width(Length::Fill).style(move |_| surface(fade(t.muted, 0.6), Color::TRANSPARENT, 3.0)));
        }
        let model = self.settings().model_label(thread.provider, thread.model.as_deref());
        card = card.push(container(print(t, format!("Context for {model} compacts automatically when needed.")).font(uifont::medium())).padding(iced::Padding { top: 4.0, ..iced::Padding::ZERO }));
        // Where the usage meter is, the thread's own usage is on its card.
        if !self.settings().usage_meter || self.limits(thread).is_none() {
            card = card.push(self.thread_usage(t, thread));
        }
        if compaction::offered(thread.provider) {
            let off = self.compact_off(thread);
            card = card.push(ui::btn("Compact context").icon("minimize-2").small().width(Length::Fill).on_maybe(off.is_none().then_some(Msg::Meter(MeterMsg::Compact))).el(t));
            if let Some(why) = off {
                card = card.push(print(t, why));
            }
        }
        card.into()
    }

    // -------------------------------------------------------------- What they do

    pub(crate) fn meter_update(&mut self, msg: MeterMsg) -> Task<Msg> {
        let wait = |then: MeterMsg| Task::perform(tokio::time::sleep(REST), move |()| Msg::Meter(then));
        match msg {
            MeterMsg::Over(kind) => {
                self.meter_moves += 1;
                if self.popup.as_ref().is_none_or(|p| p.hover && p.kind != kind) {
                    return wait(MeterMsg::Rested(kind, self.meter_moves));
                }
            }
            MeterMsg::Away(kind) => {
                self.meter_moves += 1;
                if self.popup.as_ref().is_some_and(|p| p.hover && p.kind == kind) {
                    return wait(MeterMsg::Gone(self.meter_moves));
                }
            }
            MeterMsg::Rested(kind, move_) => {
                // Not over a menu, a list or a dialog that opened meanwhile.
                let free = !self.popup_held() && !self.modal_open() && self.mention.is_none() && self.stash_menu.is_none();
                if move_ == self.meter_moves && free && self.page == Page::Chat {
                    return self.open_meter(kind, true);
                }
            }
            MeterMsg::Gone(move_) => {
                if move_ == self.meter_moves && self.popup.as_ref().is_some_and(|p| p.hover) {
                    self.popup = None;
                }
            }
            MeterMsg::Press(kind) => {
                self.meter_moves += 1;
                match &mut self.popup {
                    Some(p) if p.kind == kind && p.hover => p.hover = false,
                    Some(p) if p.kind == kind => self.popup = None,
                    _ => return self.open_meter(kind, false),
                }
            }
            MeterMsg::Compact => {
                let Some(id) = self.active_thread.clone() else { return Task::none() };
                self.popup = None;
                if self.thread(&id).is_some_and(|thread| self.compact_off(thread).is_none()) {
                    return self.start_turn(id, compaction::COMMAND.to_owned(), vec![]);
                }
            }
            MeterMsg::KeepHistory => {
                if let Some((id, context)) = self.active_thread.as_deref().and_then(|id| self.thread(id)).and_then(|t| Some((t.id.clone(), t.context?))) {
                    self.full_history.insert(id, context.at);
                }
            }
        }
        Task::none()
    }

    /// Opens a meter's card, and has the limits on it read again when they are old.
    pub(crate) fn open_meter(&mut self, kind: PopupKind, hover: bool) -> Task<Msg> {
        self.popup = Some(Popup { kind, hover });
        self.model_menu = None;
        let Some(provider) = self.active_thread.as_deref().and_then(|id| self.thread(id)).map(|t| t.provider).filter(|_| kind == PopupKind::Usage) else { return Task::none() };
        let (now, stale) = (now_secs(), if hover { STALE_HOVERED } else { STALE });
        match provider {
            ProviderKind::Claude if self.usage.as_ref().is_none_or(|u| now.saturating_sub(u.fetched_at) > stale) => self.fetch_usage(),
            ProviderKind::Claude => Task::none(),
            _ if now.saturating_sub(self.quota_at) > stale => self.fetch_quota(false),
            _ => Task::none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(label: &str, used: f32) -> Window {
        Window { label: label.into(), used, resets_at: None, minutes: None }
    }

    #[test]
    fn figures_read_as_in_the_electron_app() {
        assert_eq!([950, 1_000, 9_460, 24_400, 200_000, 1_000_000, 1_250_000].map(tokens), ["950", "1k", "9.5k", "24k", "200k", "1m", "1.3m"]);
        assert_eq!([0.0, 0.05, 0.0312, 0.1249, 0.125, 0.997].map(percent), ["0%", "5%", "3.1%", "12%", "13%", "100%"]);
        assert_eq!([runs(1), runs(3)], ["1 run", "3 runs"]);
    }

    #[test]
    fn a_reset_names_its_day_unless_it_is_today() {
        // 5 December 2026, 5:50 PM in UTC.
        let now = 1_796_493_000;
        assert_eq!(upcoming(now + 3600, now, 0), "6:50 PM");
        assert_eq!(upcoming(now + 12 * 3600, now, 0), "tomorrow at 5:50 AM");
        assert_eq!(upcoming(now + 5 * 86_400, now, 0), "12/10 5:50 PM");
        assert_eq!(upcoming(now + 3600, now, 6 * 3600), "tomorrow at 12:50 AM", "by the user's clock");
    }

    #[test]
    fn the_least_that_is_left_counts() {
        let (a, b, c) = (window("Session", 12.0), window("Weekly", 81.0), window("Weekly · Fable", 40.0));
        assert_eq!(tightest(&[&a, &b, &c]).map(|w| w.label.as_str()), Some("Weekly"));
        assert!(low(b.left(), 20) && !low(c.left(), 20) && low(20, 20) && !low(21, 20));
        assert!(!low(0, 0) && !low(20, 10), "the line is the user's, and there may be none");
        assert!(tightest(&[]).is_none());
    }

    #[test]
    fn rings_turn_to_a_new_value() {
        let (start, mut st) = (Instant::now(), Turning::default());
        let at = |ms: u64| start + Duration::from_millis(ms);
        assert!(!st.step(vec![0.5, 1.0], start), "the first value is there at once");
        assert_eq!(st.shares(start), [0.5, 1.0]);
        assert!(st.step(vec![0.25, 1.0], at(0)));
        let half = st.shares(at(200))[0];
        assert!(half < 0.5 && half > 0.25, "{half} on the way");
        assert!(st.step(vec![0.25, 1.0], at(499)) && !st.step(vec![0.25, 1.0], at(500)));
        assert_eq!(st.shares(at(500)), [0.25, 1.0]);
        // Another agent with one limit: no ring to turn from.
        assert!(!st.step(vec![0.9], at(600)));
        assert_eq!(st.shares(at(600)), [0.9]);
    }

    #[test]
    fn an_arc_runs_clockwise_from_the_top() {
        assert_eq!(arc(20.0, 6.0, 0.25), r#"<path d="M10 4A6 6 0 0 1 16.000 10.000"/>"#);
        assert!(arc(20.0, 6.0, 0.75).contains(" 0 1 1 4.000 10.000"), "the long way round");
        assert!(arc(20.0, 6.0, 1.0).starts_with("<circle"));
    }
}
