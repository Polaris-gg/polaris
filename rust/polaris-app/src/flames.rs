//! Fire round the composer at a keyword level (Ultracode, Ultrathink), as in the Electron app
//! (`apps/web/src/polaris/fx/KeywordFlames.tsx` and `flameShader.ts`). `flames.wgsl` paints it on
//! the GPU, past the composer's edges. Where nothing may move (Calm mode) or there is no GPU, the
//! composer's border glows like embers instead.

use crate::app::Msg;
use crate::beam::{Made, Slots};
use crate::fx::Heat;
use crate::later::Later;
use crate::view::El;
use iced::advanced::widget::{Tree, Widget};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, layout, renderer};
use iced::wgpu;
use iced::widget::canvas::{self, Path, Stroke, gradient};
use iced::widget::shader::{self, Pipeline, Primitive, Viewport};
use iced::widget::stack;
use iced::{Color, Element, Event, Length, Point, Rectangle, Size, Vector, mouse, window};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

/// How far the fire reaches past the composer, in px.
const TOP: f32 = 40.0;
const SIDE: f32 = 16.0;
const BOTTOM: f32 = 10.0;

/// Seconds to come up or to go out.
const FADE: f32 = 0.45;

/// The clock starts again after this long, which nobody sees and which keeps its numbers exact.
const LAP: f32 = 3600.0;

/// Frames looked at before it is decided whether this computer keeps up.
const FRAMES: usize = 90;

/// Set once those frames are in: this computer gets a simpler fire.
static WEAK: OnceLock<bool> = OnceLock::new();

/// Slower than about 45 frames a second. The one in the middle counts, so a frame that took long
/// for another reason does not.
fn too_slow(frames: &mut [f32]) -> bool {
    frames.sort_by(f32::total_cmp);
    frames.get(frames.len() / 2).is_some_and(|secs| *secs > 0.022)
}

/// One fire: how far it has come up, and for how long it has burned.
#[derive(Default)]
struct Burn {
    level: f32,
    secs: f32,
    last: Option<Instant>,
    /// Another window is in front. The flames stand still until this one is again.
    away: bool,
    frames: Vec<f32>,
}

impl Burn {
    /// Goes on to `now`, and says whether it needs a next picture.
    fn step(&mut self, want: Option<Heat>, now: Instant) -> bool {
        let gap = self.last.map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32());
        self.level = if want.is_some() { (self.level + gap / FADE).min(1.0) } else { (self.level - gap / FADE).max(0.0) };
        let burns = want == Some(Heat::Flames) && !self.away;
        if burns {
            self.secs = (self.secs + gap) % LAP;
            if self.level >= 1.0 && gap > 0.0 && WEAK.get().is_none() {
                self.frames.push(gap);
                if self.frames.len() == FRAMES {
                    let _ = WEAK.set(too_slow(&mut std::mem::take(&mut self.frames)));
                }
            }
        }
        let goes_on = burns || self.level != if want.is_some() { 1.0 } else { 0.0 };
        // The time it rests is not counted.
        self.last = goes_on.then_some(now);
        goes_on
    }

    fn hears(&mut self, want: Option<Heat>, event: &Event) -> bool {
        match event {
            Event::Window(window::Event::Focused) => self.away = false,
            Event::Window(window::Event::Unfocused) => self.away = true,
            Event::Window(window::Event::RedrawRequested(now)) => return self.step(want, *now),
            _ => {}
        }
        false
    }
}

// ------------------------------------------------------------------ on the GPU

/// Bytes of the `Fire` in `flames.wgsl`: four `vec4`s.
const UNIFORM: usize = 4 * 16;

pub struct Pipe {
    /// Made when something burns for the first time.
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
    level: f32,
    secs: f32,
    radius: f32,
    dark: bool,
    weak: bool,
    slot: AtomicUsize,
}

impl Prim {
    /// `room` is what is painted: the composer and what the fire reaches over.
    fn uniform(&self, room: Size, linear: bool, shows: f32) -> Vec<u8> {
        let flag = |on: bool| if on { 1.0 } else { 0.0 };
        [
            [room.width, room.height, self.radius, self.secs],
            [SIDE, BOTTOM, (room.width - SIDE).max(SIDE), (room.height - TOP).max(BOTTOM)],
            [self.level * shows, if self.weak { 2.0 } else { 4.0 }, flag(!self.weak), flag(!self.dark)],
            [flag(linear), 0.0, 0.0, 0.0],
        ]
        .into_iter()
        .flatten()
        .flat_map(f32::to_ne_bytes)
        .collect()
    }
}

impl Primitive for Prim {
    type Pipeline = Pipe;

    fn prepare(&self, pipe: &mut Pipe, device: &wgpu::Device, queue: &wgpu::Queue, bounds: &Rectangle, _: &Viewport) {
        self.slot.store(usize::MAX, Ordering::Relaxed);
        if self.level <= 0.0 {
            return;
        }
        let format = pipe.format;
        let made = pipe.made.get_or_insert_with(|| {
            let device = device.clone();
            Later::new(move || Made::new(&device, format, "flames", include_str!("flames.wgsl")))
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

struct Fire {
    want: Option<Heat>,
    radius: f32,
    dark: bool,
}

impl shader::Program<Msg> for Fire {
    type State = Burn;
    type Primitive = Prim;

    fn update(&self, st: &mut Burn, event: &Event, _: Rectangle, _: mouse::Cursor) -> Option<shader::Action<Msg>> {
        st.hears(self.want.filter(|h| *h == Heat::Flames), event).then(shader::Action::request_redraw)
    }

    fn draw(&self, st: &Burn, _: mouse::Cursor, _: Rectangle) -> Prim {
        let secs = crate::shot::beam_at().unwrap_or(st.secs);
        Prim { level: st.level, secs, radius: self.radius, dark: self.dark, weak: WEAK.get().copied().unwrap_or(false), slot: Default::default() }
    }
}

/// Lays the fire out larger than the composer, and draws it over what stands round that.
struct Beyond<'a>(El<'a>);

impl Widget<Msg, iced::Theme, iced::Renderer> for Beyond<'_> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.0)]
    }
    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.0));
    }
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }
    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let size = limits.max();
        let room = Size::new(size.width + 2.0 * SIDE, size.height + TOP + BOTTOM);
        let fire = self.0.as_widget_mut().layout(&mut tree.children[0], renderer, &layout::Limits::new(room, room));
        layout::Node::with_children(size, vec![fire.translate(Vector::new(-SIDE, -TOP))])
    }
    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, _: mouse::Cursor, renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>, viewport: &Rectangle) {
        let Some(room) = layout.children().next() else { return };
        self.0.as_widget_mut().update(&mut tree.children[0], event, room, mouse::Cursor::Unavailable, renderer, clipboard, shell, viewport);
    }
    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, _: mouse::Cursor, viewport: &Rectangle) {
        let Some(room) = layout.children().next() else { return };
        let Some(seen) = room.bounds().intersection(viewport) else { return };
        renderer.with_layer(seen, |renderer| self.0.as_widget().draw(&tree.children[0], renderer, theme, style, room, mouse::Cursor::Unavailable, &seen));
    }
}

// ------------------------------------------------------------------ standing still

/// The still ring: the composer's border in the colours of embers.
struct Ring {
    want: Option<Heat>,
    radius: f32,
}

const EMBERS: [(f32, u32); 5] = [(0.0, 0xb42318), (0.3, 0xea580c), (0.5, 0xf59e0b), (0.7, 0xea580c), (1.0, 0xb42318)];

/// From where to where CSS runs a `linear-gradient(120deg, …)` over a box.
fn slant(size: Size) -> (Point, Point) {
    let way = Vector::new(120f32.to_radians().sin(), -120f32.to_radians().cos());
    let half = way * ((size.width * way.x + size.height * way.y) / 2.0);
    let middle = Point::new(size.width / 2.0, size.height / 2.0);
    (middle - half, middle + half)
}

impl canvas::Program<Msg> for Ring {
    /// With what was wanted last, which is what it goes out as.
    type State = (Burn, Option<Heat>);

    fn update(&self, st: &mut Self::State, event: &Event, _: Rectangle, _: mouse::Cursor) -> Option<canvas::Action<Msg>> {
        st.1 = self.want.or(st.1);
        st.0.hears(self.want.and(Some(Heat::Embers)), event).then(canvas::Action::request_redraw)
    }

    fn draw(&self, (burn, heat): &Self::State, renderer: &iced::Renderer, _: &iced::Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<canvas::Geometry> {
        // Where there is a GPU, flames are the shader's.
        if burn.level <= 0.0 || *heat == Some(Heat::Flames) && matches!(renderer, iced::Renderer::Primary(_)) {
            return vec![];
        }
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let (from, to) = slant(bounds.size());
        let ink = EMBERS.iter().fold(gradient::Linear::new(from, to), |g, (at, rgb)| {
            let [_, r, g_, b] = rgb.to_be_bytes();
            g.add_stop(*at, Color::from_rgba8(r, g_, b, 0.9 * burn.level))
        });
        let line = Path::rounded_rectangle(Point::new(0.5, 0.5), bounds.size() - Size::new(1.0, 1.0), self.radius.into());
        frame.stroke(&line, Stroke { style: canvas::Style::Gradient(ink.into()), width: 1.5, ..Default::default() });
        vec![frame.into_geometry()]
    }
}

/// Fire round a card with corners of `radius`, over the card in a stack. Keep it mounted with
/// `None`, so that it comes up and goes out instead of popping. It takes no clicks.
pub fn flames<'a>(want: Option<Heat>, dark: bool, radius: f32) -> El<'a> {
    let fire = iced::widget::shader(Fire { want, radius, dark }).width(Length::Fill).height(Length::Fill);
    stack![Element::new(Beyond(fire.into())), iced::widget::canvas(Ring { want, radius }).width(Length::Fill).height(Length::Fill)].into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_shader_is_sound() {
        use wgpu::naga;
        let module = naga::front::wgsl::parse_str(include_str!("flames.wgsl")).expect("flames.wgsl parses");
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).expect("flames.wgsl is valid");
        let fire = module.types.iter().find(|(_, t)| t.name.as_deref() == Some("Fire")).unwrap().1;
        let naga::TypeInner::Struct { span, .. } = fire.inner else { panic!("{fire:?}") };
        let prim = Prim { level: 0.5, secs: 7.0, radius: 22.0, dark: true, weak: false, slot: Default::default() };
        let bytes = prim.uniform(Size::new(768.0, 182.0), false, 0.5);
        assert_eq!((bytes.len(), span as usize), (UNIFORM, UNIFORM));
        let floats: Vec<f32> = bytes.chunks(4).map(|c| f32::from_ne_bytes(c.try_into().unwrap())).collect();
        assert_eq!(floats[..12], [768.0, 182.0, 22.0, 7.0, 16.0, 10.0, 752.0, 142.0, 0.25, 4.0, 1.0, 0.0], "the composer is 736 by 132 px");
    }

    #[test]
    fn it_comes_up_burns_and_goes_out() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut fire = Burn::default();
        assert!(!fire.step(None, at(0)), "nothing to do while nothing burns");
        assert!(fire.step(Some(Heat::Flames), at(60_000)));
        assert_eq!(fire.level, 0.0, "the time before does not count");
        assert!(fire.step(Some(Heat::Flames), at(60_225)));
        assert!((fire.level - 0.5).abs() < 0.01 && (fire.secs - 0.225).abs() < 0.001);
        assert!(fire.step(Some(Heat::Flames), at(61_000)) && fire.level == 1.0);
        // Behind another window it stands still, and goes on from there.
        assert!(!fire.hears(Some(Heat::Flames), &Event::Window(window::Event::Unfocused)));
        assert!(!fire.step(Some(Heat::Flames), at(61_010)));
        let stood = fire.secs;
        fire.hears(Some(Heat::Flames), &Event::Window(window::Event::Focused));
        assert!(fire.step(Some(Heat::Flames), at(90_000)) && fire.secs == stood);
        assert!(fire.step(None, at(90_100)) && fire.level < 1.0);
        assert!(!fire.step(None, at(91_000)) && fire.level == 0.0);
        // Embers need no picture once they are there.
        assert!(fire.step(Some(Heat::Embers), at(92_000)));
        assert!(!fire.step(Some(Heat::Embers), at(93_000)) && fire.level == 1.0);
    }

    #[test]
    fn a_computer_that_does_not_keep_up_gets_a_simpler_fire() {
        assert!(!too_slow(&mut []));
        assert!(!too_slow(&mut [0.016, 0.9, 0.017, 0.016, 0.5]), "odd long frames do not count");
        assert!(too_slow(&mut [0.030, 0.033, 0.016, 0.031, 0.034]));
    }

    #[test]
    fn the_embers_run_from_corner_to_corner() {
        let (from, to) = slant(Size::new(736.0, 132.0));
        let along = to - from;
        let at = |x: f32, y: f32| ((x - from.x) * along.x + (y - from.y) * along.y) / (along.x * along.x + along.y * along.y);
        assert!(at(0.0, 0.0).abs() < 1e-4 && (at(736.0, 132.0) - 1.0).abs() < 1e-4 && (at(368.0, 66.0) - 0.5).abs() < 1e-4, "{from:?} {to:?}");
    }
}
