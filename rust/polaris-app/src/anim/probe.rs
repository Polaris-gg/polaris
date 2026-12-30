//! Tells where something stands in the window.

use super::*;

/// Reports its bounds (window coordinates) whenever they change, so overlays
/// can be placed against it (the composer's pickers open just above it).
pub struct Probe<'a, M, T, R> {
    pub(super) content: Element<'a, M, T, R>,
    pub(super) on_bounds: Box<dyn Fn(Rectangle) -> M + 'a>,
    pub(super) in_list: bool,
}

#[derive(Default)]
pub(super) struct Probed {
    /// The bounds it told last.
    pub(super) told: Option<Rectangle>,
    /// How far the list is scrolled that it is in.
    pub(super) scrolled: Vector,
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
