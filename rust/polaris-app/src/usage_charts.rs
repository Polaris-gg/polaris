//! The Usage page's two drawings, ported from the Electron app: each agent's trend over the
//! chosen range (`apps/web/src/components/usage/UsageProviderChart.tsx`) and the year of days
//! (`UsageActivityHeatmap.tsx`, `usageHeatmap.ts`). Days and hours are counted in UTC, as
//! everywhere in this app.

use crate::activity::day_label;
use crate::app::Msg;
use crate::theme::Tokens;
use iced::alignment::{Horizontal, Vertical};
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme, mouse};
use polaris_core::calendar::{MONTHS, civil};
use polaris_core::discord::{fmt_cost, fmt_tokens};
use polaris_core::model::{ProviderKind, UsageRecord};

/// How a range is cut up: hours for "Past 24h", else days. (seconds in a piece, pieces)
pub fn buckets(days: u32) -> (u64, usize) {
    if days <= 1 { (3_600, 24) } else { (86_400, days as usize) }
}

/// Where a range starts: whole hours or days, the last one holding `now`.
pub fn window_start(now: u64, days: u32) -> u64 {
    let (size, n) = buckets(days);
    (now / size + 1).saturating_sub(n as u64) * size
}

/// What each agent cost (or used) in every piece of the range, oldest first. Agents with
/// nothing are left out; the heaviest comes first, so the lighter ones are drawn over it.
pub fn series(log: &[UsageRecord], now: u64, days: u32, cost: bool) -> Vec<(ProviderKind, Vec<f64>)> {
    let (size, n) = buckets(days);
    let first = (now / size + 1).saturating_sub(n as u64);
    let mut out: Vec<(ProviderKind, Vec<f64>)> = vec![];
    for r in log {
        let Some(i) = (r.at / size).checked_sub(first).map(|i| i as usize).filter(|i| *i < n) else { continue };
        let value = if cost { r.cost_usd } else { (r.input_tokens + r.output_tokens) as f64 };
        match out.iter_mut().find(|s| s.0 == r.provider) {
            Some(s) => s.1[i] += value,
            None => {
                let mut values = vec![0.0; n];
                values[i] = value;
                out.push((r.provider, values));
            }
        }
    }
    let sum = |s: &(ProviderKind, Vec<f64>)| s.1.iter().sum::<f64>();
    out.sort_by(|a, b| sum(b).total_cmp(&sum(a)));
    out
}

/// "Dec 5" for a day of a range, "Dec 5, 9 PM" for an hour.
pub fn piece_label(days: u32, piece: u64) -> String {
    if days > 1 {
        return day_label(piece);
    }
    let hour = match piece % 24 {
        0 => "12 AM".to_owned(),
        h @ 1..=11 => format!("{h} AM"),
        12 => "12 PM".to_owned(),
        h => format!("{} PM", h - 12),
    };
    format!("{}, {hour}", day_label(piece / 24))
}

/// A scale whose top is a readable 1, 2 or 5 × 10ⁿ step at or above the peak, with its lines.
/// The top is rounded up: stopping at the last step under the peak would cut the tallest day.
pub fn nice_scale(peak: f64, count: usize) -> (f64, Vec<f64>) {
    if peak <= 0.0 {
        return (0.0, vec![0.0]);
    }
    let raw = peak / count.max(1) as f64;
    let magnitude = 10f64.powf(raw.log10().floor());
    let normalized = raw / magnitude;
    let step = magnitude
        * if normalized > 5.0 {
            10.0
        } else if normalized > 2.0 {
            5.0
        } else if normalized > 1.0 {
            2.0
        } else {
            1.0
        };
    let max = (peak / step).ceil() * step;
    let mut ticks = vec![];
    let mut value = 0.0;
    while value <= max + step * 1e-6 {
        ticks.push(value);
        value += step;
    }
    (max, ticks)
}

/// Shape-keeping tangents for a curve through equally spaced heights: it cannot overshoot a spike.
fn tangents(ys: &[f32], dx: f32) -> Vec<f32> {
    let n = ys.len();
    if n < 2 || dx == 0.0 {
        return vec![0.0; n];
    }
    let slopes: Vec<f32> = ys.windows(2).map(|w| (w[1] - w[0]) / dx).collect();
    let mut m = vec![0.0; n];
    m[0] = slopes[0];
    m[n - 1] = slopes[n - 2];
    for i in 1..n - 1 {
        let (before, after) = (slopes[i - 1], slopes[i]);
        m[i] = if before * after <= 0.0 { 0.0 } else { (before + after) / 2.0 };
    }
    for i in 0..n - 1 {
        let slope = slopes[i];
        if slope == 0.0 {
            (m[i], m[i + 1]) = (0.0, 0.0);
            continue;
        }
        let (a, b) = (m[i] / slope, m[i + 1] / slope);
        let size = a * a + b * b;
        if size > 9.0 {
            let k = 3.0 / size.sqrt();
            (m[i], m[i + 1]) = (k * a * slope, k * b * slope);
        }
    }
    m
}

fn words(content: String, at: Point, size: f32, color: Color, x: Horizontal, y: Vertical) -> Text {
    Text { content, position: at, color, size: size.into(), font: crate::uifont::current(), align_x: x.into(), align_y: y, ..Text::default() }
}

/// Every agent's line over the range, each measured from zero, on a scale with four steps.
pub struct Trend {
    /// An agent's color and what it cost or used in each piece, the heaviest agent first.
    pub series: Vec<(Color, Vec<f64>)>,
    /// What stands under the plot: its first, middle and last piece.
    pub marks: [String; 3],
    pub cost: bool,
    pub t: Tokens,
}

impl Trend {
    const PLOT: f32 = 224.0;
    /// 56 px of figures and 8 px to the plot.
    const AXIS: f32 = 64.0;
    pub const HEIGHT: f32 = Self::PLOT + 20.0;
}

impl canvas::Program<Msg> for Trend {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let t = self.t;
        let mut f = Frame::new(renderer, bounds.size());
        let (left, w, h) = (Self::AXIS, (bounds.width - Self::AXIS).max(1.0), Self::PLOT);
        // The scale tops out at the largest single agent and piece, not at their sum: every
        // line starts at zero, so a summed peak would leave the plot half empty.
        let peak = self.series.iter().flat_map(|s| s.1.iter().copied()).fold(0.0, f64::max);
        let (max, ticks) = nice_scale(peak, 4);
        // Room over the top line, so a stroke at the peak is not cut (8 of the web's 260 units).
        let top = h * 8.0 / 260.0;
        let y_of = |v: f64| if max <= 0.0 { h } else { h - (v / max) as f32 * (h - top) };
        let small = t.s(10.0);
        for tick in &ticks {
            let y = y_of(*tick);
            f.stroke(&Path::line(Point::new(left, y), Point::new(left + w, y)), Stroke::default().with_width(1.0).with_color(t.border));
            let figure = if *tick == 0.0 {
                "0".to_owned()
            } else if self.cost {
                fmt_cost(*tick)
            } else {
                fmt_tokens(*tick as u64)
            };
            f.fill_text(words(figure, Point::new(left - 8.0, y), small, t.muted_foreground, Horizontal::Right, Vertical::Center));
        }
        for (color, values) in &self.series {
            let n = values.len();
            if n < 2 {
                continue;
            }
            let dx = w / (n - 1) as f32;
            let ys: Vec<f32> = values.iter().map(|v| y_of(*v)).collect();
            let m = tangents(&ys, dx);
            let line = |b: &mut canvas::path::Builder| {
                b.move_to(Point::new(left, ys[0]));
                for i in 0..n - 1 {
                    let (x0, x1) = (left + i as f32 * dx, left + (i + 1) as f32 * dx);
                    b.bezier_curve_to(Point::new(x0 + dx / 3.0, ys[i] + m[i] * dx / 3.0), Point::new(x1 - dx / 3.0, ys[i + 1] - m[i + 1] * dx / 3.0), Point::new(x1, ys[i + 1]));
                }
            };
            let area = Path::new(|b| {
                line(b);
                b.line_to(Point::new(left + w, h));
                b.line_to(Point::new(left, h));
                b.close();
            });
            f.fill(&area, Color { a: 0.12, ..*color });
            f.stroke(&Path::new(|b| line(b)), Stroke::default().with_width(2.0).with_color(*color));
        }
        let under = h + 6.0;
        let mark = |s: &str, x: f32, align: Horizontal| words(s.to_uppercase(), Point::new(x, under), small, t.muted_foreground, align, Vertical::Top);
        f.fill_text(mark(&self.marks[0], left, Horizontal::Left));
        f.fill_text(mark(&self.marks[1], left + w / 2.0, Horizontal::Center));
        f.fill_text(mark(&self.marks[2], left + w, Horizontal::Right));
        vec![f.into_geometry()]
    }
}

/// How strongly each day is filled, 0 (nothing) to 4: by its rank among the days with any use,
/// days of the same value sharing one.
pub fn levels(values: &[f64]) -> Vec<u8> {
    let mut used: Vec<f64> = values.iter().copied().filter(|v| *v > 0.0).collect();
    used.sort_by(f64::total_cmp);
    let count = used.len() as f64;
    values
        .iter()
        .map(|v| {
            if *v <= 0.0 {
                return 0;
            }
            let (start, end) = (used.partition_point(|u| *u < *v), used.partition_point(|u| *u <= *v));
            let rank = (start + end) as f64 / 2.0 / count;
            1 + ((rank * 4.0).floor() as u8).min(3)
        })
        .collect()
}

/// A run of days summed up.
#[derive(Debug, PartialEq)]
pub struct Year {
    pub total: f64,
    /// Days with any use.
    pub active: usize,
    /// The longest run of such days, and the one still going. A quiet today does not end it.
    pub longest: usize,
    pub current: usize,
    /// Which day saw the most.
    pub busiest: Option<usize>,
}

pub fn year(values: &[f64]) -> Year {
    let (mut longest, mut run) = (0, 0);
    for v in values {
        run = if *v > 0.0 { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let end = values.len() - usize::from(values.last().is_some_and(|v| *v <= 0.0));
    let current = values[..end].iter().rev().take_while(|v| **v > 0.0).count();
    let mut busiest: Option<usize> = None;
    for (i, v) in values.iter().enumerate() {
        if *v > 0.0 && busiest.is_none_or(|b| *v > values[b]) {
            busiest = Some(i);
        }
    }
    Year { total: values.iter().sum(), active: values.iter().filter(|v| **v > 0.0).count(), longest, current, busiest }
}

/// This month's cost so far and where it lands at this pace, from the cost of each day up to
/// `today`. Nothing in the month's first two days, or while the month is free.
pub fn month_pace(costs: &[f64], today: u64) -> Option<(f64, f64)> {
    let (year, month, day) = civil(today);
    let so_far: f64 = costs.iter().rev().take(day as usize).sum();
    if day < 3 || so_far <= 0.0 {
        return None;
    }
    let length = match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    Some((so_far, so_far / f64::from(day) * f64::from(length)))
}

const GUTTER: f32 = 28.0;
const GAP: f32 = 3.0;
const MONTHS_ROW: f32 = 16.0;
const FOOT: f32 = 20.0;
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// Where a run of `n` days ending `today` goes in `width`: the empty squares before its first
/// day (weeks begin on Sunday), the weeks, and a square's side.
fn grid(n: usize, today: u64, width: f32) -> (usize, usize, f32) {
    let first = (today + 1).saturating_sub(n as u64);
    // The epoch began on a Thursday.
    let lead = ((first + 4) % 7) as usize;
    let weeks = (lead + n).div_ceil(7).max(1);
    (lead, weeks, ((width - GUTTER - GAP * weeks as f32) / weeks as f32).max(2.0))
}

/// How tall [`Heat`] is at a width: the months, seven rows of squares, and the line under them.
pub fn heat_height(n: usize, today: u64, width: f32) -> f32 {
    let (_, _, cell) = grid(n, today, width);
    MONTHS_ROW + GAP + 7.0 * cell + 6.0 * GAP + 12.0 + FOOT
}

/// A year of days as squares, a week to a column, with what the day under the pointer saw.
pub struct Heat {
    /// The cost and tokens of each day, the last one being today.
    pub days: Vec<(f64, u64)>,
    pub today: u64,
    pub cost: bool,
    pub t: Tokens,
}

impl Heat {
    fn value(&self, d: &(f64, u64)) -> f64 {
        if self.cost { d.0 } else { d.1 as f64 }
    }

    fn day_at(&self, p: Point, width: f32) -> Option<usize> {
        let (lead, _, cell) = grid(self.days.len(), self.today, width);
        let (x, y) = (p.x - GUTTER - GAP, p.y - MONTHS_ROW - GAP);
        if x < 0.0 || y < 0.0 {
            return None;
        }
        let (week, weekday) = ((x / (cell + GAP)) as usize, (y / (cell + GAP)) as usize);
        (weekday < 7).then(|| (week * 7 + weekday).checked_sub(lead)).flatten().filter(|i| *i < self.days.len())
    }
}

impl canvas::Program<Msg> for Heat {
    /// The day under the pointer.
    type State = Option<usize>;

    fn update(&self, hover: &mut Option<usize>, event: &iced::Event, bounds: Rectangle, cursor: mouse::Cursor) -> Option<canvas::Action<Msg>> {
        if !matches!(event, iced::Event::Mouse(_)) {
            return None;
        }
        let over = cursor.position_in(bounds).and_then(|p| self.day_at(p, bounds.width));
        if *hover == over {
            return None;
        }
        *hover = over;
        Some(canvas::Action::request_redraw())
    }

    fn draw(&self, hover: &Option<usize>, renderer: &Renderer, _: &Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let t = self.t;
        let mut f = Frame::new(renderer, bounds.size());
        let n = self.days.len();
        let (lead, weeks, cell) = grid(n, self.today, bounds.width);
        let first = (self.today + 1).saturating_sub(n as u64);
        let small = t.s(11.0);
        let x_of = |week: usize| GUTTER + GAP + week as f32 * (cell + GAP);
        let y_of = |weekday: usize| MONTHS_ROW + GAP + weekday as f32 * (cell + GAP);

        // A month is named over the week its first day here falls in. A first name crowded by
        // the second, or a last one too close to the edge to fit, is left out.
        let mut months: Vec<(usize, u32)> = vec![];
        for week in 0..weeks {
            let day = first + (week * 7).saturating_sub(lead) as u64;
            let month = civil(day).1;
            if months.last().is_none_or(|m| m.1 != month) {
                months.push((week, month));
            }
        }
        if months.len() > 1 && months[1].0 - months[0].0 < 2 {
            months.remove(0);
        }
        if months.last().is_some_and(|m| m.0 + 3 > weeks) {
            months.pop();
        }
        for (week, month) in months {
            f.fill_text(words(MONTHS[(month - 1) as usize].to_owned(), Point::new(x_of(week), 0.0), small, t.muted_foreground, Horizontal::Left, Vertical::Top));
        }
        for weekday in [1, 3, 5] {
            f.fill_text(words(WEEKDAYS[weekday].to_owned(), Point::new(0.0, y_of(weekday) + cell / 2.0), small, t.muted_foreground, Horizontal::Left, Vertical::Center));
        }

        let fill = |level: u8| match level {
            0 => Color { a: t.muted.a * 0.7, ..t.muted },
            1 => Color { a: 0.25, ..t.primary },
            2 => Color { a: 0.45, ..t.primary },
            3 => Color { a: 0.7, ..t.primary },
            _ => t.primary,
        };
        let values: Vec<f64> = self.days.iter().map(|d| self.value(d)).collect();
        for (i, level) in levels(&values).into_iter().enumerate() {
            let slot = lead + i;
            let at = Point::new(x_of(slot / 7), y_of(slot % 7));
            let square = Path::rounded_rectangle(at, Size::new(cell, cell), 2.0.into());
            f.fill(&square, fill(level));
            if *hover == Some(i) {
                f.stroke(&square, Stroke::default().with_width(1.0).with_color(Color { a: 0.6, ..t.foreground }));
            }
        }

        // Under the squares: the day under the pointer or the whole run, and what the shades mean.
        let foot = y_of(7) - GAP + 12.0 + FOOT / 2.0;
        let show = |d: &(f64, u64)| if self.cost { fmt_cost(d.0) } else { format!("{} tokens", fmt_tokens(d.1)) };
        let line = match hover.and_then(|i| self.days.get(i).map(|d| (i, d))) {
            Some((i, d)) => {
                let day = first + i as u64;
                let name = format!("{}, {}", WEEKDAYS[((day + 4) % 7) as usize], day_label(day));
                if d.0 <= 0.0 && d.1 == 0 { format!("{name}: no usage") } else { format!("{name}: {}, {} tokens", fmt_cost(d.0), fmt_tokens(d.1)) }
            }
            None => format!("{} over {n} days", show(&self.days.iter().fold((0.0, 0), |sum, d| (sum.0 + d.0, sum.1 + d.1)))),
        };
        f.fill_text(words(line, Point::new(0.0, foot), t.s(12.0), t.muted_foreground, Horizontal::Left, Vertical::Center));
        let right = bounds.width;
        f.fill_text(words("More".to_owned(), Point::new(right, foot), small, t.muted_foreground, Horizontal::Right, Vertical::Center));
        // The word's width is not known here; this is close enough for the squares before it.
        let mut x = right - small * 2.5 - 4.0;
        for level in (0..=4).rev() {
            x -= 10.0;
            f.fill(&Path::rounded_rectangle(Point::new(x, foot - 5.0), Size::new(10.0, 10.0), 2.0.into()), fill(level));
            x -= 4.0;
        }
        f.fill_text(words("Less".to_owned(), Point::new(x, foot), small, t.muted_foreground, Horizontal::Right, Vertical::Center));
        vec![f.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(at: u64, provider: ProviderKind, cost: f64) -> UsageRecord {
        UsageRecord { at, project_id: "p".into(), provider, model: "m".into(), cost_usd: cost, input_tokens: 10, output_tokens: 5, thread: None }
    }

    #[test]
    fn a_scale_ends_on_a_round_step_above_the_peak() {
        let (max, ticks) = nice_scale(0.24, 4);
        assert!((max - 0.3).abs() < 1e-9);
        assert_eq!(ticks.len(), 4);
        assert_eq!(nice_scale(0.0, 4), (0.0, vec![0.0]));
        assert_eq!(nice_scale(950.0, 4).0, 1000.0);
        assert_eq!(nice_scale(4.0, 4).1, vec![0.0, 1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn a_range_is_cut_into_hours_or_days_per_agent() {
        let now = 100 * 86_400 + 5 * 3_600 + 10;
        assert_eq!(window_start(now, 30), 71 * 86_400);
        assert_eq!(window_start(now, 1), 100 * 86_400 - 18 * 3_600);
        let log = [rec(now, ProviderKind::Codex, 1.0), rec(now - 86_400, ProviderKind::Claude, 2.0), rec(now, ProviderKind::Claude, 0.5), rec(now - 40 * 86_400, ProviderKind::Claude, 9.0)];
        let by_day = series(&log, now, 30, true);
        // The heavier agent comes first; the record older than the range is left out.
        assert_eq!(by_day.iter().map(|s| s.0).collect::<Vec<_>>(), [ProviderKind::Claude, ProviderKind::Codex]);
        assert_eq!((by_day[0].1.len(), by_day[0].1[28], by_day[0].1[29], by_day[1].1[29]), (30, 2.0, 0.5, 1.0));
        let by_hour = series(&log, now, 1, false);
        assert_eq!((by_hour[0].1.len(), by_hour[0].1[23], by_hour.len()), (24, 15.0, 2));
        assert_eq!(piece_label(30, 20_792), "Dec 5");
        assert_eq!(piece_label(1, 20_792 * 24 + 21), "Dec 5, 9 PM");
        assert_eq!(piece_label(1, 20_792 * 24), "Dec 5, 12 AM");
    }

    #[test]
    fn a_curve_does_not_overshoot_a_spike() {
        // Flat, a spike, flat again: the tangents at the flat ends and at the top are level.
        assert_eq!(tangents(&[0.0, 0.0, 10.0, 0.0, 0.0], 1.0), vec![0.0; 5]);
        // A steady climb keeps its slope.
        assert_eq!(tangents(&[0.0, 2.0, 4.0], 1.0), vec![2.0; 3]);
    }

    #[test]
    fn days_are_shaded_by_rank_and_summed_up() {
        assert_eq!(levels(&[0.0, 1.0, 2.0, 3.0, 4.0]), [0, 1, 2, 3, 4]);
        // Equal days share a shade; a lone day sits in the middle.
        assert_eq!(levels(&[5.0, 5.0, 0.0]), [3, 3, 0]);
        let y = year(&[1.0, 2.0, 0.0, 3.0, 9.0, 4.0, 0.0]);
        // Today is quiet so far: the streak of three still counts.
        assert_eq!(y, Year { total: 19.0, active: 5, longest: 3, current: 3, busiest: Some(4) });
        assert_eq!(year(&[1.0, 0.0, 0.0]).current, 0);
        assert_eq!(year(&[]), Year { total: 0.0, active: 0, longest: 0, current: 0, busiest: None });
    }

    #[test]
    fn a_month_is_projected_from_its_days_so_far() {
        // Day 20_792 is December 5, 2026: five days of the month are counted, of 31.
        let costs = [9.0, 1.0, 1.0, 1.0, 1.0, 1.0];
        let (so_far, pace) = month_pace(&costs, 20_792).unwrap();
        assert_eq!(so_far, 5.0);
        assert!((pace - 31.0).abs() < 1e-9);
        // Too early in the month to say, and a free month has no pace.
        assert_eq!(month_pace(&costs, 20_792 - 3), None);
        assert_eq!(month_pace(&[0.0; 10], 20_792), None);
    }

    #[test]
    fn a_year_of_squares_starts_in_its_weekday_row() {
        // December 26, 2026 is a Saturday, and so was the day 364 days before it.
        let today = 20_792 + 21;
        let (lead, weeks, cell) = grid(365, today, 976.0);
        assert_eq!((lead, weeks), (6, 53));
        assert!((cell - (976.0 - 28.0 - 3.0 * 53.0) / 53.0).abs() < 1e-4);
        assert!(heat_height(365, today, 976.0) > 7.0 * cell);
    }
}
