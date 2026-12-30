//! Winter: falling snow that settles on the interface, and frost on its edges. Two switches in
//! Settings → Appearance → Winter, each on its own.
//!
//! [`flakes`] sits under a page's contents and moves the snow; [`frost`] wraps a card, paints its
//! ice and carries the snow that landed on it. They share one [`Field`]: each frame a card
//! tells it where it is ([`Field::place`]), and the next frame's flakes land there. `winter.wgsl`
//! draws all of it; iced's software renderer gets plain rectangles instead.

use crate::app::Msg;
use crate::later::{self, Later};
use crate::view::El;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, overlay};
use iced::wgpu;
use iced::widget::shader::{self, Pipeline, Primitive, Viewport};
use iced::{Border, Color, Element, Event, Length, Rectangle, Size, Vector, mouse, window};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// What is switched on, for the theme in use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Season {
    pub snow: bool,
    pub ice: bool,
    pub dark: bool,
}

thread_local! {
    static SEASON: Cell<Season> = const { Cell::new(Season { snow: false, ice: false, dark: true }) };
    /// How far the list being drawn is scrolled: a card's bounds do not include it.
    static SCROLLED: Cell<f32> = const { Cell::new(0.0) };
    static FIELD: RefCell<Field> = RefCell::new(Field::default());
}

/// Sets the season the widgets draw (the app calls this on every view).
pub fn set(season: Season) {
    if SEASON.replace(season).snow && !season.snow {
        FIELD.with_borrow_mut(|f| *f = Field::default());
    }
}

/// Draws a list's contents, moved up by `offset`, so that cards in it know where they show.
pub fn scrolled<T>(offset: f32, draw: impl FnOnce() -> T) -> T {
    let before = SCROLLED.replace(SCROLLED.get() + offset);
    let out = draw();
    SCROLLED.set(before);
    out
}

// --------------------------------------------------------------------------- the snow

/// Width of one column of settled snow, px.
const COLUMN: f32 = 3.0;
/// How steep settled snow stands before it slides, px from one column to the next.
const SLOPE: f32 = 1.5;
/// Snow one flake adds, px². Far more than its own size, or a card would take an hour to fill.
const LANDS: f32 = 34.0;
/// How many cards' snow is remembered while they are out of sight.
const REMEMBERED: usize = 400;

struct Flake {
    x: f32,
    y: f32,
    /// 0 far (small, slow, passes behind everything) to 1 near.
    near: f32,
    phase: f32,
}

impl Flake {
    fn radius(&self) -> f32 {
        0.7 + self.near * 1.7
    }
    /// Only the nearer flakes land; the rest give depth. And each lands on some cards and passes
    /// behind others, so that what lies under a wide card gets its share too.
    fn lands(&self, card: u64) -> bool {
        self.near > 0.25 && ((self.phase * 7919.0) as u64 ^ card.wrapping_mul(0x9e37_79b9)) % 8 < 5
    }
}

/// The top edge of a card, and the snow on it.
struct Ledge {
    at: Rectangle,
    radius: f32,
    seed: f32,
    /// The deepest its snow gets, px.
    most: f32,
    heights: Vec<f32>,
    /// The frame it was last drawn in.
    seen: u64,
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a).max(1e-4)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A smooth 0..1 wander along `x`.
fn wander(x: f32, seed: f32) -> f32 {
    0.5 + 0.25 * (x * 0.043 + seed).sin() + 0.25 * (x * 0.117 + seed * 2.7).sin()
}

/// How far a card's rounded top edge lies under its bounds' top at `x`.
fn drop_at(x: f32, width: f32, radius: f32) -> f32 {
    let r = radius.min(width / 2.0);
    let side = r - x.min(width - x).max(0.0);
    if side <= 0.0 { 0.0 } else { r - (r * r - side * side).max(0.0).sqrt() }
}

impl Ledge {
    /// The most snow at `x`: uneven along the edge, thinning out towards the corners.
    fn limit(&self, x: f32) -> f32 {
        let side = x.min(self.at.width - x);
        let from = self.radius.min(self.at.width / 2.0) * 0.2;
        self.most * (0.5 + 0.5 * wander(x, self.seed)) * smooth(from, from + self.radius.max(self.most * 1.6), side)
    }

    fn height(&self, x: f32) -> f32 {
        self.heights.get((x / COLUMN).max(0.0) as usize).copied().unwrap_or(0.0)
    }

    /// The snow's surface at `x`, from the bounds' top (negative is above it).
    fn surface(&self, x: f32) -> f32 {
        drop_at(x, self.at.width, self.radius) - self.height(x)
    }

    /// A flake comes down at `x`: a soft heap that slides until it is no steeper than [`SLOPE`].
    fn land(&mut self, x: f32, size: f32) {
        let n = self.heights.len() as i32;
        let mid = (x / COLUMN) as i32;
        const HEAP: [f32; 11] = [0.03, 0.06, 0.09, 0.12, 0.13, 0.14, 0.13, 0.12, 0.09, 0.06, 0.03];
        for (k, share) in HEAP.iter().enumerate() {
            let i = mid + k as i32 - 5;
            if (0..n).contains(&i) {
                let most = self.limit((i as f32 + 0.5) * COLUMN);
                let h = &mut self.heights[i as usize];
                // Never lowers what is there: a card that got narrower keeps its snow.
                *h = h.max((*h + size / COLUMN * share).min(most));
            }
        }
        let (from, to) = ((mid - 8).max(0), (mid + 8).min(n - 1));
        for _ in 0..3 {
            for i in from..to {
                let (a, b) = (self.heights[i as usize], self.heights[i as usize + 1]);
                let over = (a - b).abs() - SLOPE;
                if over > 0.0 {
                    let slide = over / 2.0 * (a - b).signum();
                    self.heights[i as usize] -= slide;
                    self.heights[i as usize + 1] += slide;
                }
            }
        }
    }
}

/// All the snow: what falls, in window coordinates, and what lies on the cards.
struct Field {
    flakes: Vec<Flake>,
    ledges: HashMap<u64, Ledge>,
    size: Size,
    last: Option<Instant>,
    frame: u64,
    clock: f32,
    dice: u32,
}

impl Default for Field {
    fn default() -> Self {
        Self { flakes: vec![], ledges: HashMap::new(), size: Size::ZERO, last: None, frame: 0, clock: 0.0, dice: 0x9e37_79b9 }
    }
}

impl Field {
    /// The next of a fixed run of random numbers, 0..1.
    fn roll(&mut self) -> f32 {
        self.dice ^= self.dice << 13;
        self.dice ^= self.dice >> 17;
        self.dice ^= self.dice << 5;
        (self.dice >> 8) as f32 / (1 << 24) as f32
    }

    fn flake(&mut self, y: f32) -> Flake {
        // It may drift in from the left, so it starts from a little outside.
        let x = self.roll() * (self.size.width + 120.0) - 90.0;
        // More far flakes than near ones.
        let near = self.roll().powf(1.4);
        Flake { x, y, near, phase: self.roll() * std::f32::consts::TAU }
    }

    /// Moves on to `now`. Several pages of flakes may call it in one frame: only the first counts.
    fn tick(&mut self, now: Instant, size: Size) {
        let secs = self.last.map_or(0.016, |l| now.saturating_duration_since(l).as_secs_f32());
        if self.last.is_some() && secs < 0.002 {
            return;
        }
        self.last = Some(now);
        self.size = size;
        self.step(secs.min(0.1));
    }

    fn step(&mut self, secs: f32) {
        self.frame += 1;
        self.clock += secs;
        let want = ((self.size.width * self.size.height / 4800.0) as usize).clamp(30, 700);
        self.flakes.truncate(want);
        while self.flakes.len() < want {
            // The first ones are already on their way down.
            let y = self.roll() * self.size.height;
            let f = self.flake(y);
            self.flakes.push(f);
        }
        let wind = 9.0 + 9.0 * (self.clock * 0.13).sin() + 5.0 * (self.clock * 0.41).sin();
        let mut flakes = std::mem::take(&mut self.flakes);
        for f in &mut flakes {
            let from = f.y;
            f.y += (24.0 + 52.0 * f.near) * secs;
            f.x += (wind * (0.4 + f.near) + 11.0 * (self.clock * (0.7 + 0.5 * f.near) + f.phase).sin()) * secs;
            let mut gone = f.y > self.size.height + 4.0;
            if !gone {
                for (_, l) in self.ledges.iter_mut().filter(|(key, l)| l.seen + 1 >= self.frame && f.lands(**key)) {
                    let x = f.x - l.at.x;
                    if x < 0.0 || x >= l.at.width || f.y > l.at.y + l.at.height {
                        continue;
                    }
                    let top = l.at.y + l.surface(x);
                    if f.y >= top {
                        // One that a moving card swept up did not fall on it.
                        if from <= top + 3.0 {
                            l.land(x, LANDS * (0.5 + f.near));
                        }
                        gone = true;
                        break;
                    }
                }
            }
            if gone {
                *f = self.flake(-4.0);
            }
        }
        self.flakes = flakes;
        if self.ledges.len() > REMEMBERED {
            let mut seen: Vec<u64> = self.ledges.values().map(|l| l.seen).collect();
            seen.sort_unstable();
            let old = seen[seen.len() - REMEMBERED / 2];
            self.ledges.retain(|_, l| l.seen >= old);
        }
    }

    /// A card is drawn at `at` this frame. Returns the snow on it, smoothed, column by column.
    fn place(&mut self, key: u64, at: Rectangle, radius: f32, most: f32) -> Vec<f32> {
        let columns = (at.width / COLUMN).ceil().max(1.0) as usize;
        let frame = self.frame;
        let l = self.ledges.entry(key).or_insert_with(|| Ledge { at, radius, seed: (key % 628) as f32 / 10.0, most, heights: vec![], seen: frame });
        (l.at, l.radius, l.most, l.seen) = (at, radius, most, frame);
        l.heights.resize(columns, 0.0);
        let h = |i: isize| l.heights[i.clamp(0, columns as isize - 1) as usize];
        (0..columns as isize).map(|i| (h(i - 1) + 2.0 * h(i) + h(i + 1)) / 4.0).collect()
    }
}

// ----------------------------------------------------------------------------- the GPU

/// Bytes of `Sheet` in `winter.wgsl`: three `vec4`s.
const UNIFORM: usize = 3 * 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Ice = 0,
    Flakes = 1,
    Pile = 2,
}

/// One thing to paint. `card` is relative to the primitive's own bounds, which cover only what
/// is in sight: a long message would be more than a GPU's largest viewport.
#[derive(Debug)]
pub struct Paint {
    kind: Kind,
    card: Rectangle,
    radius: f32,
    seed: f32,
    dark: bool,
    strength: f32,
    /// Four numbers a flake, or a vertex of a pile.
    points: Vec<[f32; 4]>,
    slot: AtomicUsize,
}

struct Slot {
    uniform: wgpu::Buffer,
    group: wgpu::BindGroup,
    points: Option<wgpu::Buffer>,
}

struct Made {
    pipelines: [wgpu::RenderPipeline; 3],
    layout: wgpu::BindGroupLayout,
}

pub struct Pipe {
    made: Later<Made>,
    /// One per thing painted in a frame, kept from frame to frame.
    slots: Vec<Slot>,
    used: usize,
    linear_target: bool,
}

impl Made {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("winter"), source: wgpu::ShaderSource::Wgsl(include_str!("winter.wgsl").into()) });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("winter layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("winter pipeline layout"), bind_group_layouts: &[&layout], push_constant_ranges: &[] });
        let attributes = wgpu::vertex_attr_array![0 => Float32x4];
        let points = |step_mode| wgpu::VertexBufferLayout { array_stride: 16, step_mode, attributes: &attributes };
        let make = |vs: &str, fs: &str, buffers: &[wgpu::VertexBufferLayout<'_>], topology| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some(vs), compilation_options: Default::default(), buffers },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState { topology, ..Default::default() },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let pipelines = [
            make("vs_ice", "fs_ice", &[], wgpu::PrimitiveTopology::TriangleList),
            make("vs_flake", "fs_flake", &[points(wgpu::VertexStepMode::Instance)], wgpu::PrimitiveTopology::TriangleStrip),
            make("vs_pile", "fs_pile", &[points(wgpu::VertexStepMode::Vertex)], wgpu::PrimitiveTopology::TriangleStrip),
        ];
        Self { pipelines, layout }
    }
}

impl Pipeline for Pipe {
    fn new(device: &wgpu::Device, _: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let device = device.clone();
        Pipe { made: Later::new(move || Made::new(&device, format)), slots: vec![], used: 0, linear_target: format.is_srgb() }
    }

    fn trim(&mut self) {
        self.used = 0;
    }
}

fn bytes(v: impl IntoIterator<Item = f32>) -> Vec<u8> {
    v.into_iter().flat_map(f32::to_ne_bytes).collect()
}

impl Paint {
    fn uniform(&self, view: Size, scale: f32, linear: bool, shows: f32) -> Vec<u8> {
        let flag = |on: bool| if on { 1.0 } else { 0.0 };
        let c = self.card;
        bytes([view.width, view.height, scale, flag(linear), c.x, c.y, c.width, c.height, self.radius, self.seed, flag(self.dark), self.strength * shows])
    }
}

impl Primitive for Paint {
    type Pipeline = Pipe;

    fn prepare(&self, pipe: &mut Pipe, device: &wgpu::Device, queue: &wgpu::Queue, bounds: &Rectangle, viewport: &Viewport) {
        self.slot.store(usize::MAX, Ordering::Relaxed);
        let Some((made, shows)) = pipe.made.get() else { return };
        // Should a frame ever end without `trim`, start over instead of growing for ever.
        if pipe.used >= 2048 {
            pipe.used = 0;
        }
        let i = pipe.used;
        pipe.used += 1;
        self.slot.store(i, Ordering::Relaxed);
        if pipe.slots.len() <= i {
            let uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("winter uniform"), size: UNIFORM as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("winter group"), layout: &made.layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }] });
            pipe.slots.push(Slot { uniform, group, points: None });
        }
        let slot = &mut pipe.slots[i];
        queue.write_buffer(&slot.uniform, 0, &self.uniform(bounds.size(), viewport.scale_factor(), pipe.linear_target, shows));
        if self.points.is_empty() {
            return;
        }
        let data = bytes(self.points.iter().flatten().copied());
        let need = data.len() as u64;
        let buffer = match slot.points.take().filter(|b| b.size() >= need) {
            Some(b) => b,
            None => device.create_buffer(&wgpu::BufferDescriptor { label: Some("winter points"), size: need.next_power_of_two(), usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }),
        };
        queue.write_buffer(&buffer, 0, &data);
        slot.points = Some(buffer);
    }

    fn draw(&self, pipe: &Pipe, pass: &mut wgpu::RenderPass<'_>) -> bool {
        let (Some(slot), Some((made, _))) = (pipe.slots.get(self.slot.load(Ordering::Relaxed)), pipe.made.get()) else { return true };
        let n = self.points.len() as u32;
        pass.set_pipeline(&made.pipelines[self.kind as usize]);
        pass.set_bind_group(0, &slot.group, &[]);
        match (self.kind, &slot.points) {
            (Kind::Ice, _) => pass.draw(0..3, 0..1),
            (Kind::Flakes, Some(b)) if n > 0 => {
                pass.set_vertex_buffer(0, b.slice(..));
                pass.draw(0..4, 0..n);
            }
            (Kind::Pile, Some(b)) if n > 0 => {
                pass.set_vertex_buffer(0, b.slice(..));
                pass.draw(0..n, 0..1);
            }
            _ => {}
        }
        true
    }
}

/// Hands `Paint` to iced's own shader widget: the trait that draws a primitive is not public.
struct Hand(RefCell<Option<Paint>>);

impl shader::Program<Msg> for Hand {
    type State = ();
    type Primitive = Paint;
    fn draw(&self, _: &(), _: mouse::Cursor, _: Rectangle) -> Paint {
        self.0.borrow_mut().take().expect("drawn once")
    }
}

/// What a widget is given to draw with.
struct Brush<'r> {
    renderer: &'r mut iced::Renderer,
    theme: &'r iced::Theme,
    style: &'r renderer::Style,
}

fn paint(to: &mut Brush<'_>, at: Rectangle, what: Paint) {
    let widget: iced::widget::Shader<Msg, Hand> = iced::widget::shader(Hand(RefCell::new(Some(what))));
    let widget: &dyn Widget<Msg, iced::Theme, iced::Renderer> = &widget;
    let node = layout::Node::new(at.size()).move_to(at.position());
    widget.draw(&Tree::new(widget), to.renderer, to.theme, to.style, Layout::new(&node), mouse::Cursor::Unavailable, &at);
}

fn on_gpu(renderer: &iced::Renderer) -> bool {
    matches!(renderer, iced::Renderer::Primary(_))
}

/// Snow without a shader: white, or a blue that shows on a light page.
fn plain(dark: bool, a: f32) -> Color {
    if dark { Color::from_rgba(0.9, 0.96, 1.0, a) } else { Color::from_rgba(0.62, 0.76, 0.9, a) }
}

// -------------------------------------------------------------------------- the widgets

/// The falling snow of one part of the window (whose whole size it has), to lie under its contents.
struct Flakes(Size);

/// How often the snow moves: 60 times a second, half that while another window has the keyboard.
fn beat(focused: bool) -> Duration {
    Duration::from_micros(if focused { 16_000 } else { 33_000 })
}

struct Focus(bool);

impl Widget<Msg, iced::Theme, iced::Renderer> for Flakes {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Focus>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Focus(true))
    }
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }
    fn layout(&mut self, _: &mut Tree, _: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, Length::Fill, Length::Fill)
    }
    fn update(&mut self, tree: &mut Tree, event: &Event, _: Layout<'_>, _: mouse::Cursor, _: &iced::Renderer, _: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>, _: &Rectangle) {
        let focus = tree.state.downcast_mut::<Focus>();
        match event {
            Event::Window(window::Event::Focused) => focus.0 = true,
            Event::Window(window::Event::Unfocused) => focus.0 = false,
            Event::Window(window::Event::RedrawRequested(now)) if SEASON.get().snow => {
                FIELD.with_borrow_mut(|f| f.tick(*now, self.0));
                shell.request_redraw_at(*now + beat(focus.0));
            }
            // What is still being made comes up without anybody moving anything.
            Event::Window(window::Event::RedrawRequested(now)) if later::at_work() => shell.request_redraw_at(*now + beat(false)),
            _ => {}
        }
    }
    fn draw(&self, _: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, _: mouse::Cursor, _: &Rectangle) {
        let season = SEASON.get();
        let b = layout.bounds();
        if !season.snow || b.width < 1.0 || b.height < 1.0 {
            return;
        }
        let points: Vec<[f32; 4]> = FIELD.with_borrow(|f| {
            let near = b.expand(6.0);
            f.flakes.iter().filter(|p| near.contains(iced::Point::new(p.x, p.y))).map(|p| [p.x - b.x, p.y - b.y, p.radius(), 0.28 + 0.6 * p.near]).collect()
        });
        if on_gpu(renderer) {
            let what = Paint { kind: Kind::Flakes, card: Rectangle::with_size(b.size()), radius: 0.0, seed: 0.0, dark: season.dark, strength: 1.0, points, slot: Default::default() };
            paint(&mut Brush { renderer, theme, style }, b, what);
            return;
        }
        for [x, y, r, a] in points {
            let bounds = Rectangle { x: b.x + x - r, y: b.y + y - r, width: r * 2.0, height: r * 2.0 };
            renderer.fill_quad(Quad { bounds, border: Border { radius: r.into(), ..Default::default() }, snap: false, ..Default::default() }, plain(season.dark, a));
        }
    }
}

/// The falling snow, filling what it is laid under. Always mounted: it draws nothing while off.
pub fn flakes<'a>(window: Size) -> El<'a> {
    Element::new(Flakes(window))
}

static NEXT: AtomicU64 = AtomicU64::new(1);

/// A card's own name for its snow, for as long as it stays on the page.
struct Name(u64);

/// A card that ices over and that snow settles on.
pub struct Frost<'a> {
    content: El<'a>,
    radius: f32,
    /// How deep snow gets on it; 0 keeps it off.
    snow: f32,
    ice: f32,
    /// How far inside the content's sides the card itself starts.
    inset: f32,
    key: Option<u64>,
}

/// `content`, a card with corners of `radius`, with ice while that is on. Always wrap, whatever
/// is switched on, so that switching does not rebuild what is inside.
pub fn frost<'a>(content: impl Into<El<'a>>, radius: f32) -> Frost<'a> {
    Frost { content: content.into(), radius, snow: 0.0, ice: 1.0, inset: 0.0, key: None }
}

impl<'a> Frost<'a> {
    /// Snow settles on its top edge, up to `most` px deep.
    pub fn snow(mut self, most: f32) -> Self {
        self.snow = most;
        self
    }

    /// How much ice, 1 being a card's.
    pub fn ice(mut self, strength: f32) -> Self {
        self.ice = strength;
        self
    }

    pub fn inset(mut self, px: f32) -> Self {
        self.inset = px;
        self
    }

    /// Names the card, so its snow is still there when it comes back into view.
    pub fn key(mut self, key: u64) -> Self {
        // Apart from the counted names.
        self.key = Some(key | 1 << 63);
        self
    }

    pub fn el(self) -> El<'a> {
        Element::new(self)
    }

    fn draw_ice(&self, season: Season, seed: f32, card: Rectangle, seen: Rectangle, to: &mut Brush<'_>) {
        if on_gpu(to.renderer) {
            let rel = Rectangle { x: card.x - seen.x, y: card.y - seen.y, ..card };
            let what = Paint { kind: Kind::Ice, card: rel, radius: self.radius, seed, dark: season.dark, strength: self.ice, points: vec![], slot: Default::default() };
            paint(to, seen, what);
        } else {
            let border = Border { color: plain(season.dark, 0.35 * self.ice), width: 1.0, radius: self.radius.into() };
            to.renderer.fill_quad(Quad { bounds: card, border, ..Default::default() }, Color::TRANSPARENT);
        }
    }

    fn draw_snow(&self, season: Season, key: u64, card: Rectangle, viewport: &Rectangle, to: &mut Brush<'_>) {
        // Its top edge is out of sight, so nothing lands on it.
        if card.y < viewport.y || card.y > viewport.y + viewport.height {
            return;
        }
        let shown = Rectangle { y: card.y - SCROLLED.get(), ..card };
        let heights = FIELD.with_borrow_mut(|f| f.place(key, shown, self.radius, self.snow));
        if heights.iter().all(|h| *h < 0.05) {
            return;
        }
        let above = self.snow + 3.0;
        let room = Rectangle { x: card.x, y: card.y - above, width: card.width, height: above + self.radius + LIP + 2.0 };
        let Some(room) = room.intersection(viewport) else { return };
        let columns: Vec<(f32, f32, f32)> = heights.iter().enumerate().map(|(i, h)| ((i as f32 + 0.5) * COLUMN, *h)).filter(|(x, _)| *x < card.width).map(|(x, h)| (x, drop_at(x, card.width, self.radius), h)).collect();
        // Over the card's words and buttons, though it only reaches their upper edge.
        let Brush { renderer, theme, style } = to;
        renderer.with_layer(room, |renderer| {
            if on_gpu(renderer) {
                let (dx, dy) = (card.x - room.x, card.y - room.y);
                let points = columns.iter().flat_map(|&(x, drop, h)| [[x + dx, dy + drop - h - 1.0, -1.0, h], [x + dx, dy + drop + LIP, h + LIP, h]]).collect();
                let rel = Rectangle { x: dx, y: dy, ..card };
                let what = Paint { kind: Kind::Pile, card: rel, radius: self.radius, seed: seed_of(key), dark: season.dark, strength: 1.0, points, slot: Default::default() };
                paint(&mut Brush { renderer, theme, style }, room, what);
            } else {
                for &(x, drop, h) in columns.iter().filter(|c| c.2 > 0.2) {
                    let bounds = Rectangle { x: card.x + x - COLUMN / 2.0, y: card.y + drop - h, width: COLUMN, height: h + 1.0 };
                    renderer.fill_quad(Quad { bounds, snap: false, ..Default::default() }, plain(season.dark, 1.0));
                }
            }
        });
    }
}

/// Makes each card's frost its own.
fn seed_of(key: u64) -> f32 {
    (key % 997) as f32
}

/// How far settled snow hangs over the edge it lies on, at most.
const LIP: f32 = 4.0;

impl<'a> From<Frost<'a>> for El<'a> {
    fn from(f: Frost<'a>) -> Self {
        f.el()
    }
}

impl Widget<Msg, iced::Theme, iced::Renderer> for Frost<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Name>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Name(NEXT.fetch_add(1, Ordering::Relaxed)))
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }
    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }
    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }
    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, op: &mut dyn Operation) {
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, op);
    }
    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>, viewport: &Rectangle) {
        self.content.as_widget_mut().update(&mut tree.children[0], event, layout, cursor, renderer, clipboard, shell, viewport);
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &iced::Renderer) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }
    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, renderer: &iced::Renderer, viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, Msg, iced::Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
        let season = SEASON.get();
        let b = layout.bounds();
        let card = Rectangle { x: b.x + self.inset, width: b.width - 2.0 * self.inset, ..b };
        if card.width < 8.0 || card.height < 4.0 {
            return;
        }
        let key = self.key.unwrap_or(tree.state.downcast_ref::<Name>().0);
        let mut to = Brush { renderer, theme, style };
        // Drawn with the card, not in a layer over it: iced puts words and icons on top.
        if season.ice && self.ice > 0.0
            && let Some(seen) = card.intersection(viewport)
        {
            self.draw_ice(season, seed_of(key), card, seen, &mut to);
        }
        if season.snow && self.snow > 0.0 {
            self.draw_snow(season, key, card, viewport, &mut to);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARD: Rectangle = Rectangle { x: 200.0, y: 400.0, width: 500.0, height: 90.0 };

    fn field() -> Field {
        Field { size: Size::new(900.0, 700.0), ..Default::default() }
    }

    /// `secs` of snowfall on a card.
    fn snowed(f: &mut Field, secs: f32, card: Rectangle) -> Vec<f32> {
        for _ in 0..(secs * 60.0) as usize {
            f.step(1.0 / 60.0);
            f.place(7, card, 22.0, 9.0);
        }
        f.place(7, card, 22.0, 9.0)
    }

    #[test]
    fn snow_piles_up_on_a_card_and_stops() {
        let mut f = field();
        let mean = |h: &[f32]| h.iter().sum::<f32>() / h.len() as f32;
        let early = mean(&snowed(&mut f, 8.0, CARD));
        assert!(early > 0.1, "it starts to show within seconds: {early}");
        let late = snowed(&mut f, 120.0, CARD);
        assert!(mean(&late) > early * 2.0 && mean(&late) > 3.0, "and builds up: {}", mean(&late));
        assert!(late.iter().all(|h| (0.0..=9.0).contains(h)), "never deeper than it may get");
        assert!(late[0] < 1.0 && late[late.len() - 1] < 1.0, "thin at the round corners");
        assert!(late.windows(2).all(|w| (w[0] - w[1]).abs() <= SLOPE + 0.5), "no cliffs");
    }

    #[test]
    fn flakes_fall_onto_a_card_or_behind_it() {
        let mut f = field();
        snowed(&mut f, 30.0, CARD);
        f.step(1.0 / 60.0);
        let inside = Rectangle { y: CARD.y + 24.0, height: CARD.height - 24.0, x: CARD.x + 24.0, width: CARD.width - 48.0 };
        let within: Vec<&Flake> = f.flakes.iter().filter(|p| inside.contains(iced::Point::new(p.x, p.y))).collect();
        assert!(!within.is_empty() && within.iter().all(|p| !p.lands(7)));
    }

    #[test]
    fn a_card_out_of_sight_keeps_its_snow_and_gets_no_more() {
        let mut f = field();
        let before = snowed(&mut f, 40.0, CARD);
        for _ in 0..1200 {
            f.step(1.0 / 60.0);
        }
        assert_eq!(f.place(7, CARD, 22.0, 9.0), before);
    }

    #[test]
    fn old_cards_are_forgotten() {
        let mut f = field();
        for key in 0..(REMEMBERED as u64 + 50) {
            f.step(0.001);
            f.place(key, CARD, 8.0, 5.0);
        }
        f.step(0.001);
        assert!(f.ledges.len() <= REMEMBERED && f.ledges.contains_key(&(REMEMBERED as u64 + 49)));
    }

    #[test]
    fn the_edge_follows_the_round_corner() {
        assert_eq!(drop_at(0.0, 100.0, 20.0), 20.0);
        assert_eq!((drop_at(20.0, 100.0, 20.0), drop_at(50.0, 100.0, 20.0)), (0.0, 0.0));
        assert!((drop_at(5.0, 100.0, 20.0) - drop_at(95.0, 100.0, 20.0)).abs() < 1e-3);
    }

    #[test]
    fn scrolling_adds_up_and_ends_with_the_list() {
        scrolled(30.0, || scrolled(12.0, || assert_eq!(SCROLLED.get(), 42.0)));
        assert_eq!(SCROLLED.get(), 0.0);
    }

    #[test]
    fn the_shader_is_sound() {
        let module = wgpu::naga::front::wgsl::parse_str(include_str!("winter.wgsl")).expect("parses");
        wgpu::naga::valid::Validator::new(wgpu::naga::valid::ValidationFlags::all(), wgpu::naga::valid::Capabilities::empty()).validate(&module).expect("valid");
    }

    #[test]
    fn the_uniform_is_the_size_the_shader_expects() {
        let p = Paint { kind: Kind::Ice, card: CARD, radius: 22.0, seed: 1.0, dark: true, strength: 1.0, points: vec![], slot: Default::default() };
        assert_eq!(p.uniform(Size::new(10.0, 10.0), 1.0, false, 1.0).len(), UNIFORM);
    }
}
