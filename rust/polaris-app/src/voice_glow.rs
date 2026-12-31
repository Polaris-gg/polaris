//! The green light in the composer while somebody talks (`VoiceGlow.tsx`): what the npm library
//! `voice-glow` draws, which is under the MIT license (`assets/voice-glow-NOTICE.md`). [`Motion`]
//! follows the voice as the library's driver does, and `voice_glow.wgsl` paints one moment of it.
//! Where there is no GPU, the lower border alone is lit.

use crate::app::Msg;
use crate::beam::{Made, Slots, filtered, hue_rotate};
use crate::later::Later;
use crate::view::El;
use iced::wgpu;
use iced::widget::canvas::{self, Path, Stroke, gradient};
use iced::widget::shader::{self, Pipeline, Primitive, Viewport};
use iced::widget::stack;
use iced::{Color, Event, Length, Point, Rectangle, Size, mouse, window};
use std::f32::consts::TAU;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

/// What it follows.
#[derive(Clone)]
pub enum Sound {
    /// Somebody talks, so loud (0 to 1) whenever it is asked.
    Voice(Arc<dyn Fn() -> f32 + Send + Sync>),
    /// It is being written down: a slow, faint pulse.
    Writes,
}

/// Seven lights: how far from the middle, how wide and high, and which part of the voice moves
/// it (low, middle, high).
const LOBES: [(f32, f32, f32, usize); 7] = [(0.0, 74.0, 46.0, 0), (-36.0, 54.0, 40.0, 1), (36.0, 54.0, 40.0, 1), (-72.0, 48.0, 32.0, 2), (72.0, 48.0, 32.0, 2), (-108.0, 42.0, 26.0, 1), (108.0, 42.0, 26.0, 1)];
/// Their colors ("forest"), for a dark theme and for a light one.
const DARK: [u32; 7] = [0x46dc78, 0x28c8b4, 0x8ce650, 0x1eaa8c, 0xbeeb46, 0x32be6e, 0x1e9678];
const LIGHT: [u32; 7] = [0x1eaa50, 0x149682, 0x5ab41e, 0x148264, 0x82b414, 0x1e9650, 0x14785a];
/// The bent line's: above, between, below, and its core.
const LINE_DARK: [u32; 4] = [0xff4650, 0x5aff96, 0x508cff, 0xffffff];
const LINE_LIGHT: [u32; 4] = [0xff7ab6, 0x7ec4ff, 0x2dffab, 0xc58bff];

/// The lights wander over a ring so long, and stand closer than their places say.
const NEAR: f32 = 0.85;
const RING: f32 = 252.0 * NEAR;
const FADE_IN: f32 = 0.6;
const FADE_OUT: f32 = 0.5;

/// What is left of a loudness when silence is taken off it, on a curve that lifts quiet voices.
fn heard(level: f32, gate: f32) -> f32 {
    if level <= gate { 0.0 } else { ((1.0 - (-3.0 * (level - gate) / (1.0 - gate)).exp()) / (1.0 - (-3f32).exp())).clamp(0.0, 1.0) }
}

fn toward(from: f32, to: f32, secs: f32, rise: f32, fall: f32) -> f32 {
    from + (to - from) * (1.0 - (-secs / if to > from { rise } else { fall }).exp())
}

/// How it moves with what is heard.
#[derive(Clone, Debug, Default)]
struct Motion {
    /// How far it has come up, or gone.
    shows: f32,
    writes: bool,
    secs: f32,
    level: f32,
    bands: [f32; 3],
    /// How far the lights have wandered.
    phase: f32,
    last: Option<Instant>,
}

impl Motion {
    fn step(&mut self, want: Option<&Sound>, now: Instant) -> bool {
        let gap = self.last.map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32());
        self.shows = if want.is_some() { (self.shows + gap / FADE_IN).min(1.0) } else { (self.shows - gap / FADE_OUT).max(0.0) };
        // (A window that was away for long does not make up for it.)
        self.go_on(want, gap.min(0.05));
        let goes_on = want.is_some() || self.shows > 0.0;
        if goes_on {
            self.last = Some(now);
        } else {
            *self = Motion::default();
        }
        goes_on
    }

    fn go_on(&mut self, want: Option<&Sound>, gap: f32) {
        self.secs += gap;
        let t = self.secs;
        let loud = match want {
            Some(Sound::Voice(level)) => level().clamp(0.0, 1.0),
            Some(Sound::Writes) => 0.22 + 0.12 * (t / 0.42).sin(),
            None => 0.0,
        };
        if want.is_some() {
            self.writes = matches!(want, Some(Sound::Writes));
        }
        self.level = toward(self.level, heard(loud, 0.015), gap, 0.325, 0.86);
        let parts = [loud, loud * (0.72 + 0.28 * (t * 9.1).sin()), loud * (0.6 + 0.4 * (t * 13.7 + 2.0).sin())];
        for (band, part) in self.bands.iter_mut().zip(parts) {
            *band = toward(*band, heard(part, 0.009), gap, 0.325, 0.99);
        }
        self.phase = (self.phase + 48.0 * self.sway() * gap) % RING;
    }

    /// How loud it looks: a silent one still breathes.
    fn sway(&self) -> f32 {
        self.level + (1.0 - self.level) * 0.18 * (0.5 + 0.5 * (TAU * self.secs / 5.2).sin())
    }

    /// Its colors drift a little to both sides.
    fn hue(&self, dark: bool) -> f32 {
        let (range, secs, base) = if dark { (24.0, 12.0, 0.0) } else { (40.0, 8.5, 5.0) };
        base - range * (TAU * self.secs / secs).cos()
    }

    fn hears(&mut self, want: Option<&Sound>, event: &Event) -> bool {
        match event {
            Event::Window(window::Event::RedrawRequested(now)) => self.step(want, *now),
            _ => false,
        }
    }

    /// For a picture of the app: as it is after a while with a voice of this loudness.
    fn settled(want: &Sound, secs: f32) -> Motion {
        let mut at = Motion { shows: 1.0, secs, ..Motion::default() };
        for _ in 0..100 {
            at.go_on(Some(want), 0.05);
        }
        at
    }
}

fn ink(rgb: u32, hue: f32, brightness: f32, saturation: f32) -> [f32; 4] {
    let [_, r, g, b] = rgb.to_be_bytes();
    let c = hue_rotate(Color::from_rgb8(r, g, b), hue);
    filtered([c.r, c.g, c.b, 1.0], brightness, saturation)
}

// ------------------------------------------------------------------ on the GPU

/// Bytes of the `Voice` in `voice_glow.wgsl`: four `vec4`s, two for each light, and four colors.
const UNIFORM: usize = (4 + 2 * 7 + 4) * 16;

pub struct Pipe {
    /// Made when somebody talks for the first time.
    made: Option<Later<Made>>,
    slots: Slots,
    format: wgpu::TextureFormat,
}

impl Pipeline for Pipe {
    fn new(_: &wgpu::Device, _: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        Pipe { made: None, slots: Slots::default(), format }
    }

    fn trim(&mut self) {
        self.slots.rest();
    }
}

#[derive(Debug)]
pub struct Prim {
    motion: Motion,
    radius: f32,
    dark: bool,
    slot: AtomicUsize,
}

impl Prim {
    fn uniform(&self, size: Size, linear: bool, shows: f32) -> Vec<u8> {
        let (m, dark) = (&self.motion, self.dark);
        let flag = |on: bool| if on { 1.0 } else { 0.0 };
        let sway = m.sway();
        let (reach, spread) = if dark { (1.2, 1.05) } else { (1.8, 0.8) };
        let (wide, high) = (0.85 + spread * sway, 0.5 + reach * sway);
        let (border, inner, halo, line) = if dark { (1.16, 0.47, 0.89, 0.93) } else { (1.2, 0.85, 0.5, 1.02) };
        let (brightness, saturation) = if dark { (1.1, 1.2) } else { (0.95, 1.6) };
        // Fainter while it is written down.
        let there = m.shows * shows * if m.writes { 0.7 } else { 1.0 };
        let light = there * (0.15 + 0.85 * sway);
        let mut out = vec![
            [size.width, size.height, self.radius, m.secs % 3600.0],
            [wide, high, 60.0 * sway, sway],
            [(border * light).min(1.0), inner * light, halo * light, there * (line * sway).min(1.0)],
            [m.level, 74.4 * (0.15 + 0.85 * sway), flag(!dark), flag(linear)],
        ];
        for (x, w, h, part) in LOBES {
            // It goes out where the ring closes, and comes in on the other side.
            let at = (x * NEAR + m.phase + RING / 2.0).rem_euclid(RING) - RING / 2.0;
            let rim = at / (RING / 2.0 + 4.0);
            out.push([at * wide, (0.6 + 0.7 * m.bands[part]) * (1.0 - rim * rim).max(0.0), w, h]);
        }
        let hue = m.hue(dark);
        out.extend(if dark { DARK } else { LIGHT }.map(|rgb| ink(rgb, hue, brightness, saturation)));
        out.extend(if dark { LINE_DARK } else { LINE_LIGHT }.map(|rgb| ink(rgb, hue, brightness, saturation)));
        out.into_iter().flatten().flat_map(f32::to_ne_bytes).collect()
    }
}

impl Primitive for Prim {
    type Pipeline = Pipe;

    fn prepare(&self, pipe: &mut Pipe, device: &wgpu::Device, queue: &wgpu::Queue, bounds: &Rectangle, _: &Viewport) {
        self.slot.store(usize::MAX, Ordering::Relaxed);
        if self.motion.shows <= 0.0 {
            return;
        }
        let format = pipe.format;
        let made = pipe.made.get_or_insert_with(|| {
            let device = device.clone();
            Later::new(move || Made::new(&device, format, "voice glow", include_str!("voice_glow.wgsl")))
        });
        let Some((made, shows)) = made.get() else { return };
        self.slot.store(pipe.slots.put(made, device, queue, &self.uniform(bounds.size(), format.is_srgb(), shows)), Ordering::Relaxed);
    }

    fn draw(&self, pipe: &Pipe, pass: &mut wgpu::RenderPass<'_>) -> bool {
        let made = pipe.made.as_ref().and_then(Later::get);
        if let Some((made, _)) = made {
            pipe.slots.draw(made, self.slot.load(Ordering::Relaxed), pass);
        }
        true
    }
}

struct Glow {
    want: Option<Sound>,
    radius: f32,
    dark: bool,
}

impl Glow {
    fn now(&self, st: &Motion) -> Motion {
        match (crate::shot::beam_at(), &self.want) {
            (Some(at), Some(want)) => Motion::settled(want, at),
            _ => st.clone(),
        }
    }
}

impl shader::Program<Msg> for Glow {
    type State = Motion;
    type Primitive = Prim;

    fn update(&self, st: &mut Motion, event: &Event, _: Rectangle, _: mouse::Cursor) -> Option<shader::Action<Msg>> {
        st.hears(self.want.as_ref(), event).then(shader::Action::request_redraw)
    }

    fn draw(&self, st: &Motion, _: mouse::Cursor, _: Rectangle) -> Prim {
        Prim { motion: self.now(st), radius: self.radius, dark: self.dark, slot: Default::default() }
    }
}

// ------------------------------------------------------------------ without one

struct Border(Glow);

impl canvas::Program<Msg> for Border {
    type State = Motion;

    fn update(&self, st: &mut Motion, event: &Event, _: Rectangle, _: mouse::Cursor) -> Option<canvas::Action<Msg>> {
        st.hears(self.0.want.as_ref(), event).then(canvas::Action::request_redraw)
    }

    fn draw(&self, st: &Motion, renderer: &iced::Renderer, _: &iced::Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<canvas::Geometry> {
        let at = self.0.now(st);
        if at.shows <= 0.0 || matches!(renderer, iced::Renderer::Primary(_)) {
            return vec![];
        }
        let (size, dark) = (bounds.size(), self.0.dark);
        let color = |rgb: u32, a: f32| {
            let [r, g, b, _] = ink(rgb, at.hue(dark), 1.0, 1.0);
            Color { r, g, b, a: a * at.shows }
        };
        let inks = if dark { DARK } else { LIGHT };
        let (half, strong) = ((130.0 * (0.85 + at.sway())).min(size.width / 2.0) / size.width, 0.35 + 0.65 * at.sway());
        let sides = [(0.5 - half, inks[1], 0.0), (0.5 - half * 0.5, inks[1], 0.7), (0.5, inks[0], 1.0), (0.5 + half * 0.5, inks[2], 0.7), (0.5 + half, inks[2], 0.0)];
        let ink = sides.iter().fold(gradient::Linear::new(Point::ORIGIN, Point::new(size.width, 0.0)), |g, (x, rgb, a)| g.add_stop(*x, color(*rgb, a * strong)));
        let mut frame = canvas::Frame::new(renderer, size);
        // Only the lower half: the voice comes from below.
        frame.with_clip(Rectangle { x: 0.0, y: size.height / 2.0, width: size.width, height: size.height / 2.0 }, |frame| {
            let line = Path::rounded_rectangle(Point::new(0.5, 0.5), size - Size::new(1.0, 1.0), self.0.radius.into());
            frame.stroke(&line, Stroke { style: canvas::Style::Gradient(ink.into()), width: 1.5, ..Default::default() });
        });
        vec![frame.into_geometry()]
    }
}

/// The light in a card with corners of `radius`, over the card in a stack. Keep it mounted with
/// `None`, so that it goes out instead of vanishing. It takes no clicks.
pub fn glow<'a>(want: Option<Sound>, dark: bool, radius: f32) -> El<'a> {
    let light = iced::widget::shader(Glow { want: want.clone(), radius, dark }).width(Length::Fill).height(Length::Fill);
    stack![light, iced::widget::canvas(Border(Glow { want, radius, dark })).width(Length::Fill).height(Length::Fill)].into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn voice(level: f32) -> Sound {
        Sound::Voice(Arc::new(move || level))
    }

    #[test]
    fn the_shader_is_sound() {
        use wgpu::naga;
        let module = naga::front::wgsl::parse_str(include_str!("voice_glow.wgsl")).expect("voice_glow.wgsl parses");
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).expect("voice_glow.wgsl is valid");
        let voice_there = module.types.iter().find(|(_, t)| t.name.as_deref() == Some("Voice")).unwrap().1;
        let naga::TypeInner::Struct { span, .. } = voice_there.inner else { panic!("{voice_there:?}") };
        for dark in [true, false] {
            let prim = Prim { motion: Motion::settled(&voice(0.4), 3.0), radius: 24.0, dark, slot: Default::default() };
            let bytes = prim.uniform(Size::new(736.0, 132.0), false, 1.0);
            assert_eq!((bytes.len(), span as usize), (UNIFORM, UNIFORM));
            let floats: Vec<f32> = bytes.chunks(4).map(|c| f32::from_ne_bytes(c.try_into().unwrap())).collect();
            assert!(floats.iter().all(|f| f.is_finite()) && floats[..3] == [736.0, 132.0, 24.0] && floats[14] == if dark { 0.0 } else { 1.0 }, "{floats:?}");
        }
    }

    #[test]
    fn it_follows_the_voice_and_goes_out_with_it() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut glow = Motion::default();
        assert!(!glow.step(None, at(0)), "nobody talks: no pictures are needed");
        let mut run = |want: Option<&Sound>, from: u64, to: u64| {
            let mut goes_on = false;
            for ms in (from..to).step_by(16) {
                goes_on = glow.step(want, at(ms));
            }
            (goes_on, glow.clone())
        };
        let (on, silent) = run(Some(&voice(0.0)), 1000, 3000);
        assert!(on && silent.shows == 1.0 && silent.level == 0.0 && silent.sway() <= 0.18, "{silent:?}");
        let (_, loud) = run(Some(&voice(0.5)), 3000, 5000);
        assert!(loud.level > 0.7 && loud.sway() >= loud.level && loud.phase != silent.phase, "{loud:?}");
        assert!(loud.bands[0] > loud.bands[2], "a low voice moves the middle most: {loud:?}");
        let (_, writes) = run(Some(&Sound::Writes), 5000, 9000);
        assert!(writes.writes && writes.level < loud.level && writes.level > 0.1, "{writes:?}");
        // It stays the faint one while it goes.
        let (on, going) = run(None, 9000, 9200);
        assert!(on && going.shows < 0.8 && going.writes);
        let (on, gone) = run(None, 9200, 9800);
        assert!(!on && gone.shows == 0.0 && gone.last.is_none());
    }

    #[test]
    fn silence_is_nothing_and_a_quiet_voice_is_something() {
        assert_eq!((heard(0.0, 0.015), heard(0.015, 0.015)), (0.0, 0.0));
        assert!(heard(0.1, 0.015) > 0.2 && heard(1.0, 0.015) > 0.999);
    }
}
