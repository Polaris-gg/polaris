//! A background that lights up under the pointer.

use super::*;

/// Draws a fading background behind its content: `hover` while the cursor is
/// over it and `selected` (with an optional border) while `active`.
pub struct Hover<'a, M, T, R> {
    pub(super) content: Element<'a, M, T, R>,
    pub(super) base: Option<(Color, Option<Color>, iced::Shadow)>,
    pub(super) hover: Color,
    pub(super) selected: Option<(Color, Option<Color>)>,
    pub(super) active: bool,
    pub(super) radius: f32,
    /// A menu row: what Enter runs while the keyboard has lit it (see [`Keys`]).
    pub(super) runs: Option<M>,
}

pub(super) struct HoverState {
    pub(super) over: bool,
    pub(super) hover: Tween,
    pub(super) active: Tween,
    pub(super) init: bool,
    /// A menu row: lit at once instead of faded, and within the keyboard's reach.
    pub(super) row: bool,
    /// Lit from the keyboard.
    pub(super) lit: bool,
    /// The keyboard has the highlight: the row under a resting mouse is not lit.
    pub(super) mute: bool,
    /// The row of the choice in effect, where the keyboard starts from.
    pub(super) chosen: bool,
    /// Where it was laid out last, to scroll it into sight.
    pub(super) bounds: Rectangle,
    /// What it runs, whatever the message type.
    pub(super) runs: Option<Box<dyn std::any::Any>>,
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

pub(super) const HOVER_IN: f32 = 0.1;

pub(super) const HOVER_OUT: f32 = 0.22;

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
