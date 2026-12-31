//! What changed in files, line by line, after the Electron app's `StyledDiffCodeView.tsx` and the
//! viewer under it (`@pierre/diffs`), and a file as it is ([`file_view`]).
//!
//! One widget draws all the files. A diff can have tens of thousands of lines, so none of them is
//! a widget of its own: where each row stands is worked out once, and only those in sight are
//! shaped and drawn. It is as tall as all its files together and belongs into a list that scrolls
//! it ([`crate::anim::smooth_scroll_show`]); each file is a child of its layout, so the list can
//! go to one.

use crate::code;
use crate::grid;
use crate::icons::icon;
use crate::theme::{Tokens, mix_pub};
use crate::uifont;
use iced::advanced::graphics::text::Paragraph;
use iced::advanced::layout::{self, Layout};
use iced::advanced::mouse::click::{self, Click};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::text::{self, LineHeight, Paragraph as _, Renderer as _, Shaping, Span, Wrapping};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, clipboard, overlay};
use iced::{Border, Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Size, Vector, alignment, keyboard, mouse, window};
use polaris_core::diff::{FileDiff, Hunk, Kind, Line, Part, Side};
use polaris_core::model::DiffColors;
use polaris_core::remark;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

mod notes;
pub use notes::{Lines, Note};

mod lines;
mod rows;
mod writing;

use lines::*;
use rows::*;
use writing::{Kept, Writes};

/// What was done in the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    /// A file is to open, or to close. `stuck`: its head was held at the top of the list, with
    /// lines of it above.
    Toggle { file: usize, stuck: bool },
    /// Its name was pressed.
    Name(usize),
    /// The right button, on its head.
    Menu(usize),
    /// The lines left out above this hunk are wanted; for the number after the last one, those at
    /// the end of the file.
    Reveal { file: usize, hunk: usize },
    /// Something is to be said about these lines.
    Remark(Lines),
}

// ------------------------------------------------------------------ rows

/// No line on this side.
const NONE: u32 = u32::MAX;

// ------------------------------------------------------------------ where they stand

// ------------------------------------------------------------------ what was shaped

/// A row of code: file, row, column, and which part of a line that takes several.
type Place = (usize, usize, usize, usize);

// ------------------------------------------------------------------ selecting

/// A place in the code: before the byte `at` of a row's line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Spot {
    file: usize,
    row: usize,
    at: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Grain {
    Letter,
    Word,
    Line,
}

/// What is selected, in one column.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Picked {
    column: usize,
    grain: Grain,
    /// What the press took: a place, a word or a line.
    first: (Spot, Spot),
    ends: (Spot, Spot),
}

impl Picked {
    /// The bytes of a line of `len` that are selected.
    fn within(&self, file: usize, row: usize, column: usize, len: usize) -> Option<(usize, usize)> {
        let (a, b) = self.ends;
        let (here, first, last) = ((file, row), (a.file, a.row), (b.file, b.row));
        if column != self.column || here < first || here > last {
            return None;
        }
        let (from, to) = (if here == first { a.at } else { 0 }, if here == last { b.at } else { len });
        (from < to || len == 0 && first != last).then_some((from.min(len), to.min(len)))
    }
}

// ------------------------------------------------------------------ the view

/// What is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Head(usize),
    Name(usize),
    Copy(usize),
    Gap { file: usize, row: usize },
    Code { file: usize, column: usize },
    /// The number of a line that can be picked, or the "+" at it.
    Number { file: usize, column: usize, row: usize },
    /// The bar that shows how far a file's lines are moved to the side.
    Bar { file: usize, column: usize },
    /// Nothing that can be used.
    Page,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    Code,
    Bar { file: usize, column: usize, from: f32, aside: f32 },
    /// Lines are being picked, from this row to that one.
    Lines { file: usize, column: usize, from: usize, to: usize },
}

/// What the rows were placed for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct For {
    list: u64,
    version: u64,
    bare: bool,
    width: f32,
    split: bool,
    wrap: bool,
    scale: f32,
    font: Font,
    /// What stands between the lines, and how tall it is.
    notes: u64,
}

#[derive(Default)]
struct State {
    made: Option<For>,
    sizes: Sizes,
    placed: Vec<Placed>,
    /// Where each note is. `None`: its line is not on show.
    notes: Vec<Option<Rectangle>>,
    /// The line under the pointer: file, column and row.
    line: Option<(usize, usize, usize)>,
    shaped: RefCell<Shaped>,
    over: Option<Hit>,
    pressed: Option<Hit>,
    held: Option<Held>,
    picked: Option<Picked>,
    click: Option<Click>,
    modifiers: keyboard::Modifiers,
    /// Where the pointer is in the window, and how far the list is scrolled under it.
    pointer: Point,
    scrolled: f32,
    /// How far a column of a file is moved to the side.
    aside: HashMap<(usize, usize), f32>,
    /// The file whose path was copied just now.
    copied: Option<(usize, Instant)>,
}

/// How long the check stays on a copy button.
const COPIED: Duration = Duration::from_millis(1000);

pub struct DiffView<'a, M> {
    t: Tokens,
    files: &'a [FileDiff],
    open: &'a [bool],
    list: u64,
    version: u64,
    split: bool,
    wrap: bool,
    reveals: bool,
    /// No file has a head.
    bare: bool,
    mark: Option<usize>,
    on: Box<dyn Fn(Act) -> M + 'a>,
    /// What stands between the lines, and where.
    faces: Vec<Element<'a, M>>,
    notes: Vec<(usize, remark::Spot)>,
    remarks: bool,
    lit: Option<Lines>,
    /// The one file can be written in.
    writes: Option<Writes<'a, M>>,
    least: f32,
}

/// The files, each `open` or only its head. `list` is another number for another list of them, of
/// which nothing stays as it was; `version` for the same list whenever the files or which of them
/// are open changed.
pub fn diff_view<'a, M>(t: Tokens, files: &'a [FileDiff], open: &'a [bool], (list, version): (u64, u64), on: impl Fn(Act) -> M + 'a) -> DiffView<'a, M> {
    DiffView { t, files, open, list, version, split: false, wrap: true, reveals: false, bare: false, mark: None, on: Box::new(on), faces: vec![], notes: vec![], remarks: false, lit: None, writes: None, least: 0.0 }
}

/// One file as it is ([`FileDiff::whole`]), without a head. The line with the number `mark` stands
/// out, and is a child of the layout after the file.
pub fn file_view<'a, M>(t: Tokens, file: &'a [FileDiff; 1], version: (u64, u64), mark: Option<usize>, on: impl Fn(Act) -> M + 'a) -> DiffView<'a, M> {
    DiffView { bare: true, mark, ..diff_view(t, file, &[true], version, on) }
}

impl<M> DiffView<'_, M> {
    /// What was there and what is there now beside each other, or in one column.
    pub fn split(mut self, split: bool) -> Self {
        self.split = split;
        self
    }

    /// Long lines break, or go on to the side.
    pub fn wrap(mut self, wrap: bool) -> Self {
        self.wrap = wrap;
        self
    }

    /// The lines that are left out can be asked for.
    pub fn reveals(mut self, reveals: bool) -> Self {
        self.reveals = reveals;
        self
    }

    fn columns(&self, state: &State, file: usize) -> ([Column; 2], usize) {
        let width = state.made.map_or(0.0, |m| m.width);
        columns(self.split, width, state.placed[file].digits, state.sizes.cell)
    }

    /// The row of the marked line, and where it stands. A line after the last one is the last.
    fn marked(&self, state: &State) -> Option<(usize, Rectangle)> {
        let placed = state.placed.first().filter(|_| self.bare)?;
        let row = self.mark?.min(placed.rows.len()).checked_sub(1)?;
        let there = matches!(placed.rows[row], Row::Line { .. });
        let (top, end) = (placed.tops[row], placed.tops[row + 1]);
        there.then(|| (row, Rectangle { x: 0.0, y: placed.top + state.sizes.head + top, width: state.made.map_or(0.0, |m| m.width), height: end - top }))
    }

    fn tell(&self, shell: &mut Shell<'_, M>, act: Act) {
        shell.publish((self.on)(act));
    }

    /// How far a column can be moved to the side, and how far it is.
    fn aside(&self, state: &State, file: usize, column: usize) -> (f32, f32) {
        if self.wrap {
            return (0.0, 0.0);
        }
        let (columns, _) = self.columns(state, file);
        let most = (state.placed[file].wide[column] as f32 * state.sizes.cell - columns[column].room(state.sizes.cell)).max(0.0);
        (most, state.aside.get(&(file, column)).copied().unwrap_or(0.0).min(most))
    }

    /// Where the bar for that is, and its thumb.
    fn bar(&self, state: &State, file: usize, column: usize) -> Option<(Rectangle, Rectangle)> {
        let (most, aside) = self.aside(state, file, column);
        if most <= 0.0 || state.placed[file].rows.is_empty() {
            return None;
        }
        let c = self.columns(state, file).0[column];
        let track = Rectangle { x: c.numbers + SEAM, y: state.placed[file].bottom - state.sizes.foot + 1.0, width: c.x + c.width - c.numbers - SEAM, height: 6.0 };
        let width = (track.width * track.width / (track.width + most)).max(24.0);
        Some((track, Rectangle { x: track.x + (track.width - width) * aside / most, width, ..track }))
    }

    /// Where a file's head is drawn: at the top of what is in sight as long as lines of it are.
    fn head_y(&self, state: &State, file: usize, seen: f32) -> f32 {
        let p = &state.placed[file];
        seen.clamp(p.top, (p.bottom - state.sizes.head).max(p.top))
    }

    /// The rows a line takes, as the bytes at which it goes on.
    fn breaks(&self, state: &State, shaped: &mut Shaped, file: usize, row: usize, column: usize, line: &Line) -> Rc<Vec<usize>> {
        if !self.wrap {
            return Rc::default();
        }
        let room = cells_in(self.columns(state, file).0[column].room(state.sizes.cell), state.sizes.cell);
        shaped.breaks.entry((file, row, column)).or_insert_with(|| Rc::new(grid::breaks(&line.text, room))).clone()
    }

    /// One row of a line, shaped and colored.
    fn code(&self, state: &State, shaped: &mut Shaped, place: Place, line: &Line, part: (usize, usize)) -> Paragraph {
        let frame = shaped.frame;
        if let Some((p, used)) = shaped.code.get_mut(&place) {
            *used = frame;
            return p.clone();
        }
        let (file, row, column, _) = place;
        let old = if self.split { column == 0 } else { line.side == Side::Old };
        let hunk = match state.placed[file].rows[row] {
            Row::Line { hunk, .. } | Row::Pair { hunk, .. } => hunk as usize,
            _ => 0,
        };
        let h = &self.files[file].hunks[hunk];
        let index = if old { line.old - h.start().0 } else { line.new - h.start().1 };
        let runs = shaped.runs.entry((file, hunk, old, index / CHUNK)).or_insert_with(|| Rc::new(runs_of(h, code::language_of(&self.files[file].path), old, index / CHUNK))).clone();
        let runs = runs.get(index % CHUNK).map_or(&[][..], |r| &r[..]);
        let mut spans: Vec<Span<'_, (), Font>> = vec![];
        let (mut from, mut at) = part_start(part);
        for (end, kind) in runs.iter().copied().chain([(usize::MAX, code::Kind::Plain)]) {
            let to = end.min(part.1);
            if to > from {
                let piece = &line.text[from..to];
                spans.push(Span::new(grid::drawn(piece, at)).color(code::ink(kind, self.t.dark, self.t.foreground)));
                (from, at) = (to, grid::after(piece, at));
            }
        }
        let p = Paragraph::with_spans(content(&spans[..], state.sizes.code, state.sizes.row, uifont::code_font()));
        shaped.code.insert(place, (p.clone(), frame));
        p
    }

    /// The parts of a file's head, for the place it is drawn at.
    fn head(&self, state: &State, shaped: &mut Shaped, file: usize, y: f32) -> Head {
        let (t, s) = (self.t, &state.sizes);
        let f = &self.files[file];
        let width = state.made.map_or(0.0, |m| m.width);
        let (size, small) = (t.s(12.0), t.s(11.0));
        let middle = |x: f32, side: f32| Rectangle { x, y: y + (s.head - side) / 2.0, width: side, height: side };
        let button = t.s(20.0);
        // From the right: how many lines came and went.
        let mut right = width - 12.0;
        let mut counts = vec![];
        let both = f.added == 0 && f.removed == 0;
        for (sign, n, kind) in [('+', f.added, Kind::New), ('-', f.removed, Kind::Deleted)] {
            if n > 0 || both {
                let p = shaped.words(&format!("{sign}{n}"), small, s.head, true);
                right -= p.min_bounds().width;
                counts.push((p, Point::new(right, y), color_of(kind, t)));
                right -= t.s(7.0);
            }
        }
        let chevron = middle(8.0, button);
        let mark = middle(chevron.x + button + 8.0, t.s(16.0));
        let mut x = mark.x + mark.width + 8.0;
        let mut room = (right - x - 8.0 - button).max(0.0);
        // A long name keeps its end, where the file's own name is.
        let mut named = |name: &str, room: f32| cut(shaped, name, size, s.head, room);
        let before = f.before.as_deref().map(|before| {
            let p = named(before, room * 0.45);
            let arrow = middle(x + p.min_bounds().width + 6.0, t.s(14.0));
            let at = Point::new(x, y);
            let taken = arrow.x + arrow.width + 6.0 - x;
            (x, room) = (x + taken, room - taken);
            (p, at, arrow)
        });
        let p = named(&f.path, room);
        let name = Rectangle { x, y, width: p.min_bounds().width, height: s.head };
        Head { chevron, mark, before, name: (p, name), copy: middle(name.x + name.width + 6.0, button), counts }
    }

    /// What is at `p`, both in the view's own coordinates. `seen`: where what is in sight begins.
    fn hit(&self, state: &State, seen: f32, p: Point) -> Hit {
        let Some(file) = file_at(&state.placed, p.y) else { return Hit::Page };
        let y = self.head_y(state, file, seen);
        if p.y < y + state.sizes.head {
            let head = self.head(state, &mut state.shaped.borrow_mut(), file, y);
            return if head.copy.contains(p) {
                Hit::Copy(file)
            } else if head.name.1.contains(p) {
                Hit::Name(file)
            } else {
                Hit::Head(file)
            };
        }
        let (columns, count) = self.columns(state, file);
        let column = usize::from(count == 2 && p.x >= columns[1].x);
        if self.bar(state, file, column).is_some_and(|(track, _)| track.contains(p)) {
            return Hit::Bar { file, column };
        }
        let Some(row) = row_at(&state.placed[file], p.y - state.placed[file].top - state.sizes.head) else { return Hit::Page };
        let what = state.placed[file].rows[row];
        if self.remarks && line_in(&self.files[file], what, self.split, column).is_some() && (p.x < columns[column].numbers || self.plus(state, (file, column, row)).contains(p)) {
            return Hit::Number { file, column, row };
        }
        match what {
            Row::Gap { .. } if self.reveals => Hit::Gap { file, row },
            Row::Line { .. } | Row::Pair { .. } if p.x >= columns[column].numbers => Hit::Code { file, column },
            _ => Hit::Page,
        }
    }

    /// The line at `p`, in the view's own coordinates, if it is code or its number that is there.
    fn line_at(&self, state: &State, over: Option<Hit>, p: Point) -> Option<(usize, usize, usize)> {
        match over? {
            Hit::Number { file, column, row } => Some((file, column, row)),
            Hit::Code { file, column } => {
                let row = row_at(&state.placed[file], p.y - state.placed[file].top - state.sizes.head)?;
                line_in(&self.files[file], state.placed[file].rows[row], self.split, column).map(|_| (file, column, row))
            }
            _ => None,
        }
    }

    /// The place in a column's code that is nearest to `p`, and whether `p` is on the letter
    /// before it.
    fn spot(&self, state: &State, column: usize, p: Point) -> (Spot, bool) {
        let last = state.placed.len().saturating_sub(1);
        let file = state.placed.partition_point(|f| f.bottom <= p.y).min(last);
        let start = Spot { file, row: 0, at: 0 };
        let Some(placed) = state.placed.get(file).filter(|f| !f.rows.is_empty()) else { return (start, false) };
        let y = p.y - placed.top - state.sizes.head;
        if y < 0.0 {
            return (start, false);
        }
        let Some(row) = row_at(placed, y) else { return (Spot { row: placed.rows.len(), ..start }, false) };
        let Some(line) = line_in(&self.files[file], placed.rows[row], self.split, column) else { return (Spot { row, ..start }, false) };
        let shaped = &mut state.shaped.borrow_mut();
        let breaks = self.breaks(state, shaped, file, row, column, line);
        let part = (((y - placed.tops[row]) / state.sizes.row) as usize).min(breaks.len());
        let ends = part_of(&breaks, part, line.text.len());
        let shape = self.code(state, shaped, (file, row, column, part), line, ends);
        let x = p.x - self.columns(state, file).0[column].code + self.aside(state, file, column).1;
        let Some(cursor) = shape.buffer().hit(x, state.sizes.row / 2.0) else { return (Spot { row, at: ends.0, ..start }, false) };
        let at = ends.0 + grid::from_drawn(&line.text[ends.0..ends.1], cursor.index);
        (Spot { row, at, ..start }, cursor.affinity == cosmic_text::Affinity::Before)
    }

    /// What a press takes at a place.
    fn grain(&self, state: &State, column: usize, (spot, back): (Spot, bool), grain: Grain) -> (Spot, Spot) {
        let line = state.placed.get(spot.file).and_then(|f| f.rows.get(spot.row)).and_then(|row| line_in(&self.files[spot.file], *row, self.split, column));
        let Some(line) = line.filter(|_| grain != Grain::Letter) else { return (spot, spot) };
        let (from, to) = match grain {
            Grain::Line => (0, line.text.len()),
            _ => {
                // The letter that the pointer is on is the one before the place, on its right half.
                let on = if back { line.text[..spot.at].char_indices().next_back().map_or(spot.at, |(i, _)| i) } else { spot.at };
                crate::select::word(&line.text, on)
            }
        };
        (Spot { at: from, ..spot }, Spot { at: to, ..spot })
    }

    /// What is selected, as it is copied.
    fn selected(&self, state: &State) -> String {
        let Some(picked) = &state.picked else { return String::new() };
        let mut out: Vec<&str> = vec![];
        for (file, placed) in state.placed.iter().enumerate().take(picked.ends.1.file + 1).skip(picked.ends.0.file) {
            for (row, what) in placed.rows.iter().enumerate() {
                if let Some(line) = line_in(&self.files[file], *what, self.split, picked.column)
                    && let Some((from, to)) = picked.within(file, row, picked.column, line.text.len())
                {
                    out.push(&line.text[from..to]);
                }
            }
        }
        out.join("\n")
    }
}

/// The parts of a file's head.
struct Head {
    chevron: Rectangle,
    mark: Rectangle,
    /// What it was called, and the arrow after that.
    before: Option<(Paragraph, Point, Rectangle)>,
    name: (Paragraph, Rectangle),
    copy: Rectangle,
    counts: Vec<(Paragraph, Point, Color)>,
}

/// A name in the room there is: what is cut off is its start.
fn cut(shaped: &mut Shaped, name: &str, size: f32, line: f32, room: f32) -> Paragraph {
    let whole = shaped.words(name, size, line, false);
    let width = whole.min_bounds().width;
    if width <= room {
        return whole;
    }
    let dots = shaped.words("\u{2026}", size, line, false).min_bounds().width;
    let from = whole.buffer().layout_runs().flat_map(|run| run.glyphs.iter().map(|g| (g.x, g.start))).find(|(x, _)| width - x + dots <= room).map_or(name.len(), |(_, at)| at);
    shaped.words(&format!("\u{2026}{}", &name[from..]), size, line, false)
}

/// The file at a height of the view.
fn file_at(placed: &[Placed], y: f32) -> Option<usize> {
    let file = placed.partition_point(|f| f.bottom <= y);
    placed.get(file).filter(|f| y >= f.top).map(|_| file)
}

/// The row at a height under a file's head.
fn row_at(placed: &Placed, y: f32) -> Option<usize> {
    let row = placed.tops.partition_point(|top| *top <= y).checked_sub(1)?;
    (row < placed.rows.len()).then_some(row)
}

/// The bytes that a part of a line has.
fn part_of(breaks: &[usize], part: usize, len: usize) -> (usize, usize) {
    (part.checked_sub(1).map_or(0, |before| breaks[before]), breaks.get(part).copied().unwrap_or(len))
}

/// Where a part begins, in the first column of its row.
fn part_start(part: (usize, usize)) -> (usize, usize) {
    (part.0, 0)
}

/// What a marked line stands on, its number and its code, and the color of the number.
fn marking(dark: bool) -> (Color, Color, Color) {
    if dark {
        let blue = Color::from_rgb8(72, 144, 225);
        (fade(blue, 0.4), fade(blue, 0.25), Color::from_rgb8(0x72, 0xb6, 0xff))
    } else {
        let blue = Color::from_rgb8(88, 155, 255);
        (fade(blue, 0.25), fade(blue, 0.18), Color::from_rgb8(0x20, 0x64, 0x9e))
    }
}

/// The colors of the change itself: in the bars, the numbers and the heads (`gitDecoration` of the
/// Pierre theme, as in `code.rs`).
pub fn color_of(kind: Kind, t: Tokens) -> Color {
    let v: u32 = match (kind, t.dark) {
        (Kind::New, _) if t.changes == DiffColors::BlueOrange => return t.added(),
        (Kind::Deleted, _) if t.changes == DiffColors::BlueOrange => return t.removed(),
        (Kind::New, true) => 0x07c480,
        (Kind::New, false) => 0x18a46c,
        (Kind::Deleted, true) => 0xff2e3f,
        (Kind::Deleted, false) => 0xd52c36,
        (Kind::Changed | Kind::Renamed, _) => 0x009fff,
    };
    Color::from_rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

// ------------------------------------------------------------------ drawing

/// Draws within a rectangle.
pub(crate) struct Pen<'r> {
    pub renderer: &'r mut iced::Renderer,
    pub clip: Rectangle,
}

impl Pen<'_> {
    pub fn within(&mut self, clip: Rectangle) -> Option<Pen<'_>> {
        let clip = self.clip.intersection(&clip)?;
        Some(Pen { renderer: self.renderer, clip })
    }

    pub fn fill(&mut self, room: Rectangle, color: Color) {
        self.round(room, 0.0, color);
    }

    pub fn round(&mut self, room: Rectangle, radius: f32, color: Color) {
        if let Some(bounds) = room.intersection(&self.clip).filter(|_| color.a > 0.0) {
            self.renderer.fill_quad(Quad { bounds, border: Border { radius: radius.into(), ..Border::default() }, ..Quad::default() }, color);
        }
    }

    pub fn words(&mut self, words: &Paragraph, at: Point, color: Color) {
        if Rectangle::new(at, words.min_bounds()).intersects(&self.clip) {
            self.renderer.fill_paragraph(words, at, color, self.clip);
        }
    }

    fn icon(&mut self, name: &str, size: f32, room: Rectangle, color: Color) {
        let at = Rectangle { x: room.x + (room.width - size) / 2.0, y: room.y + (room.height - size) / 2.0, width: size, height: size };
        icon(name, size, color).paint(self.renderer, at, &self.clip);
    }
}

fn fade(color: Color, a: f32) -> Color {
    Color { a: color.a * a, ..color }
}

impl<M> DiffView<'_, M> {
    fn draw_head(&self, pen: &mut Pen<'_>, state: &State, shaped: &mut Shaped, file: usize, origin: Point, y: f32) {
        let t = self.t;
        let f = &self.files[file];
        let head = self.head(state, shaped, file, y);
        let moved = origin - Point::ORIGIN;
        let over = |hits: &[Hit]| state.over.is_some_and(|o| hits.contains(&o));
        if over(&[Hit::Head(file), Hit::Name(file), Hit::Copy(file)]) {
            pen.fill(Rectangle { x: 0.0, y, width: 3.0, height: state.sizes.head } + moved, fade(t.foreground, 0.24));
        }
        let color = color_of(f.kind, t);
        let open = !state.placed[file].rows.is_empty();
        pen.icon(if open { "chevron-down" } else { "chevron-right" }, t.s(16.0), head.chevron + moved, color);
        let mark = match f.kind {
            Kind::New => "square-plus",
            Kind::Deleted => "square-minus",
            Kind::Changed => "square-dot",
            Kind::Renamed => "square-arrow-right",
        };
        pen.icon(mark, t.s(16.0), head.mark + moved, color);
        if let Some((p, at, arrow)) = &head.before {
            pen.words(p, *at + moved, fade(t.foreground, 0.7));
            pen.icon("arrow-right", t.s(14.0), *arrow + moved, fade(t.foreground, 0.7));
        }
        let (name, at) = &head.name;
        pen.words(name, at.position() + moved, if over(&[Hit::Name(file)]) { mix_pub(t.foreground, t.primary, 0.16) } else { t.foreground });
        let copied = state.copied.is_some_and(|(at, since)| at == file && since.elapsed() < COPIED);
        if over(&[Hit::Copy(file)]) {
            pen.round(head.copy + moved, 6.0, t.accent);
        }
        let ink = if over(&[Hit::Copy(file)]) { t.foreground } else { t.muted_foreground };
        pen.icon(if copied { "check" } else { "copy" }, t.s(12.0), head.copy + moved, if copied { t.success } else { ink });
        for (p, at, color) in &head.counts {
            pen.words(p, *at + moved, *color);
        }
    }

    /// The rows of a file that are in the pen's reach. `origin` is where the view begins.
    fn draw_rows(&self, pen: &mut Pen<'_>, state: &State, shaped: &mut Shaped, file: usize, origin: Point) {
        let (t, s) = (self.t, state.sizes);
        let (f, placed) = (&self.files[file], &state.placed[file]);
        let under = origin.y + placed.top + s.head;
        let clip = pen.clip;
        let first = placed.tops.partition_point(|top| under + top <= clip.y).saturating_sub(1);
        let last = placed.tops.partition_point(|top| under + top < clip.y + clip.height).min(placed.rows.len());
        let (columns, count) = self.columns(state, file);
        for (c, column) in columns.iter().enumerate().take(count) {
            // Rows of one tone that follow each other are one rectangle: no seams between them.
            let mut row = first;
            while row < last {
                let tone_here = tone(f, placed.rows[row], self.split, c);
                let end = (row..last).find(|r| tone(f, placed.rows[*r], self.split, c) != tone_here).unwrap_or(last);
                let band = Rectangle { x: origin.x + column.x, y: under + placed.tops[row], width: column.width, height: placed.tops[end] - placed.tops[row] };
                self.draw_band(pen, tone_here, band, column.numbers - column.x);
                row = end;
            }
        }
        if let Some((_, room)) = self.marked(state) {
            let (room, (number, code, _), numbers) = (room + (origin - Point::ORIGIN), marking(t.dark), columns[0].numbers);
            pen.fill(Rectangle { width: numbers, ..room }, number);
            pen.fill(Rectangle { x: room.x + numbers + SEAM, width: (room.width - numbers - SEAM).max(0.0), ..room }, code);
        }
        if let Some(lit) = self.lit(state).filter(|lit| lit.file == file) {
            self.draw_lit(pen, state, lit, under, origin.x);
        }
        for row in first..last {
            let y = under + placed.tops[row];
            match placed.rows[row] {
                Row::Note(_) => {}
                Row::Gap { lines, .. } => self.draw_gap(pen, state, shaped, Hit::Gap { file, row }, lines, Point::new(origin.x, y)),
                Row::Words(words) => {
                    let p = shaped.words(words, t.s(12.0), s.row, false);
                    pen.words(&p, Point::new(origin.x + 36.0, y), t.muted_foreground);
                }
                Row::End { old, new } => {
                    let p = shaped.words("No newline at end of file", s.code, s.row, true);
                    for (c, column) in columns.iter().enumerate().take(count) {
                        if !self.split || [old, new][c] {
                            pen.words(&p, Point::new(origin.x + column.code, y), fade(t.foreground, 0.6));
                        }
                    }
                }
                what => {
                    for (c, column) in columns.iter().enumerate().take(count) {
                        if let Some(line) = line_in(f, what, self.split, c) {
                            self.draw_line(pen, state, shaped, (file, row, c), line, column, Point::new(origin.x, y));
                        }
                    }
                }
            }
        }
        if matches!(state.over, Some(Hit::Head(at) | Hit::Name(at) | Hit::Copy(at) | Hit::Code { file: at, .. } | Hit::Number { file: at, .. } | Hit::Gap { file: at, .. } | Hit::Bar { file: at, .. }) if at == file) || matches!(state.held, Some(Held::Bar { file: at, .. }) if at == file) {
            for c in 0..count {
                if let Some((_, thumb)) = self.bar(state, file, c) {
                    pen.round(thumb + (origin - Point::ORIGIN), 3.0, fade(t.foreground, 0.16));
                }
            }
        }
    }

    /// What rows of one tone stand on, with the bar at their left.
    fn draw_band(&self, pen: &mut Pen<'_>, tone: Tone, band: Rectangle, numbers: f32) {
        let t = self.t;
        let (color, bar) = match tone {
            Tone::Page => return,
            Tone::Empty => return pen.fill(band, fade(t.foreground, if t.dark { 0.03 } else { 0.035 })),
            Tone::Added => (t.added(), color_of(Kind::New, t)),
            Tone::Deleted => (t.removed(), color_of(Kind::Deleted, t)),
        };
        let color = fade(color, if t.dark { 0.075 } else { 0.057 });
        pen.fill(Rectangle { width: numbers, ..band }, color);
        pen.fill(Rectangle { x: band.x + numbers + SEAM, width: (band.width - numbers - SEAM).max(0.0), ..band }, color);
        let bar_at = Rectangle { width: 4.0, ..band };
        if tone == Tone::Added {
            return pen.fill(bar_at, bar);
        }
        // For what went away every other line of it.
        let from = ((pen.clip.y - band.y) / 2.0).floor().max(0.0) * 2.0;
        let to = (pen.clip.y + pen.clip.height - band.y).min(band.height);
        let mut y = from;
        while y < to {
            pen.fill(Rectangle { y: band.y + y, height: 1.0, ..bar_at }, bar);
            y += 2.0;
        }
    }

    fn draw_gap(&self, pen: &mut Pen<'_>, state: &State, shaped: &mut Shaped, here: Hit, lines: u32, at: Point) {
        let (t, s) = (self.t, state.sizes);
        let lit = state.over == Some(here);
        let p = shaped.words(&format!("{lines} unmodified line{}", if lines == 1 { "" } else { "s" }), t.s(11.0), s.gap, false);
        let (left, right) = (at.x + 8.0, at.x + state.made.map_or(0.0, |m| m.width) - 12.0);
        let width = p.min_bounds().width;
        let x = left + ((right - left - width) / 2.0).max(0.0);
        let rule = fade(t.foreground, if lit { 0.16 } else { 0.08 });
        let y = at.y + (s.gap / 2.0).floor();
        pen.fill(Rectangle { x: left, y, width: (x - 8.0 - left).max(0.0), height: 1.0 }, rule);
        pen.fill(Rectangle { x: x + width + 8.0, y, width: (right - x - width - 8.0).max(0.0), height: 1.0 }, rule);
        pen.words(&p, Point::new(x, at.y), fade(t.foreground, if lit { 0.76 } else { 0.52 }));
    }

    fn draw_line(&self, pen: &mut Pen<'_>, state: &State, shaped: &mut Shaped, (file, row, c): (usize, usize, usize), line: &Line, column: &Column, at: Point) {
        let (t, s) = (self.t, state.sizes);
        let old = if self.split { c == 0 } else { line.side == Side::Old };
        let number = shaped.words(&if old { line.old } else { line.new }.to_string(), s.code, s.row, true);
        let ink = match line.side {
            Side::Both if self.marked(state).is_some_and(|(marked, _)| marked == row) || self.lit(state).is_some_and(|lit| (lit.file, lit.column) == (file, c) && (lit.rows.0..=lit.rows.1).contains(&row)) => marking(t.dark).2,
            Side::Both => fade(t.foreground, if t.dark { 0.62 } else { 0.78 }),
            Side::Old => color_of(Kind::Deleted, t),
            Side::New => color_of(Kind::New, t),
        };
        pen.words(&number, Point::new(at.x + column.numbers - s.cell - number.min_bounds().width, at.y), ink);
        let breaks = self.breaks(state, shaped, file, row, c, line);
        let picked = match &self.writes {
            Some(_) => self.chosen(state.placed[file].rows[row]),
            None => state.picked.and_then(|p| p.within(file, row, c, line.text.len())),
        };
        let room = Rectangle { x: at.x + column.numbers + SEAM, y: at.y, width: column.x + column.width - column.numbers - SEAM, height: (breaks.len() + 1) as f32 * s.row };
        let Some(mut pen) = pen.within(room) else { return };
        let first = ((pen.clip.y - at.y) / s.row).floor().max(0.0) as usize;
        let last = (((pen.clip.y + pen.clip.height - at.y) / s.row).ceil().max(0.0) as usize).min(breaks.len() + 1);
        let x = at.x + column.code - self.aside(state, file, c).1;
        for part in first..last {
            let ends = part_of(&breaks, part, line.text.len());
            let p = self.code(state, shaped, (file, row, c, part), line, ends);
            let y = at.y + part as f32 * s.row;
            if let Some((from, to)) = picked.map(|(a, b)| (a.clamp(ends.0, ends.1), b.clamp(ends.0, ends.1))) {
                let text = &line.text[ends.0..ends.1];
                let on = |byte: usize| cosmic_text::Cursor::new(0, grid::into_drawn(text, byte - ends.0));
                let (left, width) = match line.text.is_empty() {
                    // An empty line shows that it is taken, too.
                    true => (0.0, s.cell / 2.0),
                    false => p.buffer().layout_runs().next().and_then(|run| run.highlight(on(from), on(to))).unwrap_or((0.0, 0.0)),
                };
                pen.fill(Rectangle { x: x + left, y, width, height: s.row }, fade(t.primary, 0.28));
            }
            pen.words(&p, Point::new(x, y), t.foreground);
        }
    }
}

// ------------------------------------------------------------------ the widget

impl<M> Widget<M, iced::Theme, iced::Renderer> for DiffView<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Kept>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Kept::default())
    }

    fn children(&self) -> Vec<Tree> {
        self.faces.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.faces);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let state = &mut tree.state.downcast_mut::<Kept>().state;
        let (width, scale, font) = (limits.max().width, self.t.scale, uifont::code_font());
        if state.made.is_none_or(|b| (b.scale, b.font, b.bare) != (scale, font, self.bare)) {
            state.sizes = Sizes::new(self.t, font, self.bare);
        }
        let mut notes = self.lay_notes(&mut tree.children, &state.sizes, width, renderer);
        let now = For { list: self.list, version: self.version, bare: self.bare, width, split: self.split, wrap: self.wrap, scale, font, notes: self.notes_key(&notes) };
        if state.made != Some(now) {
            let before = state.made.replace(now);
            // Other rows, or the same ones at another width: only then what is selected stays.
            if before.is_none_or(|b| (b.list, b.version, b.split) != (now.list, now.version, now.split)) {
                (state.picked, state.held, state.pressed) = (None, None, None);
            }
            if before.is_none_or(|b| b.list != now.list) {
                state.aside.clear();
                state.copied = None;
            }
            // A note that came or went moves the rows under it, and with them what is held there.
            if before.is_none_or(|b| b.notes != now.notes) {
                (state.picked, state.held, state.line) = (None, None, None);
            }
            let mut top = 0.0;
            state.placed.clear();
            for (i, (file, open)) in self.files.iter().zip(self.open).enumerate() {
                let here: Vec<_> = self.notes.iter().zip(&notes).enumerate().filter(|(_, ((file, _), _))| *file == i).map(|(note, ((_, at), node))| (note, *at, node.size().height)).collect();
                let placed = place(file, *open, top, &state.sizes, self.split, self.wrap, now.width, &here);
                top = placed.bottom;
                state.placed.push(placed);
            }
            state.shaped.get_mut().forget();
        }
        self.place_notes(state, &mut notes);
        let files = state.placed.iter().map(|f| Rectangle { x: 0.0, y: f.top, width: now.width, height: f.bottom - f.top });
        let nodes = files.chain(self.marked(state).map(|(_, row)| row)).map(|b| layout::Node::new(b.size()).move_to(b.position())).chain(notes).collect();
        let size = Size::new(now.width, state.placed.last().map_or(0.0, |f| f.bottom).max(self.least));
        self.follow(tree.state.downcast_mut::<Kept>());
        layout::Node::with_children(size, nodes)
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, op: &mut dyn Operation) {
        self.ask_notes(tree, layout, renderer, op);
        self.ask_writer(tree.state.downcast_mut::<Kept>(), layout.bounds(), op);
    }

    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, renderer: &iced::Renderer, viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        self.over_notes(tree, layout, renderer, viewport, translation)
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let bounds = layout.bounds();
        let Some(seen) = bounds.intersection(viewport) else { return };
        let kept = tree.state.downcast_ref::<Kept>();
        let state = &kept.state;
        let mut held = state.shaped.borrow_mut();
        let shaped = &mut *held;
        shaped.frame += 1;
        let look = (self.t.dark, self.t.foreground, uifont::code_font());
        if shaped.look.replace(look) != Some(look) {
            shaped.code.clear();
            shaped.words.clear();
        }
        let origin = bounds.position();
        let (top, end) = (seen.y - origin.y, seen.y + seen.height - origin.y);
        let first = state.placed.partition_point(|f| f.bottom <= top);
        for (file, placed) in state.placed.iter().enumerate().skip(first).take_while(|(_, f)| f.top < end) {
            let y = self.head_y(state, file, top);
            let mut pen = Pen { renderer, clip: seen };
            // Lines go out of sight under the head, not behind it: the page may be see-through.
            let under = Rectangle { y: origin.y + y + state.sizes.head, height: (placed.bottom - y - state.sizes.head).max(0.0), ..bounds };
            if let Some(mut pen) = pen.within(under).filter(|_| !placed.rows.is_empty()) {
                self.draw_rows(&mut pen, state, shaped, file, origin);
                if state.line.is_some_and(|(at, ..)| at == file) {
                    let clip = pen.clip;
                    self.draw_plus(pen.renderer, state, origin, clip);
                }
            }
            if !self.bare {
                self.draw_head(&mut pen, state, shaped, file, origin, y);
            }
        }
        shaped.sweep();
        drop(held);
        self.draw_caret(renderer, kept, origin, seen);
        self.draw_notes(tree, renderer, theme, style, layout, cursor, seen);
    }

    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, M>, viewport: &Rectangle) {
        let bounds = layout.bounds();
        let seen = bounds.intersection(viewport).unwrap_or(Rectangle { height: 0.0, ..bounds });
        let (origin, top) = (bounds.position() - Point::ORIGIN, seen.y - bounds.y);
        // A press in a note is not one on the lines around it.
        let taken = self.tell_notes(tree, event, layout, cursor, renderer, clipboard, shell, seen);
        let kept = tree.state.downcast_mut::<Kept>();
        let state = &mut kept.state;
        if taken && !matches!(event, Event::Mouse(_)) {
            return;
        }
        // What is under the pointer changes when it moves, and when the list moves under it.
        if matches!(event, Event::Mouse(_) | Event::Window(window::Event::RedrawRequested(_))) {
            let over = cursor.position_over(seen).map(|p| self.hit(state, top, p - origin));
            let line = if self.remarks { cursor.position_over(seen).and_then(|p| self.line_at(state, over, p - origin)) } else { None };
            if (over, line) != (state.over, state.line) {
                (state.over, state.line) = (over, line);
                shell.request_redraw();
            }
        }
        self.tell_writer(kept, event, cursor, bounds, seen, clipboard, shell, viewport);
        let state = &mut kept.state;
        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => state.modifiers = *modifiers,
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some(here) = cursor.position() {
                    state.scrolled = here.y - position.y;
                }
                state.pointer = *position;
                match state.held {
                    // A pointer outside still drags the selection, as far as what is in sight.
                    Some(Held::Code) => {
                        let y = (position.y + state.scrolled).clamp(seen.y, (seen.y + seen.height - 1.0).max(seen.y));
                        let Some(mut picked) = state.picked else { return };
                        let here = self.grain(state, picked.column, self.spot(state, picked.column, Point::new(position.x, y) - origin), picked.grain);
                        picked.ends = (picked.first.0.min(here.0), picked.first.1.max(here.1));
                        if state.picked.replace(picked) != Some(picked) {
                            shell.request_redraw();
                        }
                    }
                    Some(Held::Lines { file, column, from, to }) => {
                        let y = (position.y + state.scrolled).clamp(seen.y, (seen.y + seen.height - 1.0).max(seen.y)) - origin.y;
                        if let Some(row) = self.line_near(state, file, column, y).filter(|row| *row != to) {
                            state.held = Some(Held::Lines { file, column, from, to: row });
                            shell.request_redraw();
                        }
                    }
                    Some(Held::Bar { file, column, from, aside }) => {
                        let (most, _) = self.aside(state, file, column);
                        if let Some((track, thumb)) = self.bar(state, file, column) {
                            let moved = (position.x - from) * most / (track.width - thumb.width).max(1.0);
                            state.aside.insert((file, column), (aside + moved).clamp(0.0, most));
                            shell.request_redraw();
                        }
                    }
                    None => {}
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let (Some(hit), Some(p)) = (state.over.filter(|_| !shell.is_event_captured()), cursor.position()) else {
                    if state.picked.take().is_some() {
                        shell.request_redraw();
                    }
                    return;
                };
                match hit {
                    Hit::Code { column, .. } => {
                        let click = Click::new(state.pointer, mouse::Button::Left, state.click);
                        state.click = Some(click);
                        let grain = match click.kind() {
                            click::Kind::Single => Grain::Letter,
                            click::Kind::Double => Grain::Word,
                            click::Kind::Triple => Grain::Line,
                        };
                        let spot = self.spot(state, column, p - origin);
                        let extend = state.picked.filter(|k| state.modifiers.shift() && grain == Grain::Letter && k.column == column);
                        let (grain, first) = extend.map_or_else(|| (grain, self.grain(state, column, spot, grain)), |k| (k.grain, k.first));
                        let here = self.grain(state, column, spot, grain);
                        state.picked = Some(Picked { column, grain, first, ends: (first.0.min(here.0), first.1.max(here.1)) });
                        state.held = Some(Held::Code);
                    }
                    Hit::Bar { file, column } => {
                        let (_, aside) = self.aside(state, file, column);
                        state.held = Some(Held::Bar { file, column, from: state.pointer.x, aside });
                    }
                    Hit::Number { file, column, row } => {
                        state.picked = None;
                        state.held = Some(Held::Lines { file, column, from: row, to: row });
                    }
                    Hit::Page => state.picked = None,
                    _ => {
                        state.picked = None;
                        state.pressed = Some(hit);
                    }
                }
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                match state.held.take() {
                    // On Linux the middle button pastes what is selected.
                    Some(Held::Code) => {
                        let selected = self.selected(state);
                        if !selected.is_empty() {
                            clipboard.write(clipboard::Kind::Primary, selected);
                        }
                    }
                    Some(Held::Lines { file, column, from, to }) => {
                        if let Some(lines) = self.lines_of(state, file, column, (from, to)) {
                            self.tell(shell, Act::Remark(lines));
                        }
                        shell.request_redraw();
                    }
                    _ => {}
                }
                let Some(hit) = state.pressed.take().filter(|hit| state.over == Some(*hit)) else { return };
                match hit {
                    Hit::Head(file) => self.tell(shell, Act::Toggle { file, stuck: self.head_y(state, file, top) > state.placed[file].top }),
                    Hit::Name(file) => self.tell(shell, Act::Name(file)),
                    Hit::Copy(file) => {
                        clipboard.write(clipboard::Kind::Standard, self.files[file].path.clone());
                        state.copied = Some((file, Instant::now()));
                    }
                    Hit::Gap { file, row } => {
                        if let Some(Row::Gap { hunk, .. }) = state.placed[file].rows.get(row) {
                            self.tell(shell, Act::Reveal { file, hunk: *hunk as usize });
                        }
                    }
                    Hit::Code { .. } | Hit::Number { .. } | Hit::Bar { .. } | Hit::Page => {}
                }
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                if let Some(Hit::Head(file) | Hit::Name(file) | Hit::Copy(file)) = state.over.filter(|_| !shell.is_event_captured()) {
                    self.tell(shell, Act::Menu(file));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let Some(Hit::Code { file, column } | Hit::Bar { file, column }) = state.over else { return };
                let (x, y) = match *delta {
                    mouse::ScrollDelta::Lines { x, y } => (x * 60.0, y * 60.0),
                    mouse::ScrollDelta::Pixels { x, y } => (x, y),
                };
                // Shift turns the wheel to the side. A touchpad goes the way it is moved most.
                let by = if state.modifiers.shift() { x + y } else if x.abs() > y.abs() { x } else { return };
                let (most, aside) = self.aside(state, file, column);
                if most > 0.0 {
                    state.aside.insert((file, column), (aside - by).clamp(0.0, most));
                    shell.capture_event();
                    shell.request_redraw();
                }
            }
            event if crate::select::is_copy(event) && !shell.is_event_captured() => {
                let selected = self.selected(state);
                if !selected.is_empty() {
                    clipboard.write(clipboard::Kind::Standard, selected);
                    shell.capture_event();
                }
            }
            Event::Window(window::Event::RedrawRequested(now)) => {
                if let Some((_, since)) = state.copied {
                    if *now < since + COPIED { shell.request_redraw_at(since + COPIED) } else { state.copied = None }
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &iced::Renderer) -> mouse::Interaction {
        let state = &tree.state.downcast_ref::<Kept>().state;
        match state.held {
            Some(Held::Code) => return mouse::Interaction::Text,
            Some(Held::Lines { .. }) => return mouse::Interaction::Pointer,
            _ => {}
        }
        if let Some(over) = layout.bounds().intersection(viewport).and_then(|seen| self.note_interaction(tree, layout, cursor, seen, renderer)) {
            return over;
        }
        match state.over.filter(|_| cursor.is_over(layout.bounds())) {
            Some(Hit::Head(_) | Hit::Name(_) | Hit::Copy(_) | Hit::Gap { .. } | Hit::Number { .. }) => mouse::Interaction::Pointer,
            Some(Hit::Code { .. }) => mouse::Interaction::Text,
            Some(Hit::Page) if self.writes.is_some() => mouse::Interaction::Text,
            _ => mouse::Interaction::None,
        }
    }
}

impl<'a, M: 'a> From<DiffView<'a, M>> for Element<'a, M> {
    fn from(view: DiffView<'a, M>) -> Self {
        Element::new(view)
    }
}

#[cfg(test)]
mod tests;
