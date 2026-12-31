//! Lists that glide: the wheel, the bar, and the way to a place in them.

use super::*;

/// Pixels per wheel notch, about what Chromium scrolls on Linux.
pub(super) const WHEEL_STEP: f32 = 110.0;

/// How long one notch glides.
pub(super) const WHEEL_GLIDE: f32 = 0.2;

pub(super) const BAR_W: f32 = 6.0;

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
pub(super) const GO: f32 = 0.35;

pub struct SmoothScroll<'a, M, T, R> {
    pub(super) content: Element<'a, M, T, R>,
    /// A new key (another thread, another page) resets the scroll position.
    pub(super) key: u64,
    /// Start at the bottom and follow new content while already there.
    pub(super) bottom: bool,
    pub(super) bar: Color,
    /// Only as tall as the content, up to the room there is.
    pub(super) fit: bool,
    pub(super) show: Option<Show>,
    /// Back in sight, it is where it was.
    pub(super) keeps: bool,
    /// What it stands on. The bar stays while there is more than fits, and the text fades into
    /// this where more of it follows.
    pub(super) paper: Option<Color>,
    pub(super) seek: Option<Seek>,
    /// Something is dragged over it: near its upper and its lower edge it moves by itself.
    pub(super) pulls: bool,
}

impl<'a, M, T, R> SmoothScroll<'a, M, T, R> {
    fn new(content: impl Into<Element<'a, M, T, R>>, key: u64, bar: Color) -> Self {
        Self { content: content.into(), key, bottom: false, bar, fit: false, show: None, keeps: false, paper: None, seek: None, pulls: false }
    }
}

/// So near to its edge a list is pulled along, and this fast at the edge itself, in px a second.
pub(super) const EDGE: f32 = 44.0;

pub(super) const PULLED: f32 = 720.0;

/// How fast a list in `bounds` moves while something is dragged over it at the height `y`.
pub(super) fn pull(y: f32, bounds: Rectangle) -> f32 {
    let edge = EDGE.min(bounds.height / 4.0);
    let near = |gap: f32| ((edge - gap) / edge).clamp(0.0, 1.0);
    PULLED * (near(bounds.y + bounds.height - y) - near(y - bounds.y))
}

/// How far the text fades there.
pub(super) const FADE: f32 = 24.0;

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
pub(super) const PULSE: f32 = 0.65;

pub(super) const PULSES: f32 = 2.0;

/// How strong the ring is after `secs`. `None`: it is over.
pub(super) fn ring(secs: f32, still: bool) -> Option<f32> {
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

pub(super) struct ScrollState {
    pub(super) key: u64,
    pub(super) init: bool,
    /// Where the glide is heading; `glide` eases from the old offset to it.
    pub(super) target: f32,
    pub(super) glide: Tween,
    pub(super) content_h: f32,
    pub(super) view_h: f32,
    pub(super) last_scroll: Option<Instant>,
    /// Dragging the scrollbar thumb: cursor y and offset when grabbed.
    pub(super) drag: Option<(f32, f32)>,
    pub(super) bar_hover: bool,
    /// Where the list starts in the window, as laid out last.
    pub(super) top: f32,
    /// The last request to bring a box into sight that was answered.
    pub(super) asked: u64,
    pub(super) keeps: bool,
    /// The last [`Seek`] that was answered, and what it found, with the time the ring began.
    pub(super) sought: u64,
    pub(super) ring: Option<(Rectangle, Instant)>,
    /// When something that is dragged moved it last.
    pub(super) pulled: Option<Instant>,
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
pub(super) fn turns(target: f32, max: f32, by: f32) -> bool {
    if by < 0.0 { target > 0.0 } else { target < max }
}

/// Where a list scrolled to `offset`, `view` tall, has to scroll so that what lies at `at` in it,
/// `height` tall, is in sight: no further than it takes, and nowhere (`None`) if it is already.
pub(super) fn nearest(offset: f32, view: f32, at: f32, height: f32) -> Option<f32> {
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
    pub(super) fn offset(&self) -> f32 {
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
    pub(super) fn show(&mut self, y: f32, height: f32) {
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

/// [`smooth_scroll_show`] over lines that are written: what `seek` names stays in sight, too.
pub fn smooth_scroll_written<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(content: impl Into<Element<'a, M, T, R>>, key: u64, bar: Color, show: Option<Show>, fit: bool, seek: Option<Seek>) -> Element<'a, M, T, R> {
    Element::new(SmoothScroll { fit, show, seek, keeps: true, ..SmoothScroll::new(content, key, bar) })
}

/// [`smooth_scroll_fit`] over a list of rows: a new number in `show` brings the row at that place
/// into sight.
pub fn smooth_scroll_fit_to<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(content: impl Into<Element<'a, M, T, R>>, key: u64, bar: Color, show: (u64, usize)) -> Element<'a, M, T, R> {
    Element::new(SmoothScroll { fit: true, show: Some(Show::sight(show)), ..SmoothScroll::new(content, key, bar) })
}

pub(super) fn shift(cursor: mouse::Cursor, bounds: Rectangle, offset: f32) -> mouse::Cursor {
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
            if kept.is_some() {
                // It stays where one was reading, wherever the caret is.
                st.sought = self.seek.as_ref().map_or(0, |seek| seek.n);
            }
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
        let typed = shell.input_method().is_enabled();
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
        // Where words are put together before they are typed goes along with the page.
        if !typed && let InputMethod::Enabled { cursor, .. } = shell.input_method_mut() {
            cursor.y -= offset;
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
