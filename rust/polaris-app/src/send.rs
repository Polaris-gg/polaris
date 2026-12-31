//! The composer's round button (`ComposerPrimaryActions.tsx`): it sends; while a turn runs it
//! queues what is typed behind that turn or steers the turn with it, or stops it when nothing
//! is typed; it resumes a queue that waits, and saves a queued message that was rewritten.
//!
//! Its size, place, colours, arrow, hover and the light under its lower edge are the Electron
//! app's. Over that it wears a little night sky of its own, drawn by hand: a lit body, a soft
//! glow, a few stars, and two north stars on its rim that twinkle while there is something to
//! send.

use crate::app::Msg;
use crate::theme::Tokens;
use crate::view::El;
use iced::widget::canvas::{self, Path, Stroke, gradient};
use iced::{Color, Point, Rectangle, Size, mouse};
use std::f32::consts::TAU;
use std::time::{Duration, Instant};

/// What the button does when pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Primary {
    Send,
    /// Stop the running turn and send this message as the next one.
    Steer,
    /// Put this message behind the running turn.
    Queue,
    Stop,
    /// Let the queue that waits go on.
    Resume,
    /// Save the queued message that is being rewritten.
    Update,
}

/// What the composer is in when its button is drawn.
#[derive(Clone, Copy, Debug, Default)]
pub struct Scene {
    /// A turn runs in the thread.
    pub running: bool,
    /// Something is typed, quoted or attached.
    pub ready: bool,
    /// A queued message is being rewritten in the composer.
    pub editing: bool,
    /// Messages are queued and wait for "Resume".
    pub held: bool,
    /// Sending while a turn runs queues (the "Follow-up behavior" setting) instead of steering.
    pub queues: bool,
}

/// A running turn with nothing typed can only be stopped; with something typed the message
/// queues behind it or steers it. With no turn and nothing typed, a queue that waits is resumed.
pub fn primary(s: Scene) -> Primary {
    match s {
        Scene { editing: true, .. } => Primary::Update,
        Scene { running: true, ready: false, .. } => Primary::Stop,
        Scene { running: true, queues: true, .. } => Primary::Queue,
        Scene { running: true, .. } => Primary::Steer,
        Scene { ready: false, held: true, .. } => Primary::Resume,
        _ => Primary::Send,
    }
}

/// What Ctrl or ⌘ makes of the button: the other way of sending behind a running turn.
pub fn other(what: Primary) -> Option<Primary> {
    match what {
        Primary::Queue => Some(Primary::Steer),
        Primary::Steer => Some(Primary::Queue),
        _ => None,
    }
}

/// What the composer offers in place of the round button while a plan waits for the user's
/// word (`showPlanFollowUpPrompt` in `ComposerPrimaryActions.tsx`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanAnswer {
    /// Words are typed: they go to the agent, which plans on.
    Refine,
    /// Nothing is typed: the plan is carried out, here or in a thread of its own.
    Implement,
}

/// `typed`: there are words in the composer. `held`: messages are queued and wait for "Resume",
/// which the idle round button is then for.
pub fn plan_answer(typed: bool, held: bool) -> Option<PlanAnswer> {
    match (typed, held) {
        (true, _) => Some(PlanAnswer::Refine),
        (false, false) => Some(PlanAnswer::Implement),
        (false, true) => None,
    }
}

impl Primary {
    /// The tooltip, in the Electron app's words.
    pub fn label(self) -> &'static str {
        match self {
            Primary::Send => "Submit message",
            Primary::Steer => "Steer message",
            Primary::Queue => "Queue message",
            Primary::Stop => "Interrupt",
            Primary::Resume => "Resume thread",
            Primary::Update => "Update queued message",
        }
    }

    /// Pressing does something even with nothing typed.
    pub fn always_on(self) -> bool {
        matches!(self, Primary::Stop | Primary::Resume)
    }
}

/// The button's colour, and its colour under the pointer: the theme's action colour to send
/// (`bg-message-action`), its attention colour, deepened until white reads on it, to steer, and
/// its error colour to stop (`bg-destructive/90`).
pub fn body(t: Tokens, what: Primary) -> (Color, Color) {
    match what {
        Primary::Send | Primary::Queue | Primary::Resume | Primary::Update => (t.primary, t.primary_hover),
        Primary::Stop => (Color { a: 0.9, ..t.error }, t.error),
        Primary::Steer => {
            let (h, s, _) = crate::theme::to_hsl(t.attention);
            (crate::fx::hsl(h, s.min(0.66), 0.46), crate::fx::hsl(h, s.min(0.66), 0.42))
        }
    }
}

/// `c` with its hue turned by `turn` degrees and its lightness moved by `lift`.
fn shade(c: Color, turn: f32, lift: f32) -> Color {
    let (h, s, l) = crate::theme::to_hsl(c);
    Color { a: c.a, ..crate::fx::hsl(h + turn, s, (l + lift).clamp(0.0, 1.0)) }
}

fn mix(a: Color, b: Color, by: f32) -> Color {
    Color { r: a.r + (b.r - a.r) * by, g: a.g + (b.g - a.g) * by, b: a.b + (b.b - a.b) * by, a: a.a + (b.a - a.a) * by }
}

fn faded(c: Color, by: f32) -> Color {
    Color { a: c.a * by, ..c }
}

fn white(a: f32) -> Color {
    Color { a, ..Color::WHITE }
}

/// The button's side in px before the interface scale (`sm:h-8 sm:w-8`), and how far its
/// decoration may reach outside it.
pub const SIDE: f32 = 32.0;
const SPILL: f32 = 10.0;

/// Seconds for the hover to come and go (`duration-150`) and for a press to sink in.
const HOVER: f32 = 0.15;
const PRESS: f32 = 0.08;
/// How often the stars are redrawn while they twinkle.
const TWINKLE: Duration = Duration::from_millis(66);

/// The stars inside the body: `(x, y, radius, brightness, beat)` in a 32 px button's px from its
/// centre, kept clear of the glyph in the middle.
const STARS: [(f32, f32, f32, f32, f32); 6] = [(-8.6, -7.4, 0.8, 0.85, 0.0), (-10.8, 2.6, 0.55, 0.6, 0.37), (-5.4, 10.4, 0.65, 0.7, 0.71), (8.4, 9.2, 0.75, 0.8, 0.19), (11.0, 0.4, 0.5, 0.55, 0.58), (3.6, -11.2, 0.55, 0.65, 0.83)];
/// The north stars on the rim: `(x, y, size, beat)`.
const NORTH: [(f32, f32, f32, f32); 2] = [(11.3, -11.3, 5.4, 0.0), (-13.4, 10.0, 3.0, 0.5)];

/// How a star shows at `secs`: its size (times) and its alpha, on a slow beat of its own.
pub fn twinkle(secs: f32, beat: f32, lively: bool) -> (f32, f32) {
    if !lively {
        return (0.9, 0.7);
    }
    let wave = 0.5 + 0.5 * (TAU * (secs / 1.9 + beat)).sin();
    (0.8 + 0.3 * wave, 0.6 + 0.4 * wave)
}

/// Where the app's own sparkle (`assets/sparkle.svg`) pulls the curve from one tip to the next,
/// with the tip one unit from the middle.
const WAIST: (f32, f32) = (0.052, 0.419);

/// A point of the sparkle's quarter `i` (clockwise from the top), leaning `lean` radians.
fn sparkle_point(i: usize, (x, y): (f32, f32), lean: f32) -> (f32, f32) {
    let (x, y) = match i % 4 {
        0 => (x, y),
        1 => (-y, x),
        2 => (-x, -y),
        _ => (y, -x),
    };
    let (sin, cos) = lean.sin_cos();
    (x * cos - y * sin, x * sin + y * cos)
}

/// The sparkle, `size` from its middle to a tip: four points, the sides curving in.
fn star(at: Point, size: f32, lean: f32) -> Path {
    Path::new(|b| {
        let p = |i: usize, xy: (f32, f32)| {
            let (x, y) = sparkle_point(i, xy, lean);
            Point::new(at.x + size * x, at.y + size * y)
        };
        b.move_to(p(0, (0.0, -1.0)));
        for i in 0..4 {
            b.bezier_curve_to(p(i, (WAIST.0, -WAIST.1)), p(i, (WAIST.1, -WAIST.0)), p(i, (1.0, 0.0)));
        }
        b.close();
    })
}

struct Face {
    what: Primary,
    /// Pressing does something.
    on: bool,
    /// The stars twinkle.
    lively: bool,
    /// On a dark card.
    dark: bool,
    base: Color,
    hover: Color,
    ink: Color,
    /// The north stars' colour.
    gold: Color,
    msg: Msg,
    /// What the button is while Ctrl or ⌘ is held, with its colours.
    other: Option<(Primary, Color, Color)>,
}

#[derive(Default)]
struct Motion {
    down: bool,
    /// Ctrl or ⌘ is held.
    other: bool,
    /// 0..1 towards hovered and towards pressed.
    hover: f32,
    press: f32,
    at: Option<Instant>,
}

impl Face {
    fn over(&self, bounds: Rectangle, cursor: mouse::Cursor) -> bool {
        self.on && cursor.position_in(bounds).is_some_and(|p| (p.x - bounds.width / 2.0).hypot(p.y - bounds.height / 2.0) <= bounds.width / 2.0)
    }
}

impl crate::still::Shape for Face {
    fn look(&self, st: &Motion, _: bool) -> u64 {
        use crate::still::{ink, look_of};
        // The stars take a step at each beat of theirs, however often the window is drawn.
        let step = if self.lively { (crate::beam::beam_secs() / TWINKLE.as_secs_f32()) as u32 } else { 0 };
        let other = self.other.filter(|_| st.other).map(|(what, base, hover)| (what as u8, ink(base), ink(hover)));
        look_of((self.what as u8, self.on, self.lively, self.dark, [self.base, self.hover, self.ink, self.gold].map(ink), other, [st.hover, st.press].map(f32::to_bits), step))
    }

    fn spill(&self, size: Size) -> f32 {
        SPILL * size.width / SIDE
    }
}

/// Moves `value` towards `to` (0 or 1) by `dt` seconds of a change that takes `secs`.
fn approach(value: f32, to: f32, dt: f32, secs: f32) -> f32 {
    let step = dt / secs;
    if value < to { (value + step).min(to) } else { (value - step).max(to) }
}

impl canvas::Program<Msg> for Face {
    type State = Motion;

    fn update(&self, st: &mut Motion, event: &iced::Event, bounds: Rectangle, cursor: mouse::Cursor) -> Option<canvas::Action<Msg>> {
        let over = self.over(bounds, cursor);
        match event {
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if over => {
                st.down = true;
                Some(canvas::Action::request_redraw().and_capture())
            }
            iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if st.down => {
                st.down = false;
                let msg = if st.other && self.other.is_some() { Msg::SendOther } else { self.msg.clone() };
                if over { Some(canvas::Action::publish(msg).and_capture()) } else { Some(canvas::Action::request_redraw()) }
            }
            iced::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(held)) => {
                let other = held.command();
                (std::mem::replace(&mut st.other, other) != other && self.other.is_some()).then(canvas::Action::request_redraw)
            }
            iced::Event::Window(iced::window::Event::RedrawRequested(now)) => {
                let dt = st.at.map_or(0.0, |at| now.saturating_duration_since(at).as_secs_f32()).min(0.1);
                st.at = Some(*now);
                let (hover, press) = (if over { 1.0 } else { 0.0 }, if st.down && over { 1.0 } else { 0.0 });
                st.hover = approach(st.hover, hover, dt, HOVER);
                st.press = approach(st.press, press, dt, PRESS);
                if st.hover != hover || st.press != press {
                    Some(canvas::Action::request_redraw())
                } else if self.lively {
                    Some(canvas::Action::request_redraw_at(*now + TWINKLE))
                } else {
                    None
                }
            }
            iced::Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft) => {
                let want = if over { 1.0 } else { 0.0 };
                (st.hover != want).then(canvas::Action::request_redraw)
            }
            _ => None,
        }
    }

    fn mouse_interaction(&self, _: &Motion, bounds: Rectangle, cursor: mouse::Cursor) -> mouse::Interaction {
        if self.over(bounds, cursor) { mouse::Interaction::Pointer } else { mouse::Interaction::default() }
    }

    fn draw(&self, st: &Motion, renderer: &iced::Renderer, _: &iced::Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<canvas::Geometry> {
        // One unit is a px of a 32 px button. The decoration reaches a little outside the box.
        let unit = bounds.width / SIDE;
        let spill = SPILL * unit;
        let mut f = canvas::Frame::with_bounds(renderer, Rectangle::new(Point::new(-spill, -spill), Size::new(bounds.width + 2.0 * spill, bounds.height + 2.0 * spill)));
        let centre = Point::new(bounds.width / 2.0, bounds.height / 2.0);
        // `hover:scale-105`, and a press sinks in.
        let s = unit * (1.0 + 0.05 * st.hover - 0.08 * st.press);
        let at = |x: f32, y: f32| Point::new(centre.x + x * s, centre.y + y * s);
        // A button that does nothing is at 64 % and casts nothing (`disabled:opacity-64
        // disabled:shadow-none`); a pressed one casts nothing either (`active:shadow-none`).
        let dim = if self.on { 1.0 } else { 0.64 };
        let raised = if self.on { 1.0 - st.press } else { 0.0 };
        // With Ctrl or ⌘ held it shows the other way of sending (`MorphIcon`).
        let (what, own, hot) = match self.other {
            Some(other) if st.other => other,
            _ => (self.what, self.base, self.hover),
        };
        let base = mix(own, hot, st.hover);
        let solid = Color { a: 1.0, ..base };
        let secs = crate::beam::beam_secs();
        let sky = what != Primary::Stop;

        if raised > 0.0 {
            // The glow of something ready to go: the body's own colour, fading out. On a light
            // card a glow is a coloured shadow, so it is kept fainter there.
            if self.lively {
                let glow = (0.05 + 0.03 * st.hover) * raised * if self.dark { 1.0 } else { 0.45 };
                for i in 0..4 {
                    f.fill(&Path::circle(centre, (17.5 + i as f32 * 1.5) * s), faded(solid, glow));
                }
            }
            // `shadow-xs` in the body's colour (`shadow-message-action/24`): 0 1px 2px.
            for (grow, a) in [(1.6, 0.05), (0.8, 0.08), (0.0, 0.11)] {
                f.fill(&Path::circle(at(0.0, 1.0), (16.0 + grow) * s), faded(solid, a * raised));
            }
            // `inset-shadow-control-highlight`, which in the Electron app falls outside the
            // button: a line of light under its lower edge.
            if sky {
                f.fill(&Path::circle(at(0.0, 1.0), 16.0 * s), white(0.16 * raised));
            }
        }
        // The body: lighter at the top left, deeper at the bottom right, and under the stars a
        // little cooler there too.
        let (top, bottom) = if sky { (shade(base, -6.0, 0.07), shade(base, 10.0, -0.08)) } else { (shade(base, 0.0, 0.04), shade(base, 0.0, -0.04)) };
        let fill = gradient::Linear::new(at(-9.0, -14.0), at(9.0, 14.0)).add_stop(0.0, faded(top, dim)).add_stop(1.0, faded(bottom, dim));
        f.fill(&Path::circle(centre, 16.0 * s), fill);
        if sky {
            // A soft light in the upper right, where the north star is.
            for (r, a) in [(8.0, 0.05), (5.6, 0.05), (3.2, 0.06)] {
                f.fill(&Path::circle(at(5.0, -5.6), r * s), white(a * dim));
            }
            for (x, y, r, bright, beat) in STARS {
                let (size, alpha) = twinkle(secs, beat, self.lively);
                f.fill(&Path::circle(at(x, y), r * size * s), white(bright * alpha * dim));
            }
        }
        // The rim: a line of light just inside the edge, brightest at the top.
        let rim = gradient::Linear::new(at(0.0, -16.0), at(0.0, 16.0)).add_stop(0.0, white(0.3 * dim)).add_stop(0.55, white(0.07 * dim)).add_stop(1.0, white(0.02 * dim));
        f.stroke(&Path::circle(centre, 15.5 * s), Stroke { style: canvas::Gradient::Linear(rim).into(), width: s, ..Stroke::default() });

        // The glyph.
        let ink = faded(self.ink, if self.on { 1.0 } else { 0.85 });
        let pen = |width: f32| Stroke::default().with_color(ink).with_width(width * s).with_line_cap(canvas::LineCap::Round).with_line_join(canvas::LineJoin::Round);
        // Lucide's icons are drawn in a 24 px box and shown at 16 px.
        let u = 2.0 / 3.0;
        match what {
            Primary::Queue => {
                // `list-plus`: `M16 5H3`, `M11 12H3`, `M16 19H3`, `M18 9v6`, `M21 12h-6`.
                let list = Path::new(|b| {
                    for (x1, y1, x2, y2) in [(-9.0, -7.0, 4.0, -7.0), (-9.0, 0.0, -1.0, 0.0), (-9.0, 7.0, 4.0, 7.0), (6.0, -3.0, 6.0, 3.0), (3.0, 0.0, 9.0, 0.0)] {
                        b.move_to(at(x1 * u, y1 * u));
                        b.line_to(at(x2 * u, y2 * u));
                    }
                });
                f.stroke(&list, pen(1.5));
            }
            Primary::Resume => {
                // `play`, filled: a triangle with soft corners, a little right of the middle.
                let play = Path::new(|b| {
                    b.move_to(at(-5.0 * u, -7.0 * u));
                    b.line_to(at(7.5 * u, 0.0));
                    b.line_to(at(-5.0 * u, 7.0 * u));
                    b.close();
                });
                f.fill(&play, ink);
                f.stroke(&play, pen(1.5));
            }
            Primary::Update => {
                // `check`: `M20 6 9 17l-5-5`.
                let check = Path::new(|b| {
                    b.move_to(at(8.0 * u, -6.0 * u));
                    b.line_to(at(-3.0 * u, 5.0 * u));
                    b.line_to(at(-8.0 * u, 0.0));
                });
                f.stroke(&check, pen(1.6));
            }
            Primary::Send => {
                // The Electron app's own arrow: `M7 11.5V2.5M7 2.5L3 6.5M7 2.5L11 6.5` in a 14 px box.
                let arrow = Path::new(|b| {
                    b.move_to(at(0.0, 4.5));
                    b.line_to(at(0.0, -4.5));
                    b.move_to(at(-4.0, -0.5));
                    b.line_to(at(0.0, -4.5));
                    b.line_to(at(4.0, -0.5));
                });
                f.stroke(&arrow, pen(1.8));
            }
            Primary::Steer => {
                // Lucide's `corner-up-right` at 16 px: `m15 14 5-5-5-5` and `M4 20v-7a4 4 0 0 1 4-4h12`.
                // How far a quarter circle of radius 4 pulls its handles.
                let k = 4.0 * 0.5523;
                let turn = Path::new(|b| {
                    b.move_to(at(-8.0 * u, 8.0 * u));
                    b.line_to(at(-8.0 * u, 1.0 * u));
                    b.bezier_curve_to(at(-8.0 * u, (1.0 - k) * u), at((-4.0 - k) * u, -3.0 * u), at(-4.0 * u, -3.0 * u));
                    b.line_to(at(8.0 * u, -3.0 * u));
                    b.move_to(at(3.0 * u, 2.0 * u));
                    b.line_to(at(8.0 * u, -3.0 * u));
                    b.line_to(at(3.0 * u, -8.0 * u));
                });
                f.stroke(&turn, pen(1.5));
            }
            Primary::Stop => {
                // An 8 px square with 1.5 px corners.
                let side = 8.0 * s;
                f.fill(&Path::rounded_rectangle(at(-4.0, -4.0), Size::new(side, side), (1.5 * s).into()), ink);
            }
        }

        // The north stars, half on the rim and half off it: warm, paled towards white, with an
        // edge of their own colour so they read on the body and on the card alike.
        if sky {
            let (fill, edge) = (mix(self.gold, Color::WHITE, 0.74), self.gold);
            for (x, y, size, beat) in NORTH {
                let (grow, alpha) = twinkle(secs, beat, self.lively);
                let lean = if self.lively { 0.16 * (TAU * (secs / 3.1 + beat)).sin() } else { 0.0 };
                let shape = star(at(x, y), size * grow * s, lean);
                f.fill(&shape, faded(fill, alpha * dim.max(0.8)));
                f.stroke(&shape, Stroke::default().with_color(faded(edge, 0.8 * alpha * dim)).with_width(0.7 * s).with_line_join(canvas::LineJoin::Round));
            }
        }
        vec![f.into_geometry()]
    }
}

/// The button for `what`. `ready`: there is something to send. `calm`: nothing moves.
pub fn button<'a>(t: Tokens, what: Primary, ready: bool, calm: bool) -> El<'a> {
    let (base, hover) = body(t, what);
    let on = what.always_on() || ready;
    let face = Face {
        what,
        on,
        lively: on && what != Primary::Stop && !calm,
        dark: t.dark,
        base,
        hover,
        ink: t.primary_foreground,
        gold: t.warning,
        msg: if what == Primary::Stop { Msg::Stop } else { Msg::Send },
        other: other(what).map(|o| {
            let (base, hover) = body(t, o);
            (o, base, hover)
        }),
    };
    crate::still::still(face).width(t.s(SIDE)).height(t.s(SIDE)).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_button_does() {
        let at = |running, ready| Scene { running, ready, ..Default::default() };
        assert_eq!(primary(at(false, false)), Primary::Send);
        assert_eq!(primary(at(false, true)), Primary::Send);
        // A turn is running: with nothing typed the button stops it, with something typed it
        // steers, or queues where the setting says so.
        assert_eq!(primary(at(true, false)), Primary::Stop);
        assert_eq!(primary(at(true, true)), Primary::Steer);
        assert_eq!(primary(Scene { queues: true, ..at(true, true) }), Primary::Queue);
        assert_eq!(primary(Scene { queues: true, ..at(true, false) }), Primary::Stop);
        // Ctrl or ⌘ turns the one into the other, and nothing else into anything.
        assert_eq!((other(Primary::Queue), other(Primary::Steer)), (Some(Primary::Steer), Some(Primary::Queue)));
        assert_eq!([Primary::Send, Primary::Stop, Primary::Resume, Primary::Update].map(other), [None; 4]);
        // A queue that waits is resumed by the idle button, unless something is typed.
        assert_eq!(primary(Scene { held: true, ..at(false, false) }), Primary::Resume);
        assert_eq!(primary(Scene { held: true, ..at(false, true) }), Primary::Send);
        assert_eq!(primary(Scene { held: true, ..at(true, false) }), Primary::Stop);
        // Rewriting a queued message: the button saves it, whatever else goes on.
        assert_eq!(primary(Scene { editing: true, queues: true, held: true, ..at(true, true) }), Primary::Update);
        assert!(Primary::Stop.always_on() && Primary::Resume.always_on() && !Primary::Update.always_on() && !Primary::Queue.always_on());
        assert_eq!([Primary::Send.label(), Primary::Steer.label(), Primary::Stop.label()], ["Submit message", "Steer message", "Interrupt"]);
        assert_eq!([Primary::Queue.label(), Primary::Resume.label(), Primary::Update.label()], ["Queue message", "Resume thread", "Update queued message"]);
    }

    #[test]
    fn a_plan_that_waits_is_refined_with_words_and_carried_out_without() {
        assert_eq!(plan_answer(true, false), Some(PlanAnswer::Refine));
        assert_eq!(plan_answer(false, false), Some(PlanAnswer::Implement));
        // A queue that waits keeps the idle button for "Resume"; words still refine.
        assert_eq!(plan_answer(false, true), None);
        assert_eq!(plan_answer(true, true), Some(PlanAnswer::Refine));
    }

    /// WCAG contrast of white on `c`.
    fn white_on(c: Color) -> f32 {
        let lin = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        1.05 / (0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b) + 0.05)
    }

    #[test]
    fn each_job_has_its_own_colour_and_white_reads_on_it() {
        for t in [Tokens::light(), Tokens::dark()] {
            let (send, steer, stop) = (body(t, Primary::Send).0, body(t, Primary::Steer).0, body(t, Primary::Stop).0);
            assert_eq!(send, t.primary);
            // Steering keeps the theme's attention hue, deep enough for a white glyph.
            let (hue, _, _) = crate::theme::to_hsl(t.attention);
            let (got, _, light) = crate::theme::to_hsl(steer);
            assert!((got - hue).abs() < 1.0 && light < 0.5, "{got} {hue} {light}");
            assert!(white_on(steer) >= 4.5, "{}", white_on(steer));
            assert!(stop.r > stop.g && stop.r > stop.b);
            assert!(send != steer && steer != stop);
        }
    }

    #[test]
    fn stars_twinkle_only_when_there_is_something_to_send() {
        // Still: every star the same, whatever the time.
        assert_eq!(twinkle(0.0, 0.0, false), twinkle(7.3, 0.5, false));
        // Lively: a star swells and fades on a 1.9 s beat, and two stars half a beat apart are
        // never in step.
        let (small, faint) = twinkle(1.9 * 0.75, 0.0, true);
        let (big, bright) = twinkle(1.9 * 0.25, 0.0, true);
        assert!((small - 0.8).abs() < 1e-3 && (faint - 0.6).abs() < 1e-3 && (big - 1.1).abs() < 1e-3 && (bright - 1.0).abs() < 1e-3);
        assert!((twinkle(1.9 * 0.25, 0.5, true).0 - small).abs() < 1e-3);
        // They keep off the glyph in the middle and inside the body.
        assert!(STARS.iter().all(|(x, y, r, _, _)| x.hypot(*y) - r * 1.1 >= 9.0 && x.hypot(*y) + r * 1.1 <= 15.0));
    }

    #[test]
    fn the_north_stars_are_the_apps_own_sparkle() {
        // `assets/sparkle.svg` runs from its top tip (12, 1.5) by (12.55, 7.6) and (16.4, 11.45)
        // to its right tip (22.5, 12), around a middle at (12, 12).
        let unit = |x: f32, y: f32| ((x - 12.0) / 10.5, (y - 12.0) / 10.5);
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 2e-3 && (a.1 - b.1).abs() < 2e-3;
        assert!(near(sparkle_point(0, (WAIST.0, -WAIST.1), 0.0), unit(12.55, 7.6)));
        assert!(near(sparkle_point(0, (WAIST.1, -WAIST.0), 0.0), unit(16.4, 11.45)));
        // Each quarter starts where the one before it ended: top, right, bottom, left, top.
        let tips: Vec<_> = (0..4).map(|i| sparkle_point(i, (0.0, -1.0), 0.0)).collect();
        for (tip, want) in tips.iter().zip([(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)]) {
            assert!(near(*tip, want), "{tip:?} {want:?}");
        }
        for i in 0..4 {
            assert!(near(sparkle_point(i, (1.0, 0.0), 0.0), tips[(i + 1) % 4]));
        }
        // Leaning turns it about its middle.
        assert!(near(sparkle_point(0, (0.0, -1.0), std::f32::consts::FRAC_PI_2), (1.0, 0.0)));
    }

    #[test]
    fn hover_and_press_move_by_time() {
        assert_eq!(approach(0.0, 1.0, HOVER / 2.0, HOVER), 0.5);
        assert_eq!(approach(0.9, 1.0, 1.0, HOVER), 1.0);
        assert_eq!(approach(0.25, 0.0, HOVER / 2.0, HOVER), 0.0);
    }
}
