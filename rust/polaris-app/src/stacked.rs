//! Boxes under each other, as many as you like: each takes what its content needs. When that is
//! more than the height there is, the long ones are cut (and scroll), but never under a height
//! that is still of use: past that the whole stack is taller than its place and scrolls.

use crate::app::Msg;
use crate::view::El;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay, renderer};
use iced::{Event, Length, Point, Rectangle, Size, Vector, mouse};

/// Divides `room` among boxes that would like `wanted` each. One that wants less than an even
/// part gets what it wants, and what it leaves goes to the others.
pub fn shares(wanted: &[f32], room: f32) -> Vec<f32> {
    let mut order: Vec<usize> = (0..wanted.len()).collect();
    order.sort_by(|a, b| wanted[*a].total_cmp(&wanted[*b]));
    let (mut out, mut left) = (vec![0.0; wanted.len()], room.max(0.0));
    for (done, i) in order.into_iter().enumerate() {
        out[i] = wanted[i].min(left / (wanted.len() - done) as f32);
        left -= out[i];
    }
    out
}

/// The height of each box: its part of `room`, but at least `least` of what it wants.
pub fn heights(wanted: &[f32], room: f32, least: f32) -> Vec<f32> {
    shares(wanted, room).into_iter().zip(wanted).map(|(part, want)| part.max(want.min(least))).collect()
}

struct Stacked<'a> {
    boxes: Vec<El<'a>>,
    room: f32,
    least: f32,
}

/// The boxes from the top down in a place `room` tall; see [`heights`]. Each must be only as
/// tall as its content (`Length::Shrink`).
pub fn stacked<'a>(boxes: Vec<El<'a>>, room: f32, least: f32) -> El<'a> {
    iced::Element::new(Stacked { boxes, room, least })
}

impl Widget<Msg, iced::Theme, iced::Renderer> for Stacked<'_> {
    fn children(&self) -> Vec<Tree> {
        self.boxes.iter().map(Tree::new).collect()
    }
    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.boxes);
    }
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }
    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let width = limits.max().width;
        let count = self.boxes.len();
        // Once with no end to the height, to learn what each needs, then with its part of it.
        let mut lay = |i: usize, height: f32| self.boxes[i].as_widget_mut().layout(&mut tree.children[i], renderer, &layout::Limits::new(Size::ZERO, Size::new(width, height)));
        let wanted: Vec<f32> = (0..count).map(|i| lay(i, f32::INFINITY).size().height).collect();
        let mut y = 0.0;
        let nodes = heights(&wanted, self.room, self.least)
            .into_iter()
            .enumerate()
            .map(|(i, height)| {
                let node = lay(i, height).move_to(Point::new(0.0, y));
                y += height;
                node
            })
            .collect();
        layout::Node::with_children(Size::new(width, y), nodes)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, op: &mut dyn Operation) {
        for ((child, state), layout) in self.boxes.iter_mut().zip(&mut tree.children).zip(layout.children()) {
            child.as_widget_mut().operate(state, layout, renderer, op);
        }
    }
    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>, viewport: &Rectangle) {
        for ((child, state), layout) in self.boxes.iter_mut().zip(&mut tree.children).zip(layout.children()) {
            child.as_widget_mut().update(state, event, layout, cursor, renderer, clipboard, shell, viewport);
        }
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &iced::Renderer) -> mouse::Interaction {
        let each = self.boxes.iter().zip(&tree.children).zip(layout.children());
        each.map(|((child, state), layout)| child.as_widget().mouse_interaction(state, layout, cursor, viewport, renderer)).max().unwrap_or_default()
    }
    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        for ((child, state), layout) in self.boxes.iter().zip(&tree.children).zip(layout.children()) {
            child.as_widget().draw(state, renderer, theme, style, layout, cursor, viewport);
        }
    }
    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, renderer: &iced::Renderer, viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, Msg, iced::Theme, iced::Renderer>> {
        overlay::from_children(&mut self.boxes, tree, layout, renderer, viewport, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::{heights, shares};

    #[test]
    fn many_boxes_keep_a_height_of_use_and_the_stack_grows() {
        assert_eq!(heights(&[100.0, 5000.0], 800.0, 300.0), [100.0, 700.0], "they fit: as before");
        assert_eq!(heights(&[5000.0, 120.0, 5000.0, 5000.0], 600.0, 300.0), [300.0, 120.0, 300.0, 300.0]);
    }

    #[test]
    fn a_short_box_leaves_its_room_to_the_long_ones() {
        assert_eq!(shares(&[100.0, 200.0], 800.0), [100.0, 200.0], "room for all: each as tall as its content");
        assert_eq!(shares(&[100.0, 5000.0], 800.0), [100.0, 700.0]);
        assert_eq!(shares(&[5000.0, 100.0, 5000.0], 900.0), [400.0, 100.0, 400.0]);
        assert_eq!(shares(&[500.0, 500.0], 600.0), [300.0, 300.0]);
        assert_eq!(shares(&[10.0], -5.0), [0.0]);
        assert!(shares(&[], 100.0).is_empty());
    }
}
