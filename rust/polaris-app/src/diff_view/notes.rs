//! What stands between the lines of a diff or of a file: a comment being written, and those that
//! were (`AnnotatableCodeView.tsx` in the Electron app). And how lines are picked for one: with the
//! "+" at the line under the pointer, or by dragging over the numbers.

use super::*;
use polaris_core::remark::Spot as At;
use std::hash::{DefaultHasher, Hash, Hasher};

/// Something under a line, as wide as the code beside it.
pub struct Note<'a, M> {
    pub file: usize,
    /// The line.
    pub at: At,
    pub face: Element<'a, M>,
}

/// Lines of a file, from one to another.
pub type Lines = (usize, At, At);

/// A field this tall is full, and the wheel moves what is in it; else it moves the list, wherever
/// the pointer is.
const FULL: f32 = 300.0;

/// The light behind the lines that are picked goes over these rows of a file, in this column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Lit {
    pub file: usize,
    pub column: usize,
    pub rows: (usize, usize),
}

/// Whether a line is the one with this number on this side.
fn is_at(line: &Line, (side, number): At) -> bool {
    if side == Side::Old { line.side != Side::New && line.old == number } else { line.side != Side::Old && line.new == number }
}

/// The column that has a side.
fn column_of(side: Side, split: bool) -> usize {
    usize::from(split && side != Side::Old)
}

/// The rows of a file with those of its notes after the lines they are about. `notes`: which one,
/// and where it belongs. The first of all, which is being written, comes last at its line.
pub(super) fn with_notes(rows: Vec<Row>, file: &FileDiff, split: bool, notes: &[(usize, At)]) -> Vec<Row> {
    let (mut out, mut due) = (Vec::with_capacity(rows.len() + notes.len()), vec![]);
    for row in rows {
        // The line and the word that the file ends with it stay together.
        if !matches!(row, Row::End { .. }) {
            out.append(&mut due);
        }
        out.push(row);
        for (note, at) in notes.iter().rev() {
            if line_in(file, row, split, column_of(at.0, split)).is_some_and(|line| is_at(line, *at)) {
                due.push(Row::Note(*note as u32));
            }
        }
    }
    out.append(&mut due);
    out
}

/// A row's line in a column: the side and the number that tell it from all others.
fn spot_of(file: &FileDiff, row: Row, split: bool, column: usize) -> Option<At> {
    let line = line_in(file, row, split, column)?;
    let old = if split { column == 0 } else { line.side == Side::Old };
    Some(if old { (Side::Old, line.old) } else { (Side::New, line.new) })
}

impl<'a, M> DiffView<'a, M> {
    /// These stand between the lines. One that is being written comes first: what its field knows
    /// goes by its place among them.
    pub fn notes(mut self, notes: Vec<Note<'a, M>>) -> Self {
        for note in notes {
            self.notes.push((note.file, note.at));
            self.faces.push(note.face);
        }
        self
    }

    /// Lines can be picked, to say something about them.
    pub fn remarks(mut self, on: bool) -> Self {
        self.remarks = on;
        self
    }

    /// The lines that something is being said about.
    pub fn picked(mut self, lines: Option<Lines>) -> Self {
        self.lit = lines;
        self
    }

    /// Lays out what stands between the lines, at the width it has there.
    pub(super) fn lay_notes(&mut self, children: &mut [Tree], sizes: &Sizes, width: f32, renderer: &iced::Renderer) -> Vec<layout::Node> {
        let mut nodes = vec![];
        for ((face, child), (file, at)) in self.faces.iter_mut().zip(children).zip(&self.notes) {
            let digits = self.files.get(*file).map_or(3, digits);
            let column = columns(self.split, width, digits, sizes.cell).0[column_of(at.0, self.split)];
            let room = Size::new((column.x + column.width - column.numbers).max(0.0), f32::INFINITY);
            let node = face.as_widget_mut().layout(child, renderer, &layout::Limits::new(Size::ZERO, room));
            nodes.push(node.move_to(Point::new(column.numbers, 0.0)));
        }
        nodes
    }

    /// Where the notes are and how tall, as a number: the rows are others with another one.
    pub(super) fn notes_key(&self, nodes: &[layout::Node]) -> u64 {
        let mut h = DefaultHasher::new();
        for (note, node) in self.notes.iter().zip(nodes) {
            (note, node.size().height.to_bits()).hash(&mut h);
        }
        h.finish()
    }

    /// Finds the place of each note under the rows there are.
    pub(super) fn place_notes(&self, state: &mut State, nodes: &mut [layout::Node]) {
        state.notes = vec![None; self.notes.len()];
        for placed in &state.placed {
            for (row, top) in placed.rows.iter().zip(&placed.tops) {
                if let Row::Note(note) = row {
                    let (note, y) = (*note as usize, placed.top + state.sizes.head + top);
                    let node = std::mem::take(&mut nodes[note]);
                    let x = node.bounds().x;
                    nodes[note] = node.move_to(Point::new(x, y));
                    state.notes[note] = Some(nodes[note].bounds());
                }
            }
        }
    }

    /// The nodes of the notes, after those of the files and of the marked line.
    fn note_nodes<'b>(&self, state: &State, layout: Layout<'b>) -> impl Iterator<Item = Layout<'b>> + use<'b, M> {
        layout.children().skip(self.files.len() + usize::from(self.marked(state).is_some()))
    }

    /// The part of a note that is in sight: a head that stays at the top is over it. `seen`: what
    /// is in sight of the view, and `origin`, where the view begins.
    fn note_in_sight(&self, state: &State, note: usize, seen: Rectangle, origin: Vector) -> Option<Rectangle> {
        let room = (*state.notes.get(note)?)? + origin;
        let under = self.head_y(state, self.notes[note].0, seen.y - origin.y) + state.sizes.head + origin.y;
        let top = seen.y.max(under);
        room.intersection(&Rectangle { y: top, height: (seen.y + seen.height - top).max(0.0), ..seen })
    }

    /// The notes hear of everything before the lines do. Says whether one of them took it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn tell_notes(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, M>, seen: Rectangle) -> bool {
        let before = shell.is_event_captured();
        let state = &tree.state.downcast_ref::<Kept>().state;
        let origin = layout.bounds().position() - Point::ORIGIN;
        let places: Vec<_> = self.note_nodes(state, layout).collect();
        let sights: Vec<_> = (0..places.len()).map(|note| state.notes.get(note).copied().flatten().map(|_| self.note_in_sight(state, note, seen, origin))).collect();
        let wheel = matches!(event, Event::Mouse(mouse::Event::WheelScrolled { .. }));
        for (((face, child), place), sight) in self.faces.iter_mut().zip(&mut tree.children).zip(places).zip(sights) {
            if wheel && place.bounds().height < self.t.s(FULL) {
                continue;
            }
            // One whose line is not on show has no place. One that is only out of sight goes on
            // hearing the keys: what is written in it does not stop there.
            let Some(sight) = sight else { continue };
            let sight = sight.unwrap_or(Rectangle { height: 0.0, ..place.bounds() });
            let cursor = if cursor.is_over(sight) { cursor } else { mouse::Cursor::Unavailable };
            face.as_widget_mut().update(child, event, place, cursor, renderer, clipboard, shell, &sight);
        }
        shell.is_event_captured() && !before
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_notes(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, seen: Rectangle) {
        let state = &tree.state.downcast_ref::<Kept>().state;
        let origin = layout.bounds().position() - Point::ORIGIN;
        for (note, ((face, child), place)) in self.faces.iter().zip(&tree.children).zip(self.note_nodes(state, layout)).enumerate() {
            let Some(sight) = self.note_in_sight(state, note, seen, origin) else { continue };
            let cursor = if cursor.is_over(sight) { cursor } else { mouse::Cursor::Unavailable };
            // A layer of its own ends where the head begins.
            renderer.with_layer(sight, |renderer| face.as_widget().draw(child, renderer, theme, style, place, cursor, &sight));
        }
    }

    pub(super) fn note_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, seen: Rectangle, renderer: &iced::Renderer) -> Option<mouse::Interaction> {
        let state = &tree.state.downcast_ref::<Kept>().state;
        let origin = layout.bounds().position() - Point::ORIGIN;
        self.faces.iter().zip(&tree.children).zip(self.note_nodes(state, layout)).enumerate().find_map(|(note, ((face, child), place))| {
            let sight = self.note_in_sight(state, note, seen, origin).filter(|sight| cursor.is_over(*sight))?;
            Some(face.as_widget().mouse_interaction(child, place, cursor, &sight, renderer))
        })
    }

    pub(super) fn ask_notes(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, op: &mut dyn Operation) {
        let state = &tree.state.downcast_ref::<Kept>().state;
        let places: Vec<_> = self.note_nodes(state, layout).zip(state.notes.clone()).collect();
        for ((face, child), (place, there)) in self.faces.iter_mut().zip(&mut tree.children).zip(places) {
            if there.is_some() {
                face.as_widget_mut().operate(child, place, renderer, op);
            }
        }
    }

    pub(super) fn over_notes<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, renderer: &iced::Renderer, viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        let state = &tree.state.downcast_ref::<Kept>().state;
        let places: Vec<_> = self.note_nodes(state, layout).zip(state.notes.clone()).collect();
        let over = self.faces.iter_mut().zip(&mut tree.children).zip(places).filter(|(_, (_, there))| there.is_some());
        let over: Vec<_> = over.filter_map(|((face, child), (place, _))| face.as_widget_mut().overlay(child, place, renderer, viewport, translation)).collect();
        (!over.is_empty()).then(|| overlay::Group::with_children(over).overlay())
    }

    // --------------------------------------------------------------- picking lines

    /// The row that is nearest to a height of the view and has a line in this column of this file.
    pub(super) fn line_near(&self, state: &State, file: usize, column: usize, y: f32) -> Option<usize> {
        let placed = state.placed.get(file).filter(|p| !p.rows.is_empty())?;
        let y = (y - placed.top - state.sizes.head).clamp(0.0, placed.tops[placed.rows.len()] - 1.0);
        let row = row_at(placed, y)?;
        let has = |row: &usize| line_in(&self.files[file], placed.rows[*row], self.split, column).is_some();
        (0..=row).rev().find(has).or_else(|| (row..placed.rows.len()).find(has))
    }

    /// The "+" at a row: over the end of its number. Where one writes, it leaves the place before the
    /// first letter to the caret.
    pub(super) fn plus(&self, state: &State, (file, column, row): (usize, usize, usize)) -> Rectangle {
        let placed = &state.placed[file];
        let (numbers, cell) = (self.columns(state, file).0[column].numbers, state.sizes.cell);
        let x = if self.writes.is_some() { numbers + SEAM + cell / 2.0 - state.sizes.row } else { numbers - cell };
        Rectangle { x, y: placed.top + state.sizes.head + placed.tops[row], width: state.sizes.row, height: state.sizes.row }
    }

    /// The lines between two rows, for whoever wants to say something about them.
    pub(super) fn lines_of(&self, state: &State, file: usize, column: usize, (a, b): (usize, usize)) -> Option<Lines> {
        let at = |row: usize| spot_of(&self.files[file], *state.placed[file].rows.get(row)?, self.split, column);
        Some((file, at(a.min(b))?, at(a.max(b))?))
    }

    /// The rows that are lit: those being picked, or those that something is being said about.
    pub(super) fn lit(&self, state: &State) -> Option<Lit> {
        if let Some(Held::Lines { file, column, from, to }) = state.held {
            return Some(Lit { file, column, rows: (from.min(to), from.max(to)) });
        }
        let (file, first, last) = self.lit?;
        let placed = state.placed.get(file)?;
        let column = column_of(last.0, self.split);
        let row = |at: At| placed.rows.iter().position(|row| line_in(&self.files[file], *row, self.split, column_of(at.0, self.split)).is_some_and(|line| is_at(line, at)));
        let (a, b) = (row(first)?, row(last)?);
        Some(Lit { file, column, rows: (a.min(b), a.max(b)) })
    }

    /// The light behind them. Rows that follow each other are one rectangle: no seams.
    pub(super) fn draw_lit(&self, pen: &mut Pen<'_>, state: &State, lit: Lit, under: f32, x: f32) {
        let placed = &state.placed[lit.file];
        let column = self.columns(state, lit.file).0[lit.column];
        let (number, code, _) = marking(self.t.dark);
        let is_line = |row: &usize| matches!(placed.rows[*row], Row::Line { .. } | Row::Pair { .. } | Row::End { .. });
        let mut row = lit.rows.0;
        while row <= lit.rows.1 {
            let end = (row..=lit.rows.1).find(|r| !is_line(r)).unwrap_or(lit.rows.1 + 1);
            if end > row {
                let band = Rectangle { x: x + column.x, y: under + placed.tops[row], width: column.numbers - column.x, height: placed.tops[end] - placed.tops[row] };
                pen.fill(band, number);
                pen.fill(Rectangle { x: x + column.numbers + SEAM, width: (column.x + column.width - column.numbers - SEAM).max(0.0), ..band }, code);
            }
            row = end + 1;
        }
    }

    /// The "+" that opens a field for a comment at the line under the pointer.
    pub(super) fn draw_plus(&self, renderer: &mut iced::Renderer, state: &State, origin: Point, sight: Rectangle) {
        let Some(line) = state.line.filter(|_| self.remarks && state.held.is_none()) else { return };
        let room = self.plus(state, line) + (origin - Point::ORIGIN);
        let Some(clip) = room.intersection(&sight) else { return };
        // Over the words of the line, so in a layer of its own.
        renderer.with_layer(clip, |renderer| {
            let mut pen = Pen { renderer, clip };
            pen.round(room, 4.0, color_of(Kind::Changed, self.t));
            pen.icon("plus", self.t.s(16.0), room, Color { a: 1.0, ..self.t.background });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polaris_core::diff::parse;

    const PATCH: &str = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -4,4 +4,4 @@\n four\n-five\n-six\n+5\n+6\n seven\n\\ No newline at end of file\n";

    fn old(n: usize) -> At {
        (Side::Old, n)
    }

    fn new(n: usize) -> At {
        (Side::New, n)
    }

    #[test]
    fn a_note_stands_under_its_line() {
        let file = &parse(PATCH)[0];
        let noted = |split: bool, notes: &[(usize, At)]| {
            let rows = with_notes(rows(file, split), file, split, notes);
            rows.iter().enumerate().filter_map(|(at, row)| if let Row::Note(n) = row { Some((at, *n)) } else { None }).collect::<Vec<_>>()
        };
        // Row 0 is what is left out above, then "four", "five", "six", "5", "6", "seven" and its end.
        assert_eq!(noted(false, &[(0, old(5)), (1, new(5)), (2, new(4))]), [(2, 2), (4, 0), (7, 1)]);
        assert_eq!(noted(false, &[(0, new(7)), (1, new(7))]), [(8, 1), (9, 0)], "after the word that the file ends there, the one being written under the other");
        // Beside each other "five" and "5" share a row, and so do the notes under it.
        assert_eq!(noted(true, &[(0, old(5)), (1, new(5)), (2, old(4))]), [(2, 2), (4, 1), (5, 0)]);
        assert_eq!(noted(false, &[(0, new(3)), (1, old(40))]), [], "their lines are not on show");
        // A line that stayed can be told by both of its numbers.
        assert_eq!(noted(false, &[(0, old(7))]), [(8, 0)]);
    }

    #[test]
    fn what_was_picked_is_told_by_side_and_number() {
        let files = parse(PATCH);
        let open = [true];
        let sizes = Sizes { head: 32.0, row: 20.0, gap: 24.0, foot: 8.0, code: 13.0, cell: 8.0 };
        let made = |split: bool| For { list: 0, version: 0, bare: false, width: 800.0, split, wrap: true, scale: 1.0, font: Font::MONOSPACE, notes: 0 };
        let state = |split: bool| State { made: Some(made(split)), sizes, placed: vec![place(&files[0], true, 0.0, &sizes, split, true, 800.0, &[])], ..State::default() };
        let view = |split: bool| diff_view(Tokens::dark(), &files, &open, (0, 0), |_| ()).split(split);

        let (one, two) = (state(false), state(true));
        assert_eq!(view(false).lines_of(&one, 0, 0, (4, 2)), Some((0, old(5), new(5))), "upwards, too");
        assert_eq!(view(true).lines_of(&two, 0, 0, (1, 2)), Some((0, old(4), old(5))));
        assert_eq!(view(true).lines_of(&two, 0, 1, (1, 2)), Some((0, new(4), new(5))));
        assert_eq!(view(false).lines_of(&one, 0, 0, (0, 1)), None, "what is left out is not a line");
        // Dragging over what is no line stays at the last one before it, or takes the first one.
        let near = |y: f32| view(false).line_near(&one, 0, 0, y);
        assert_eq!([near(-50.0), near(40.0), near(32.0 + 24.0 + 25.0), near(900.0)], [Some(1), Some(1), Some(2), Some(6)]);

        // The same lines are lit again, in the column of their side.
        let lit = |split: bool, state: &State, a: At, b: At| view(split).picked(Some((0, a, b))).lit(state);
        assert_eq!(lit(false, &one, new(5), old(5)), Some(Lit { file: 0, column: 0, rows: (2, 4) }));
        assert_eq!(lit(true, &two, new(5), new(6)), Some(Lit { file: 0, column: 1, rows: (2, 3) }));
        assert_eq!(lit(true, &two, new(5), new(60)), None);
    }
}
