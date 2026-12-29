//! A list in parts, each under a head that stays at the top of what is in sight as long as its part
//! does (CSS `position: sticky`). To be scrolled by [`crate::anim::smooth_scroll_to`].

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Shell, Widget};
use iced::{Color, Element, Event, Length, Point, Rectangle, Size, Vector, mouse};

pub struct Headed<'a, M, T, R> {
    /// Heads and rows as they stand under each other.
    boxes: Vec<Element<'a, M, T, R>>,
    /// Which of them are heads.
    heads: Vec<usize>,
    /// What a head stands on.
    face: Color,
    /// The free room over the list, and under each part.
    gap: f32,
}

/// The parts, each a head and its rows, and the place among the boxes laid out of the row `lit` (its
/// part, and its place there), with room for the head over it: to be brought into sight.
pub fn headed<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(parts: Vec<(Element<'a, M, T, R>, Vec<Element<'a, M, T, R>>)>, lit: (usize, usize), face: Color, gap: f32) -> (Element<'a, M, T, R>, usize) {
    let (mut boxes, mut heads, mut at) = (vec![], vec![], 0);
    for (part, (head, rows)) in parts.into_iter().enumerate() {
        heads.push(boxes.len());
        boxes.push(head);
        if part == lit.0 {
            at = boxes.len() + lit.1;
        }
        boxes.extend(rows);
    }
    at += boxes.len();
    (Element::new(Headed { boxes, heads, face, gap }), at)
}

/// Which of the heads stays at the top, and how far that is from its own place. `parts`: where each
/// head begins, how high it is, and where the last of its rows ends.
fn stuck(parts: impl Iterator<Item = (f32, f32, f32)>, top: f32) -> Option<(usize, f32)> {
    let (part, (begin, height, end)) = parts.enumerate().take_while(|(_, (begin, ..))| *begin < top).last()?;
    // Its rows push it out as they end.
    (end > top).then(|| (part, top.min(end - height) - begin))
}

impl<M, T, R: iced::advanced::Renderer> Headed<'_, M, T, R> {
    /// The head that stays at the top of what is in sight, how far it is moved for that, and where
    /// it is then.
    fn stuck(&self, layout: Layout<'_>, viewport: &Rectangle) -> Option<(usize, f32, Rectangle)> {
        let at: Vec<Rectangle> = layout.children().take(self.boxes.len()).map(|child| child.bounds()).collect();
        let parts = self.heads.iter().enumerate().map(|(part, head)| {
            let last = self.heads.get(part + 1).map_or(at.len(), |next| *next) - 1;
            (at[*head].y, at[*head].height, at[last].y + at[last].height)
        });
        let (part, by) = stuck(parts, viewport.y)?;
        let head = self.heads[part];
        Some((head, by, at[head] + Vector::new(0.0, by)))
    }

    /// The pointer as the rows see it: a head in front of them is in its way.
    fn behind(&self, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) -> mouse::Cursor {
        match self.stuck(layout, viewport) {
            Some((.., place)) if cursor.is_over(place) => mouse::Cursor::Unavailable,
            _ => cursor,
        }
    }
}

impl<M, T, R: iced::advanced::Renderer> Widget<M, T, R> for Headed<'_, M, T, R> {
    fn children(&self) -> Vec<Tree> {
        self.boxes.iter().map(Tree::new).collect()
    }
    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.boxes);
    }
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }
    fn layout(&mut self, tree: &mut Tree, renderer: &R, limits: &layout::Limits) -> layout::Node {
        let limits = layout::Limits::new(Size::ZERO, Size::new(limits.max().width, f32::INFINITY));
        let mut heads = self.heads.iter().copied().peekable();
        let (mut nodes, mut places) = (Vec::with_capacity(self.boxes.len() * 2), Vec::with_capacity(self.boxes.len()));
        let (mut y, mut head) = (self.gap, 0.0);
        for (i, (child, state)) in self.boxes.iter_mut().zip(&mut tree.children).enumerate() {
            let is_head = heads.next_if_eq(&i).is_some();
            if is_head && i > 0 {
                y += self.gap;
            }
            let node = child.as_widget_mut().layout(state, renderer, &limits);
            let size = node.size();
            // The first row brings everything over it along.
            let over = if is_head { 0.0 } else if i == 1 { y } else { head };
            places.push(layout::Node::new(Size::new(size.width, size.height + over)).move_to(Point::new(0.0, y - over)));
            nodes.push(node.move_to(Point::new(0.0, y)));
            y += size.height;
            if is_head {
                head = size.height;
            }
        }
        nodes.append(&mut places);
        layout::Node::with_children(Size::new(limits.max().width, y + self.gap), nodes)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &R, op: &mut dyn Operation) {
        for ((child, state), layout) in self.boxes.iter_mut().zip(&mut tree.children).zip(layout.children()) {
            child.as_widget_mut().operate(state, layout, renderer, op);
        }
    }
    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &R, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, M>, viewport: &Rectangle) {
        let cursor = self.behind(layout, cursor, viewport);
        for ((child, state), layout) in self.boxes.iter_mut().zip(&mut tree.children).zip(layout.children()) {
            child.as_widget_mut().update(state, event, layout, cursor, renderer, clipboard, shell, viewport);
        }
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &R) -> mouse::Interaction {
        let cursor = self.behind(layout, cursor, viewport);
        let each = self.boxes.iter().zip(&tree.children).zip(layout.children());
        each.map(|((child, state), layout)| child.as_widget().mouse_interaction(state, layout, cursor, viewport, renderer)).max().unwrap_or_default()
    }
    fn draw(&self, tree: &Tree, renderer: &mut R, theme: &T, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let stuck = self.stuck(layout, viewport);
        let cursor = self.behind(layout, cursor, viewport);
        for (i, ((child, state), layout)) in self.boxes.iter().zip(&tree.children).zip(layout.children()).enumerate() {
            if layout.bounds().intersects(viewport) && stuck.is_none_or(|(head, ..)| head != i) {
                child.as_widget().draw(state, renderer, theme, style, layout, cursor, viewport);
            }
        }
        if let Some((head, by, place)) = stuck
            && let Some(layout) = layout.children().nth(head)
        {
            // A layer of its own, or the rows' words would be in front of it.
            renderer.with_layer(place, |renderer| {
                renderer.fill_quad(Quad { bounds: place, ..Default::default() }, self.face);
                renderer.with_translation(Vector::new(0.0, by), |renderer| {
                    self.boxes[head].as_widget().draw(&tree.children[head], renderer, theme, style, layout, cursor, &layout.bounds());
                });
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::space;

    type Test<'a> = Element<'a, (), iced::Theme, ()>;

    /// Two parts of three and two rows: heads 32 high, rows 28, 8 between them.
    fn list<'a>(lit: (usize, usize)) -> (Test<'a>, usize) {
        let rows = |count: usize| (0..count).map(|_| space().height(28).into()).collect::<Vec<Test<'a>>>();
        headed(vec![(space().height(32).into(), rows(3)), (space().height(32).into(), rows(2))], lit, Color::BLACK, 8.0)
    }

    #[test]
    fn a_row_comes_into_sight_under_its_head() {
        let laid = |lit| {
            let (mut list, at) = list(lit);
            let mut tree = Tree::new(list.as_widget());
            let node = list.as_widget_mut().layout(&mut tree, &(), &layout::Limits::new(Size::ZERO, Size::new(300.0, 100.0)));
            assert_eq!(node.size().height, 8.0 + 32.0 + 3.0 * 28.0 + 8.0 + 32.0 + 2.0 * 28.0 + 8.0);
            let place = node.children()[at].bounds();
            (place.y, place.height)
        };
        assert_eq!(laid((0, 0)), (0.0, 68.0), "the first one from the top of the list on");
        assert_eq!(laid((0, 2)), (64.0, 60.0));
        assert_eq!(laid((1, 0)), (132.0, 60.0), "from its head on");
        assert_eq!(laid((1, 1)), (160.0, 60.0));
    }

    #[test]
    fn a_head_stays_until_its_rows_end() {
        let parts = || [(8.0, 32.0, 124.0), (132.0, 32.0, 220.0)].into_iter();
        assert_eq!(stuck(parts(), 0.0), None);
        assert_eq!(stuck(parts(), 8.0), None, "it is where it belongs");
        assert_eq!(stuck(parts(), 50.0), Some((0, 42.0)));
        assert_eq!(stuck(parts(), 110.0), Some((0, 84.0)), "pushed out by the end of its rows");
        assert_eq!(stuck(parts(), 126.0), None, "between two parts");
        assert_eq!(stuck(parts(), 150.0), Some((1, 18.0)));
        assert_eq!(stuck(parts(), 400.0), None);
        assert_eq!(stuck(std::iter::empty(), 10.0), None);
    }
}
