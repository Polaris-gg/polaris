//! The card that tells about a thread while the pointer rests on its row in the sidebar
//! (`ThreadHoverCard.tsx`): beside the row, level with its top. It only shows, so the pointer
//! goes through it, and it is built the moment it opens: a long list costs nothing.

use crate::app::Msg;
use crate::ui::place_in;
use crate::view::El;
use iced::advanced::layout::{self, Layout};
use iced::advanced::overlay;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, renderer};
use iced::{Event, Length, Point, Rectangle, Size, Vector, mouse, window};
use std::cell::Cell;
use std::time::{Duration, Instant};

/// The pointer rests this long on a row first (the thread list's `TooltipProvider`)...
const REST: Duration = Duration::from_millis(150);
/// ...unless another row's card is open, or was a moment ago.
const WARM: Duration = Duration::from_millis(400);
/// From the row to its card.
const GAP: f32 = 4.0;

thread_local! {
    /// How many cards are open, and when the last one closed.
    static CARDS: Cell<(usize, Option<Instant>)> = const { Cell::new((0, None)) };
}

fn warm(now: Instant) -> bool {
    let (open, closed) = CARDS.get();
    open > 0 || closed.is_some_and(|at| now.duration_since(at) < WARM)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Away,
    /// The pointer is on the row since then.
    Resting(Instant),
    Open,
    /// A press on the row put the card away until the pointer has left.
    Done,
}

impl Stage {
    fn next(self, over: bool, pressed: bool, warm: bool, now: Instant) -> Self {
        match self {
            _ if !over => Self::Away,
            _ if pressed => Self::Done,
            Self::Away if warm => Self::Open,
            Self::Away => Self::Resting(now),
            Self::Resting(since) if now.duration_since(since) >= REST => Self::Open,
            same => same,
        }
    }
}

/// A row's stage. An open one counts in [`CARDS`], also when its row goes from the list.
#[derive(Default)]
struct State(Stage);

impl State {
    fn set(&mut self, stage: Stage) {
        let (open, closed) = CARDS.get();
        match (self.0 == Stage::Open, stage == Stage::Open) {
            (false, true) => CARDS.set((open + 1, closed)),
            (true, false) => CARDS.set((open.saturating_sub(1), Some(Instant::now()))),
            _ => {}
        }
        self.0 = stage;
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.set(Stage::Away);
    }
}

pub struct Peek<'a> {
    row: El<'a>,
    make: Box<dyn Fn() -> El<'a> + 'a>,
    card: Option<El<'a>>,
    window: Size,
    on: bool,
}

/// `row` with the card `make` builds. `on`: nothing is open over the page that hides the row.
pub fn peek<'a>(row: impl Into<El<'a>>, window: Size, on: bool, make: impl Fn() -> El<'a> + 'a) -> El<'a> {
    El::new(Peek { row: row.into(), make: Box::new(make), card: None, window, on })
}

impl Widget<Msg, iced::Theme, iced::Renderer> for Peek<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.row), Tree::empty()]
    }

    fn diff(&self, tree: &mut Tree) {
        // The card's own tree is brought up to date when the card is built.
        tree.children[0].diff(&self.row);
    }

    fn size(&self) -> Size<Length> {
        self.row.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.row.as_widget().size_hint()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        self.row.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }

    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>, viewport: &Rectangle) {
        if let Event::Mouse(_) | Event::Window(window::Event::RedrawRequested(_)) = event {
            let state = tree.state.downcast_mut::<State>();
            let now = Instant::now();
            let over = self.on && cursor.is_over(layout.bounds()) && !matches!(event, Event::Mouse(mouse::Event::CursorLeft));
            let pressed = matches!(event, Event::Mouse(mouse::Event::ButtonPressed(_)));
            let (was, stage) = (state.0, state.0.next(over, pressed, warm(now), now));
            state.set(stage);
            if let Stage::Resting(since) = stage {
                shell.request_redraw_at(since + REST);
            }
            if (was == Stage::Open) != (stage == Stage::Open) {
                shell.invalidate_layout();
                shell.request_redraw();
            }
        }
        self.row.as_widget_mut().update(&mut tree.children[0], event, layout, cursor, renderer, clipboard, shell, viewport);
    }

    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &iced::Renderer) -> mouse::Interaction {
        self.row.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        self.row.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, operation: &mut dyn Operation) {
        self.row.as_widget_mut().operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, renderer: &iced::Renderer, viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, Msg, iced::Theme, iced::Renderer>> {
        let open = self.on && tree.state.downcast_ref::<State>().0 == Stage::Open;
        let [row_tree, card_tree] = tree.children.as_mut_slice() else { return None };
        let inner = self.row.as_widget_mut().overlay(row_tree, layout, renderer, viewport, translation);
        let card = open.then(|| {
            let card = self.card.get_or_insert_with(|| {
                let card = (self.make)();
                card_tree.diff(&card);
                card
            });
            let row = layout.bounds() + translation;
            overlay::Element::new(Box::new(Card { card, tree: card_tree, at: Point::new(row.x + row.width + GAP, row.y), window: self.window }))
        });
        if inner.is_none() && card.is_none() {
            return None;
        }
        Some(overlay::Group::with_children(inner.into_iter().chain(card).collect()).overlay())
    }
}

struct Card<'a, 'b> {
    card: &'b mut El<'a>,
    tree: &'b mut Tree,
    at: Point,
    window: Size,
}

impl overlay::Overlay<Msg, iced::Theme, iced::Renderer> for Card<'_, '_> {
    fn layout(&mut self, renderer: &iced::Renderer, _bounds: Size) -> layout::Node {
        let node = self.card.as_widget_mut().layout(self.tree, renderer, &layout::Limits::new(Size::ZERO, self.window));
        let (x, y) = place_in(self.window, self.at, node.size());
        node.move_to(Point::new(x, y))
    }

    fn draw(&self, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor) {
        self.card.as_widget().draw(self.tree, renderer, theme, style, layout, cursor, &layout.bounds());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_opens_after_a_rest_and_the_next_one_at_once() {
        let start = Instant::now();
        let resting = Stage::Away.next(true, false, false, start);
        assert_eq!(resting, Stage::Resting(start));
        assert_eq!(resting.next(true, false, false, start + REST / 2), resting, "not yet, and the rest counts from its start");
        assert_eq!(resting.next(true, false, false, start + REST), Stage::Open);
        assert_eq!(resting.next(false, false, false, start + REST), Stage::Away);
        assert_eq!(Stage::Away.next(true, false, true, start), Stage::Open, "from one row to the next there is no wait");
    }

    #[test]
    fn a_press_puts_the_card_away_until_the_pointer_left() {
        let now = Instant::now();
        let done = Stage::Open.next(true, true, true, now);
        assert_eq!(done, Stage::Done);
        assert_eq!(done.next(true, false, true, now + REST * 9), Stage::Done);
        assert_eq!(done.next(false, false, true, now), Stage::Away);
    }

    #[test]
    fn open_cards_are_counted_also_when_their_row_goes() {
        let now = Instant::now();
        assert!(!warm(now));
        let mut row = State::default();
        row.set(Stage::Open);
        row.set(Stage::Open);
        assert_eq!(CARDS.get().0, 1);
        drop(row);
        assert_eq!(CARDS.get().0, 0);
        assert!(warm(Instant::now()));
        assert!(!warm(Instant::now() + WARM * 2));
    }
}
