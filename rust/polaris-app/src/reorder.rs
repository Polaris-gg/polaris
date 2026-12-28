//! Things in a line (tabs beside each other, cards under each other) that can be dragged to
//! another place in it. The others make way while the pointer is still down.

use crate::app::Msg;
use crate::view::El;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, overlay, renderer};
use iced::{Border, Color, Event, Length, Padding, Point, Rectangle, Size, Vector, mouse};

/// A press that moves less than this is a click.
const SLACK: f32 = 5.0;

/// The place in the line for the one at `held` once its start was dragged to `start`: the one
/// whose start is nearest. `spans` are the (start, length) of each. The places stay the same as
/// things move, so nothing jumps back and forth between two of them.
fn place(spans: &[(f32, f32)], held: usize, start: f32) -> usize {
    let long = spans[held].1;
    let away = |i: usize| {
        let (at, len) = spans[i];
        (if i > held { at + len - long } else { at } - start).abs()
    };
    (0..spans.len()).fold(held, |best, i| if away(i) < away(best) { i } else { best })
}

/// Moves `held` to the place of `other`, unless it is on that side of it (`after`) already.
pub fn move_past<T: PartialEq>(list: &mut Vec<T>, held: &T, other: &T, after: bool) {
    let at = |x: &T| list.iter().position(|y| y == x);
    if let (Some(from), Some(to)) = (at(held), at(other))
        && from != to
        && (from > to) != after
    {
        let item = list.remove(from);
        list.insert(to, item);
    }
}

/// How the line runs and what of a thing can be grabbed and is outlined.
#[derive(Clone, Copy)]
pub struct Line {
    pub down: bool,
    /// Only this much from the top of a thing can be grabbed.
    pub grip: f32,
    /// And only this much from its left side.
    pub side: f32,
    /// What the outline leaves out at the edges.
    pub inset: Padding,
    pub radius: f32,
    pub ink: Color,
}

struct Reorder<'a, K> {
    content: El<'a>,
    keys: Vec<K>,
    line: Line,
    on_move: fn(K, K, bool) -> Msg,
}

struct Held<K> {
    keys: Vec<K>,
    /// What was pressed, where, and how far from its start.
    press: Option<(K, Point, f32)>,
    dragging: bool,
}

/// `content` lays out one box per key, in that order (more may follow them). `on_move` gets the
/// key being dragged, the one whose place it takes, and whether that is further on.
pub fn reorder<'a, K: Copy + PartialEq + 'static>(content: impl Into<El<'a>>, keys: Vec<K>, line: Line, on_move: fn(K, K, bool) -> Msg) -> El<'a> {
    iced::Element::new(Reorder { content: content.into(), keys, line, on_move })
}

impl<K: Copy + PartialEq + 'static> Reorder<'_, K> {
    fn boxes(&self, layout: Layout<'_>) -> Vec<Rectangle> {
        layout.children().take(self.keys.len()).map(|c| c.bounds()).collect()
    }
    fn gripped(&self, layout: Layout<'_>, cursor: mouse::Cursor) -> Option<usize> {
        let p = cursor.position_over(layout.bounds())?;
        self.boxes(layout).iter().position(|b| b.contains(p) && p.y < b.y + self.line.grip && p.x < b.x + self.line.side)
    }
    fn along(&self, p: Point) -> f32 {
        if self.line.down { p.y } else { p.x }
    }
}

impl<K: Copy + PartialEq + 'static> Widget<Msg, iced::Theme, iced::Renderer> for Reorder<'_, K> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Held<K>>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Held { keys: self.keys.clone(), press: None, dragging: false })
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }
    fn diff(&self, tree: &mut Tree) {
        let st = tree.state.downcast_mut::<Held<K>>();
        if st.keys != self.keys {
            // Each box takes its state along (how far it is scrolled, what is lit in it).
            let inner = &mut tree.children[0].children;
            if st.keys.len() <= inner.len() {
                let rest = inner.split_off(st.keys.len());
                let mut old: Vec<(K, Tree)> = st.keys.drain(..).zip(inner.drain(..)).collect();
                for k in &self.keys {
                    let kept = old.iter().position(|(o, _)| o == k).map(|i| old.remove(i).1);
                    inner.push(kept.unwrap_or_else(Tree::empty));
                }
                inner.extend(rest);
            }
            st.keys = self.keys.clone();
        }
        tree.diff_children(std::slice::from_ref(&self.content));
    }
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }
    // It has no box of its own: what is around it sees the line itself.
    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, op: &mut dyn Operation) {
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, op);
    }
    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>, viewport: &Rectangle) {
        let st = tree.state.downcast_mut::<Held<K>>();
        let mut seen = cursor;
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                st.dragging = false;
                st.press = None;
                if let (Some(i), Some(p)) = (self.gripped(layout, cursor), cursor.position())
                    && self.keys.len() > 1
                {
                    let b = self.boxes(layout)[i];
                    st.press = Some((self.keys[i], p, self.along(p) - self.along(b.position())));
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                // Beside the line the pointer still counts.
                if let (Some((key, from, hold)), Some(p)) = (st.press, cursor.land().position()) {
                    if !st.dragging && from.distance(p) > SLACK {
                        st.dragging = true;
                        shell.request_redraw();
                    }
                    let boxes = self.boxes(layout);
                    match self.keys.iter().position(|k| *k == key).filter(|i| *i < boxes.len()) {
                        Some(held) if st.dragging => {
                            let spans: Vec<(f32, f32)> = boxes.iter().map(|b| if self.line.down { (b.y, b.height) } else { (b.x, b.width) }).collect();
                            let to = place(&spans, held, self.along(p) - hold);
                            if to != held {
                                shell.publish((self.on_move)(key, self.keys[to], to > held));
                            }
                        }
                        Some(_) => {}
                        None => (st.press, st.dragging) = (None, false),
                    }
                }
                if st.dragging {
                    seen = mouse::Cursor::Unavailable;
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                st.press = None;
                if std::mem::take(&mut st.dragging) {
                    // The end of a drag is not a click on what is under it.
                    seen = mouse::Cursor::Unavailable;
                    shell.request_redraw();
                }
            }
            _ => {}
        }
        self.content.as_widget_mut().update(&mut tree.children[0], event, layout, seen, renderer, clipboard, shell, viewport);
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &iced::Renderer) -> mouse::Interaction {
        if tree.state.downcast_ref::<Held<K>>().dragging {
            return mouse::Interaction::Grabbing;
        }
        match self.content.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer) {
            mouse::Interaction::None if self.keys.len() > 1 && self.gripped(layout, cursor).is_some() => mouse::Interaction::Grab,
            other => other,
        }
    }
    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
        let st = tree.state.downcast_ref::<Held<K>>();
        let held = st.press.filter(|_| st.dragging).and_then(|(key, ..)| self.keys.iter().position(|k| *k == key));
        if let Some(b) = held.and_then(|i| self.boxes(layout).get(i).copied()) {
            let Line { inset, radius, ink, .. } = self.line;
            let bounds = Rectangle { x: b.x + inset.left, y: b.y + inset.top, width: b.width - inset.left - inset.right, height: b.height - inset.top - inset.bottom };
            let border = Border { color: ink, width: 1.5, radius: radius.into() };
            renderer.fill_quad(renderer::Quad { bounds, border, ..Default::default() }, Color { a: 0.08, ..ink });
        }
    }
    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, renderer: &iced::Renderer, viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, Msg, iced::Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::{move_past, place};

    #[test]
    fn a_dragged_thing_takes_the_nearest_place() {
        // 40, 100 and 60 long, 4 apart.
        let spans = [(0.0, 40.0), (44.0, 100.0), (148.0, 60.0)];
        assert_eq!(place(&spans, 0, 51.0), 0, "not yet half way past the long one");
        assert_eq!(place(&spans, 0, 53.0), 1);
        assert_eq!(place(&spans, 0, 900.0), 2, "past the end is the last place");
        assert_eq!(place(&spans, 2, -900.0), 0);
        // After the first change of place, the same pointer asks for nothing more.
        assert_eq!(place(&[(0.0, 100.0), (104.0, 40.0), (148.0, 60.0)], 1, 53.0), 1);
        assert_eq!(place(&[(0.0, 100.0), (104.0, 40.0), (148.0, 60.0)], 1, 51.0), 0, "and back again");
    }

    #[test]
    fn moving_past_another_counts_once() {
        let mut list = vec!['a', 'b', 'c', 'd'];
        move_past(&mut list, &'a', &'c', true);
        assert_eq!(list, ['b', 'c', 'a', 'd']);
        move_past(&mut list, &'a', &'c', true);
        assert_eq!(list, ['b', 'c', 'a', 'd'], "said twice, it is there already");
        move_past(&mut list, &'d', &'b', false);
        assert_eq!(list, ['d', 'b', 'c', 'a']);
        move_past(&mut list, &'x', &'b', false);
        move_past(&mut list, &'b', &'x', true);
        move_past(&mut list, &'b', &'b', true);
        assert_eq!(list, ['d', 'b', 'c', 'a']);
    }
}
