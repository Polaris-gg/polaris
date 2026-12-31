//! Small custom widgets that make the UI move without rebuilding it every
//! frame. Each one keeps its own clock in the widget tree and asks for redraws
//! only while it is animating:
//!
//! - `SmoothScroll`: wheel scrolling that glides like Chromium's (a short,
//!   fixed-length ease per notch, so it never lags behind), touchpads 1:1, a
//!   draggable fading scrollbar, and stick-to-bottom for the chat.
//! - `Hover`: hover and "selected" backgrounds that fade in and out; a menu's rows light at once.
//! - `Keys`: the arrow keys and Enter in a menu.
//! - `Reveal`: pages and new messages rise and fade in; popovers and dialogs grow from 98 %
//!   as the Electron app's do.
//! - `Grow`: a section that unfolds to its height (the "Worked for" groups).
//! - `Switch`: a toggle whose knob slides.
//! - `Shimmer`: the sweep over the mascot's "Working" / "Thinking".
//! - `Sweep`: the band of light over a running turn's step or its "Thinking" row.

use iced::advanced::input_method::InputMethod;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay};
use iced::widget::Id;
use iced::{Border, Color, Element, Event, Length, Point, Rectangle, Size, Vector, keyboard, mouse};
use std::collections::HashMap;
use std::time::{Duration, Instant};

mod busy;
mod hover;
mod menu;
mod probe;
mod reveal;
mod scroll;
mod switch;

pub use busy::*;
pub use hover::*;
pub use menu::*;
pub use probe::*;
pub use reveal::*;
pub use scroll::*;
pub use switch::*;

pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// CSS `cubic-bezier(0.4, 0, 0.2, 1)`: the curve the Electron app's popovers and dialogs move on
/// (Tailwind's default one, and its `ease-in-out`).
pub fn ease_css(t: f32) -> f32 {
    bezier(0.4, 0.0, 0.2, 1.0, t)
}

/// CSS `ease-in-out`, `cubic-bezier(0.42, 0, 0.58, 1)`, as script animations name it (Tailwind's
/// class of that name is [`ease_css`]).
pub fn ease_in_out_css(t: f32) -> f32 {
    bezier(0.42, 0.0, 0.58, 1.0, t)
}

/// CSS `ease-out`, `cubic-bezier(0, 0, 0.58, 1)`: slower to settle than [`ease_out`].
pub fn ease_out_css(t: f32) -> f32 {
    bezier(0.0, 0.0, 0.58, 1.0, t)
}

/// CSS `cubic-bezier(x1, y1, x2, y2)` at `t` of its time.
fn bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    // The ends are exact: a pop-up starts at its starting size and ends at its own.
    if x <= 0.0 || x >= 1.0 {
        return x;
    }
    let along = |a: f32, b: f32, s: f32| {
        let u = 1.0 - s;
        3.0 * u * u * s * a + 3.0 * u * s * s * b + s * s * s
    };
    // The curve's own parameter where it is `x` far along: it only rises, so halving finds it.
    let (mut low, mut high) = (0.0f32, 1.0f32);
    for _ in 0..20 {
        let mid = (low + high) / 2.0;
        if along(x1, x2, mid) < x { low = mid } else { high = mid }
    }
    along(y1, y2, (low + high) / 2.0)
}

fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 }
}

fn is_redraw(event: &Event) -> bool {
    matches!(event, Event::Window(iced::window::Event::RedrawRequested(_)))
}

/// A value easing towards a target over a fixed time.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tween {
    from: f32,
    to: f32,
    start: Instant,
    dur: f32,
}

impl Tween {
    pub(crate) fn at_rest(v: f32) -> Self {
        Self { from: v, to: v, start: Instant::now() - Duration::from_secs(5), dur: 0.15 }
    }
    pub(crate) fn value(&self) -> f32 {
        let p = self.start.elapsed().as_secs_f32() / self.dur;
        self.from + (self.to - self.from) * ease_out(p)
    }
    pub(crate) fn running(&self) -> bool {
        self.start.elapsed().as_secs_f32() < self.dur
    }
    /// Where it ends.
    pub(crate) fn to(&self) -> f32 {
        self.to
    }
    pub(crate) fn set(&mut self, to: f32, dur: f32) {
        if (to - self.to).abs() < f32::EPSILON {
            return;
        }
        *self = Self { from: self.value(), to, start: Instant::now(), dur };
    }
}

// ------------------------------------------------------------------ SmoothScroll

thread_local! {
    /// Where the lists that keep their place were when they went out of sight, by their keys: how
    /// far they were scrolled, and the last request that was answered.
    static PLACES: std::cell::RefCell<HashMap<u64, (f32, u64)>> = std::cell::RefCell::default();
    /// The chats on screen, by the keys of their lists.
    static TRACKS: std::cell::RefCell<HashMap<u64, Track>> = std::cell::RefCell::default();
}

// ------------------------------------------------------------------------ Hover

impl<'a, M: Clone + 'static, T: 'a, R: iced::advanced::Renderer + 'a> From<Hover<'a, M, T, R>> for Element<'a, M, T, R> {
    fn from(h: Hover<'a, M, T, R>) -> Self {
        Element::new(h)
    }
}

// -------------------------------------------------------------------------- Keys

// ------------------------------------------------------------------------ Reveal

impl<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a> From<Reveal<'a, M, T, R>> for Element<'a, M, T, R> {
    fn from(r: Reveal<'a, M, T, R>) -> Self {
        Element::new(r)
    }
}

// -------------------------------------------------------------------------- Grow

// ------------------------------------------------------------------------ Switch

impl<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a> From<Switch<M>> for Element<'a, M, T, R> {
    fn from(s: Switch<M>) -> Self {
        Element::new(s)
    }
}

// -------------------------------------------------------------------------- Spin

// ------------------------------------------------------------------------- Pulse

// ----------------------------------------------------------------------- Shimmer

// ------------------------------------------------------------------------- Sweep

impl<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a> From<Sweep<'a, M, T, R>> for Element<'a, M, T, R> {
    fn from(s: Sweep<'a, M, T, R>) -> Self {
        Element::new(s)
    }
}

// ------------------------------------------------------------------------- Probe

// -------------------------------------------------------------------------- Scrim

