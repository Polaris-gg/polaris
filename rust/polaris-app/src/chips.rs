//! Chips in running text: a pill with a picture for something the text names (`ContextChip.tsx` in
//! the Electron app), or a link with a picture before its words. [`crate::select::Rich`] has them
//! among its spans, so that they wrap, and are selected and copied, with the words around them.

use crate::icons::Vector;
use iced::advanced::layout::{self, Layout};
use iced::advanced::text::Highlight;
use iced::advanced::widget::Tree;
use iced::advanced::{Renderer as _, overlay, renderer};
use iced::{Color, Element, Point, Rectangle, Size, mouse};
use std::ops::Range;
use std::time::Duration;

/// How long the pointer rests on a chip before its tip shows.
pub const REST: Duration = Duration::from_millis(420);
/// Between a chip and its tip, and between the tip and the window's edges.
const GAP: f32 = 5.0;
const EDGE: f32 = 8.0;

/// What was done to a chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Click,
    /// With Ctrl held, or ⌘ on a Mac.
    Command,
    Right,
}

pub struct Chip<'a, Message> {
    /// Which of the text's spans it is. The first one has the room for what is painted here: at its
    /// ends, or, before the words of a link, all of it.
    pub spans: Range<usize>,
    pub icon: Vector,
    /// How large its picture is, and how far from its left edge.
    pub side: f32,
    pub inset: f32,
    pub height: f32,
    /// What it is painted on, and what under the pointer. A link has none: a line of dots is under
    /// its words then.
    pub faces: Option<[Highlight; 2]>,
    /// What is copied for it, if that is not its words.
    pub copy: Option<String>,
    pub tip: Element<'a, Message>,
    pub on_press: Box<dyn Fn(Press) -> Message + 'a>,
}

impl<Message> Chip<'_, Message> {
    /// What is painted of it in a line, for where its words are there.
    pub fn pill(&self, words: Rectangle) -> Rectangle {
        Rectangle { y: words.center_y() - self.height / 2.0, height: self.height, ..words }
    }

    /// Paints what is under its words. `pieces`: where they are, one for each line they are on.
    pub fn paint(&self, renderer: &mut iced::Renderer, pieces: &[Rectangle], hovered: bool, viewport: &Rectangle) {
        for (i, piece) in pieces.iter().enumerate() {
            let pill = self.pill(*piece);
            if let Some(face) = self.faces.map(|faces| faces[usize::from(hovered)]) {
                renderer.fill_quad(renderer::Quad { bounds: pill, border: face.border, ..Default::default() }, face.background);
            }
            if i == 0 {
                self.icon.paint(renderer, Rectangle { x: pill.x + self.inset, y: pill.center_y() - self.side / 2.0, width: self.side, height: self.side }, viewport);
            }
        }
    }
}

/// How far apart the dots under a link are, and how large each is.
const DOTS: f32 = 4.0;
const DOT: f32 = 1.7;

/// Paints the line of dots under words that a link is under the pointer with. `words`: where they
/// are; `from`: where the link begins, as the dots go on from one piece of it to the next.
pub fn dotted(renderer: &mut iced::Renderer, words: Rectangle, from: f32, size: f32, ink: Color) {
    let y = words.center_y() + size * 0.65 - 1.0 - DOT / 2.0;
    for x in dots(words.x - from, words.width) {
        let bounds = Rectangle { x: from + x, y, width: DOT, height: DOT };
        renderer.fill_quad(renderer::Quad { bounds, border: iced::border::rounded(DOT / 2.0), ..Default::default() }, ink);
    }
}

/// Where the dots begin that are in `width` pixels from `at` on.
fn dots(at: f32, width: f32) -> impl Iterator<Item = f32> {
    let first = (at / DOTS).ceil();
    (0..).map(move |k| (first + k as f32) * DOTS + (DOTS - DOT) / 2.0).take_while(move |x| x + DOT <= at + width)
}

/// The tip of a chip, over it, or under it where there is no room.
pub struct Tip<'a, 'b, Message> {
    pub content: &'b mut Element<'a, Message>,
    pub tree: &'b mut Tree,
    /// Where the chip is in the window.
    pub chip: Rectangle,
}

impl<Message> overlay::Overlay<Message, iced::Theme, iced::Renderer> for Tip<'_, '_, Message> {
    fn layout(&mut self, renderer: &iced::Renderer, window: Size) -> layout::Node {
        let limits = layout::Limits::new(Size::ZERO, Size::new((window.width - 2.0 * EDGE).max(0.0), window.height));
        let node = self.content.as_widget_mut().layout(self.tree, renderer, &limits);
        let at = place(self.chip, node.size(), window);
        node.move_to(at)
    }

    fn draw(&self, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor) {
        self.content.as_widget().draw(self.tree, renderer, theme, style, layout, cursor, &layout.bounds());
    }
}

fn place(chip: Rectangle, tip: Size, window: Size) -> Point {
    let x = (chip.center_x() - tip.width / 2.0).min(window.width - tip.width - EDGE).max(EDGE);
    let over = chip.y - GAP - tip.height;
    Point::new(x, if over >= 0.0 { over } else { chip.y + chip.height + GAP })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dots_of_a_link_go_on_over_its_pieces() {
        let whole: Vec<f32> = dots(0.0, 41.0).collect();
        assert_eq!(whole.len(), 10);
        let pieces: Vec<f32> = dots(0.0, 18.0).chain(dots(18.0, 23.0)).collect();
        // The one that a border goes through is left out.
        assert_eq!(pieces, whole.iter().copied().filter(|x| *x < 16.0 || *x > 18.0).collect::<Vec<_>>());
        assert_eq!(dots(5.0, 2.0).count(), 0);
    }

    #[test]
    fn a_tip_stays_in_the_window() {
        let window = Size::new(400.0, 300.0);
        let at = |x: f32, y: f32, width: f32| place(Rectangle { x, y, width: 60.0, height: 17.0 }, Size::new(width, 24.0), window);
        assert_eq!(at(100.0, 100.0, 80.0), Point::new(90.0, 71.0));
        // At the left and the right edge, and wider than the window.
        assert_eq!([at(0.0, 100.0, 80.0).x, at(340.0, 100.0, 80.0).x, at(100.0, 100.0, 500.0).x], [EDGE, 312.0, EDGE]);
        // No room over it.
        assert_eq!(at(100.0, 10.0, 80.0).y, 32.0);
    }
}
