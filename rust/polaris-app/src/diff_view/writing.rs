//! Writing in a file as it is (the Electron app's `FilePreviewPanel.tsx` does so in the same
//! viewer): its lines keep their numbers and colors, and the caret goes among them. What is typed
//! goes to a sheet the page holds, a plain one (`polaris_core::docs`), where each line is a block.

use super::*;
use crate::doc_view::{CARET, Desk, Ground, Paper, Tell, Writer};
use iced::advanced::widget::operation::Focusable;
use polaris_core::docs::{At, Sheet};

/// What the widget keeps between two frames.
#[derive(Default)]
pub(super) struct Kept {
    pub(super) state: State,
    pub(super) writer: Writer,
    /// The sheet's moves up to which the lines went aside with the caret.
    followed: u64,
}

/// The text of the file, and who is told what to do with it.
pub(super) struct Writes<'a, M> {
    sheet: &'a Sheet,
    tell: Box<dyn Fn(Tell) -> M + 'a>,
}

/// Where the lines stand.
struct Lined<'v, 'a, M> {
    view: &'v DiffView<'a, M>,
    state: &'v State,
}

impl<'a, M> DiffView<'a, M> {
    /// It can be written in. The file has to have a line for each block of the `sheet`.
    pub fn writes(mut self, sheet: &'a Sheet, tell: impl Fn(Tell) -> M + 'a) -> Self {
        self.writes = Some(Writes { sheet, tell: Box::new(tell) });
        self
    }

    /// It is at least so high. A press under the last line goes to the end.
    pub fn least(mut self, least: f32) -> Self {
        self.least = least;
        self
    }

    fn desk(&self, state: &State) -> Option<Desk<'_, M>> {
        let writes = self.writes.as_ref().filter(|_| self.bare && !state.placed.is_empty())?;
        Some(Desk { sheet: writes.sheet, paper: Paper::Plain, tell: &*writes.tell, size: state.sizes.code })
    }

    /// The lines were placed. A caret that moved takes them to the side with it, where they do
    /// not break.
    pub(super) fn follow(&self, kept: &mut Kept) {
        let Some(desk) = self.desk(&kept.state) else { return };
        kept.writer.laid(desk.paper);
        if std::mem::replace(&mut kept.followed, desk.sheet.moves()) == desk.sheet.moves() {
            return;
        }
        let (most, aside) = self.aside(&kept.state, 0, 0);
        if most > 0.0 {
            let (column, cell) = (self.columns(&kept.state, 0).0[0], kept.state.sizes.cell);
            let x = kept.writer.caret(&Lined { view: self, state: &kept.state }, desk.sheet.caret()).x + aside - column.code;
            let (least, last) = (x + 2.0 * cell - column.room(cell), x - 2.0 * cell);
            kept.state.aside.insert((0, 0), aside.max(least).min(last).clamp(0.0, most));
        }
    }

    /// The parts of the text that are asked for by their names.
    pub(super) fn ask_writer(&self, kept: &mut Kept, bounds: Rectangle, operation: &mut dyn Operation) {
        let Some(desk) = self.desk(&kept.state) else { return };
        let caret = kept.writer.caret(&Lined { view: self, state: &kept.state }, desk.sheet.caret()) + (bounds.position() - Point::ORIGIN);
        operation.focusable(None, bounds, &mut kept.writer);
        operation.container(Some(&CARET), Rectangle { y: caret.y - 12.0, height: caret.height + 24.0, ..caret });
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn tell_writer(&self, kept: &mut Kept, event: &Event, cursor: mouse::Cursor, bounds: Rectangle, seen: Rectangle, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, M>, viewport: &Rectangle) {
        let Kept { state, writer, .. } = kept;
        let Some(desk) = self.desk(state) else {
            return writer.unfocus();
        };
        let text = matches!(state.over, Some(Hit::Code { .. } | Hit::Page)) && !shell.is_event_captured();
        let over = cursor.position_over(seen).filter(|_| text).map(|p| p - (bounds.position() - Point::ORIGIN));
        writer.hears(&desk, &Lined { view: self, state }, event, over, cursor, bounds, viewport, clipboard, shell);
    }

    /// What is selected of the line in a row.
    pub(super) fn chosen(&self, row: Row) -> Option<(usize, usize)> {
        let (from, to) = self.writes.as_ref()?.sheet.marked()?;
        let Row::Line { at, .. } = row else { return None };
        let (at, len) = (at as usize, self.files[0].hunks[0].lines[at as usize].text.len());
        (from.block..=to.block).contains(&at).then(|| (if at == from.block { from.byte.min(len) } else { 0 }, if at == to.block { to.byte.min(len) } else { len }))
    }

    pub(super) fn draw_caret(&self, renderer: &mut iced::Renderer, kept: &Kept, origin: Point, clip: Rectangle) {
        let Some(desk) = self.desk(&kept.state).filter(|desk| kept.writer.shows() && desk.sheet.marked().is_none()) else { return };
        let s = &kept.state.sizes;
        let line = kept.writer.caret(&Lined { view: self, state: &kept.state }, desk.sheet.caret()) + (origin - Point::ORIGIN);
        let (width, height) = ((s.code / 9.0).max(1.0), 1.3 * s.code);
        let column = self.columns(&kept.state, 0).0[0];
        let code = Rectangle { x: origin.x + column.numbers + SEAM, width: column.x + column.width - column.numbers - SEAM, ..clip };
        if let Some(mut pen) = (Pen { renderer, clip }).within(code) {
            pen.fill(Rectangle { x: line.x - width / 2.0, y: line.y + (line.height - height) / 2.0, width, height }, self.t.primary);
        }
    }
}

/// In which part of a line a place is. `back`: rather at the end of one than at the beginning of
/// the next.
fn part(breaks: &[usize], byte: usize, back: bool) -> usize {
    let part = breaks.partition_point(|at| *at <= byte);
    if back && part > 0 && breaks[part - 1] == byte { part - 1 } else { part }
}

impl<M> Lined<'_, '_, M> {
    fn placed(&self) -> &Placed {
        &self.state.placed[0]
    }

    /// The line in a row, or the one a note there belongs to.
    fn line_of(&self, row: usize) -> usize {
        let rows = self.placed().rows.iter().take(row + 1).rev();
        rows.filter_map(|row| if let Row::Line { at, .. } = row { Some(*at as usize) } else { None }).next().unwrap_or(0)
    }

    /// A line, the row it stands in, and where it breaks.
    fn line(&self, at: usize) -> Option<(usize, &Line, Rc<Vec<usize>>)> {
        let rows = &self.placed().rows;
        // (There can be notes above it.)
        let row = (at..rows.len()).find(|row| matches!(rows[*row], Row::Line { at: line, .. } if line as usize == at))?;
        let line = self.view.files[0].hunks.first()?.lines.get(at)?;
        let breaks = self.view.breaks(self.state, &mut self.state.shaped.borrow_mut(), 0, row, 0, line);
        Some((row, line, breaks))
    }

    /// Where the code begins, as far as it is moved to the side.
    fn left(&self) -> f32 {
        self.view.columns(self.state, 0).0[0].code - self.aside()
    }

    fn shape(&self, (row, line, breaks): &(usize, &Line, Rc<Vec<usize>>), part: usize) -> (Paragraph, usize, usize) {
        let ends = part_of(breaks, part, line.text.len());
        (self.view.code(self.state, &mut self.state.shaped.borrow_mut(), (0, *row, 0, part), line, ends), ends.0, ends.1)
    }

    /// The place in a part of a line that is `x` from its beginning.
    fn at(&self, block: usize, part: usize, x: f32) -> Option<(At, bool)> {
        let line = self.line(block)?;
        let (shape, from, to) = self.shape(&line, part.min(line.2.len()));
        let hit = shape.buffer().hit(x, self.state.sizes.row / 2.0);
        let byte = hit.map_or(from, |cursor| from + grid::from_drawn(&line.1.text[from..to], cursor.index));
        let back = hit.is_some_and(|cursor| cursor.affinity == cosmic_text::Affinity::Before);
        Some((At { block, byte }, back || (byte == to && byte > from)))
    }
}

impl<M> Ground for Lined<'_, '_, M> {
    fn hit(&self, p: Point) -> (At, bool) {
        let placed = self.placed();
        let y = (p.y - placed.top - self.state.sizes.head).max(0.0);
        let row = row_at(placed, y).unwrap_or(placed.rows.len().saturating_sub(1));
        let part = ((y - placed.tops[row]) / self.state.sizes.row) as usize;
        self.at(self.line_of(row), part, p.x - self.left()).unwrap_or_default()
    }

    fn caret(&self, at: At, back: bool) -> Rectangle {
        let row = self.state.sizes.row;
        let Some(line) = self.line(at.block) else { return Rectangle::new(Point::new(self.left(), 0.0), Size::new(0.0, row)) };
        let byte = at.byte.min(line.1.text.len());
        let part = part(&line.2, byte, back);
        let (shape, from, to) = self.shape(&line, part);
        let on = |byte: usize| cosmic_text::Cursor::new(0, grid::into_drawn(&line.1.text[from..to], byte - from));
        let x = shape.buffer().layout_runs().next().and_then(|run| run.highlight(on(from), on(byte))).map_or(0.0, |(_, width)| width);
        let y = self.placed().top + self.state.sizes.head + self.placed().tops[line.0] + part as f32 * row;
        Rectangle::new(Point::new(self.left() + x, y), Size::new(0.0, row))
    }

    fn beside(&self, at: At, back: bool, down: bool, goal: f32) -> Option<(At, bool)> {
        let (_, _, breaks) = self.line(at.block)?;
        let (part, x) = (part(&breaks, at.byte, back), goal - self.left());
        match (down, part) {
            (true, part) if part < breaks.len() => self.at(at.block, part + 1, x),
            (true, _) => self.at(at.block + 1, 0, x),
            (false, 0) => self.at(at.block.checked_sub(1)?, usize::MAX, x),
            (false, part) => self.at(at.block, part - 1, x),
        }
    }

    fn edge(&self, at: At, back: bool, end: bool) -> (At, bool) {
        let Some((_, line, breaks)) = self.line(at.block) else { return (at, back) };
        let part = part(&breaks, at.byte, back);
        let (from, to) = part_of(&breaks, part, line.text.len());
        (At { byte: if end { to } else { from }, ..at }, end && part < breaks.len())
    }

    fn word(&self, at: At, back: bool) -> (At, At) {
        let Some((_, line, _)) = self.line(at.block) else { return (at, at) };
        // The letter that was hit stands before the caret when its right half was.
        let on = if back { line.text[..at.byte].char_indices().next_back().map_or(0, |(i, _)| i) } else { at.byte };
        let (from, to) = crate::select::word(&line.text, on);
        (At { byte: from, ..at }, At { byte: to, ..at })
    }

    fn height(&self) -> f32 {
        self.placed().bottom
    }

    fn aside(&self) -> f32 {
        self.view.aside(self.state, 0, 0).1
    }
}
