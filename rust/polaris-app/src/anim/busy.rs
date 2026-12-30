//! What shows that something goes on: a spinner, a pulse, a band of light.

use super::*;

/// An icon that turns while something runs (one turn in 2.4 s, like the web's dashed circle).
pub struct Spin {
    pub(super) handle: iced::widget::svg::Handle,
    pub(super) size: f32,
    pub(super) color: Color,
    pub(super) turning: bool,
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

/// A dot that fades to half and back while something goes on (`animate-status-pulse`).
pub struct Pulse {
    pub(super) size: f32,
    pub(super) color: Color,
    pub(super) beats: bool,
}

pub fn pulse<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(size: f32, color: Color, beats: bool) -> Element<'a, M, T, R> {
    Element::new(Pulse { size, color, beats })
}

/// How long a beat takes, and the part of it that each fade does, in six steps.
pub(super) const BEAT: f32 = 2.0;

pub(super) const FADING: f32 = 0.1;

/// How strong the dot is at `phase`, 0 to 1 of a beat: it fades from 0.4 on, and comes back from
/// 0.9 on.
pub(super) fn beat(phase: f32) -> f32 {
    let faded = |from: f32| ((phase - from) / FADING * 6.0 + 0.001).floor().clamp(0.0, 6.0) / 6.0;
    1.0 - 0.5 * (faded(0.4) - faded(0.9))
}

/// The part of a beat until it can look different.
pub(super) fn until_next(phase: f32) -> f32 {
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

/// A bright band that sweeps across a label (the "Working" word). Only the letters are drawn,
/// slice by slice in their own strength, so nothing shows behind them over a see-through window
/// or a picture.
pub struct Shimmer<'a, M, T, R> {
    pub(super) content: Element<'a, M, T, R>,
    pub(super) color: Color,
}

/// `content` is a text without a color of its own: it is drawn in `color`.
pub fn shimmer<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(content: impl Into<Element<'a, M, T, R>>, color: Color) -> Element<'a, M, T, R> {
    Element::new(Shimmer { content: content.into(), color })
}

/// The slices a shimmering label `b` is drawn in at `t` (0..1 of a sweep), each with its strength.
/// They meet on whole pixels, so no letter is cut by a seam or drawn twice.
pub(super) fn shimmer_slices(b: Rectangle, t: f32) -> Vec<(Rectangle, f32)> {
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

pub(super) struct ShimmerState {
    pub(super) start: Instant,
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

pub(super) const SWEEP_SECS: f32 = 2.2;

/// The band is drawn in strips this wide, each in one colour.
pub(super) const STRIP: f32 = 3.0;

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
pub(super) fn sweep_strips(band: Band, b: Rectangle, edge: f32) -> Vec<(Rectangle, f32)> {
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
    pub(super) content: Element<'a, M, T, R>,
    pub(super) band: Band,
    pub(super) base: Color,
    pub(super) peak: Color,
    pub(super) lead: f32,
    pub(super) tail: f32,
    pub(super) still: bool,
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

pub(super) fn blend(a: Color, b: Color, t: f32) -> Color {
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
