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

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay};
use iced::widget::Id;
use iced::{Border, Color, Element, Event, Length, Point, Rectangle, Size, Vector, keyboard, mouse};
use std::collections::HashMap;
use std::time::{Duration, Instant};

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

/// Pixels per wheel notch, about what Chromium scrolls on Linux.
const WHEEL_STEP: f32 = 110.0;
/// How long one notch glides.
const WHEEL_GLIDE: f32 = 0.2;
const BAR_W: f32 = 6.0;

/// Where a chat's list (one that starts at the bottom) is: `minimap.rs` reads it, and tells it
/// where to go.
#[derive(Clone, Copy, Debug, Default)]
pub struct Track {
    pub key: u64,
    /// Where the list starts in the window.
    pub top: f32,
    pub offset: f32,
    pub view: f32,
    /// Where it is going, or is.
    pub to: f32,
    /// How far it goes.
    pub max: f32,
    /// Room under its last row, in px (see [`spare`]).
    pub spare: f32,
    /// Go there: a place in the list that is to be at its top.
    pub goal: Option<f32>,
}

thread_local! {
    /// Where the lists that keep their place were when they went out of sight, by their keys: how
    /// far they were scrolled, and the last request that was answered.
    static PLACES: std::cell::RefCell<HashMap<u64, (f32, u64)>> = std::cell::RefCell::default();
    /// The chats on screen, by the keys of their lists.
    static TRACKS: std::cell::RefCell<HashMap<u64, Track>> = std::cell::RefCell::default();
}

/// Where the chat's list `key` is. Of one that was not drawn yet nothing is known: another key.
pub fn track(key: u64) -> Track {
    TRACKS.with_borrow(|tracks| tracks.get(&key).copied().unwrap_or_default())
}

/// Has the chat's list `key` go there: a place in it that is to be at its top.
pub fn go(key: u64, to: f32) {
    TRACKS.with_borrow_mut(|tracks| {
        if let Some(track) = tracks.get_mut(&key) {
            track.goal = Some(to);
        }
    });
}

/// So much room there is to be under the last row of the chat's list `key`, from its next layout on.
pub fn spare(key: u64, room: f32) {
    TRACKS.with_borrow_mut(|tracks| tracks.entry(key).or_default().spare = room);
}

/// These chats are on screen now: the others are nowhere.
pub fn tracked(keys: &[u64]) {
    TRACKS.with_borrow_mut(|tracks| tracks.retain(|key, _| keys.contains(key)));
}

/// How long the list takes to a message picked on the map.
const GO: f32 = 0.35;

pub struct SmoothScroll<'a, M, T, R> {
    content: Element<'a, M, T, R>,
    /// A new key (another thread, another page) resets the scroll position.
    key: u64,
    /// Start at the bottom and follow new content while already there.
    bottom: bool,
    bar: Color,
    /// Only as tall as the content, up to the room there is.
    fit: bool,
    show: Option<Show>,
    /// Back in sight, it is where it was.
    keeps: bool,
    /// What it stands on. The bar stays while there is more than fits, and the text fades into
    /// this where more of it follows.
    paper: Option<Color>,
    seek: Option<Seek>,
    /// Something is dragged over it: near its upper and its lower edge it moves by itself.
    pulls: bool,
}

impl<'a, M, T, R> SmoothScroll<'a, M, T, R> {
    fn new(content: impl Into<Element<'a, M, T, R>>, key: u64, bar: Color) -> Self {
        Self { content: content.into(), key, bottom: false, bar, fit: false, show: None, keeps: false, paper: None, seek: None, pulls: false }
    }
}

/// So near to its edge a list is pulled along, and this fast at the edge itself, in px a second.
const EDGE: f32 = 44.0;
const PULLED: f32 = 720.0;

/// How fast a list in `bounds` moves while something is dragged over it at the height `y`.
fn pull(y: f32, bounds: Rectangle) -> f32 {
    let edge = EDGE.min(bounds.height / 4.0);
    let near = |gap: f32| ((edge - gap) / edge).clamp(0.0, 1.0);
    PULLED * (near(bounds.y + bounds.height - y) - near(y - bounds.y))
}

/// How far the text fades there.
const FADE: f32 = 24.0;

/// A part of the content that has a name (a container's `id`) is to come into sight.
#[derive(Clone, Debug)]
pub struct Seek {
    /// Another number for each request.
    pub n: u64,
    /// The first of these that the content has.
    pub names: Vec<Id>,
    /// It comes into the middle, with a ring of this color around it that pulses. `None`: there is
    /// no ring, and the list moves no further than it takes.
    pub ring: Option<Color>,
    /// The ring stands, and the way there is no glide (calm mode).
    pub still: bool,
}

/// One pulse of the ring in the Electron app (`settings-search-target-pulse`), and how many there
/// are.
const PULSE: f32 = 0.65;
const PULSES: f32 = 2.0;

/// How strong the ring is after `secs`. `None`: it is over.
fn ring(secs: f32, still: bool) -> Option<f32> {
    let turn = secs / PULSE;
    (turn < PULSES).then(|| if still { 1.0 } else { 0.5 - 0.5 * (turn * std::f32::consts::TAU).cos() })
}

/// Where in the content the containers with these names are.
pub(crate) struct Find<'a> {
    pub names: &'a [Id],
    pub found: Vec<Option<Rectangle>>,
}

impl Operation for Find<'_> {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if let Some(at) = id.and_then(|id| self.names.iter().position(|name| name == id)) {
            self.found[at].get_or_insert(bounds);
        }
    }
}

impl<'a> Find<'a> {
    pub(crate) fn of(names: &'a [Id]) -> Self {
        Self { names, found: vec![None; names.len()] }
    }

    pub(crate) fn first(self) -> Option<Rectangle> {
        self.found.into_iter().flatten().next()
    }
}

/// One of the boxes that the content lays out is to come into sight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Show {
    /// Another number for each request.
    pub n: u64,
    /// The place of the box among the others.
    pub at: usize,
    /// One of those within it, by its place there.
    pub within: Option<usize>,
    pub to: To,
    /// Without a glide.
    pub at_once: bool,
}

/// Where a box comes to stand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum To {
    /// Anywhere in sight, by the shortest way.
    Sight,
    Top,
    Middle,
}

impl Show {
    fn sight((n, at): (u64, usize)) -> Show {
        Show { n, at, within: None, to: To::Sight, at_once: false }
    }

    /// Where it is in the content.
    fn find(&self, content: &layout::Node) -> Option<Rectangle> {
        let outer = content.children().get(self.at)?;
        let Some(within) = self.within else { return Some(outer.bounds()) };
        Some(outer.children().get(within)?.bounds() + (outer.bounds().position() - Point::ORIGIN))
    }
}

struct ScrollState {
    key: u64,
    init: bool,
    /// Where the glide is heading; `glide` eases from the old offset to it.
    target: f32,
    glide: Tween,
    content_h: f32,
    view_h: f32,
    last_scroll: Option<Instant>,
    /// Dragging the scrollbar thumb: cursor y and offset when grabbed.
    drag: Option<(f32, f32)>,
    bar_hover: bool,
    /// Where the list starts in the window, as laid out last.
    top: f32,
    /// The last request to bring a box into sight that was answered.
    asked: u64,
    keeps: bool,
    /// The last [`Seek`] that was answered, and what it found, with the time the ring began.
    sought: u64,
    ring: Option<(Rectangle, Instant)>,
    /// When something that is dragged moved it last.
    pulled: Option<Instant>,
}

impl Default for ScrollState {
    fn default() -> Self {
        Self {
            key: 0,
            init: false,
            target: 0.0,
            glide: Tween::at_rest(0.0),
            content_h: 0.0,
            view_h: 0.0,
            last_scroll: None,
            drag: None,
            bar_hover: false,
            top: 0.0,
            asked: 0,
            keeps: false,
            sought: 0,
            ring: None,
            pulled: None,
        }
    }
}

impl Drop for ScrollState {
    fn drop(&mut self) {
        self.leave();
    }
}

/// Whether the wheel, moving a list by `by`, still moves it: at its end the turn is for what the
/// list lies in.
fn turns(target: f32, max: f32, by: f32) -> bool {
    if by < 0.0 { target > 0.0 } else { target < max }
}

/// Where a list scrolled to `offset`, `view` tall, has to scroll so that what lies at `at` in it,
/// `height` tall, is in sight: no further than it takes, and nowhere (`None`) if it is already.
fn nearest(offset: f32, view: f32, at: f32, height: f32) -> Option<f32> {
    if at < offset {
        Some(at)
    } else if at + height > offset + view {
        Some(at + height - view)
    } else {
        None
    }
}

impl ScrollState {
    /// The list goes out of sight.
    fn leave(&self) {
        if self.keeps {
            let _ = PLACES.try_with(|places| {
                let mut places = places.borrow_mut();
                if places.len() >= 500 {
                    places.clear();
                }
                places.insert(self.key, (self.target, self.asked));
            });
        }
    }
    fn max(&self) -> f32 {
        (self.content_h - self.view_h).max(0.0)
    }
    fn offset(&self) -> f32 {
        self.glide.value().clamp(0.0, self.max())
    }
    fn jump(&mut self, to: f32) {
        let to = to.clamp(0.0, self.max());
        self.target = to;
        self.glide = Tween::at_rest(to);
    }
    fn glide_to(&mut self, to: f32, dur: f32) {
        let to = to.clamp(0.0, self.max());
        self.target = to;
        let from = self.offset();
        self.glide = Tween { from, to, start: Instant::now(), dur };
    }
    /// Where the list has to scroll for a box in it. `None`: nowhere.
    fn way(&self, to: To, at: Rectangle) -> Option<f32> {
        match to {
            To::Sight => nearest(self.offset(), self.view_h, at.y, at.height.min(self.view_h)),
            To::Top => Some(at.y),
            To::Middle => Some(at.y + (at.height - self.view_h) / 2.0),
        }
    }
    /// Brings a row into sight (`y` as the row is laid out in the window), at once.
    fn show(&mut self, y: f32, height: f32) {
        if let Some(to) = nearest(self.target, self.view_h, y - self.top, height) {
            self.jump(to);
        }
    }
    fn thumb(&self, bounds: Rectangle) -> Option<Rectangle> {
        let max = self.max();
        if max <= 1.0 {
            return None;
        }
        let h = (self.view_h * self.view_h / self.content_h).max(32.0).min(self.view_h);
        let y = bounds.y + self.offset() / max * (self.view_h - h);
        Some(Rectangle { x: bounds.x + bounds.width - BAR_W - 3.0, y, width: BAR_W, height: h })
    }
}

pub fn smooth_scroll<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(
    content: impl Into<Element<'a, M, T, R>>,
    key: u64,
    bottom: bool,
    bar: Color,
) -> Element<'a, M, T, R> {
    Element::new(SmoothScroll { bottom, ..SmoothScroll::new(content, key, bar) })
}

/// [`smooth_scroll`] over a page that is shown at a part of it.
pub fn smooth_scroll_seek<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(content: impl Into<Element<'a, M, T, R>>, key: u64, bar: Color, seek: Option<Seek>) -> Element<'a, M, T, R> {
    Element::new(SmoothScroll { seek, ..SmoothScroll::new(content, key, bar) })
}

/// [`smooth_scroll`] that is only as tall as its content and scrolls once it runs out of room.
pub fn smooth_scroll_fit<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(content: impl Into<Element<'a, M, T, R>>, key: u64, bar: Color) -> Element<'a, M, T, R> {
    Element::new(SmoothScroll { fit: true, ..SmoothScroll::new(content, key, bar) })
}

/// [`smooth_scroll`], or [`smooth_scroll_fit`], over which something is dragged (`pulls`), or in
/// which something is to be seen.
pub fn smooth_scroll_pulled<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(content: impl Into<Element<'a, M, T, R>>, key: u64, bar: Color, fit: bool, pulls: bool, seek: Option<Seek>) -> Element<'a, M, T, R> {
    Element::new(SmoothScroll { fit, pulls, seek, ..SmoothScroll::new(content, key, bar) })
}

/// [`smooth_scroll_fit`] over a text that is to be read to its end: that there is more of it can be
/// seen without a try. `paper`: the color it stands on.
pub fn smooth_scroll_whole<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(content: impl Into<Element<'a, M, T, R>>, key: u64, bar: Color, paper: Color) -> Element<'a, M, T, R> {
    Element::new(SmoothScroll { fit: true, paper: Some(paper), ..SmoothScroll::new(content, key, bar) })
}

/// [`smooth_scroll`] over boxes laid out by `content` itself (`stacked.rs`): a new number in
/// `show` glides to the box at that place.
pub fn smooth_scroll_to<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(content: impl Into<Element<'a, M, T, R>>, key: u64, bar: Color, show: (u64, usize)) -> Element<'a, M, T, R> {
    Element::new(SmoothScroll { show: Some(Show::sight(show)), ..SmoothScroll::new(content, key, bar) })
}

/// [`smooth_scroll`] over a list that is laid out as several boxes, which goes to one of them. It
/// starts there when it comes into sight, and is where it was when it does so once more. `fit`: it
/// is only as tall as its content.
pub fn smooth_scroll_show<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(content: impl Into<Element<'a, M, T, R>>, key: u64, bar: Color, show: Option<Show>, fit: bool) -> Element<'a, M, T, R> {
    Element::new(SmoothScroll { fit, show, keeps: true, ..SmoothScroll::new(content, key, bar) })
}

/// [`smooth_scroll_fit`] over a list of rows: a new number in `show` brings the row at that place
/// into sight.
pub fn smooth_scroll_fit_to<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(content: impl Into<Element<'a, M, T, R>>, key: u64, bar: Color, show: (u64, usize)) -> Element<'a, M, T, R> {
    Element::new(SmoothScroll { fit: true, show: Some(Show::sight(show)), ..SmoothScroll::new(content, key, bar) })
}

fn shift(cursor: mouse::Cursor, bounds: Rectangle, offset: f32) -> mouse::Cursor {
    let moved = |p: Point| Point::new(p.x, p.y + offset);
    match cursor {
        mouse::Cursor::Available(p) if bounds.contains(p) => mouse::Cursor::Available(moved(p)),
        // What lies over the list has the pointer: it is still told where that is.
        mouse::Cursor::Levitating(p) if bounds.contains(p) => mouse::Cursor::Levitating(moved(p)),
        _ => mouse::Cursor::Unavailable,
    }
}

impl<M, T, R: iced::advanced::Renderer> Widget<M, T, R> for SmoothScroll<'_, M, T, R> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<ScrollState>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(ScrollState::default())
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }
    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, if self.fit { Length::Shrink } else { Length::Fill })
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &R, limits: &layout::Limits) -> layout::Node {
        let max = limits.max();
        let child_limits = layout::Limits::new(Size::ZERO, Size::new(max.width, f32::INFINITY));
        let child = self.content.as_widget_mut().layout(&mut tree.children[0], renderer, &child_limits);
        let size = limits.resolve(Length::Fill, if self.fit { Length::Shrink } else { Length::Fill }, child.size());
        if self.fit && max.height.is_infinite() {
            // Only asked how tall it would be (`stacked.rs`): where it is scrolled to stays.
            return layout::Node::with_children(size, vec![child]);
        }
        let st = tree.state.downcast_mut::<ScrollState>();
        let old_max = st.max();
        let was_at_bottom = st.target >= old_max - 8.0;
        st.content_h = child.size().height + if self.bottom { TRACKS.with_borrow(|tracks| tracks.get(&self.key).map_or(0.0, |track| track.spare)) } else { 0.0 };
        st.view_h = size.height;
        let new_max = st.max();
        let fresh = !st.init || st.key != self.key;
        if fresh {
            st.leave();
            st.init = true;
            (st.key, st.keeps) = (self.key, self.keeps);
            st.drag = None;
            let kept = PLACES.with_borrow(|places| places.get(&self.key).copied()).filter(|_| self.keeps);
            st.jump(kept.map_or(if self.bottom { new_max } else { 0.0 }, |(at, _)| at));
            st.asked = self.show.map_or(0, |show| show.n);
            if let Some(show) = self.show.filter(|show| show.to != To::Sight && kept.is_none_or(|(_, asked)| asked != show.n))
                && let Some(to) = show.find(&child).and_then(|room| st.way(show.to, room))
            {
                st.jump(to);
            }
        } else if self.bottom && was_at_bottom && new_max > old_max + 0.5 {
            // Follow growing content (streamed text) with a short glide.
            if st.glide.running() || new_max - old_max > 4.0 {
                st.glide_to(new_max, 0.16);
            } else {
                st.jump(new_max);
            }
        } else if st.target > new_max {
            st.jump(new_max);
        }
        if let Some(show) = self.show
            && show.n != st.asked
        {
            st.asked = show.n;
            if let Some(to) = show.find(&child).and_then(|room| st.way(show.to, room)) {
                if show.at_once { st.jump(to) } else { st.glide_to(to, 0.2) }
            }
        }
        if fresh {
            st.ring = None;
        }
        if let Some(seek) = self.seek.as_ref().filter(|seek| seek.n != st.sought) {
            st.sought = seek.n;
            let mut find = Find::of(&seek.names);
            self.content.as_widget_mut().operate(&mut tree.children[0], Layout::new(&child), renderer, &mut find);
            let st = tree.state.downcast_mut::<ScrollState>();
            if let Some(room) = find.first() {
                st.ring = seek.ring.map(|_| (room, Instant::now()));
                if let Some(to) = st.way(if seek.ring.is_some() { To::Middle } else { To::Sight }, room) {
                    if fresh || seek.still { st.jump(to) } else { st.glide_to(to, GO) }
                }
            }
        }
        layout::Node::with_children(size, vec![child])
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &R, op: &mut dyn Operation) {
        if let Some(child) = layout.children().next() {
            self.content.as_widget_mut().operate(&mut tree.children[0], child, renderer, op);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &R,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        {
            // The scrollbar comes first: grabbing it must not click what is under it.
            let st = tree.state.downcast_mut::<ScrollState>();
            st.top = bounds.y;
            let thumb = st.thumb(bounds);
            let grab_zone = thumb.map(|t| Rectangle { x: t.x - 6.0, width: t.width + 9.0, y: bounds.y, height: bounds.height });
            match event {
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                    if let (Some(p), Some(zone), Some(th)) = (cursor.position(), grab_zone, thumb) && zone.contains(p) {
                        if !th.contains(p) {
                            // Click on the track: jump there, then drag from the thumb's middle.
                            let max = st.max();
                            let frac = ((p.y - bounds.y - th.height / 2.0) / (st.view_h - th.height)).clamp(0.0, 1.0);
                            st.glide_to(frac * max, 0.18);
                        }
                        st.drag = Some((p.y, st.target));
                        st.last_scroll = Some(Instant::now());
                        shell.capture_event();
                        shell.request_redraw();
                        return;
                    }
                }
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if st.drag.is_some() => {
                    st.drag = None;
                    shell.capture_event();
                    return;
                }
                Event::Mouse(mouse::Event::CursorMoved { position }) => {
                    if let (Some((y0, off0)), Some(th)) = (st.drag, thumb) {
                        let travel = (st.view_h - th.height).max(1.0);
                        st.jump(off0 + (position.y - y0) / travel * st.max());
                        st.last_scroll = Some(Instant::now());
                        shell.request_redraw();
                        shell.capture_event();
                        return;
                    }
                    let over = grab_zone.is_some_and(|z| z.contains(*position));
                    if over != st.bar_hover {
                        st.bar_hover = over;
                        if over {
                            st.last_scroll = Some(Instant::now());
                        }
                        shell.request_redraw();
                    }
                }
                _ => {}
            }
        }

        let offset = tree.state.downcast_ref::<ScrollState>().offset();
        let child_viewport = Rectangle { y: bounds.y + offset, ..bounds };
        if let Some(child) = layout.children().next() {
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                child,
                shift(cursor, bounds, offset),
                renderer,
                clipboard,
                shell,
                &child_viewport,
            );
        }
        let st = tree.state.downcast_mut::<ScrollState>();
        if self.bottom && is_redraw(event) {
            let Track { goal, spare, .. } = track(self.key);
            if let Some(to) = goal {
                st.glide_to(to, GO);
                st.last_scroll = Some(Instant::now());
            }
            let now = Track { key: self.key, top: bounds.y, offset: st.offset(), view: st.view_h, to: st.target, max: st.max(), spare, goal: None };
            TRACKS.with_borrow_mut(|tracks| tracks.insert(self.key, now));
        }
        // With something dragged over it the layer that shows this has the pointer.
        let over = if self.pulls { cursor.land() } else { cursor };
        match event {
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if over.is_over(bounds) && !shell.is_event_captured() => {
                let by = match delta {
                    mouse::ScrollDelta::Lines { y, .. } | mouse::ScrollDelta::Pixels { y, .. } => -y,
                };
                if st.max() <= 0.0 || (self.fit && !turns(st.target, st.max(), by)) {
                    return;
                }
                match delta {
                    // A wheel notch glides; quick notches chain into one smooth move.
                    mouse::ScrollDelta::Lines { y, .. } => {
                        let to = st.target - y * WHEEL_STEP;
                        st.glide_to(to, WHEEL_GLIDE);
                    }
                    // Touchpads already send smooth deltas: follow the fingers 1:1.
                    mouse::ScrollDelta::Pixels { y, .. } => {
                        let to = st.target - y;
                        st.jump(to);
                    }
                }
                st.last_scroll = Some(Instant::now());
                shell.capture_event();
                shell.request_redraw();
            }
            e if is_redraw(e) => {
                let still = self.seek.as_ref().is_some_and(|seek| seek.still);
                st.ring = st.ring.filter(|(_, since)| ring(since.elapsed().as_secs_f32(), still).is_some());
                let pull = over.position_over(bounds).filter(|_| self.pulls).map_or(0.0, |p| pull(p.y, bounds));
                let pulled = pull != 0.0 && turns(st.target, st.max(), pull);
                if pulled {
                    let now = Instant::now();
                    let secs = st.pulled.replace(now).map_or(0.0, |last| now.duration_since(last).as_secs_f32().min(0.05));
                    st.jump(st.target + pull * secs);
                    st.last_scroll = Some(now);
                } else {
                    st.pulled = None;
                }
                if st.glide.running() || st.ring.is_some() || pulled {
                    shell.request_redraw();
                } else if st.last_scroll.is_some_and(|s| s.elapsed() < Duration::from_millis(1500)) || st.drag.is_some() {
                    // The scrollbar fades out; a slower redraw is enough for that.
                    shell.request_redraw_at(Instant::now() + Duration::from_millis(32));
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &R) -> mouse::Interaction {
        let bounds = layout.bounds();
        let st = tree.state.downcast_ref::<ScrollState>();
        if st.drag.is_some() || st.bar_hover {
            return mouse::Interaction::Idle;
        }
        match layout.children().next() {
            Some(child) => self.content.as_widget().mouse_interaction(&tree.children[0], child, shift(cursor, bounds, st.offset()), viewport, renderer),
            None => mouse::Interaction::None,
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &R,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, T, R>> {
        let offset = tree.state.downcast_ref::<ScrollState>().offset();
        let bounds = layout.bounds();
        let child = layout.children().next()?;
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            child,
            renderer,
            &bounds.intersection(viewport).unwrap_or(*viewport),
            translation - Vector::new(0.0, offset),
        )
    }

    fn draw(&self, tree: &Tree, renderer: &mut R, theme: &T, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let bounds = layout.bounds();
        // A list in a list shows no more than what is in sight of the outer one.
        let Some(seen) = bounds.intersection(viewport) else { return };
        let st = tree.state.downcast_ref::<ScrollState>();
        let Some(child) = layout.children().next() else { return };
        let offset = st.offset();
        let child_viewport = Rectangle { y: seen.y + offset, ..seen };
        renderer.with_layer(seen, |renderer| {
            renderer.with_translation(Vector::new(0.0, -offset), |renderer| {
                crate::winter::scrolled(offset, || self.content.as_widget().draw(&tree.children[0], renderer, theme, style, child, shift(cursor, bounds, offset), &child_viewport));
            });
        });
        if let Some(seek) = &self.seek
            && let Some(ink) = seek.ring
            && let Some((room, since)) = st.ring
            && let Some(on) = ring(since.elapsed().as_secs_f32(), seek.still)
        {
            let around = Rectangle { x: bounds.x + room.x, y: bounds.y + room.y - offset, ..room }.expand(2.0 * on);
            let border = Border { color: Color { a: ink.a * 0.7 * on, ..ink }, width: 2.0 * on, radius: 12.0.into() };
            renderer.with_layer(seen, |renderer| renderer.fill_quad(Quad { bounds: around, border, snap: false, ..Default::default() }, Color::TRANSPARENT));
        }
        if let Some(paper) = self.paper {
            // The nearer the end, the less it fades.
            let depth = |hidden: f32| (hidden / FADE).clamp(0.0, 1.0);
            for (hidden, top) in [(offset, true), (st.max() - offset, false)] {
                if hidden < 1.0 {
                    continue;
                }
                let edge = Rectangle { y: if top { bounds.y } else { bounds.y + bounds.height - FADE }, height: FADE, ..bounds };
                let (over, clear) = (Color { a: paper.a * depth(hidden), ..paper }, Color { a: 0.0, ..paper });
                let (from, to) = if top { (over, clear) } else { (clear, over) };
                let ink = iced::gradient::Linear::new(iced::Radians(std::f32::consts::PI)).add_stop(0.0, from).add_stop(1.0, to);
                renderer.with_layer(seen, |renderer| renderer.fill_quad(Quad { bounds: edge, snap: false, ..Default::default() }, iced::Gradient::from(ink)));
            }
        }
        if let Some(th) = st.thumb(bounds) {
            let since = st.last_scroll.map(|s| s.elapsed().as_secs_f32()).unwrap_or(9.0);
            let held = st.drag.is_some() || st.bar_hover;
            let alpha = if held || self.paper.is_some() || since < 0.9 { 1.0 } else { (1.0 - (since - 0.9) / 0.5).clamp(0.0, 1.0) };
            if alpha > 0.0 {
                renderer.with_layer(seen, |renderer| {
                    renderer.fill_quad(
                        Quad { bounds: th, border: Border { radius: (BAR_W / 2.0).into(), ..Default::default() }, snap: false, ..Default::default() },
                        Color { a: self.bar.a * alpha * if held { 1.4 } else { 1.0 }, ..self.bar },
                    );
                });
            }
        }
    }
}

// ------------------------------------------------------------------------ Hover

/// Draws a fading background behind its content: `hover` while the cursor is
/// over it and `selected` (with an optional border) while `active`.
pub struct Hover<'a, M, T, R> {
    content: Element<'a, M, T, R>,
    base: Option<(Color, Option<Color>, iced::Shadow)>,
    hover: Color,
    selected: Option<(Color, Option<Color>)>,
    active: bool,
    radius: f32,
    /// A menu row: what Enter runs while the keyboard has lit it (see [`Keys`]).
    runs: Option<M>,
}

struct HoverState {
    over: bool,
    hover: Tween,
    active: Tween,
    init: bool,
    /// A menu row: lit at once instead of faded, and within the keyboard's reach.
    row: bool,
    /// Lit from the keyboard.
    lit: bool,
    /// The keyboard has the highlight: the row under a resting mouse is not lit.
    mute: bool,
    /// The row of the choice in effect, where the keyboard starts from.
    chosen: bool,
    /// Where it was laid out last, to scroll it into sight.
    bounds: Rectangle,
    /// What it runs, whatever the message type.
    runs: Option<Box<dyn std::any::Any>>,
}

pub fn hover<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(
    content: impl Into<Element<'a, M, T, R>>,
    hover: Color,
    radius: f32,
) -> Hover<'a, M, T, R> {
    Hover { content: content.into(), base: None, hover, selected: None, active: false, radius, runs: None }
}

impl<'a, M, T, R> Hover<'a, M, T, R> {
    /// What the content always sits on. The hover fades in over it (a background of the content's
    /// own would hide the hover).
    pub fn base(mut self, bg: Color, border: Option<Color>, shadow: iced::Shadow) -> Self {
        self.base = Some((bg, border, shadow));
        self
    }

    /// Background (and border) shown while `active`; fades when it changes.
    pub fn selected(mut self, active: bool, bg: Color, border: Option<Color>) -> Self {
        self.active = active;
        self.selected = Some((bg, border));
        self
    }

    /// Makes this a row of a menu: lit at once like the Electron app's, and run by Enter while
    /// the keyboard has lit it (inside [`keys`]). `None` leaves it as it was.
    pub fn runs(mut self, msg: impl Into<Option<M>>) -> Self {
        self.runs = msg.into();
        self
    }
}

impl<M: Clone + 'static, T, R> Hover<'_, M, T, R> {
    fn boxed(&self) -> Option<Box<dyn std::any::Any>> {
        self.runs.clone().map(|m| Box::new(m) as Box<dyn std::any::Any>)
    }
}

impl<'a, M: Clone + 'static, T: 'a, R: iced::advanced::Renderer + 'a> From<Hover<'a, M, T, R>> for Element<'a, M, T, R> {
    fn from(h: Hover<'a, M, T, R>) -> Self {
        Element::new(h)
    }
}

const HOVER_IN: f32 = 0.1;
const HOVER_OUT: f32 = 0.22;

impl<M: Clone + 'static, T, R: iced::advanced::Renderer> Widget<M, T, R> for Hover<'_, M, T, R> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<HoverState>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(HoverState {
            over: false,
            hover: Tween::at_rest(0.0),
            active: Tween::at_rest(if self.active { 1.0 } else { 0.0 }),
            init: true,
            row: self.runs.is_some(),
            lit: false,
            mute: false,
            chosen: self.active,
            bounds: Rectangle::default(),
            runs: self.boxed(),
        })
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }
    fn diff(&self, tree: &mut Tree) {
        let st = tree.state.downcast_mut::<HoverState>();
        if st.init {
            st.init = false;
            st.active = Tween::at_rest(if self.active { 1.0 } else { 0.0 });
        } else {
            st.active.set(if self.active { 1.0 } else { 0.0 }, 0.18);
        }
        (st.row, st.chosen, st.runs) = (self.runs.is_some(), self.active, self.boxed());
        tree.diff_children(std::slice::from_ref(&self.content));
    }
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }
    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }
    fn layout(&mut self, tree: &mut Tree, renderer: &R, limits: &layout::Limits) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &R, op: &mut dyn Operation) {
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, op);
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &R,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(&mut tree.children[0], event, layout, cursor, renderer, clipboard, shell, viewport);
        let st = tree.state.downcast_mut::<HoverState>();
        let bounds = layout.bounds();
        st.bounds = bounds;
        let moved = matches!(
            event,
            Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft | mouse::Event::WheelScrolled { .. }) | Event::Window(iced::window::Event::Unfocused)
        );
        let drawn = is_redraw(event);
        // What lies under a resting pointer changes, too, when things around it come and go. In a
        // menu only the mouse that moves takes the highlight from the keyboard.
        if moved || drawn && !st.row {
            let over = cursor.position().is_some_and(|p| bounds.contains(p) && viewport.contains(p));
            if over != st.over {
                st.over = over;
                st.hover.set(if over { 1.0 } else { 0.0 }, if over { HOVER_IN } else { HOVER_OUT });
                shell.request_redraw();
            }
        }
        if drawn && (st.hover.running() || st.active.running()) {
            shell.request_redraw();
        }
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &R) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }
    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &R,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, T, R>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
    fn draw(&self, tree: &Tree, renderer: &mut R, theme: &T, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let st = tree.state.downcast_ref::<HoverState>();
        let bounds = layout.bounds();
        let radius = self.radius.min(bounds.height / 2.0).min(bounds.width / 2.0);
        if let Some((bg, border, shadow)) = self.base {
            let border = match border {
                Some(b) => Border { color: crate::theme::edge(bg, b), width: 1.0, radius: radius.into() },
                None => Border { radius: radius.into(), ..Default::default() },
            };
            renderer.fill_quad(Quad { bounds, border, shadow, snap: false }, bg);
        }
        let a = st.active.value();
        if let Some((bg, border)) = self.selected && a > 0.001 {
            let border = border.map(|b| Border { color: crate::theme::edge(bg, Color { a: b.a * a, ..b }), width: 1.0, radius: radius.into() });
            renderer.fill_quad(
                Quad { bounds, border: border.unwrap_or(Border { radius: radius.into(), ..Default::default() }), snap: false, ..Default::default() },
                Color { a: bg.a * a, ..bg },
            );
        }
        // A menu's row is lit or not, as the Electron app's: one row at a time, the keyboard's
        // while the keyboard has the highlight.
        let h = if st.row { f32::from(u8::from(st.lit || (st.over && !st.mute))) } else { st.hover.value() };
        if h > 0.001 {
            renderer.fill_quad(
                Quad { bounds, border: Border { radius: radius.into(), ..Default::default() }, snap: false, ..Default::default() },
                Color { a: self.hover.a * h, ..self.hover },
            );
        }
        self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
    }
}

// -------------------------------------------------------------------------- Keys

/// A menu the keyboard can walk: the down and up arrows light its rows one after the other
/// (round and round, as the Electron app's menus do) and Enter runs the lit one. A row is a
/// [`Hover`] that was told what it runs; a list that scrolls follows the lit row. Moving the mouse
/// hands the highlight back to it. While it is on screen it takes those keys before anything
/// under it, so it belongs around pop-ups only.
pub struct Keys<'a, M, T, R> {
    content: Element<'a, M, T, R>,
    /// What the left arrow does.
    left: Option<M>,
}

pub fn keys<'a, M: Clone + 'static, T: 'a, R: iced::advanced::Renderer + 'a>(content: impl Into<Element<'a, M, T, R>>) -> Element<'a, M, T, R> {
    keys_left(content, None)
}

/// The same, with something to do for the left arrow.
pub fn keys_left<'a, M: Clone + 'static, T: 'a, R: iced::advanced::Renderer + 'a>(content: impl Into<Element<'a, M, T, R>>, left: Option<M>) -> Element<'a, M, T, R> {
    Element::new(Keys { content: content.into(), left })
}

/// The menu rows under `tree` in the order they are laid out, each with the scrolling list it is
/// in (its place in `scrolls`).
fn gather<'t>(tree: &'t mut Tree, mut within: Option<usize>, rows: &mut Vec<(&'t mut HoverState, Option<usize>)>, scrolls: &mut Vec<&'t mut ScrollState>) {
    if tree.tag == tree::Tag::of::<HoverState>() {
        let st = tree.state.downcast_mut::<HoverState>();
        if st.row {
            rows.push((st, within));
            return;
        }
    } else if tree.tag == tree::Tag::of::<ScrollState>() {
        scrolls.push(tree.state.downcast_mut::<ScrollState>());
        within = Some(scrolls.len() - 1);
    }
    for child in &mut tree.children {
        gather(child, within, rows, scrolls);
    }
}

/// The row an arrow key lights among `n`: one on from `at` (the row lit, under the mouse or
/// chosen), round the ends; with none to start from, the first going down and the last going up.
fn next_row(at: Option<usize>, n: usize, by: i32) -> Option<usize> {
    if n == 0 {
        return None;
    }
    Some(match at {
        Some(i) => (i as i32 + by).rem_euclid(n as i32) as usize,
        None if by > 0 => 0,
        None => n - 1,
    })
}

/// Lights the next row under `tree` and brings it into sight. `false`: there are no rows.
fn light(tree: &mut Tree, by: i32) -> bool {
    let (mut rows, mut scrolls) = (Vec::new(), Vec::new());
    gather(tree, None, &mut rows, &mut scrolls);
    let at = rows.iter().position(|(r, _)| r.lit).or_else(|| rows.iter().position(|(r, _)| r.over && !r.mute)).or_else(|| rows.iter().position(|(r, _)| r.chosen));
    let Some(next) = next_row(at, rows.len(), by) else { return false };
    for (row, _) in &mut rows {
        (row.lit, row.mute) = (false, true);
    }
    let (row, scroll) = &mut rows[next];
    row.lit = true;
    if let Some(scroll) = *scroll {
        scrolls[scroll].show(row.bounds.y, row.bounds.height);
    }
    true
}

/// Gives the highlight back to the mouse. `true`: the keyboard had it.
fn unlight(tree: &mut Tree) -> bool {
    let (mut rows, mut scrolls) = (Vec::new(), Vec::new());
    gather(tree, None, &mut rows, &mut scrolls);
    let had = rows.iter().any(|(r, _)| r.lit || r.mute);
    for (row, _) in &mut rows {
        (row.lit, row.mute) = (false, false);
    }
    had
}

impl<M: Clone + 'static, T, R: iced::advanced::Renderer> Widget<M, T, R> for Keys<'_, M, T, R> {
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
    fn layout(&mut self, tree: &mut Tree, renderer: &R, limits: &layout::Limits) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &R, op: &mut dyn Operation) {
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, op);
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &R,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        use keyboard::key::Named;
        if let Event::Keyboard(keyboard::Event::KeyPressed { key: keyboard::Key::Named(key), modifiers, .. }) = event
            && !shell.is_event_captured()
            && !modifiers.command()
            && !modifiers.alt()
        {
            match key {
                Named::ArrowDown | Named::ArrowUp => {
                    if light(&mut tree.children[0], if *key == Named::ArrowDown { 1 } else { -1 }) {
                        shell.request_redraw();
                        shell.capture_event();
                        return;
                    }
                }
                Named::ArrowLeft => {
                    if let Some(msg) = &self.left {
                        shell.publish(msg.clone());
                        shell.capture_event();
                        return;
                    }
                }
                Named::Enter => {
                    let (mut rows, mut scrolls) = (Vec::new(), Vec::new());
                    gather(&mut tree.children[0], None, &mut rows, &mut scrolls);
                    let runs = rows.iter().find(|(r, _)| r.lit).and_then(|(r, _)| r.runs.as_ref()).and_then(|m| m.downcast_ref::<M>()).cloned();
                    if let Some(msg) = runs {
                        shell.publish(msg);
                        shell.capture_event();
                        return;
                    }
                }
                _ => {}
            }
        }
        self.content.as_widget_mut().update(&mut tree.children[0], event, layout, cursor, renderer, clipboard, shell, viewport);
        if matches!(event, Event::Mouse(mouse::Event::CursorMoved { .. })) && unlight(&mut tree.children[0]) {
            shell.request_redraw();
        }
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &R) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }
    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &R,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, T, R>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
    fn draw(&self, tree: &Tree, renderer: &mut R, theme: &T, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
    }
}

// ------------------------------------------------------------------------ Reveal

/// Fades and rises its content in when it first appears, or when `key` changes. Popovers and
/// dialogs grow instead, as the Electron app's do.
pub struct Reveal<'a, M, T, R> {
    content: Element<'a, M, T, R>,
    /// The surface color the content sits on; a veil of it fades away to fake opacity.
    veil: Color,
    radius: f32,
    rise: f32,
    duration: f32,
    key: u64,
    /// Grows from this share of its size about a point of its box (0..1 each way), on the
    /// Electron app's curve.
    grows: Option<(f32, f32, f32)>,
    still: bool,
    /// What it shows, by a name of its own ([`Reveal::id`]).
    id: Option<u64>,
    /// How far the fade and the rise are at each share of their time.
    curve: fn(f32) -> f32,
}

struct RevealState {
    start: Instant,
    key: u64,
    /// It was whole when it appeared: nothing plays.
    done: bool,
}

static VEILS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// When each named entrance began, and the page they are on.
static ARRIVED: std::sync::Mutex<Option<(u64, std::collections::HashMap<u64, Instant>)>> = std::sync::Mutex::new(None);

/// Named entrances ([`Reveal::id`]) play once per `page`: called with what is on screen before
/// it is drawn. Another page, or the same one opened again, starts them over.
pub fn page(page: u64) {
    let mut arrived = ARRIVED.lock().unwrap_or_else(|e| e.into_inner());
    if arrived.as_ref().is_none_or(|(of, _)| *of != page) {
        *arrived = Some((page, Default::default()));
    }
}

/// When the entrance named `id` began: now, unless it has been on this page before.
fn arrived(id: u64) -> Instant {
    let mut arrived = ARRIVED.lock().unwrap_or_else(|e| e.into_inner());
    *arrived.get_or_insert_with(Default::default).1.entry(id).or_insert_with(Instant::now)
}

/// Fades are faked with a veil of the surface color, which would show as a
/// solid block over a background picture: off while one is behind the window.
pub fn set_veils(on: bool) {
    VEILS.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn reveal<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(
    content: impl Into<Element<'a, M, T, R>>,
    veil: Color,
    radius: f32,
) -> Reveal<'a, M, T, R> {
    let veil = if VEILS.load(std::sync::atomic::Ordering::Relaxed) { veil } else { Color::TRANSPARENT };
    Reveal { content: content.into(), veil, radius, rise: 8.0, duration: 0.2, key: 0, grows: None, still: false, id: None, curve: ease_out }
}

impl<'a, M, T, R> Reveal<'a, M, T, R> {
    pub fn rise(mut self, px: f32) -> Self {
        self.rise = px;
        self
    }
    pub fn duration(mut self, secs: f32) -> Self {
        self.duration = secs;
        self
    }
    /// The Electron app's popover (`ui/popover.tsx`): from 98 % and clear to whole in 150 ms,
    /// growing away from `origin`, the point of its box nearest the button that opened it.
    pub fn popover(mut self, origin: (f32, f32)) -> Self {
        self.grows = Some((0.98, origin.0, origin.1));
        self.duration = 0.15;
        self
    }
    /// Its dialogs (`ui/dialog-styles.ts`): from 98 % and clear to whole in 200 ms, about the middle.
    pub fn pop(mut self) -> Self {
        self.grows = Some((0.98, 0.5, 0.5));
        self.duration = 0.2;
        self
    }
    /// Play again whenever this changes (a page or thread switch).
    pub fn key(mut self, key: u64) -> Self {
        self.key = key;
        self
    }
    /// Whole from the start if it appears while this is set. One that is on its way finishes:
    /// the wrapper can stay around what has long been there (a block of a reply written
    /// earlier) and play only for what is new.
    pub fn still(mut self, still: bool) -> Self {
        self.still = still;
        self
    }
    /// Fades on this curve instead of [`ease_out`].
    pub fn curve(mut self, curve: fn(f32) -> f32) -> Self {
        self.curve = curve;
        self
    }
    /// A name for what it shows, one of a kind on its page. The widget tree knows a row by its
    /// place: when one above it goes, the row gets a new state and would come in a second
    /// time. Named, it goes on from where it was ([`page`]).
    pub fn id(mut self, id: u64) -> Self {
        self.id = Some(id);
        self
    }
}

impl<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a> From<Reveal<'a, M, T, R>> for Element<'a, M, T, R> {
    fn from(r: Reveal<'a, M, T, R>) -> Self {
        Element::new(r)
    }
}

impl<M, T, R: iced::advanced::Renderer> Widget<M, T, R> for Reveal<'_, M, T, R> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<RevealState>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(RevealState { start: self.id.map_or_else(Instant::now, arrived), key: self.key, done: self.still })
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }
    fn diff(&self, tree: &mut Tree) {
        let st = tree.state.downcast_mut::<RevealState>();
        if st.key != self.key {
            st.key = self.key;
            st.start = Instant::now();
            st.done = self.still;
        }
        tree.diff_children(std::slice::from_ref(&self.content));
    }
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }
    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }
    fn layout(&mut self, tree: &mut Tree, renderer: &R, limits: &layout::Limits) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &R, op: &mut dyn Operation) {
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, op);
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &R,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(&mut tree.children[0], event, layout, cursor, renderer, clipboard, shell, viewport);
        let st = tree.state.downcast_ref::<RevealState>();
        if !st.done && is_redraw(event) && st.start.elapsed().as_secs_f32() < self.duration + 0.03 {
            shell.request_redraw();
        }
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &R) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }
    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &R,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, T, R>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
    fn draw(&self, tree: &Tree, renderer: &mut R, theme: &T, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let st = tree.state.downcast_ref::<RevealState>();
        let f = (self.curve)(st.start.elapsed().as_secs_f32() / self.duration);
        if st.done || f >= 1.0 {
            self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
            return;
        }
        let bounds = layout.bounds();
        let (f, clip, moved) = match self.grows {
            Some((from, x, y)) => {
                let f = ease_css(st.start.elapsed().as_secs_f32() / self.duration);
                // Room for its shadow.
                (f, bounds.expand(64.0), grown(bounds, (x, y), from + (1.0 - from) * f))
            }
            None => (f, Rectangle { y: bounds.y - 1.0, height: bounds.height + self.rise + 2.0, ..bounds }, iced::Transformation::translate(0.0, (1.0 - f) * self.rise)),
        };
        renderer.with_layer(clip, |renderer| {
            renderer.with_transformation(moved, |renderer| {
                self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
            });
        });
        let veil = Color { a: self.veil.a * (1.0 - f), ..self.veil };
        if veil.a <= 0.0 {
            return;
        }
        // In a layer of its own, over the content's: a layer draws its text over its quads, so
        // a veil in the content's layer hides the boxes and leaves every word at full strength.
        renderer.with_layer(clip, |renderer| {
            renderer.with_transformation(moved, |renderer| {
                renderer.fill_quad(Quad { bounds, border: Border { radius: self.radius.into(), ..Default::default() }, snap: false, ..Default::default() }, veil);
            });
        });
    }
}

// -------------------------------------------------------------------------- Grow

/// Unfolds from zero to its content's height when it first appears.
pub struct Grow<'a, M, T, R> {
    content: Element<'a, M, T, R>,
    duration: f32,
}

struct GrowState {
    start: Instant,
}

pub fn grow<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(content: impl Into<Element<'a, M, T, R>>) -> Element<'a, M, T, R> {
    Element::new(Grow { content: content.into(), duration: 0.22 })
}

impl<M, T, R: iced::advanced::Renderer> Widget<M, T, R> for Grow<'_, M, T, R> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<GrowState>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(GrowState { start: Instant::now() })
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }
    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }
    fn size(&self) -> Size<Length> {
        let s = self.content.as_widget().size();
        Size::new(s.width, Length::Shrink)
    }
    fn layout(&mut self, tree: &mut Tree, renderer: &R, limits: &layout::Limits) -> layout::Node {
        let child = self.content.as_widget_mut().layout(&mut tree.children[0], renderer, &limits.loose());
        let st = tree.state.downcast_ref::<GrowState>();
        let f = ease_in_out(st.start.elapsed().as_secs_f32() / self.duration);
        let size = child.size();
        layout::Node::with_children(Size::new(size.width, size.height * f), vec![child])
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &R, op: &mut dyn Operation) {
        if let Some(child) = layout.children().next() {
            self.content.as_widget_mut().operate(&mut tree.children[0], child, renderer, op);
        }
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &R,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        if let Some(child) = layout.children().next() {
            self.content.as_widget_mut().update(&mut tree.children[0], event, child, cursor, renderer, clipboard, shell, viewport);
        }
        let st = tree.state.downcast_ref::<GrowState>();
        if is_redraw(event) && st.start.elapsed().as_secs_f32() < self.duration + 0.05 {
            shell.invalidate_layout();
            shell.request_redraw();
        }
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &R) -> mouse::Interaction {
        match layout.children().next() {
            Some(child) => self.content.as_widget().mouse_interaction(&tree.children[0], child, cursor, viewport, renderer),
            None => mouse::Interaction::None,
        }
    }
    fn draw(&self, tree: &Tree, renderer: &mut R, theme: &T, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let Some(child) = layout.children().next() else { return };
        let bounds = layout.bounds();
        let st = tree.state.downcast_ref::<GrowState>();
        let f = ease_out(st.start.elapsed().as_secs_f32() / self.duration);
        if f >= 1.0 {
            self.content.as_widget().draw(&tree.children[0], renderer, theme, style, child, cursor, viewport);
            return;
        }
        renderer.with_layer(bounds, |renderer| {
            self.content.as_widget().draw(&tree.children[0], renderer, theme, style, child, cursor, viewport);
        });
    }
}

// ------------------------------------------------------------------------ Switch

/// A toggle like the web app's: a pill track and a knob that slides.
pub struct Switch<M> {
    on: bool,
    on_toggle: Option<Box<dyn Fn(bool) -> M>>,
    track_on: Color,
    track_off: Color,
    knob: Color,
}

struct SwitchState {
    pos: Tween,
    hover: Tween,
    init: bool,
}

pub fn switch<M>(on: bool, on_toggle: impl Fn(bool) -> M + 'static, track_on: Color, track_off: Color, knob: Color) -> Switch<M> {
    Switch { on, on_toggle: Some(Box::new(on_toggle)), track_on, track_off, knob }
}

const SW: f32 = 30.0;
const SH: f32 = 18.0;

impl<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a> From<Switch<M>> for Element<'a, M, T, R> {
    fn from(s: Switch<M>) -> Self {
        Element::new(s)
    }
}

impl<M, T, R: iced::advanced::Renderer> Widget<M, T, R> for Switch<M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<SwitchState>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(SwitchState { pos: Tween::at_rest(if self.on { 1.0 } else { 0.0 }), hover: Tween::at_rest(0.0), init: true })
    }
    fn diff(&self, tree: &mut Tree) {
        let st = tree.state.downcast_mut::<SwitchState>();
        let v = if self.on { 1.0 } else { 0.0 };
        if st.init {
            st.init = false;
            st.pos = Tween::at_rest(v);
        } else {
            st.pos.set(v, 0.2);
        }
    }
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(SW), Length::Fixed(SH))
    }
    fn layout(&mut self, _tree: &mut Tree, _renderer: &R, _limits: &layout::Limits) -> layout::Node {
        layout::Node::new(Size::new(SW, SH))
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &R,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _viewport: &Rectangle,
    ) {
        let st = tree.state.downcast_mut::<SwitchState>();
        let over = cursor.is_over(layout.bounds());
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if over => {
                if let Some(f) = &self.on_toggle {
                    shell.publish(f(!self.on));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let target = if over { 1.0 } else { 0.0 };
                if (st.hover.to - target).abs() > 0.5 {
                    st.hover.set(target, 0.12);
                    shell.request_redraw();
                }
            }
            e if is_redraw(e) && (st.pos.running() || st.hover.running()) => {
                shell.request_redraw();
            }
            _ => {}
        }
    }
    fn mouse_interaction(&self, _tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, _viewport: &Rectangle, _renderer: &R) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) { mouse::Interaction::Pointer } else { mouse::Interaction::None }
    }
    fn draw(&self, tree: &Tree, renderer: &mut R, _theme: &T, _style: &renderer::Style, layout: Layout<'_>, _cursor: mouse::Cursor, _viewport: &Rectangle) {
        let st = tree.state.downcast_ref::<SwitchState>();
        let b = layout.bounds();
        let p = st.pos.value();
        let mixc = |a: Color, c: Color, k: f32| Color::from_rgba(a.r + (c.r - a.r) * k, a.g + (c.g - a.g) * k, a.b + (c.b - a.b) * k, a.a + (c.a - a.a) * k);
        let track = mixc(self.track_off, self.track_on, p);
        let h = st.hover.value();
        let track = mixc(track, Color { a: track.a, ..Color::WHITE }, 0.06 * h);
        renderer.fill_quad(Quad { bounds: b, border: Border { radius: (SH / 2.0).into(), ..Default::default() }, snap: false, ..Default::default() }, track);
        let k = SH - 4.0;
        // The knob stretches a little mid-slide, like a pressed iOS switch.
        let stretch = (p * std::f32::consts::PI).sin() * 3.0;
        let x = b.x + 2.0 + (SW - 4.0 - k) * p - stretch * p;
        renderer.fill_quad(
            Quad {
                bounds: Rectangle { x, y: b.y + 2.0, width: k + stretch, height: k },
                border: Border { radius: (k / 2.0).into(), ..Default::default() },
                shadow: iced::Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.25), offset: Vector::new(0.0, 1.0), blur_radius: 3.0 },
                snap: false,
            },
            self.knob,
        );
    }
}

// -------------------------------------------------------------------------- Spin

/// An icon that turns while something runs (one turn in 2.4 s, like the web's dashed circle).
pub struct Spin {
    handle: iced::widget::svg::Handle,
    size: f32,
    color: Color,
    turning: bool,
}

pub fn spin<'a, M: 'a, T: 'a>(handle: iced::widget::svg::Handle, size: f32, color: Color, turning: bool) -> Element<'a, M, T, iced::Renderer> {
    Element::new(Spin { handle, size, color, turning })
}

impl<M, T> Widget<M, T, iced::Renderer> for Spin {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Instant>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Instant::now())
    }
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.size), Length::Fixed(self.size))
    }
    fn layout(&mut self, _tree: &mut Tree, _renderer: &iced::Renderer, _limits: &layout::Limits) -> layout::Node {
        layout::Node::new(Size::new(self.size, self.size))
    }
    fn update(
        &mut self,
        _tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        // Off screen (scrolled away) it rests.
        if self.turning && is_redraw(event) && layout.bounds().intersects(viewport) {
            shell.request_redraw();
        }
    }
    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, _theme: &T, _style: &renderer::Style, layout: Layout<'_>, _cursor: mouse::Cursor, viewport: &Rectangle) {
        use iced::advanced::svg::Renderer as _;
        let bounds = layout.bounds();
        if !bounds.intersects(viewport) {
            return;
        }
        let turn = if self.turning { tree.state.downcast_ref::<Instant>().elapsed().as_secs_f32() / 2.4 } else { 0.0 };
        let picture = crate::icons::tinted(&self.handle, Some(self.color)).rotation(iced::Radians(turn.fract() * std::f32::consts::TAU));
        // On whole device pixels, like every icon (`icons::Vector`).
        let Some(room) = crate::icons::fitted(bounds, Size::new(1.0, 1.0), crate::bot::scale()) else { return };
        renderer.draw_svg(picture, room, room.expand(1.0));
    }
}

// ------------------------------------------------------------------------- Pulse

/// A dot that fades to half and back while something goes on (`animate-status-pulse`).
pub struct Pulse {
    size: f32,
    color: Color,
    beats: bool,
}

pub fn pulse<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(size: f32, color: Color, beats: bool) -> Element<'a, M, T, R> {
    Element::new(Pulse { size, color, beats })
}

/// How long a beat takes, and the part of it that each fade does, in six steps.
const BEAT: f32 = 2.0;
const FADING: f32 = 0.1;

/// How strong the dot is at `phase`, 0 to 1 of a beat: it fades from 0.4 on, and comes back from
/// 0.9 on.
fn beat(phase: f32) -> f32 {
    let faded = |from: f32| ((phase - from) / FADING * 6.0 + 0.001).floor().clamp(0.0, 6.0) / 6.0;
    1.0 - 0.5 * (faded(0.4) - faded(0.9))
}

/// The part of a beat until it can look different.
fn until_next(phase: f32) -> f32 {
    match phase {
        p if p < 0.4 => 0.4 - p,
        p if (0.4 + FADING..0.9).contains(&p) => 0.9 - p,
        _ => FADING / 6.0,
    }
}

impl<M, T, R: iced::advanced::Renderer> Widget<M, T, R> for Pulse {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Instant>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Instant::now())
    }
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.size), Length::Fixed(self.size))
    }
    fn layout(&mut self, _tree: &mut Tree, _renderer: &R, _limits: &layout::Limits) -> layout::Node {
        layout::Node::new(Size::new(self.size, self.size))
    }
    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, _cursor: mouse::Cursor, _renderer: &R, _clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, M>, viewport: &Rectangle) {
        if self.beats && is_redraw(event) && layout.bounds().intersects(viewport) {
            let phase = (tree.state.downcast_ref::<Instant>().elapsed().as_secs_f32() / BEAT).fract();
            shell.request_redraw_at(Instant::now() + Duration::from_secs_f32(until_next(phase) * BEAT));
        }
    }
    fn draw(&self, tree: &Tree, renderer: &mut R, _theme: &T, _style: &renderer::Style, layout: Layout<'_>, _cursor: mouse::Cursor, _viewport: &Rectangle) {
        let strength = if self.beats { beat((tree.state.downcast_ref::<Instant>().elapsed().as_secs_f32() / BEAT).fract()) } else { 1.0 };
        let round = Border { radius: (self.size / 2.0).into(), ..Default::default() };
        renderer.fill_quad(Quad { bounds: layout.bounds(), border: round, snap: false, ..Default::default() }, Color { a: self.color.a * strength, ..self.color });
    }
}

// ----------------------------------------------------------------------- Shimmer

/// A bright band that sweeps across a label (the "Working" word). Only the letters are drawn,
/// slice by slice in their own strength, so nothing shows behind them over a see-through window
/// or a picture.
pub struct Shimmer<'a, M, T, R> {
    content: Element<'a, M, T, R>,
    color: Color,
}

/// `content` is a text without a color of its own: it is drawn in `color`.
pub fn shimmer<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(content: impl Into<Element<'a, M, T, R>>, color: Color) -> Element<'a, M, T, R> {
    Element::new(Shimmer { content: content.into(), color })
}

/// The slices a shimmering label `b` is drawn in at `t` (0..1 of a sweep), each with its strength.
/// They meet on whole pixels, so no letter is cut by a seam or drawn twice.
fn shimmer_slices(b: Rectangle, t: f32) -> Vec<(Rectangle, f32)> {
    let (left, right) = (b.x.floor(), (b.x + b.width).ceil());
    let step = ((right - left) / 16.0).ceil().max(1.0);
    let band = b.width * 0.45;
    let centre = b.x - band + (b.width + band * 2.0) * t;
    let mut out = Vec::with_capacity(16);
    let mut x = left;
    while x < right {
        let width = step.min(right - x);
        let away = ((x + width / 2.0 - centre).abs() / band.max(1.0)).min(1.0);
        out.push((Rectangle { x, y: b.y, width, height: b.height }, 1.0 - 0.55 * away));
        x += step;
    }
    out
}

struct ShimmerState {
    start: Instant,
}

impl<M, T, R: iced::advanced::Renderer> Widget<M, T, R> for Shimmer<'_, M, T, R> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<ShimmerState>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(ShimmerState { start: Instant::now() })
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
    fn layout(&mut self, tree: &mut Tree, renderer: &R, limits: &layout::Limits) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &R,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(&mut tree.children[0], event, layout, cursor, renderer, clipboard, shell, viewport);
        if is_redraw(event) {
            shell.request_redraw();
        }
    }
    fn draw(&self, tree: &Tree, renderer: &mut R, theme: &T, _: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let st = tree.state.downcast_ref::<ShimmerState>();
        let t = (st.start.elapsed().as_secs_f32() / 1.6).fract();
        // Text clips itself to the viewport it is given.
        for (slice, strength) in shimmer_slices(layout.bounds(), t) {
            let Some(part) = slice.intersection(viewport) else { continue };
            let style = renderer::Style { text_color: Color { a: self.color.a * strength, ..self.color } };
            self.content.as_widget().draw(&tree.children[0], renderer, theme, &style, layout, cursor, &part);
        }
    }
}

// ------------------------------------------------------------------------- Sweep

/// The band of light that crosses a row of a running turn, as the Electron app draws it
/// (`apps/web/src/index.css`): 72 px wide, one pass in 2.2 s.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Band {
    /// `live-tool-shine`, over a step's own words: nothing at the band's edges, the full light
    /// in its middle. It goes from just left of the words to just right of them.
    Shine,
    /// `live-activity-focus`, over the "Thinking" row: softer towards its edges, and it travels
    /// its own width past the row's end before it comes round again.
    Focus,
}

pub const BAND: f32 = 72.0;
const SWEEP_SECS: f32 = 2.2;
/// The band is drawn in strips this wide, each in one colour.
const STRIP: f32 = 3.0;

impl Band {
    /// How much of the light a point `x` px into the band gets, 0 to 1.
    pub fn light(self, x: f32) -> f32 {
        if !(0.0..=BAND).contains(&x) {
            return 0.0;
        }
        match self {
            Band::Shine => 1.0 - (x - BAND / 2.0).abs() / (BAND / 2.0),
            Band::Focus => {
                // The mask's stops: 12 % at 0.675 rem, 55 % at 1.575 rem, all of it at 2.25 rem.
                const STOPS: [(f32, f32); 7] = [(0.0, 0.0), (10.8, 0.12), (25.2, 0.55), (36.0, 1.0), (46.8, 0.55), (61.2, 0.12), (72.0, 0.0)];
                let k = STOPS.iter().rposition(|(at, _)| *at <= x).unwrap_or(0).min(STOPS.len() - 2);
                let ((a, la), (b, lb)) = (STOPS[k], STOPS[k + 1]);
                la + (lb - la) * (x - a) / (b - a)
            }
        }
    }

    /// The band's left edge at `phase` (0 to 1 of a pass) over a row from `left` to `right`.
    pub fn edge(self, left: f32, right: f32, phase: f32) -> f32 {
        let end = if self == Band::Focus { right + BAND } else { right };
        left - BAND + (end - left + BAND) * phase
    }
}

/// The strips `b` is drawn in while a band whose left edge is at `edge` crosses it, each with
/// the light it gets. They meet on whole pixels, so no letter is cut by a seam or drawn twice.
fn sweep_strips(band: Band, b: Rectangle, edge: f32) -> Vec<(Rectangle, f32)> {
    let (left, right, edge) = (b.x.floor(), (b.x + b.width).ceil(), edge.floor());
    let part = |from: f32, to: f32, light: f32| {
        let (from, to) = (from.max(left), to.min(right));
        (to > from).then_some((Rectangle { x: from, y: b.y, width: to - from, height: b.height }, light))
    };
    let mut out = Vec::new();
    out.extend(part(left, edge, 0.0));
    let mut x = 0.0;
    while x < BAND {
        let to = (x + STRIP).min(BAND);
        out.extend(part(edge + x, edge + to, band.light((x + to) / 2.0)));
        x = to;
    }
    out.extend(part(edge + BAND, right, 0.0));
    out
}

/// A label a band of light crosses: its letters are drawn in `base`, and in `peak` where the
/// band is. Its content is a text without a colour of its own.
pub struct Sweep<'a, M, T, R> {
    content: Element<'a, M, T, R>,
    band: Band,
    base: Color,
    peak: Color,
    lead: f32,
    tail: f32,
    still: bool,
}

pub fn sweep<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(content: impl Into<Element<'a, M, T, R>>, band: Band, base: Color, peak: Color) -> Sweep<'a, M, T, R> {
    Sweep { content: content.into(), band, base, peak, lead: 0.0, tail: 0.0, still: false }
}

impl<'a, M, T, R> Sweep<'a, M, T, R> {
    /// The row the band crosses reaches this far beyond the label, left and right: the icon
    /// beside "Thinking" is part of its row.
    pub fn within(mut self, lead: f32, tail: f32) -> Self {
        (self.lead, self.tail) = (lead, tail);
        self
    }

    /// No band: the label in its own colour (calm mode).
    pub fn still(mut self, still: bool) -> Self {
        self.still = still;
        self
    }
}

impl<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a> From<Sweep<'a, M, T, R>> for Element<'a, M, T, R> {
    fn from(s: Sweep<'a, M, T, R>) -> Self {
        Element::new(s)
    }
}

fn blend(a: Color, b: Color, t: f32) -> Color {
    Color { r: a.r + (b.r - a.r) * t, g: a.g + (b.g - a.g) * t, b: a.b + (b.b - a.b) * t, a: a.a + (b.a - a.a) * t }
}

impl<M, T, R: iced::advanced::Renderer> Widget<M, T, R> for Sweep<'_, M, T, R> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<ShimmerState>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(ShimmerState { start: Instant::now() })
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
    fn layout(&mut self, tree: &mut Tree, renderer: &R, limits: &layout::Limits) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &R,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(&mut tree.children[0], event, layout, cursor, renderer, clipboard, shell, viewport);
        if !self.still && is_redraw(event) && layout.bounds().intersects(viewport) {
            shell.request_redraw();
        }
    }
    fn draw(&self, tree: &Tree, renderer: &mut R, theme: &T, _: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let b = layout.bounds();
        let strips = if self.still {
            vec![(b, 0.0)]
        } else {
            let phase = (tree.state.downcast_ref::<ShimmerState>().start.elapsed().as_secs_f32() / SWEEP_SECS).fract();
            sweep_strips(self.band, b, self.band.edge(b.x - self.lead, b.x + b.width + self.tail, phase))
        };
        // Text clips itself to the viewport it is given.
        for (strip, light) in strips {
            let Some(part) = strip.intersection(viewport) else { continue };
            let style = renderer::Style { text_color: blend(self.base, self.peak, light) };
            self.content.as_widget().draw(&tree.children[0], renderer, theme, &style, layout, cursor, &part);
        }
    }
}

// ------------------------------------------------------------------------- Probe

/// Reports its bounds (window coordinates) whenever they change, so overlays
/// can be placed against it (the composer's pickers open just above it).
pub struct Probe<'a, M, T, R> {
    content: Element<'a, M, T, R>,
    on_bounds: Box<dyn Fn(Rectangle) -> M + 'a>,
    in_list: bool,
}

#[derive(Default)]
struct Probed {
    /// The bounds it told last.
    told: Option<Rectangle>,
    /// How far the list is scrolled that it is in.
    scrolled: Vector,
}

pub fn probe<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(content: impl Into<Element<'a, M, T, R>>, on_bounds: impl Fn(Rectangle) -> M + 'a) -> Element<'a, M, T, R> {
    Element::new(Probe { content: content.into(), on_bounds: Box::new(on_bounds), in_list: false })
}

/// The same for something in a list that scrolls. How far that is scrolled is known as soon as the
/// pointer moves over it, so before it can be clicked.
pub fn probe_in_list<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(content: impl Into<Element<'a, M, T, R>>, on_bounds: impl Fn(Rectangle) -> M + 'a) -> Element<'a, M, T, R> {
    Element::new(Probe { content: content.into(), on_bounds: Box::new(on_bounds), in_list: true })
}

impl<M, T, R: iced::advanced::Renderer> Widget<M, T, R> for Probe<'_, M, T, R> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Probed>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Probed::default())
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
    fn layout(&mut self, tree: &mut Tree, renderer: &R, limits: &layout::Limits) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &R, op: &mut dyn Operation) {
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, op);
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &R,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(&mut tree.children[0], event, layout, cursor, renderer, clipboard, shell, viewport);
        let st = tree.state.downcast_mut::<Probed>();
        // The event has the pointer's place in the window, `cursor` the one among what scrolls.
        if self.in_list
            && let Event::Mouse(mouse::Event::CursorMoved { position }) = event
            && let Some(inside) = cursor.position()
        {
            st.scrolled = inside - *position;
        }
        let b = layout.bounds() - st.scrolled;
        let moved = st.told.is_none_or(|old| (old.y - b.y).abs() > 0.5 || (old.x - b.x).abs() > 0.5 || (old.width - b.width).abs() > 0.5);
        if moved {
            st.told = Some(b);
            shell.publish((self.on_bounds)(b));
        }
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &R) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }
    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &R,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, T, R>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
    fn draw(&self, tree: &Tree, renderer: &mut R, theme: &T, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
    }
}

// -------------------------------------------------------------------------- Scrim

/// What sits behind a dialog: a dim that fades in and, once ready, a blurred
/// picture of the window that fades in over it. Clicks pass through to the
/// dialog's own close area.
pub struct Scrim {
    dim: Color,
    frost: Option<(iced::widget::image::Handle, Instant)>,
    since: Instant,
}

/// `since`: when the dialog opened; `frost`: the blurred window and when it arrived.
pub fn scrim<'a, M: 'a>(dim: Color, frost: Option<(iced::widget::image::Handle, Instant)>, since: Instant) -> Element<'a, M, iced::Theme, iced::Renderer> {
    Element::new(Scrim { dim, frost, since })
}

/// The Electron app's dialog backdrop: `transition-all duration-200`.
const SCRIM_IN: f32 = 0.2;

impl<M> Widget<M, iced::Theme, iced::Renderer> for Scrim {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }
    fn layout(&mut self, _: &mut Tree, _: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.max())
    }
    fn update(&mut self, _: &mut Tree, event: &Event, _: Layout<'_>, _: mouse::Cursor, _: &iced::Renderer, _: &mut dyn Clipboard, shell: &mut Shell<'_, M>, _: &Rectangle) {
        let busy = self.since.elapsed().as_secs_f32() < SCRIM_IN + 0.05 || self.frost.as_ref().is_some_and(|(_, at)| at.elapsed().as_secs_f32() < SCRIM_IN + 0.05);
        if busy && is_redraw(event) {
            shell.request_redraw();
        }
    }
    fn draw(&self, _: &Tree, renderer: &mut iced::Renderer, _: &iced::Theme, _: &renderer::Style, layout: Layout<'_>, _: mouse::Cursor, _: &Rectangle) {
        use iced::advanced::Renderer as _;
        use iced::advanced::image::Renderer as _;
        let bounds = layout.bounds();
        if let Some((handle, at)) = &self.frost {
            let f = ease_out(at.elapsed().as_secs_f32() / SCRIM_IN);
            let mut picture = iced::advanced::image::Image::new(handle.clone());
            picture.opacity = f;
            picture.border_radius = 12.0.into();
            renderer.draw_image(picture, bounds, bounds);
        }
        let f = ease_out(self.since.elapsed().as_secs_f32() / SCRIM_IN);
        renderer.fill_quad(Quad { bounds, border: Border { radius: 12.0.into(), ..Default::default() }, ..Default::default() }, Color { a: self.dim.a * f, ..self.dim });
    }
}

/// What draws a box `scale` times its size with the point `origin` of it (0..1 each way) staying
/// where it is.
fn grown(bounds: Rectangle, origin: (f32, f32), scale: f32) -> iced::Transformation {
    let (x, y) = (bounds.x + bounds.width * origin.0, bounds.y + bounds.height * origin.1);
    iced::Transformation::translate(x * (1.0 - scale), y * (1.0 - scale)) * iced::Transformation::scale(scale)
}

#[cfg(test)]
mod arrival_tests {
    use super::*;

    #[test]
    fn a_named_entrance_begins_once_per_page() {
        page(11);
        let first = arrived(7);
        std::thread::sleep(Duration::from_millis(2));
        // The row moved and has a new state: it goes on from where it was.
        assert_eq!(arrived(7), first);
        assert!(arrived(8) > first, "another row is another arrival");
        // The page is drawn again: nothing starts over.
        page(11);
        assert_eq!(arrived(7), first);
        // Another page, and back: what is on it comes in anew.
        page(12);
        page(11);
        assert!(arrived(7) > first);
    }
}

#[cfg(test)]
mod menu_tests {
    use super::*;

    fn row(chosen: bool) -> Tree {
        let state = HoverState { over: false, hover: Tween::at_rest(0.0), active: Tween::at_rest(0.0), init: false, row: true, lit: false, mute: false, chosen, bounds: Rectangle::default(), runs: None };
        Tree { tag: tree::Tag::of::<HoverState>(), state: tree::State::new(state), children: Vec::new() }
    }

    fn plain(children: Vec<Tree>) -> Tree {
        Tree { tag: tree::Tag::stateless(), state: tree::State::None, children }
    }

    fn lit(tree: &mut Tree) -> Vec<bool> {
        let (mut rows, mut scrolls) = (Vec::new(), Vec::new());
        gather(tree, None, &mut rows, &mut scrolls);
        rows.iter().map(|(r, _)| r.lit).collect()
    }

    #[test]
    fn the_arrows_go_round_the_rows() {
        assert_eq!([next_row(None, 3, 1), next_row(None, 3, -1)], [Some(0), Some(2)], "from nowhere: the first going down, the last going up");
        assert_eq!([next_row(Some(0), 3, 1), next_row(Some(2), 3, 1), next_row(Some(0), 3, -1)], [Some(1), Some(0), Some(2)]);
        assert_eq!(next_row(None, 0, 1), None, "an empty menu lights nothing");
    }

    #[test]
    fn the_keyboard_lights_one_row_at_a_time_and_the_mouse_takes_it_back() {
        // Three rows, the second inside something else (a button, a tooltip): order is as laid out.
        let mut menu = plain(vec![row(false), plain(vec![plain(vec![row(false)])]), row(false)]);
        assert!(light(&mut menu, 1));
        assert_eq!(lit(&mut menu), [true, false, false]);
        assert!(light(&mut menu, 1));
        assert_eq!(lit(&mut menu), [false, true, false]);
        assert!(light(&mut menu, -1) && light(&mut menu, -1));
        assert_eq!(lit(&mut menu), [false, false, true], "up from the first is the last");
        assert!(unlight(&mut menu), "the keyboard had it");
        assert_eq!(lit(&mut menu), [false, false, false]);
        assert!(!unlight(&mut menu), "nothing to give back twice");
        assert!(!light(&mut plain(Vec::new()), 1), "no rows: the key is not the menu's");
    }

    #[test]
    fn the_keyboard_starts_from_the_choice_in_effect() {
        let mut menu = plain(vec![row(false), row(true), row(false)]);
        assert!(light(&mut menu, 1));
        assert_eq!(lit(&mut menu), [false, false, true], "down from the chosen row");
        // A row under the mouse comes before the chosen one.
        let mut menu = plain(vec![row(false), row(true), row(false)]);
        menu.children[0].state.downcast_mut::<HoverState>().over = true;
        assert!(light(&mut menu, 1));
        assert_eq!(lit(&mut menu), [false, true, false]);
    }

    #[test]
    fn a_list_at_its_end_leaves_the_wheel_to_the_one_around_it() {
        assert!(turns(0.0, 100.0, 1.0) && turns(50.0, 100.0, -1.0) && turns(100.0, 100.0, -1.0));
        assert!(!turns(100.0, 100.0, 1.0), "down at the bottom");
        assert!(!turns(0.0, 100.0, -1.0), "up at the top");
    }

    #[test]
    fn a_lit_row_out_of_sight_scrolls_into_it() {
        // A list 100 tall showing 0..100 of its rows, 28 each.
        assert_eq!(nearest(0.0, 100.0, 28.0, 28.0), None, "in sight already");
        assert_eq!(nearest(0.0, 100.0, 84.0, 28.0), Some(12.0), "cut off below: just far enough");
        assert_eq!(nearest(50.0, 100.0, 28.0, 28.0), Some(28.0), "above: to its top");
        let mut scroll = ScrollState::default();
        (scroll.content_h, scroll.view_h, scroll.top) = (280.0, 100.0, 40.0);
        scroll.show(40.0 + 196.0, 28.0);
        assert_eq!(scroll.offset(), 124.0, "a row laid out at 236 in a list that starts at 40");
        // Rows in a scrolling list know which list it is.
        let mut rows = row(false);
        rows.state.downcast_mut::<HoverState>().bounds = Rectangle { x: 0.0, y: 40.0 + 252.0, width: 10.0, height: 28.0 };
        let mut tree = plain(vec![row(false), Tree { tag: tree::Tag::of::<ScrollState>(), state: tree::State::new(scroll), children: vec![plain(vec![rows])] }]);
        assert!(light(&mut tree, -1), "up from nowhere is the last row");
        assert_eq!(tree.children[1].state.downcast_ref::<ScrollState>().offset(), 180.0, "scrolled to the end to show it");
    }

    #[test]
    fn pop_ups_grow_on_the_stylesheets_curve() {
        assert_eq!([ease_css(0.0), ease_css(1.0), ease_css(-1.0), ease_css(2.0)], [0.0, 1.0, 0.0, 1.0]);
        // CSS `ease-out`: 0.685 of the way at half time, where the cube is at 0.875 already.
        assert!((ease_out_css(0.5) - 0.685).abs() < 2e-3, "{}", ease_out_css(0.5));
        assert!((0..=20).map(|k| ease_out_css(k as f32 / 20.0)).is_sorted());
        assert_eq!([ease_out_css(0.0), ease_out_css(1.0)], [0.0, 1.0]);
        // cubic-bezier(0.4, 0, 0.2, 1) at a quarter, a half and three quarters of the time.
        for (x, y) in [(0.25, 0.2366), (0.5, 0.7756), (0.75, 0.9594)] {
            assert!((ease_css(x) - y).abs() < 2e-4, "{x}: {}", ease_css(x));
        }
        // A box grown from 98 % about its bottom left corner keeps that corner in place.
        let b = Rectangle { x: 300.0, y: 400.0, width: 200.0, height: 100.0 };
        let grow = grown(b, (0.0, 1.0), 0.98);
        let corner = Point::new(b.x, b.y + b.height) * grow;
        assert!((corner.x - 300.0).abs() < 1e-3 && (corner.y - 500.0).abs() < 1e-3, "{corner:?}");
        let far = Point::new(b.x + b.width, b.y) * grow;
        assert!((far.x - 496.0).abs() < 1e-3 && (far.y - 402.0).abs() < 1e-3, "2 % in from the far corner: {far:?}");
    }
}

#[cfg(test)]
mod hover_tests {
    use super::*;
    use iced::widget::space;

    /// Has a face of 100 x 20 px at `y` hear of `event` with the pointer resting at (50, 10), and
    /// says whether it is lit.
    fn lit(face: &mut Hover<'_, (), (), ()>, tree: &mut Tree, y: f32, event: Event) -> bool {
        let all = Rectangle { x: 0.0, y: 0.0, width: 200.0, height: 200.0 };
        let node = face.layout(tree, &(), &layout::Limits::new(Size::ZERO, all.size())).move_to(iced::Point::new(0.0, y));
        let cursor = mouse::Cursor::Available(iced::Point::new(50.0, 10.0));
        face.update(tree, &event, Layout::new(&node), cursor, &(), &mut iced::advanced::clipboard::Null, &mut Shell::new(&mut vec![]), &all);
        tree.state.downcast_ref::<HoverState>().over
    }

    #[test]
    fn a_face_that_moves_is_lit_by_where_it_is() {
        let face = || hover::<(), (), ()>(space().width(100).height(20), Color::WHITE, 0.0);
        let (moved, drawn) = (|| Event::Mouse(mouse::Event::CursorMoved { position: iced::Point::new(50.0, 10.0) }), || Event::Window(iced::window::Event::RedrawRequested(Instant::now())));
        let mut card = face();
        let mut tree = Tree::new(&card as &dyn Widget<(), (), ()>);
        assert!(lit(&mut card, &mut tree, 0.0, moved()));
        // Another row came above it, and the mouse stays where it is.
        assert!(!lit(&mut card, &mut tree, 40.0, drawn()));
        assert!(lit(&mut card, &mut tree, 0.0, drawn()));
        // A menu's row waits for the mouse.
        let mut row = face().runs(());
        let mut tree = Tree::new(&row as &dyn Widget<(), (), ()>);
        assert!(!lit(&mut row, &mut tree, 0.0, drawn()));
        assert!(lit(&mut row, &mut tree, 0.0, moved()));
    }
}

#[cfg(test)]
mod place_tests {
    use super::*;
    use iced::widget::{Column, space};

    /// Lays out a list of `rows`, each 10 high, with 100 of it in sight. Says where it is.
    fn laid(tree: &mut Tree, key: u64, rows: usize, show: Option<Show>) -> f32 {
        let rows: Column<'_, (), iced::Theme, ()> = Column::with_children((0..rows).map(|_| space().height(10).into()));
        let mut list = smooth_scroll_show(rows, key, Color::BLACK, show, false);
        tree.diff(list.as_widget());
        list.as_widget_mut().layout(tree, &(), &layout::Limits::new(Size::ZERO, Size::new(50.0, 100.0)));
        tree.state.downcast_ref::<ScrollState>().target
    }

    fn middle(n: u64, at: usize) -> Option<Show> {
        Some(Show { n, at, within: None, to: To::Middle, at_once: true })
    }

    #[test]
    fn a_box_within_another_is_brought_into_sight() {
        let laid = |show: Show| {
            let group = |rows: usize| Column::with_children((0..rows).map(|_| space().height(10).into())).into();
            let groups: Column<'_, (), iced::Theme, ()> = Column::with_children([group(20), group(30)]);
            let mut list = smooth_scroll_show(groups, 5, Color::BLACK, Some(show), false);
            let mut tree = Tree::new(list.as_widget());
            list.as_widget_mut().layout(&mut tree, &(), &layout::Limits::new(Size::ZERO, Size::new(50.0, 100.0)));
            tree.state.downcast_ref::<ScrollState>().target
        };
        let show = |n: u64, at: usize, within: Option<usize>| Show { n, at, within, to: To::Top, at_once: true };
        assert_eq!([laid(show(1, 1, None)), laid(show(2, 1, Some(4))), laid(show(3, 0, Some(4)))], [200.0, 240.0, 40.0]);
    }

    #[test]
    fn a_page_is_shown_at_the_part_that_was_asked_for() {
        let mut tree = Tree::empty();
        // Where it is heading, and what the ring is around.
        let mut laid = |key: u64, seek: Option<(u64, &[&'static str])>| {
            let row = |i: usize| iced::widget::container(space().height(10)).id(format!("row {i}")).into();
            let rows: Column<'_, (), iced::Theme, ()> = Column::with_children((0..50).map(row));
            let seek = seek.map(|(n, names)| Seek { n, names: names.iter().map(|name| Id::new(name)).collect(), ring: Some(Color::BLACK), still: false });
            let mut page = smooth_scroll_seek(rows, key, Color::BLACK, seek);
            tree.diff(page.as_widget());
            page.as_widget_mut().layout(&mut tree, &(), &layout::Limits::new(Size::ZERO, Size::new(50.0, 100.0)));
            let st = tree.state.downcast_ref::<ScrollState>();
            (st.target, st.glide.running(), st.ring.map(|(at, _)| at.y))
        };
        assert_eq!(laid(1, Some((1, &["row 20"]))), (155.0, false, Some(200.0)), "it starts there, with the row in the middle");
        assert_eq!(laid(1, Some((2, &["no such row", "row 40"]))), (355.0, true, Some(400.0)), "it glides to another one");
        assert_eq!(laid(1, Some((2, &["no such row", "row 40"]))).0, 355.0);
        assert_eq!(laid(2, None), (0.0, false, None), "another page starts at its top");
        assert_eq!(laid(2, Some((3, &["no such row"]))), (0.0, false, None));
        assert_eq!(laid(2, Some((4, &["row 49"]))), (400.0, true, Some(490.0)), "no further than its end");
    }

    #[test]
    fn the_ring_pulses_twice() {
        let on = |secs: f32| ring(secs, false).map(|on| (on * 100.0).round());
        assert_eq!([0.0, 0.1625, 0.325, 0.65, 0.975, 1.31].map(on), [Some(0.0), Some(50.0), Some(100.0), Some(0.0), Some(100.0), None]);
        assert_eq!([0.0, 0.65, 1.31].map(|secs| ring(secs, true)), [Some(1.0), Some(1.0), None], "in calm mode it stands");
    }

    #[test]
    fn a_list_is_back_where_it_was() {
        let mut tree = Tree::empty();
        assert_eq!(laid(&mut tree, 1, 100, middle(1, 50)), 455.0, "the row is in the middle");
        tree.state.downcast_mut::<ScrollState>().jump(120.0);
        assert_eq!(laid(&mut tree, 1, 100, middle(1, 50)), 120.0, "it was scrolled by hand after that");
        // Another list is in its place for a while.
        assert_eq!(laid(&mut tree, 2, 100, None), 0.0);
        assert_eq!(laid(&mut tree, 1, 100, middle(1, 50)), 120.0);
        // And nothing at all.
        drop(tree);
        let mut tree = Tree::empty();
        assert_eq!(laid(&mut tree, 1, 100, middle(1, 50)), 120.0);
        drop(tree);
        // A row that was asked for in the meantime comes first.
        let mut tree = Tree::empty();
        assert_eq!(laid(&mut tree, 1, 100, middle(2, 10)), 55.0);
        tree.state.downcast_mut::<ScrollState>().jump(700.0);
        assert_eq!(laid(&mut tree, 2, 100, None), 0.0);
        assert_eq!(laid(&mut tree, 1, 20, middle(2, 10)), 100.0, "it became shorter");
    }
}

#[cfg(test)]
mod shimmer_tests {
    use super::*;

    #[test]
    fn slices_cover_the_label_once_and_only_fade_it() {
        let b = Rectangle { x: 10.4, y: 3.0, width: 61.3, height: 17.0 };
        for t in [0.0, 0.3, 0.5, 0.99] {
            let parts = shimmer_slices(b, t);
            assert!(parts[0].0.x <= b.x && parts.last().map(|(r, _)| r.x + r.width).unwrap() >= b.x + b.width);
            for w in parts.windows(2) {
                assert_eq!(w[0].0.x + w[0].0.width, w[1].0.x, "no gap, no overlap");
            }
            assert!(parts.iter().all(|(r, a)| r.x.fract() == 0.0 && (0.44..=1.0).contains(a)));
        }
        let mid = shimmer_slices(b, 0.5);
        assert!(mid[mid.len() / 2].1 > mid[0].1, "the band is brightest where it is");
    }

    #[test]
    fn the_band_is_shaped_as_the_stylesheet_says() {
        // The step's shine is a tent; the "Thinking" focus follows the mask's stops.
        assert_eq!([Band::Shine.light(0.0), Band::Shine.light(18.0), Band::Shine.light(36.0), Band::Shine.light(72.0)], [0.0, 0.5, 1.0, 0.0]);
        for (x, light) in [(0.0, 0.0), (10.8, 0.12), (25.2, 0.55), (36.0, 1.0), (46.8, 0.55), (61.2, 0.12), (72.0, 0.0)] {
            assert!((Band::Focus.light(x) - light).abs() < 1e-5, "{x}");
        }
        assert!((Band::Focus.light(18.0) - 0.335).abs() < 1e-5, "halfway between two stops");
        assert_eq!([Band::Focus.light(-1.0), Band::Shine.light(73.0)], [0.0, 0.0]);
    }

    #[test]
    fn a_dot_fades_to_half_in_steps_and_draws_only_when_it_changes() {
        assert_eq!([0.0, 0.2, 0.39, 0.51, 0.7, 0.89].map(beat), [1.0, 1.0, 1.0, 0.5, 0.5, 0.5]);
        // Six steps each way: from one look to the next it never waits longer than the look lasts.
        let (mut phase, mut looks) = (0.0, vec![beat(0.0)]);
        while phase < 1.0 {
            phase += until_next(phase).max(0.001);
            looks.push(beat(phase.min(0.999)));
        }
        assert!(looks.windows(2).all(|w| (w[0] - w[1]).abs() < 0.0834 + 0.001), "{looks:?}");
        assert!(looks.contains(&1.0) && looks.contains(&0.5) && looks.len() < 24, "{looks:?}");
    }

    #[test]
    fn a_pass_starts_left_of_the_row_and_ends_right_of_it() {
        // A step's words from 100 to 300: the band comes in from 28 and has just left at 300.
        assert_eq!([Band::Shine.edge(100.0, 300.0, 0.0), Band::Shine.edge(100.0, 300.0, 1.0)], [28.0, 300.0]);
        // "Thinking" goes its own width further, so there is a breath before the next pass.
        assert_eq!([Band::Focus.edge(100.0, 300.0, 0.0), Band::Focus.edge(100.0, 300.0, 1.0)], [28.0, 372.0]);
    }

    #[test]
    fn strips_cover_the_label_once_whatever_the_band_does() {
        let b = Rectangle { x: 10.4, y: 3.0, width: 161.3, height: 17.0 };
        for band in [Band::Shine, Band::Focus] {
            for phase in [0.0, 0.1, 0.37, 0.5, 0.8, 0.999] {
                let parts = sweep_strips(band, b, band.edge(b.x - 32.0, b.x + b.width + 2.0, phase));
                assert_eq!(parts[0].0.x, 10.0);
                assert_eq!(parts.last().map(|(r, _)| r.x + r.width), Some(172.0));
                for w in parts.windows(2) {
                    assert_eq!(w[0].0.x + w[0].0.width, w[1].0.x, "no gap, no overlap");
                }
                assert!(parts.iter().all(|(r, light)| r.x.fract() == 0.0 && r.width > 0.0 && (0.0..=1.0).contains(light)));
            }
        }
        // Mid-pass the middle of the band is the brightest strip, and the ends are unlit.
        let parts = sweep_strips(Band::Shine, b, 60.0);
        let brightest = parts.iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        assert!(brightest.1 > 0.9 && (brightest.0.x - 96.0).abs() <= 3.0);
        assert_eq!((parts[0].1, parts.last().unwrap().1), (0.0, 0.0));
    }
}
