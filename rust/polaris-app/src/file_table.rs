//! The table in a file with commas or tabs between its values (`DelimitedTablePreview.tsx` in the
//! Electron app).
//!
//! One widget draws it. It can have thousands of cells, so none of them is a widget of its own, and
//! only those in sight are drawn. It is as tall as all its rows and belongs into a list that scrolls
//! it ([`crate::anim::smooth_scroll_show`]); its first row stays at the top of what is in sight.

use crate::diff_view::Pen;
use crate::mdtable::spread;
use crate::theme::Tokens;
use crate::ui::fade;
use crate::uifont;
use iced::advanced::graphics::text::Paragraph;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::text::{self, LineHeight, Paragraph as _, Shaping, Wrapping};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, clipboard};
use iced::{Element, Event, Font, Length, Pixels, Point, Rectangle, Size, alignment, keyboard, mouse, window};

/// A cell asks for no more room than this, the free edge around its words included.
const WIDEST: f32 = 320.0;
/// That edge, at the sides and over and under them.
const EDGE: (f32, f32) = (12.0, 6.0);
const TEXT: f32 = 12.0;
const LINE: f32 = 16.0;

/// A cell: its row and its column.
type Place = (usize, usize);

struct Cell {
    words: Paragraph,
    /// The room it asks for.
    asks: f32,
    /// Its words would go on: how they break depends on the room it gets.
    breaks: bool,
}

/// What the cells were placed for.
#[derive(Clone, Copy, PartialEq)]
struct For {
    list: u64,
    version: u64,
    scale: f32,
    font: Font,
    width: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    Cells,
    /// The bar that shows how far the table is moved to the side.
    Bar { from: f32, aside: f32 },
}

#[derive(Default)]
struct State {
    made: Option<For>,
    cells: Vec<Vec<Cell>>,
    /// Where each column begins and where the last one ends, and the same for the rows.
    lefts: Vec<f32>,
    tops: Vec<f32>,
    aside: f32,
    held: Option<Held>,
    /// The cells that are selected, from the one that was pressed to the one across.
    picked: Option<(Place, Place)>,
    over: bool,
    modifiers: keyboard::Modifiers,
    /// Where what is in sight begins and ends in the table, and how far the pointer is off for it.
    sight: (f32, f32),
    scrolled: f32,
}

pub struct TableView<'a> {
    t: Tokens,
    rows: &'a [Vec<String>],
    list: u64,
    version: u64,
}

/// The table with these rows, the first of which names the columns. `list` is another number for
/// another table, `version` for the same one whenever something in it changed.
pub fn table_view(t: Tokens, rows: &[Vec<String>], (list, version): (u64, u64)) -> TableView<'_> {
    TableView { t, rows, list, version }
}

/// The columns that share a width, each beginning on a whole pixel.
fn lefts(asks: &[f32], width: f32) -> Vec<f32> {
    let mut at = 0.0;
    let ends = spread(asks, width).into_iter().map(|w| { at += w; f32::round(at) });
    std::iter::once(0.0).chain(ends).collect()
}

/// The one of the rows or columns that `at` is in, or the nearest.
fn nearest(edges: &[f32], at: f32) -> usize {
    edges.partition_point(|edge| *edge <= at).saturating_sub(1).min(edges.len().saturating_sub(2))
}

/// The cells between two that lie across from each other, for a spreadsheet.
fn copied(rows: &[Vec<String>], (a, b): (Place, Place)) -> String {
    let (top, end) = (a.0.min(b.0), a.0.max(b.0));
    let (left, right) = (a.1.min(b.1), a.1.max(b.1));
    let single = top == end && left == right;
    let cell = |row: &Vec<String>, c: usize| {
        let words = row.get(c).map_or("", String::as_str);
        if !single && words.contains(['\t', '\n', '\r', '"']) { format!("\"{}\"", words.replace('"', "\"\"")) } else { words.to_owned() }
    };
    let rows = rows.iter().take(end + 1).skip(top);
    rows.map(|row| (left..=right).map(|c| cell(row, c)).collect::<Vec<_>>().join("\t")).collect::<Vec<_>>().join("\n")
}

impl State {
    fn width(&self) -> f32 {
        self.lefts.last().copied().unwrap_or(0.0)
    }

    /// How far it can be moved to the side.
    fn most(&self) -> f32 {
        (self.width() - self.made.map_or(0.0, |m| m.width)).max(0.0)
    }

    /// Where the first row is: at the top of what is in sight.
    fn head(&self) -> f32 {
        let last = self.tops.len().saturating_sub(2);
        self.sight.0.min(self.tops.get(last).copied().unwrap_or(0.0)).max(0.0)
    }

    /// The bar for moving it to the side, and its thumb.
    fn bar(&self) -> Option<(Rectangle, Rectangle)> {
        let (width, most) = (self.made?.width, self.most());
        let track = Rectangle { x: 0.0, y: self.sight.1 - 9.0, width, height: 6.0 };
        let thumb = (width * width / (width + most)).max(24.0);
        (most > 0.0).then(|| (track, Rectangle { x: (width - thumb) * self.aside.min(most) / most, width: thumb, ..track }))
    }

    /// The cell at a place of the table, or the nearest.
    fn at(&self, p: Point) -> Place {
        let head = self.head();
        let row = if p.y < head + self.tops.get(1).copied().unwrap_or(0.0) { 0 } else { nearest(&self.tops, p.y) };
        (row, nearest(&self.lefts, p.x + self.aside))
    }

    fn place(&mut self, view: &TableView<'_>, now: For) {
        let t = view.t;
        let (side, over) = (t.s(EDGE.0), t.s(EDGE.1));
        let before = self.made.replace(now);
        if before.is_none_or(|b| b.list != now.list) {
            self.aside = 0.0;
        }
        if before.is_none_or(|b| For { width: 0.0, ..b } != For { width: 0.0, ..now }) {
            let most = t.s(WIDEST) - 2.0 * side;
            let shape = |words: &String, font: Font| {
                let words = Paragraph::with_text(text::Text {
                    content: words.as_str(),
                    bounds: Size::INFINITE,
                    size: Pixels(t.s(TEXT)),
                    line_height: LineHeight::Absolute(Pixels(t.s(LINE))),
                    font,
                    align_x: text::Alignment::Default,
                    align_y: alignment::Vertical::Top,
                    shaping: Shaping::Advanced,
                    wrapping: Wrapping::WordOrGlyph,
                });
                let width = words.min_bounds().width.ceil();
                Cell { words, asks: width.min(most) + 2.0 * side, breaks: width > most }
            };
            self.cells = view.rows.iter().enumerate().map(|(r, row)| row.iter().map(|c| shape(c, if r == 0 { uifont::medium() } else { uifont::current() })).collect()).collect();
            (self.picked, self.held) = (None, None);
        }
        let mut asks = vec![0.0f32; self.cells.iter().map(Vec::len).max().unwrap_or(0)];
        for (c, cell) in self.cells.iter().flat_map(|row| row.iter().enumerate()) {
            asks[c] = asks[c].max(cell.asks);
        }
        self.lefts = lefts(&asks, now.width);
        let mut y = 0.0;
        self.tops = vec![y];
        for row in &mut self.cells {
            let mut height = t.s(LINE);
            for (c, cell) in row.iter_mut().enumerate() {
                if cell.breaks {
                    cell.words.resize(Size::new(self.lefts[c + 1] - self.lefts[c] - 2.0 * side, f32::INFINITY));
                }
                height = height.max(cell.words.min_bounds().height);
            }
            // And the line under it.
            y += (height + 2.0 * over).round() + 1.0;
            self.tops.push(y);
        }
    }
}

impl TableView<'_> {
    /// One row, its top at `y` of the table.
    fn draw_row(&self, pen: &mut Pen<'_>, state: &State, row: usize, origin: Point, y: f32) {
        let t = self.t;
        let height = state.tops[row + 1] - state.tops[row];
        let band = Rectangle { x: origin.x, y: origin.y + y, width: state.made.map_or(0.0, |m| m.width), height };
        let head = row == 0;
        if head || row % 2 == 0 {
            pen.fill(band, fade(t.muted, if head { 0.6 } else { 0.3 }));
        }
        pen.fill(Rectangle { y: band.y + height - 1.0, height: 1.0, ..band }, if head { t.border } else { fade(t.border, 0.6) });
        let first = nearest(&state.lefts, state.aside);
        let last = nearest(&state.lefts, state.aside + band.width);
        for (c, cell) in state.cells[row].iter().enumerate().take(last + 1).skip(first) {
            let room = Rectangle { x: origin.x - state.aside + state.lefts[c], width: state.lefts[c + 1] - state.lefts[c], ..band };
            let picked = state.picked.is_some_and(|(a, b)| (a.0.min(b.0)..=a.0.max(b.0)).contains(&row) && (a.1.min(b.1)..=a.1.max(b.1)).contains(&c));
            if picked {
                pen.fill(room, fade(t.primary, 0.28));
            }
            // The names of the columns end on one line, the values begin on one.
            let down = if head { height - 1.0 - t.s(EDGE.1) - cell.words.min_bounds().height } else { t.s(EDGE.1) };
            if let Some(mut pen) = pen.within(room) {
                pen.words(&cell.words, Point::new(room.x + t.s(EDGE.0), room.y + down), t.foreground);
            }
        }
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for TableView<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, _renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        let now = For { list: self.list, version: self.version, scale: self.t.scale, font: uifont::current(), width: limits.max().width };
        if state.made != Some(now) {
            state.place(self, now);
        }
        layout::Node::new(Size::new(now.width, state.tops.last().copied().unwrap_or(0.0)))
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, _theme: &iced::Theme, _style: &renderer::Style, layout: Layout<'_>, _cursor: mouse::Cursor, viewport: &Rectangle) {
        let bounds = layout.bounds();
        let Some(seen) = bounds.intersection(viewport) else { return };
        let state = tree.state.downcast_ref::<State>();
        if state.cells.is_empty() {
            return;
        }
        let origin = bounds.position();
        let mut pen = Pen { renderer, clip: seen };
        let head = state.head();
        self.draw_row(&mut pen, state, 0, origin, head);
        // The others go out of sight under it, not behind it: it can be seen through.
        let under = origin.y + head + state.tops[1];
        if let Some(mut pen) = pen.within(Rectangle { y: under, height: (seen.y + seen.height - under).max(0.0), ..seen }) {
            let first = nearest(&state.tops, under - origin.y).max(1);
            for row in first..state.cells.len() {
                if origin.y + state.tops[row] >= seen.y + seen.height {
                    break;
                }
                self.draw_row(&mut pen, state, row, origin, state.tops[row]);
            }
        }
        if let Some((_, thumb)) = state.bar().filter(|_| state.over || matches!(state.held, Some(Held::Bar { .. }))) {
            pen.round(thumb + (origin - Point::ORIGIN), 3.0, fade(self.t.foreground, 0.16));
        }
    }

    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, _renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, M>, viewport: &Rectangle) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<State>();
        let seen = bounds.intersection(viewport).unwrap_or(Rectangle { height: 0.0, ..bounds });
        let origin = bounds.position() - Point::ORIGIN;
        state.sight = (seen.y - bounds.y, seen.y - bounds.y + seen.height);
        if matches!(event, Event::Mouse(_) | Event::Window(window::Event::RedrawRequested(_))) {
            let over = cursor.is_over(seen);
            if over != state.over {
                state.over = over;
                shell.request_redraw();
            }
        }
        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => state.modifiers = *modifiers,
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some(here) = cursor.position() {
                    state.scrolled = here.y - position.y;
                }
                match state.held {
                    Some(Held::Cells) => {
                        let y = (position.y + state.scrolled).clamp(seen.y, (seen.y + seen.height - 1.0).max(seen.y));
                        let here = state.at(Point::new(position.x, y) - origin);
                        if let Some(picked) = state.picked.as_mut().filter(|p| p.1 != here) {
                            picked.1 = here;
                            shell.request_redraw();
                        }
                    }
                    Some(Held::Bar { from, aside }) => {
                        if let Some((track, thumb)) = state.bar() {
                            let most = state.most();
                            state.aside = (aside + (position.x - from) * most / (track.width - thumb.width).max(1.0)).clamp(0.0, most);
                            shell.request_redraw();
                        }
                    }
                    None => {}
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let here = cursor.position_over(seen).filter(|_| !shell.is_event_captured()).map(|p| p - origin);
                let Some(here) = here.filter(|_| !state.cells.is_empty()) else {
                    if state.picked.take().is_some() {
                        shell.request_redraw();
                    }
                    return;
                };
                if state.bar().is_some_and(|(track, _)| track.contains(here)) {
                    state.held = Some(Held::Bar { from: here.x + bounds.x, aside: state.aside });
                } else {
                    let cell = state.at(here);
                    let first = state.picked.filter(|_| state.modifiers.shift()).map_or(cell, |p| p.0);
                    (state.picked, state.held) = (Some((first, cell)), Some(Held::Cells));
                }
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => state.held = None,
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if state.over => {
                let (x, y) = match *delta {
                    mouse::ScrollDelta::Lines { x, y } => (x * 60.0, y * 60.0),
                    mouse::ScrollDelta::Pixels { x, y } => (x, y),
                };
                // Shift turns the wheel to the side. A touchpad goes the way it is moved most.
                let by = if state.modifiers.shift() { x + y } else if x.abs() > y.abs() { x } else { return };
                if state.most() > 0.0 {
                    state.aside = (state.aside - by).clamp(0.0, state.most());
                    shell.capture_event();
                    shell.request_redraw();
                }
            }
            event if crate::select::is_copy(event) && !shell.is_event_captured() => {
                if let Some(picked) = state.picked {
                    clipboard.write(clipboard::Kind::Standard, copied(self.rows, picked));
                    shell.capture_event();
                }
            }
            _ => {}
        }
    }
}

impl<'a, M: 'a> From<TableView<'a>> for Element<'a, M> {
    fn from(view: TableView<'a>) -> Self {
        Element::new(view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(rows: &[&[&str]]) -> Vec<Vec<String>> {
        rows.iter().map(|row| row.iter().map(|c| (*c).to_owned()).collect()).collect()
    }

    fn placed(rows: &[Vec<String>], width: f32) -> State {
        let t = Tokens { scale: 1.0, ..Tokens::dark() };
        let view = table_view(t, rows, (1, 1));
        let mut state = State::default();
        state.place(&view, For { list: 1, version: 1, scale: 1.0, font: Font::DEFAULT, width });
        state
    }

    #[test]
    fn columns_take_the_page_and_go_on_where_it_is_too_narrow() {
        assert_eq!(lefts(&[100.0, 300.0], 800.0), [0.0, 200.0, 800.0]);
        assert_eq!(lefts(&[100.0, 300.0], 200.0), [0.0, 100.0, 400.0]);
        assert_eq!(lefts(&[], 200.0), [0.0]);
        assert_eq!([nearest(&[0.0, 10.0, 30.0], -1.0), nearest(&[0.0, 10.0, 30.0], 10.0), nearest(&[0.0, 10.0, 30.0], 99.0)], [0, 1, 1]);
    }

    #[test]
    fn a_long_value_breaks_and_a_short_row_is_a_row() {
        let long = "a long line of many words ".repeat(12);
        let rows = table(&[&["name", "note"], &["one", &long], &["two"], &["three", "a\nb"]]);
        let state = placed(&rows, 400.0);
        let heights: Vec<f32> = state.tops.windows(2).map(|t| t[1] - t[0]).collect();
        // One line, its free edge and the rule under it.
        assert_eq!((heights[0], heights[2], heights[3]), (29.0, 29.0, 45.0));
        assert!(heights[1] > 60.0, "{heights:?}");
        // With more room there are fewer lines.
        let wide = placed(&rows, 1600.0);
        assert!(wide.tops[2] < state.tops[2] && wide.most() == 0.0);
        assert!(placed(&rows, 200.0).most() > 0.0);
        assert!(placed(&[], 200.0).cells.is_empty());
    }

    #[test]
    fn the_first_row_stays_in_sight() {
        let rows = table(&[&["name"], &["one"], &["two"], &["three"]]);
        let mut state = placed(&rows, 400.0);
        state.sight = (0.0, 60.0);
        assert_eq!((state.head(), state.at(Point::new(5.0, 40.0))), (0.0, (1, 0)));
        state.sight = (30.0, 90.0);
        assert_eq!((state.head(), state.at(Point::new(5.0, 40.0)), state.at(Point::new(5.0, 70.0))), (30.0, (0, 0), (2, 0)));
        // It leaves with the last one.
        state.sight = (110.0, 170.0);
        assert_eq!(state.head(), 87.0);
    }

    #[test]
    fn selected_cells_are_copied_for_a_spreadsheet() {
        let rows = table(&[&["a", "b"], &["1", "two\nlines"], &["3"]]);
        assert_eq!(copied(&rows, ((1, 1), (1, 1))), "two\nlines");
        assert_eq!(copied(&rows, ((2, 1), (0, 0))), "a\tb\n1\t\"two\nlines\"\n3\t");
    }
}
