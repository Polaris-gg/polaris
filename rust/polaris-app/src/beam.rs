//! The composer's beam, and which shape a project's avatar gets.
//!
//! The beam is a port of the `border-beam` library's looks as the Electron app's composer wears
//! them (`apps/web/src/polaris/vendor/border-beam/styles.ts` and `pulseDriver.ts`; the licence
//! is in `assets/border-beam-NOTICE.md`). [`frame`] works out one moment of a look, `beam.wgsl`
//! paints it on the GPU, and where there is no GPU a canvas draws the border line alone.

use crate::app::Msg;
use crate::fx::{Look, Shape};
use crate::later::Later;
use crate::view::El;
use iced::wgpu;
use iced::widget::canvas::{self, Path, Stroke};
use iced::widget::shader::{self, Pipeline, Primitive, Viewport};
use iced::widget::stack;
use iced::{Color, Length, Point, Rectangle, Size, mouse};
use std::f32::consts::{PI, TAU};
use std::time::Instant;

// ------------------------------------------------------------------ timing

/// One clock for every beam, so a change of look or a rebuilt composer never restarts the lap.
/// The Send button's stars keep time by it too, so a screenshot stops them with the beams.
pub(crate) fn beam_secs() -> f32 {
    if let Some(at) = crate::shot::beam_at() {
        return at;
    }
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f32()
}

/// CSS `cubic-bezier(x1, y1, x2, y2)` at `t`.
fn bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let curve = |a: f32, b: f32, s: f32| 3.0 * (1.0 - s) * (1.0 - s) * s * a + 3.0 * (1.0 - s) * s * s * b + s * s * s;
    // The curve's x never turns back, so its parameter for `t` is found by halving.
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..20 {
        let mid = (low + high) / 2.0;
        if curve(x1, x2, mid) < t { low = mid } else { high = mid }
    }
    curve(y1, y2, (low + high) / 2.0)
}

/// CSS `ease`.
fn ease(t: f32) -> f32 {
    bezier(0.25, 0.1, 0.25, 1.0, t)
}

/// CSS `ease-in-out`.
fn ease_in_out(t: f32) -> f32 {
    bezier(0.42, 0.0, 0.58, 1.0, t)
}

fn linear(t: f32) -> f32 {
    t
}

/// A value run through CSS keyframes `(offset, value)`, `at` (0..1) of the way through.
fn keyed(keys: &[(f32, f32)], at: f32, timing: fn(f32) -> f32) -> f32 {
    let at = at.clamp(0.0, 1.0);
    for pair in keys.windows(2) {
        let ((a, from), (b, to)) = (pair[0], pair[1]);
        if at <= b {
            return from + (to - from) * timing(((at - a) / (b - a).max(1e-6)).clamp(0.0, 1.0));
        }
    }
    keys.last().map_or(0.0, |k| k.1)
}

/// The library's pulse driver: back and forth between `a` and `b` on a cosine.
fn swing(a: f32, b: f32, secs: f32, period: f32, delay: f32) -> f32 {
    a + (b - a) * (1.0 - (TAU * (secs - delay) / period).cos()) / 2.0
}

/// Seconds for a beam to fade in and to fade out (the library's `beam-fade-in` and `-out`).
const FADE_IN: f32 = 0.6;
const FADE_OUT: f32 = 0.5;

/// One look on screen: when it started, and when (and how bright) it began to fade out.
struct Layer {
    look: Look,
    start: Instant,
    end: Option<(Instant, f32)>,
}

impl Layer {
    fn level(&self, now: Instant) -> f32 {
        // A flash starts at full strength: its own keyframes are its rise and fall.
        let risen = if self.look.shape == Shape::Flash { 1.0 } else { ease(now.saturating_duration_since(self.start).as_secs_f32() / FADE_IN) };
        match self.end {
            None => risen,
            Some((end, from)) => from * (1.0 - ease(now.saturating_duration_since(end).as_secs_f32() / FADE_OUT)),
        }
    }
}

/// A flash that has finished. The composer may still name it; it is no longer wanted.
fn played_out(look: &Look, now: Instant) -> bool {
    look.since.is_some_and(|at| now.saturating_duration_since(at).as_secs_f32() >= look.duration)
}

/// The looks on screen: usually one, two while one fades into another.
#[derive(Default)]
pub struct Fades {
    layers: Vec<Layer>,
}

/// Brings the layers in line with the wanted look: ends the current one if it changed, starts
/// the new one, and drops what has faded out.
fn retarget(layers: &mut Vec<Layer>, want: Option<&Look>, now: Instant) {
    let want = want.filter(|l| !played_out(l, now));
    let live = layers.iter().position(|l| l.end.is_none());
    let same = live.is_some_and(|i| Some(&layers[i].look) == want);
    if !same {
        if let Some(i) = live {
            let level = layers[i].level(now);
            layers[i].end = Some((now, level));
        }
        if let Some(look) = want {
            layers.push(Layer { look: look.clone(), start: now, end: None });
        }
    }
    layers.retain(|l| l.end.is_none() || l.level(now) > 0.001);
}

impl Fades {
    /// The frames to paint now, the oldest look first.
    fn frames(&self, size: Size, now: Instant) -> Vec<Frame> {
        let secs = beam_secs();
        self.layers.iter().map(|l| frame(&l.look, size, secs, l.level(now), now)).filter(|f| f.show.iter().take(3).any(|s| *s > 0.001)).collect()
    }
}

fn redraw(event: &iced::Event) -> bool {
    matches!(event, iced::Event::Window(iced::window::Event::RedrawRequested(_)))
}

// ------------------------------------------------------------------ one frame of a look

/// One soft spot of colour: `radial-gradient(ellipse rx ry at x y, colour, transparent)`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Blob {
    /// The centre, in px from the card's top left.
    pub at: [f32; 2],
    pub radii: [f32; 2],
    /// Straight colour, and the alpha at the centre.
    pub ink: [f32; 4],
}

/// One moment of a look: what `beam.wgsl` is given.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub shape: Shape,
    pub dark: bool,
    /// Ring: where the turning light is, in turns.
    pub angle: f32,
    /// How much of the border line, the glow inside it and the bloom shows (0..1 each), and the
    /// alpha of the soft edge just inside the border.
    pub show: [f32; 4],
    /// Brightness and saturation of the line and the inner glow, then of the bloom.
    pub filters: [f32; 4],
    /// Breath: the corner accents (top left, top right, bottom left, bottom right).
    pub corners: [f32; 4],
    /// Line: where the glow is along the bottom edge in px, then its width and height (times).
    pub spot: [f32; 3],
    /// Flash: straight colour and alpha.
    pub flash: [f32; 4],
    pub ring: [Blob; 9],
    pub glow: [Blob; 9],
    pub bloom: [Blob; 9],
}

/// Where the library's nine blobs sit (fractions of the card) and their radii in px
/// (`colorPalettes[..].border`).
const PLACES: [(f32, f32, f32, f32); 9] = [
    (0.33, -0.074, 70.0, 40.0),
    (0.12, -0.05, 60.0, 35.0),
    (0.021, 0.683, 40.0, 70.0),
    (0.021, 0.683, 20.0, 35.0),
    (0.744, 1.0, 180.0, 32.0),
    (0.55, 1.0, 85.0, 26.0),
    (0.939, 0.0, 74.0, 32.0),
    (1.0, 0.271, 26.0, 42.0),
    (1.0, 0.271, 52.0, 48.0),
];

/// Breath: which of the three swelling groups each blob is in, and which corner's dimming it
/// follows: 0 top left, 1 top right, 2 bottom left, 3 bottom right (`PULSE_RING_MAP`).
const GROUP: [usize; 9] = [0, 1, 2, 0, 1, 2, 0, 1, 2];
const CORNER: [usize; 9] = [0, 0, 2, 2, 3, 3, 1, 1, 1];
/// Breath: the inner glow's blob radii (`PULSE_INNER_SIZES`).
const BREATH_INNER: [(f32, f32); 9] = [(65.0, 35.0), (55.0, 30.0), (35.0, 65.0), (15.0, 30.0), (173.0, 28.0), (80.0, 22.0), (69.0, 28.0), (22.0, 38.0), (47.0, 44.0)];
/// Breath: the bloom's seven blobs: which place and colour, and their radii (`PULSE_INNER_BLOOM`).
const BREATH_BLOOM: [(usize, f32, f32); 7] = [(0, 84.0, 48.0), (1, 72.0, 42.0), (2, 48.0, 84.0), (4, 216.0, 38.0), (5, 102.0, 31.0), (6, 89.0, 38.0), (8, 62.0, 58.0)];

/// Line: each blob's radii and its offset from the travelling glow, in px
/// (`lineColorPalettes.forest`, dark then light).
const LINE_DARK: [(f32, f32, f32, f32); 9] = [
    (36.0, 36.0, 0.0, 2.0),
    (30.0, 32.0, 39.0, 0.0),
    (33.0, 28.0, -36.0, 2.0),
    (29.0, 34.0, -54.0, 0.0),
    (27.0, 30.0, 51.0, -1.0),
    (36.0, 24.0, 21.0, 1.0),
    (30.0, 22.0, -21.0, 0.0),
    (25.0, 28.0, 66.0, 1.0),
    (23.0, 30.0, -66.0, -1.0),
];
const LINE_LIGHT: [(f32, f32, f32, f32); 9] = [
    (45.0, 36.0, 0.0, 2.0),
    (35.0, 32.0, 65.0, 0.0),
    (40.0, 28.0, -60.0, 2.0),
    (35.0, 34.0, -90.0, 0.0),
    (38.0, 30.0, 85.0, -1.0),
    (50.0, 24.0, 35.0, 1.0),
    (40.0, 22.0, -35.0, 0.0),
    (35.0, 28.0, 110.0, 1.0),
    (30.0, 30.0, -110.0, -1.0),
];

/// How strongly the line, the inner glow and the bloom show, and the soft inner edge's alpha:
/// the library's `sizeThemePresets` times the multipliers the composer sets in `composerFx.css`
/// (its stock look is tuned for quiet cards, too faint for a status signal).
fn strengths(shape: Shape, dark: bool) -> ([f32; 3], f32) {
    let lift = if dark { [3.0, 1.6, 2.0] } else { [7.0, 2.6, 0.5] };
    let (preset, edge) = match (shape, dark) {
        (Shape::Ring, true) => ([0.26, 0.42, 0.24], 0.27),
        (Shape::Ring, false) => ([0.12, 0.26, 0.34], 0.14),
        (Shape::Breath, true) => ([1.54, 0.44, 0.66], 0.0),
        (Shape::Breath, false) => ([0.32, 0.4, 0.8], 0.0),
        (Shape::Line, true) => ([1.14, 0.7, 0.8], 0.1),
        (Shape::Line, false) => ([0.16, 0.32, 0.3], 0.14),
        (Shape::Flash, _) => return ([1.0, 0.0, 0.0], 0.0),
    };
    (std::array::from_fn(|i| preset[i] * lift[i]), edge)
}

/// The library's `saturate` filter for a shape.
fn saturation(shape: Shape, dark: bool) -> f32 {
    match (shape, dark) {
        (Shape::Ring | Shape::Breath | Shape::Line, true) => 1.2,
        (Shape::Ring, false) => 1.5,
        (Shape::Breath, false) => 0.75,
        (Shape::Line, false) => 1.95,
        (Shape::Flash, _) => 1.0,
    }
}

/// CSS `hue-rotate(deg)`.
pub(crate) fn hue_rotate(c: Color, deg: f32) -> Color {
    if deg == 0.0 {
        return c;
    }
    let (s, k) = deg.to_radians().sin_cos();
    let m = [
        [0.213 + k * 0.787 - s * 0.213, 0.715 - k * 0.715 - s * 0.715, 0.072 - k * 0.072 + s * 0.928],
        [0.213 - k * 0.213 + s * 0.143, 0.715 + k * 0.285 + s * 0.140, 0.072 - k * 0.072 - s * 0.283],
        [0.213 - k * 0.213 - s * 0.787, 0.715 - k * 0.715 + s * 0.715, 0.072 + k * 0.928 + s * 0.072],
    ];
    let row = |r: [f32; 3]| (r[0] * c.r + r[1] * c.g + r[2] * c.b).clamp(0.0, 1.0);
    Color { r: row(m[0]), g: row(m[1]), b: row(m[2]), a: c.a }
}

fn blob(x: f32, y: f32, rx: f32, ry: f32, c: Color, alpha: f32) -> Blob {
    Blob { at: [x, y], radii: [rx, ry], ink: [c.r, c.g, c.b, alpha] }
}

/// One moment of `look` on a card of `size`: `secs` on the beams' clock, shown at `level`
/// (0..1) of its strength. `now` is only for a flash, which runs from when it began.
pub fn frame(look: &Look, size: Size, secs: f32, level: f32, now: Instant) -> Frame {
    let (w, h) = (size.width, size.height);
    let dark = look.dark;
    let (strong, edge) = strengths(look.shape, dark);
    let half = if look.mono { 0.5 } else { 1.0 };
    // CSS clamps an opacity to 1, so a strong layer is at full strength early in its fade.
    let shown = |i: usize, by: f32| (level * by * strong[i] * half * look.strength).clamp(0.0, 1.0);
    let sat = saturation(look.shape, dark);
    // The colours drift on a twelve-second swing; a ring's line and inner glow are only
    // filtered while they do.
    let drift = if look.drift > 0.0 { keyed(&[(0.0, -look.drift), (0.5, look.drift), (1.0, -look.drift)], (secs / 12.0).fract(), ease_in_out) } else { 0.0 };
    let inks: [Color; 9] = std::array::from_fn(|i| hue_rotate(look.blobs[i], drift));
    let mut f = Frame {
        shape: look.shape,
        dark,
        angle: 0.0,
        show: [shown(0, 1.0), shown(1, 1.0), shown(2, 1.0), edge],
        filters: [1.0, 1.0, look.brightness, sat],
        corners: [0.0; 4],
        spot: [0.0, 1.0, 1.0],
        flash: [0.0; 4],
        ring: [Blob::default(); 9],
        glow: [Blob::default(); 9],
        bloom: [Blob::default(); 9],
    };
    match look.shape {
        Shape::Ring => {
            f.angle = (secs / look.duration).fract();
            if look.drift > 0.0 {
                f.filters = [look.brightness, sat, look.brightness, sat];
            }
            // The blobs were sized for a 350 × 140 card; the web component stretches them to
            // the card it measures.
            let (sx, sy) = ((w / 350.0).clamp(0.35, 4.0), (h / 140.0).clamp(0.35, 4.0));
            for (i, (x, y, rx, ry)) in PLACES.into_iter().enumerate() {
                f.ring[i] = blob(x * w, y * h, rx * sx, ry * sy, inks[i], 1.0);
                // Nine tenths the size, rounded to whole px before the stretch, at 45 %.
                f.glow[i] = blob(x * w, y * h, (rx * 9.0 / 10.0).round() * sx, (ry * 9.0 / 10.0).round() * sy, inks[i], if look.mono { 0.225 } else { 0.45 });
            }
        }
        Shape::Breath => {
            f.filters = [look.brightness, sat, look.brightness, sat];
            // `pulseParams` and `pulseOscillatorDefs`: three groups of blobs swell and slide,
            // each corner dims on its own beat, and all of them grow taller and shorter.
            let pace = look.duration / 2.3;
            let (sp, dr, op, gh) = (0.28, if dark { 33.0 } else { 40.0 }, if dark { 0.48 } else { 0.45 }, if dark { 0.34 } else { 0.22 });
            let (bs, ss, ghs) = ((if dark { 1.9 } else { 2.6 }) * pace, (if dark { 2.6 } else { 4.6 }) * pace, (if dark { 2.4 } else { 5.5 }) * pace);
            let s = |a: f32, b: f32, period: f32, delay: f32| swing(a, b, secs, period, delay);
            let wide = [s(1.0 - sp, 1.0 + sp * 1.1, ss * 0.9, 0.0), s(1.0 + sp, 1.0 - sp * 0.85, ss * 1.1, 0.0), s(1.0 - sp * 0.6, 1.0 + sp * 1.15, ss * 0.98, 0.0)];
            let tall = [s(1.0 + sp * 0.9, 1.0 - sp * 0.85, ss * 1.26, 0.0), s(1.0 - sp * 0.8, 1.0 + sp * 1.05, ss * 0.81, 0.0), s(1.0 + sp * 0.75, 1.0 - sp, ss * 1.4, 0.0)];
            let dx = [s(-dr, dr * 0.9, bs * 1.6, 0.0), s(dr * 0.8, -dr * 0.9, bs * 1.88, 0.0), s(-dr * 0.6, dr, bs * 1.45, 0.0)];
            let dy = [s(dr * 0.55, -dr * 0.7, bs * 1.6, 0.0), s(-dr, dr * 0.65, bs * 1.88, 0.0), s(-dr * 0.85, dr * 0.45, bs * 1.45, 0.0)];
            let taller = s(1.0 - gh, 1.0 + gh, ghs, 0.0);
            let lit = [s(1.0 - op, 1.0, bs, 0.0), s(1.0 - op, 1.0, bs * 1.32, bs * 0.28), s(1.0 - op, 1.0, bs * 0.84, bs * 0.55), s(1.0 - op, 1.0, bs * 1.58, bs * 0.83)];
            for (i, (x, y, rx, ry)) in PLACES.into_iter().enumerate() {
                let (g, at) = (GROUP[i], [x * w + dx[GROUP[i]], y * h + dy[GROUP[i]]]);
                f.ring[i] = blob(at[0], at[1], rx * wide[g], ry * tall[g] * taller, inks[i], lit[CORNER[i]]);
                let (rx, ry) = BREATH_INNER[i];
                f.glow[i] = blob(at[0], at[1], rx * wide[g], ry * tall[g] * taller, inks[i], lit[CORNER[i]]);
            }
            // The bloom stands still, at the breathing's average.
            for (slot, (i, rx, ry)) in BREATH_BLOOM.into_iter().enumerate() {
                f.bloom[slot] = blob(PLACES[i].0 * w, PLACES[i].1 * h, rx, ry, inks[i], 1.0 - op * 0.5);
            }
            let accent = if dark { 0.18 } else { 0.08 };
            f.corners = [lit[0] * accent, lit[1] * accent, lit[2] * accent, lit[3] * accent];
        }
        Shape::Line => {
            // `beam-travel`, `beam-edge-fade` and `beam-breathe`: left to right along the
            // bottom, widest in the middle, faded in and out at the ends.
            let at = (secs / look.duration).fract();
            let x = keyed(&[(0.0, 0.06), (0.1, 0.15), (0.2, 0.25), (0.3, 0.35), (0.4, 0.44), (0.5, 0.5), (0.6, 0.56), (0.7, 0.65), (0.8, 0.75), (0.9, 0.85), (1.0, 0.94)], at, linear);
            let wide = keyed(&[(0.0, 0.5), (0.1, 0.8), (0.2, 1.1), (0.3, 1.3), (0.4, 1.45), (0.5, 1.5), (0.6, 1.45), (0.7, 1.3), (0.8, 1.1), (0.9, 0.8), (1.0, 0.5)], at, linear);
            let ends = keyed(&[(0.0, 0.0), (0.125, 0.0), (0.325, 1.0), (0.675, 1.0), (0.875, 0.0), (1.0, 0.0)], at, linear);
            let tall = keyed(&[(0.0, 0.8), (0.25, 1.25), (0.55, 0.85), (0.8, 1.3), (1.0, 0.8)], (secs / (look.duration * 1.3)).fract(), ease_in_out);
            for (i, (rx, ry, ox, oy)) in (if dark { LINE_DARK } else { LINE_LIGHT }).into_iter().enumerate() {
                f.ring[i] = blob(x * w + ox, h + oy, rx * wide, ry * tall, inks[i], 1.0);
            }
            // The library's inner colours for this palette are malformed CSS, so the web app
            // never shows them: only the soft edge is left of the inner glow, and no bloom.
            f.spot = [x * w, wide, tall];
            f.show = [shown(0, ends), shown(1, ends), 0.0, edge];
        }
        Shape::Flash => {
            // `polaris-flash-pulse`: three dips, then out.
            let at = look.since.map_or(1.0, |t| now.saturating_duration_since(t).as_secs_f32() / look.duration.max(0.001));
            let alpha = if at >= 1.0 { 0.0 } else { keyed(&[(0.0, 1.0), (0.11, 0.15), (0.22, 1.0), (0.35, 0.15), (0.48, 1.0), (0.61, 0.15), (0.74, 1.0), (1.0, 0.0)], at, ease_in_out) };
            let c = look.blobs[0];
            f.flash = [c.r, c.g, c.b, alpha];
            f.show = [if alpha > 0.0 { level } else { 0.0 }, 0.0, 0.0, 0.0];
        }
    }
    f
}

// ------------------------------------------------------------------ the same paint, by hand

fn ramp(x: f32, a: f32, b: f32, from: f32, to: f32) -> f32 {
    from + (to - from) * ((x - a) / (b - a)).clamp(0.0, 1.0)
}

/// The window the turning light shows through (the library's conic mask), `x` in turns from
/// where the light is.
pub fn window(x: f32) -> f32 {
    match x {
        x if !(0.30..=0.95).contains(&x) => 0.0,
        x if x < 0.36 => ramp(x, 0.30, 0.36, 0.0, 0.1),
        x if x < 0.44 => ramp(x, 0.36, 0.44, 0.1, 0.35),
        x if x < 0.52 => ramp(x, 0.44, 0.52, 0.35, 1.0),
        x if x < 0.80 => 1.0,
        x if x < 0.86 => ramp(x, 0.80, 0.86, 1.0, 0.35),
        x if x < 0.92 => ramp(x, 0.86, 0.92, 0.35, 0.1),
        x => ramp(x, 0.92, 0.95, 0.1, 0.0),
    }
}

/// The highlight in the light's lead: stops every 3 % to either side of 66 %.
pub fn highlight(x: f32, dark: bool) -> f32 {
    let a = if dark { [0.1, 0.3, 0.6, 0.75] } else { [0.08, 0.2, 0.4, 0.55] };
    let d = (x - 0.66).abs() / 0.03;
    match d {
        d if d >= 4.0 => 0.0,
        d if d >= 3.0 => a[0] * (4.0 - d),
        d if d >= 2.0 => a[1] + (a[0] - a[1]) * (d - 2.0),
        d if d >= 1.0 => a[2] + (a[1] - a[2]) * (d - 1.0),
        d => a[3] + (a[2] - a[3]) * d,
    }
}

/// `top` over `under`, both premultiplied `[r, g, b, a]`.
fn over(top: [f32; 4], under: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|i| top[i] + under[i] * (1.0 - top[3]))
}

/// A CSS background list of blobs at `p`: the first is on top. Premultiplied.
fn blobs_at(list: &[Blob; 9], p: Point) -> [f32; 4] {
    list.iter().rev().fold([0.0; 4], |under, b| {
        let d = (((p.x - b.at[0]) / b.radii[0].max(0.001)).powi(2) + ((p.y - b.at[1]) / b.radii[1].max(0.001)).powi(2)).sqrt();
        let a = (1.0 - d).clamp(0.0, 1.0) * b.ink[3];
        over([b.ink[0] * a, b.ink[1] * a, b.ink[2] * a, a], under)
    })
}

/// CSS `brightness()` then `saturate()` on a premultiplied colour (the shader's `filtered`).
pub(crate) fn filtered(c: [f32; 4], brightness: f32, saturation: f32) -> [f32; 4] {
    if c[3] <= 0.0 || (brightness == 1.0 && saturation == 1.0) {
        return c;
    }
    let lit: [f32; 3] = std::array::from_fn(|i| (c[i] / c[3] * brightness).clamp(0.0, 1.0));
    let s = saturation;
    let rows = [
        [0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s],
        [0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s],
        [0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s],
    ];
    let out: [f32; 3] = std::array::from_fn(|i| (rows[i][0] * lit[0] + rows[i][1] * lit[1] + rows[i][2] * lit[2]).clamp(0.0, 1.0));
    [out[0] * c[3], out[1] * c[3], out[2] * c[3], c[3]]
}

/// What the border line shows at `p`: the shader's line layer and, for the breathing look, the
/// bloom that lies on it, for the canvas that stands in where there is no GPU (and for the
/// tests). Straight colour and alpha.
pub fn line_at(f: &Frame, size: Size, p: Point) -> Color {
    let tint = if f.dark { 1.0 } else { 0.0 };
    let line = match f.shape {
        Shape::Ring => {
            let (dx, dy) = (p.x - size.width / 2.0, p.y - size.height / 2.0);
            let turn = (dx.atan2(-dy) / TAU - f.angle).rem_euclid(1.0);
            let hl = highlight(turn, f.dark);
            over([tint * hl, tint * hl, tint * hl, hl], blobs_at(&f.ring, p)).map(|v| v * window(turn))
        }
        Shape::Breath => blobs_at(&f.ring, p),
        Shape::Line => {
            let reach = (((p.x - f.spot[0]) / (78.0 * f.spot[1])).powi(2) + ((p.y - size.height) / (60.0 * f.spot[2])).powi(2)).sqrt();
            let mask = if reach < 0.45 { ramp(reach, 0.0, 0.45, 1.0, 0.5) } else { ramp(reach, 0.45, 1.0, 0.5, 0.0) };
            blobs_at(&f.ring, p).map(|v| v * mask)
        }
        Shape::Flash => return Color { r: f.flash[0], g: f.flash[1], b: f.flash[2], a: f.flash[3] * f.show[0] },
    };
    let line = filtered(line, f.filters[0], f.filters[1]).map(|v| v * f.show[0].min(1.0));
    // The bloom is a second light on the line: its colours blurred by 8 px, of which the half
    // that falls inside the card is there (see `beam.wgsl`). That half is centred 6.4 px in from
    // the nearest side. The ring's bloom is too faint to matter for a stand-in.
    let bloom = if f.shape == Shape::Breath && f.show[2] > 0.0 {
        let sides = [(p.x, (1.0, 0.0)), (size.width - p.x, (-1.0, 0.0)), (p.y, (0.0, 1.0)), (size.height - p.y, (0.0, -1.0))];
        let (_, (nx, ny)) = sides.into_iter().fold((f32::MAX, (0.0, 0.0)), |near, side| if side.0 < near.0 { side } else { near });
        filtered(blobs_at(&f.bloom, Point::new(p.x + nx * 6.4, p.y + ny * 6.4)), f.filters[2], f.filters[3]).map(|v| v * 0.525 * f.show[2].min(1.0))
    } else {
        [0.0; 4]
    };
    let c = over(bloom, line);
    if c[3] <= 0.0 {
        return Color::TRANSPARENT;
    }
    Color { r: (c[0] / c[3]).min(1.0), g: (c[1] / c[3]).min(1.0), b: (c[2] / c[3]).min(1.0), a: c[3].min(1.0) }
}

// ------------------------------------------------------------------ on the GPU

/// Bytes of one `Beam` uniform in `beam.wgsl`: seven `vec4`s and three lists of nine blobs.
const UNIFORM: usize = (7 + 3 * 9 * 2) * 16;

/// `shows`: how much of all this is there by now.
fn uniform(f: &Frame, size: Size, radius: f32, scale: f32, linear_target: bool, shows: f32) -> Vec<u8> {
    let shape = match f.shape {
        Shape::Ring => 0.0,
        Shape::Breath => 1.0,
        Shape::Line => 2.0,
        Shape::Flash => 3.0,
    };
    let flag = |on: bool| if on { 1.0 } else { 0.0 };
    let mut v: Vec<f32> = Vec::with_capacity(UNIFORM / 4);
    v.extend([size.width, size.height, radius, scale]);
    v.extend([shape, f.angle, flag(f.dark), flag(linear_target)]);
    v.extend([f.show[0] * shows, f.show[1] * shows, f.show[2] * shows, f.show[3]]);
    v.extend(f.filters);
    v.extend(f.corners);
    v.extend([f.spot[0], f.spot[1], f.spot[2], 0.0]);
    v.extend(f.flash);
    for list in [&f.ring, &f.glow, &f.bloom] {
        for b in list {
            v.extend([b.at[0], b.at[1], b.radii[0], b.radii[1]]);
            v.extend(b.ink);
        }
    }
    v.into_iter().flat_map(f32::to_ne_bytes).collect()
}

/// A shader that fills its place with one uniform to go by, ready to paint: the beam's, or the
/// fire's (`flames.rs`).
pub(crate) struct Made {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

/// The uniforms of one frame, one for each time something is painted, kept from frame to frame.
#[derive(Default)]
pub(crate) struct Slots {
    list: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
    /// How many of them this frame has handed out.
    used: usize,
}

impl Slots {
    /// Keeps `bytes` for this frame, and says where they are.
    pub(crate) fn put(&mut self, made: &Made, device: &wgpu::Device, queue: &wgpu::Queue, bytes: &[u8]) -> usize {
        // Should a frame ever end without `rest`, start over instead of growing for ever.
        if self.used > 64 {
            self.used = 0;
        }
        if self.list.len() <= self.used {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some("uniform"), size: bytes.len() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("group"), layout: &made.layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }] });
            self.list.push((buffer, group));
        }
        queue.write_buffer(&self.list[self.used].0, 0, bytes);
        self.used += 1;
        self.used - 1
    }

    /// The frame is over.
    pub(crate) fn rest(&mut self) {
        self.used = 0;
    }

    pub(crate) fn draw(&self, made: &Made, at: usize, pass: &mut wgpu::RenderPass<'_>) {
        let Some((_, group)) = self.list.get(at) else { return };
        pass.set_pipeline(&made.pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
    }
}

pub struct Pipe {
    made: Later<Made>,
    slots: Slots,
    /// The target stores linear light: colours are converted on the way out.
    linear_target: bool,
}

impl Made {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat, name: &'static str, source: &'static str) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(name), source: wgpu::ShaderSource::Wgsl(source.into()) });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(name),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(name), bind_group_layouts: &[&layout], push_constant_ranges: &[] });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(name),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                // The shader's colours are premultiplied.
                targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        Self { pipeline, layout }
    }
}

impl Pipeline for Pipe {
    fn new(device: &wgpu::Device, _: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let device = device.clone();
        Pipe { made: Later::new(move || Made::new(&device, format, "beam", include_str!("beam.wgsl"))), slots: Slots::default(), linear_target: format.is_srgb() }
    }

    fn trim(&mut self) {
        self.slots.rest();
    }
}

/// The looks to paint in one frame.
#[derive(Debug)]
pub struct Prim {
    frames: Vec<Frame>,
    radius: f32,
    /// Where this primitive's uniforms are among the pipeline's, set when it is prepared.
    first: std::sync::atomic::AtomicUsize,
}

impl Primitive for Prim {
    type Pipeline = Pipe;

    fn prepare(&self, pipe: &mut Pipe, device: &wgpu::Device, queue: &wgpu::Queue, bounds: &Rectangle, viewport: &Viewport) {
        GPU.store(true, std::sync::atomic::Ordering::Relaxed);
        self.first.store(usize::MAX, std::sync::atomic::Ordering::Relaxed);
        let Some((made, shows)) = pipe.made.get() else { return };
        for (i, f) in self.frames.iter().enumerate() {
            let at = pipe.slots.put(made, device, queue, &uniform(f, bounds.size(), self.radius, viewport.scale_factor(), pipe.linear_target, shows));
            if i == 0 {
                self.first.store(at, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }

    fn draw(&self, pipe: &Pipe, pass: &mut wgpu::RenderPass<'_>) -> bool {
        let first = self.first.load(std::sync::atomic::Ordering::Relaxed);
        let Some((made, _)) = pipe.made.get() else { return true };
        for i in 0..self.frames.len() {
            pipe.slots.draw(made, first.saturating_add(i), pass);
        }
        true
    }
}

/// Set once the GPU has painted a beam: from then on the canvas stand-in keeps out of the way.
static GPU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct Painted {
    look: Option<Look>,
    radius: f32,
}

impl shader::Program<Msg> for Painted {
    type State = Fades;
    type Primitive = Prim;

    fn update(&self, st: &mut Fades, event: &iced::Event, _: Rectangle, _: mouse::Cursor) -> Option<shader::Action<Msg>> {
        retarget(&mut st.layers, self.look.as_ref(), Instant::now());
        // Animations drive themselves: the beam asks for its own next frame, so the rest of the
        // window is not rebuilt for it.
        (!st.layers.is_empty() && redraw(event)).then(shader::Action::request_redraw)
    }

    fn draw(&self, st: &Fades, _: mouse::Cursor, bounds: Rectangle) -> Prim {
        Prim { frames: st.frames(bounds.size(), Instant::now()), radius: self.radius, first: Default::default() }
    }
}

// ------------------------------------------------------------------ without a GPU

/// A point on a rounded rectangle's outline, `s` in 0..1 clockwise from the top-left corner's end.
fn outline(w: f32, h: f32, r: f32, s: f32) -> Point {
    let r = r.min(w / 2.0).min(h / 2.0);
    let (sw, sh, arc) = (w - 2.0 * r, h - 2.0 * r, PI * r / 2.0);
    let total = 2.0 * (sw + sh) + 4.0 * arc;
    let mut d = s.rem_euclid(1.0) * total;
    // top edge, tr arc, right edge, br arc, bottom edge, bl arc, left edge, tl arc
    let segs = [(sw, 0), (arc, 1), (sh, 2), (arc, 3), (sw, 4), (arc, 5), (sh, 6), (arc, 7)];
    for (len, kind) in segs {
        if d <= len {
            let f = if len > 0.0 { d / len } else { 0.0 };
            return match kind {
                0 => Point::new(r + sw * f, 0.0),
                1 => arc_pt(w - r, r, r, -PI / 2.0 + f * PI / 2.0),
                2 => Point::new(w, r + sh * f),
                3 => arc_pt(w - r, h - r, r, f * PI / 2.0),
                4 => Point::new(w - r - sw * f, h),
                5 => arc_pt(r, h - r, r, PI / 2.0 + f * PI / 2.0),
                6 => Point::new(0.0, h - r - sh * f),
                _ => arc_pt(r, r, r, PI + f * PI / 2.0),
            };
        }
        d -= len;
    }
    Point::new(r, 0.0)
}

fn arc_pt(cx: f32, cy: f32, r: f32, a: f32) -> Point {
    Point::new(cx + r * a.cos(), cy + r * a.sin())
}

/// The stand-in for iced's software renderer, which has no shaders: the border line alone, in
/// the same colours at the same places, as short strokes along the outline.
struct Drawn {
    look: Option<Look>,
    radius: f32,
}

impl canvas::Program<Msg> for Drawn {
    type State = Fades;

    fn update(&self, st: &mut Fades, event: &iced::Event, _: Rectangle, _: mouse::Cursor) -> Option<canvas::Action<Msg>> {
        if GPU.load(std::sync::atomic::Ordering::Relaxed) {
            st.layers.clear();
            return None;
        }
        retarget(&mut st.layers, self.look.as_ref(), Instant::now());
        (!st.layers.is_empty() && redraw(event)).then(canvas::Action::request_redraw)
    }

    fn draw(&self, st: &Fades, renderer: &iced::Renderer, _: &iced::Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<canvas::Geometry> {
        if matches!(renderer, iced::Renderer::Primary(_)) {
            return vec![];
        }
        let mut out = canvas::Frame::new(renderer, bounds.size());
        for f in st.frames(bounds.size(), Instant::now()) {
            let width = if f.shape == Shape::Flash { 2.0 } else { 1.0 };
            // The line runs down the middle of the border.
            let (w, h, inset) = (bounds.width - width, bounds.height - width, width / 2.0);
            if w <= 0.0 || h <= 0.0 {
                continue;
            }
            let pieces = ((w + h) / 2.0) as usize;
            let pieces = pieces.clamp(120, 700);
            let at = |i: usize| {
                let p = outline(w, h, (self.radius - inset).max(0.5), i as f32 / pieces as f32);
                Point::new(p.x + inset, p.y + inset)
            };
            let mut from = at(0);
            for i in 0..pieces {
                let to = at(i + 1);
                let color = line_at(&f, bounds.size(), Point::new((from.x + to.x) / 2.0, (from.y + to.y) / 2.0));
                if color.a >= 0.01 {
                    out.stroke(&Path::line(from, to), Stroke::default().with_width(width).with_color(color).with_line_cap(canvas::LineCap::Butt));
                }
                from = to;
            }
        }
        vec![out.into_geometry()]
    }
}

/// The beam over a card with corners of `radius`. Keep it mounted with `look: None` when
/// nothing shows: a look that starts fades in, one that stops fades out and a change of look
/// fades across, all from the widget's own state.
pub fn beam<'a>(look: Option<Look>, radius: f32) -> El<'a> {
    stack![
        iced::widget::shader(Painted { look: look.clone(), radius }).width(Length::Fill).height(Length::Fill),
        iced::widget::canvas(Drawn { look, radius }).width(Length::Fill).height(Length::Fill),
    ]
    .into()
}

/// FNV-1a over the lowercased name, as in the Electron app's `botLook.ts`.
pub fn shape_for(project: &str) -> u8 {
    let key = project.trim().to_lowercase();
    let key = if key.is_empty() { "project".to_owned() } else { key };
    let mut h: u32 = 0x811c9dc5;
    for ch in key.chars() {
        h ^= ch as u32;
        h = h.wrapping_mul(0x01000193);
    }
    (h % 18) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::{self, Tier};
    use std::time::Duration;

    const CARD: Size = Size { width: 736.0, height: 132.0 };

    fn at(look: &Look, secs: f32) -> Frame {
        frame(look, CARD, secs, 1.0, Instant::now())
    }

    #[test]
    fn css_timing_curves() {
        for curve in [ease, ease_in_out] {
            assert!(curve(0.0).abs() < 1e-3 && (curve(1.0) - 1.0).abs() < 1e-3);
            assert!((0..=20).map(|i| curve(i as f32 / 20.0)).collect::<Vec<_>>().windows(2).all(|w| w[0] <= w[1] + 1e-4), "never goes back");
        }
        // `ease` is quick at first, `ease-in-out` even.
        assert!(ease(0.25) > 0.38 && ease(0.25) < 0.44, "{}", ease(0.25));
        assert!((ease_in_out(0.5) - 0.5).abs() < 1e-3 && ease_in_out(0.25) < 0.15);
        let keys = [(0.0, 1.0), (0.5, 3.0), (1.0, 0.0)];
        assert_eq!(keyed(&keys, 0.25, linear), 2.0);
        assert_eq!(keyed(&keys, 0.75, linear), 1.5);
        assert_eq!(keyed(&keys, 2.0, linear), 0.0);
    }

    #[test]
    fn the_window_and_the_highlight_are_the_librarys() {
        // Dark from 0 to 30 % and from 95 %, fully open from 52 to 80 %.
        for (x, open) in [(0.0, 0.0), (0.29, 0.0), (0.36, 0.1), (0.44, 0.35), (0.52, 1.0), (0.66, 1.0), (0.80, 1.0), (0.86, 0.35), (0.92, 0.1), (0.95, 0.0), (0.99, 0.0)] {
            assert!((window(x) - open).abs() < 1e-4, "{x}: {}", window(x));
        }
        assert!((window(0.48) - 0.675).abs() < 1e-4);
        for (x, dark, light) in [(0.54, 0.0, 0.0), (0.57, 0.1, 0.08), (0.60, 0.3, 0.2), (0.63, 0.6, 0.4), (0.66, 0.75, 0.55), (0.69, 0.6, 0.4), (0.75, 0.1, 0.08), (0.78, 0.0, 0.0), (0.2, 0.0, 0.0)] {
            assert!((highlight(x, true) - dark).abs() < 1e-4 && (highlight(x, false) - light).abs() < 1e-4, "{x}");
        }
    }

    #[test]
    fn a_ring_turns_once_a_lap_and_stretches_its_blobs_to_the_card() {
        let look = fx::look(Tier::Medium, true).unwrap();
        assert_eq!(at(&look, 0.0).angle, 0.0);
        assert!((at(&look, 0.49).angle - 0.25).abs() < 1e-4);
        assert!((at(&look, 1.96 + 0.98).angle - 0.5).abs() < 1e-3);
        let f = at(&look, 0.0);
        // 736 wide is 2.1 times the 350 the blobs were sized for; 132 tall is a little under 140.
        let (sx, sy) = (736.0 / 350.0, 132.0 / 140.0);
        assert_eq!(f.ring[0].at, [0.33 * 736.0, -0.074 * 132.0]);
        assert!((f.ring[0].radii[0] - 70.0 * sx).abs() < 1e-3 && (f.ring[0].radii[1] - 40.0 * sy).abs() < 1e-3);
        // The inner glow's blobs are nine tenths the size, rounded as the library rounds, at 45 %.
        assert!((f.glow[1].radii[1] - 32.0 * sy).abs() < 1e-3 && (f.glow[4].radii[0] - 162.0 * sx).abs() < 1e-3);
        assert_eq!((f.ring[0].ink[3], f.glow[0].ink[3]), (1.0, 0.45));
        // A small card: the stretch stops at 0.35; a huge one: at 4.
        let small = frame(&look, Size::new(60.0, 30.0), 0.0, 1.0, Instant::now());
        assert!((small.ring[0].radii[0] - 70.0 * 0.35).abs() < 1e-3 && (small.ring[0].radii[1] - 40.0 * 0.35).abs() < 1e-3);
        let huge = frame(&look, Size::new(3000.0, 132.0), 0.0, 1.0, Instant::now());
        assert!((huge.ring[0].radii[0] - 280.0).abs() < 1e-3);
    }

    #[test]
    fn how_strong_each_layer_is() {
        // Medium on dark: 0.26 × 3, 0.42 × 1.6 and 0.24 × 2, each times its strength of 0.9.
        let f = at(&fx::look(Tier::Medium, true).unwrap(), 0.0);
        for (got, want) in f.show.iter().zip([0.26 * 3.0 * 0.9, 0.42 * 1.6 * 0.9, 0.24 * 2.0 * 0.9, 0.27]) {
            assert!((got - want).abs() < 1e-4, "{got} {want}");
        }
        // On light the line is lifted more and the bloom less.
        let light = at(&fx::look(Tier::Medium, false).unwrap(), 0.0);
        assert!((light.show[0] - 0.12 * 7.0 * 0.9).abs() < 1e-4 && (light.show[2] - 0.34 * 0.5 * 0.9).abs() < 1e-4 && light.show[3] == 0.14);
        // Still colours are not filtered; drifting ones are, as the library's hue animation does.
        assert_eq!(&f.filters[..2], &[1.0, 1.0]);
        assert_eq!(at(&fx::look(Tier::High, true).unwrap(), 0.0).filters, [1.3, 1.2, 1.3, 1.2]);
        assert_eq!(at(&fx::look(Tier::High, false).unwrap(), 0.0).filters[1], 1.5);
        // Grey is at half strength, its inner blobs too.
        let grey = at(&fx::look(Tier::Neutral, true).unwrap(), 0.0);
        assert!((grey.show[0] - 0.39).abs() < 1e-4 && grey.glow[0].ink[3] == 0.225);
        // A layer never shows more than fully, and fading in scales all three.
        let low = at(&fx::look(Tier::Low, true).unwrap(), 0.0);
        assert_eq!(low.show[0], 1.0);
        let half = frame(&fx::look(Tier::Medium, true).unwrap(), CARD, 0.0, 0.5, Instant::now());
        assert!((half.show[0] - f.show[0] / 2.0).abs() < 1e-4 && half.show[3] == 0.27);
    }

    #[test]
    fn high_drifts_a_little_and_the_rest_stand_still() {
        let high = fx::look(Tier::High, true).unwrap();
        // At the middle of the swing's rise the colours are their own; three seconds either side
        // they are at the ends of it.
        let (start, mid, end) = (at(&high, 0.0), at(&high, 3.0), at(&high, 6.0));
        assert!((mid.ring[0].ink[0] - high.blobs[0].r).abs() < 0.02 && (mid.ring[0].ink[2] - high.blobs[0].b).abs() < 0.02);
        assert_ne!(start.ring[0].ink, end.ring[0].ink);
        let medium = fx::look(Tier::Medium, true).unwrap();
        assert_eq!(at(&medium, 0.0).ring[0].ink, at(&medium, 6.0).ring[0].ink);
        // A turn of the wheel leaves white white and brings a colour back after a full one.
        let white = hue_rotate(Color::WHITE, 77.0);
        assert!((white.r - 1.0).abs() < 1e-3 && (white.g - 1.0).abs() < 1e-3 && (white.b - 1.0).abs() < 1e-3);
        let c = hue_rotate(Color::from_rgb8(0xff, 0x6f, 0xb5), 360.0);
        assert!((c.r - 1.0).abs() < 0.01 && (c.g - 111.0 / 255.0).abs() < 0.01 && (c.b - 181.0 / 255.0).abs() < 0.01);
    }

    #[test]
    fn low_breathes_in_place() {
        let low = fx::look(Tier::Low, true).unwrap();
        let (a, b) = (at(&low, 0.0), at(&low, 0.7));
        assert_eq!((a.shape, a.angle, b.angle), (Shape::Breath, 0.0, 0.0), "nothing turns");
        assert_eq!(a.filters, [0.75, 1.2, 0.75, 1.2]);
        // At the start every swing is at its first end: the first group is narrow and tall,
        // pushed 33 px left; the top-left corner is at its dimmest.
        let (x, y, rx, ry) = PLACES[0];
        assert!((a.ring[0].at[0] - (x * 736.0 - 33.0)).abs() < 1e-3 && (a.ring[0].at[1] - (y * 132.0 + 33.0 * 0.55)).abs() < 1e-3);
        assert!((a.ring[0].radii[0] - rx * 0.72).abs() < 1e-3 && (a.ring[0].radii[1] - ry * (1.0 + 0.28 * 0.9) * 0.66).abs() < 1e-3);
        assert!((a.ring[0].ink[3] - 0.52).abs() < 1e-4 && (a.corners[0] - 0.52 * 0.18).abs() < 1e-4);
        // The blobs are not stretched to the card, and they move.
        assert_ne!(a.ring[0], b.ring[0]);
        assert!(a.ring.iter().zip(&b.ring).all(|(p, q)| (p.at[0] - q.at[0]).abs() <= 66.0));
        // The bloom keeps still at the breathing's average.
        assert_eq!(a.bloom, b.bloom);
        assert_eq!(a.bloom[3].radii, [216.0, 38.0]);
        assert!((a.bloom[3].ink[3] - 0.76).abs() < 1e-4);
        assert_eq!(a.bloom[7], Blob::default());
    }

    #[test]
    fn the_idle_line_crosses_the_bottom_edge() {
        let idle = fx::idle_look(true);
        let x = |secs: f32| at(&idle, secs).spot[0] / 736.0;
        assert!((x(0.0) - 0.06).abs() < 1e-4 && (x(3.5) - 0.5).abs() < 1e-4 && (x(6.99) - 0.94).abs() < 1e-2);
        // Widest in the middle, and out of sight at both ends.
        assert!((at(&idle, 3.5).spot[1] - 1.5).abs() < 1e-4 && (at(&idle, 0.0).spot[1] - 0.5).abs() < 1e-4);
        assert_eq!(at(&idle, 0.0).show[0], 0.0);
        assert_eq!(at(&idle, 6.5).show[0], 0.0);
        let mid = at(&idle, 3.5);
        assert_eq!((mid.show[0], mid.show[2], mid.show[3]), (1.0, 0.0, 0.1));
        // Its blobs sit on the bottom edge around the glow.
        assert!((mid.ring[0].at[0] - 368.0).abs() < 1e-2 && mid.ring[0].at[1] == 134.0);
        assert!((mid.ring[1].at[0] - (368.0 + 39.0)).abs() < 1e-2 && mid.ring[1].at[1] == 132.0);
        assert!(mid.glow.iter().all(|b| b.ink[3] == 0.0));
    }

    #[test]
    fn the_flash_dips_three_times_and_goes_out() {
        let t0 = Instant::now();
        let red = Color::from_rgb8(0xfb, 0x41, 0x4a);
        let look = fx::flash_look(red, t0, true);
        let alpha = |secs: f32| frame(&look, CARD, 0.0, 1.0, t0 + Duration::from_secs_f32(secs)).flash[3];
        for (secs, want) in [(0.0, 1.0), (0.44, 0.15), (0.88, 1.0), (1.4, 0.15), (1.92, 1.0), (2.44, 0.15), (2.96, 1.0), (4.0, 0.0), (9.0, 0.0)] {
            assert!((alpha(secs) - want).abs() < 1e-3, "{secs}: {}", alpha(secs));
        }
        let f = frame(&look, CARD, 0.0, 1.0, t0 + Duration::from_secs(1));
        assert_eq!((f.shape, &f.flash[..3]), (Shape::Flash, &[red.r, red.g, red.b][..]));
        assert!(!played_out(&look, t0 + Duration::from_secs(3)) && played_out(&look, t0 + Duration::from_secs(4)));
        assert!(!played_out(&fx::look(Tier::High, true).unwrap(), t0 + Duration::from_secs(400)));
    }

    #[test]
    fn looks_fade_in_out_and_across() {
        let t0 = Instant::now();
        let after = |ms: u64| t0 + Duration::from_millis(ms);
        let (gold, teal) = (fx::look(Tier::Medium, true).unwrap(), fx::look(Tier::XHigh, true).unwrap());
        let mut layers = vec![];
        retarget(&mut layers, Some(&gold), t0);
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].level(t0), 0.0);
        assert!(layers[0].level(after(300)) > 0.5 && layers[0].level(after(600)) > 0.999);
        // The same look again changes nothing.
        retarget(&mut layers, Some(&gold), after(700));
        assert_eq!(layers.len(), 1);
        // Another look: the old one fades out while the new one fades in.
        retarget(&mut layers, Some(&teal), after(1000));
        assert_eq!(layers.len(), 2);
        assert!(layers[0].end.is_some() && layers[1].end.is_none());
        assert!(layers[0].level(after(1250)) < 0.5 && layers[1].level(after(1250)) > 0.3);
        retarget(&mut layers, Some(&teal), after(1600));
        assert_eq!(layers.len(), 1, "the old look is gone once it has faded");
        // Nothing wanted: it fades out and the list empties.
        retarget(&mut layers, None, after(2000));
        retarget(&mut layers, None, after(2600));
        assert!(layers.is_empty());
        // A flash is at full strength at once, and is dropped when it has played out even if
        // the composer still asks for it.
        let flash = fx::flash_look(Color::WHITE, t0, true);
        retarget(&mut layers, Some(&flash), t0);
        assert_eq!(layers[0].level(t0), 1.0);
        retarget(&mut layers, Some(&flash), after(4100));
        retarget(&mut layers, Some(&flash), after(4700));
        assert!(layers.is_empty());
    }

    #[test]
    fn the_line_is_lit_where_the_window_is() {
        let look = fx::look(Tier::XHigh, true).unwrap();
        // The light is at 66 % of a turn from the angle: with the angle at 0.59 that is a
        // quarter turn, the middle of the right edge.
        let f = at(&look, 0.59 * look.duration);
        let right = line_at(&f, CARD, Point::new(735.5, 66.0));
        assert!(right.a > 0.6 && right.r > 0.85 && right.g > 0.9 && right.b > 0.9, "white-hot under the highlight: {right:?}");
        // Opposite it the window is shut.
        assert_eq!(line_at(&f, CARD, Point::new(0.5, 66.0)).a, 0.0);
        // Just ahead of the highlight the line is the blob's colour: with the angle at 0.8056
        // the middle of the wide fifth blob, on the bottom edge, is half a turn round.
        let f = at(&look, 0.8056 * look.duration);
        let bottom = line_at(&f, CARD, Point::new(0.744 * 736.0, 131.5));
        let fifth = look.blobs[4];
        assert!(bottom.a > 0.5 && (bottom.r - fifth.r).abs() < 0.05 && (bottom.g - fifth.g).abs() < 0.05, "{bottom:?}");
        // Between two blobs on the top edge there is nothing to show.
        assert_eq!(line_at(&at(&look, 0.2 * look.duration), CARD, Point::new(0.62 * 736.0, 0.5)).a, 0.0);
    }

    #[test]
    fn the_bloom_is_a_second_light_on_the_line() {
        // Low's bloom stands still under its breathing blobs: above the seventh, near the top
        // right corner, the line is clearly brighter with it than without.
        let mut f = at(&fx::look(Tier::Low, true).unwrap(), 2.0);
        let p = Point::new(0.939 * 736.0, 0.5);
        let with = line_at(&f, CARD, p);
        f.show[2] = 0.0;
        let without = line_at(&f, CARD, p);
        assert!(with.a > without.a + 0.1, "{with:?} {without:?}");
        // It is the look's own blue.
        assert!(with.b > with.g && with.g > with.r, "{with:?}");
    }

    #[test]
    fn the_shader_is_sound() {
        use wgpu::naga;
        let module = naga::front::wgsl::parse_str(include_str!("beam.wgsl")).expect("beam.wgsl parses");
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).expect("beam.wgsl is valid");
    }

    #[test]
    fn the_uniform_is_the_size_the_shader_expects() {
        let f = at(&fx::look(Tier::High, true).unwrap(), 1.0);
        let bytes = uniform(&f, CARD, 22.0, 1.25, false, 1.0);
        assert_eq!(bytes.len(), UNIFORM);
        assert_eq!(UNIFORM, 976);
        let float = |i: usize| f32::from_ne_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!([float(0), float(1), float(2), float(3)], [736.0, 132.0, 22.0, 1.25]);
        assert_eq!((float(4), float(6), float(7)), (0.0, 1.0, 0.0));
        // The first ring blob starts after the seven vectors.
        assert_eq!([float(28), float(29)], f.ring[0].at);
        assert_eq!(float(28 + 9 * 8), f.glow[0].at[0]);
    }

    #[test]
    fn project_shapes_are_stable() {
        assert_eq!(shape_for("Polaris"), shape_for("  polaris "));
        assert!(shape_for("") < 18);
    }
}
