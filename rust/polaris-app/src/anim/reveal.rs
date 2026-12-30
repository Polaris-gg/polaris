//! What comes in: pages, messages, pop-ups, groups that unfold, and the dim behind a dialog.

use super::*;

/// Fades and rises its content in when it first appears, or when `key` changes. Popovers and
/// dialogs grow instead, as the Electron app's do.
pub struct Reveal<'a, M, T, R> {
    pub(super) content: Element<'a, M, T, R>,
    /// The surface color the content sits on; a veil of it fades away to fake opacity.
    pub(super) veil: Color,
    pub(super) radius: f32,
    pub(super) rise: f32,
    pub(super) duration: f32,
    pub(super) key: u64,
    /// Grows from this share of its size about a point of its box (0..1 each way), on the
    /// Electron app's curve.
    pub(super) grows: Option<(f32, f32, f32)>,
    pub(super) still: bool,
    /// What it shows, by a name of its own ([`Reveal::id`]).
    pub(super) id: Option<u64>,
    /// How far the fade and the rise are at each share of their time.
    pub(super) curve: fn(f32) -> f32,
}

pub(super) struct RevealState {
    pub(super) start: Instant,
    pub(super) key: u64,
    /// It was whole when it appeared: nothing plays.
    pub(super) done: bool,
}

pub(super) static VEILS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// When each named entrance began, and the page they are on.
pub(super) static ARRIVED: std::sync::Mutex<Option<(u64, std::collections::HashMap<u64, Instant>)>> = std::sync::Mutex::new(None);

/// Named entrances ([`Reveal::id`]) play once per `page`: called with what is on screen before
/// it is drawn. Another page, or the same one opened again, starts them over.
pub fn page(page: u64) {
    let mut arrived = ARRIVED.lock().unwrap_or_else(|e| e.into_inner());
    if arrived.as_ref().is_none_or(|(of, _)| *of != page) {
        *arrived = Some((page, Default::default()));
    }
}

/// When the entrance named `id` began: now, unless it has been on this page before.
pub(super) fn arrived(id: u64) -> Instant {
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

/// Unfolds from zero to its content's height when it first appears.
pub struct Grow<'a, M, T, R> {
    pub(super) content: Element<'a, M, T, R>,
    pub(super) duration: f32,
}

pub(super) struct GrowState {
    pub(super) start: Instant,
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

/// What sits behind a dialog: a dim that fades in and, once ready, a blurred
/// picture of the window that fades in over it. Clicks pass through to the
/// dialog's own close area.
pub struct Scrim {
    pub(super) dim: Color,
    pub(super) frost: Option<(iced::widget::image::Handle, Instant)>,
    pub(super) since: Instant,
}

/// `since`: when the dialog opened; `frost`: the blurred window and when it arrived.
pub fn scrim<'a, M: 'a>(dim: Color, frost: Option<(iced::widget::image::Handle, Instant)>, since: Instant) -> Element<'a, M, iced::Theme, iced::Renderer> {
    Element::new(Scrim { dim, frost, since })
}

/// The Electron app's dialog backdrop: `transition-all duration-200`.
pub(super) const SCRIM_IN: f32 = 0.2;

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
pub(super) fn grown(bounds: Rectangle, origin: (f32, f32), scale: f32) -> iced::Transformation {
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
