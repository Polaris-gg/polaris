//! A terminal as it is seen and used, after the Electron app's (`terminal/ghostty/surface.ts`,
//! `renderer.ts`): the cells of a screen, the lines above it, and the keys and the mouse for the
//! programs in it. The shell and its screen are `polaris_core::terminal`; which terminals there
//! are and where they stand is `terminals.rs`.
//!
//! Everything a program writes changes the screen alone, so it is read anew each time the window
//! is drawn. Words are shaped once and kept as long as they are in sight.

use crate::diff_view::Pen;
use crate::term_keys::{self, Does, Mouse, Press};
use crate::theme::Tokens;
use crate::uifont;
use iced::advanced::graphics::text::Paragraph;
use iced::advanced::input_method::{self, InputMethod};
use iced::advanced::layout::{self, Layout};
use iced::advanced::mouse::click::{self, Click};
use iced::advanced::renderer;
use iced::advanced::text::{self, LineHeight, Paragraph as _, Shaping, Wrapping};
use iced::advanced::widget::operation::Focusable;
use iced::advanced::widget::{Id, Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, clipboard};
use iced::{Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Size, Vector, alignment, keyboard, mouse, window};
use polaris_core::terminal::emulator::event::EventListener;
use polaris_core::terminal::emulator::grid::{Dimensions, Indexed, Scroll};
use polaris_core::terminal::emulator::index::{self, Column, Side};
use polaris_core::terminal::emulator::selection::{Selection, SelectionType};
use polaris_core::terminal::emulator::term::cell::Flags;
use polaris_core::terminal::emulator::term::{Term, TermMode, viewport_to_point};
use polaris_core::terminal::emulator::vte::ansi::{Color as Named, CursorShape, NamedColor, Rgb};
use polaris_core::terminal::{self, Link, Palette, Target, Terminal, link_at};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Letters are this large, a row this much taller, and so much stays free around the cells.
const LETTERS: f32 = 12.0;
const LINE: f32 = 1.35;
const PAD: f32 = 4.0;
/// The cursor is there for this long, then away for as long.
const BLINK: Duration = Duration::from_millis(500);
/// A selection pulled over the edge takes one more row this often.
const PULL: Duration = Duration::from_millis(80);
/// A press that moves further than this selects.
const SLACK: f32 = 4.0;
/// After a double click there may be a third one: what is selected is offered after this long.
const AGAIN: Duration = Duration::from_millis(500);
/// Rows that a notch of the wheel goes.
const NOTCH: f32 = 3.0;
/// The bar at the right that shows which of the lines are in sight: its width, and the least height.
const BAR: f32 = 6.0;
const THUMB: f32 = 18.0;

/// What was done in a terminal, for the app to act on.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// It was pressed: it is the one in use.
    Press,
    /// Something was selected with the pointer, which is here now.
    Selected(Point),
    /// Its menu is asked for, here.
    Menu(Point),
    /// A link in it was pressed.
    Open(Target),
}

/// The terminal that has the focus: its number, 0 for none. The window's shortcuts are heard
/// outside of the widgets (`app.rs`, `hear_keys`), where no widget can be asked.
static FOCUS: AtomicU32 = AtomicU32::new(0);

/// The terminal that the keys go to, if they go to one.
pub fn focused() -> Option<u32> {
    Some(FOCUS.load(Ordering::Relaxed)).filter(|id| *id != 0)
}

/// What the focus is given to for the terminal with this number.
pub fn id(n: u32) -> Id {
    Id::from(format!("terminal-{n}"))
}

// ------------------------------------------------------------------- colors

/// The sixteen colors of Ghostty, which the Electron app draws with.
const ANSI: [u32; 16] = [
    0x1d1f21, 0xcc6666, 0xb5bd68, 0xf0c674, 0x81a2be, 0xb294bb, 0x8abeb7, 0xc5c8c6, // plain
    0x666666, 0xd54e53, 0xb9ca4a, 0xe7c547, 0x7aa6da, 0xc397d8, 0x70c0b1, 0xeaeaea, // bright
];
/// The same as they can be read on a light page.
const ANSI_LIGHT: [u32; 16] = [
    0x1d1f21, 0xb54848, 0x6a7a1f, 0x9a6d00, 0x3f6e97, 0x8a5a96, 0x2f7f76, 0x6b6e6c, // plain
    0x666666, 0xc03a40, 0x5f7a00, 0x8f6b00, 0x3a75b8, 0x9a5fb5, 0x1f8576, 0x4a4d4b, // bright
];

fn rgb(c: Color) -> Rgb {
    let [r, g, b, _] = c.into_rgba8();
    Rgb { r, g, b }
}

fn color(c: Rgb) -> Color {
    Color::from_rgb8(c.r, c.g, c.b)
}

/// The colors programs ask for by number, for a window that looks like this.
pub fn palette(t: Tokens) -> Palette {
    let ansi = if t.dark { ANSI } else { ANSI_LIGHT };
    let of = |n: u32| Rgb { r: (n >> 16) as u8, g: (n >> 8) as u8, b: n as u8 };
    Palette { ansi: ansi.map(of), foreground: rgb(t.foreground), background: rgb(t.background), cursor: rgb(cursor(t)) }
}

fn cursor(t: Tokens) -> Color {
    if t.dark { t.primary_text } else { t.primary }
}

fn selection(t: Tokens) -> Color {
    if t.dark { Color::from_rgba8(180, 203, 255, 0.25) } else { Color::from_rgba8(37, 63, 99, 0.2) }
}

fn fade(color: Color, a: f32) -> Color {
    Color { a: color.a * a, ..color }
}

// ----------------------------------------------------- what is on the screen

/// Words in one color and style that stand next to each other.
#[derive(Clone, Debug, PartialEq)]
struct Run {
    row: usize,
    column: usize,
    text: String,
    ink: Color,
    bold: bool,
    italic: bool,
    /// Where the next letter would stand. A sign that may be wider than its cell stands alone.
    end: Option<usize>,
}

/// Cells next to each other in one color.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Band {
    row: usize,
    column: usize,
    cells: usize,
    color: Color,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stroke {
    Under,
    Double,
    Wave,
    Dots,
    Dashes,
    Through,
}

/// A sign that is drawn with lines and boxes, so that those of neighboring cells meet.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Sign {
    row: usize,
    column: usize,
    c: char,
    ink: Color,
}

/// All there is to draw.
#[derive(Clone, Debug, Default, PartialEq)]
struct Frame {
    bands: Vec<Band>,
    selected: Vec<Band>,
    strokes: Vec<(Band, Stroke)>,
    signs: Vec<Sign>,
    runs: Vec<Run>,
    /// The cursor, unless it is a filled block, which is one of the bands.
    cursor: Option<(Band, CursorShape)>,
}

/// How a frame is colored, and what of the cursor shows.
#[derive(Clone, Copy, Debug)]
struct Look {
    palette: Palette,
    selection: Color,
    /// The terminal has the focus.
    focused: bool,
    /// The cursor is in the dark half of its blinking.
    off: bool,
}

/// One more cell in `bands`: a longer last one, or a new one.
fn band(bands: &mut Vec<Band>, next: Band) {
    match bands.last_mut() {
        Some(last) if (last.row, last.column + last.cells, last.color) == (next.row, next.column, next.color) => last.cells += next.cells,
        _ => bands.push(next),
    }
}

/// What is in sight, with `more` rows over it, from which the rows of the frame are counted.
fn read<T: EventListener>(screen: &Term<T>, look: &Look, more: usize) -> Frame {
    let content = screen.renderable_content();
    let first = -((content.display_offset + more) as i32);
    let higher = (0..more * screen.columns()).map(|n| {
        let point = index::Point::new(index::Line(first + (n / screen.columns()) as i32), Column(n % screen.columns()));
        Indexed { point, cell: &screen.grid()[point] }
    });
    let (palette, own) = (&look.palette, content.colors);
    let mut frame = Frame::default();
    let shape = if look.focused || content.cursor.shape == CursorShape::Hidden { content.cursor.shape } else { CursorShape::HollowBlock };
    let shape = if look.off { CursorShape::Hidden } else { shape };
    for cell in higher.chain(content.display_iter) {
        let flags = cell.flags;
        if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        let (row, column) = ((cell.point.line.0 - first) as usize, cell.point.column.0);
        let cells = if flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
        let here = |color: Color| Band { row, column, cells, color };
        // The page itself is behind a cell without a color of its own.
        let mut under = match cell.bg {
            Named::Named(NamedColor::Background) => own[NamedColor::Background],
            other => Some(palette.of(other, own)),
        };
        let mut ink = palette.of(cell.fg, own);
        if flags.contains(Flags::INVERSE) {
            (ink, under) = (under.unwrap_or(palette.background), Some(ink));
        }
        if cell.point == content.cursor.point {
            let mark = color(own[NamedColor::Cursor].unwrap_or(palette.cursor));
            match shape {
                CursorShape::Block => (ink, under) = (palette.background, Some(rgb(mark))),
                CursorShape::Hidden => {}
                other => frame.cursor = Some((here(mark), other)),
            }
        }
        if let Some(under) = under {
            band(&mut frame.bands, here(color(under)));
        }
        if content.selection.is_some_and(|range| range.contains_cell(&cell, content.cursor.point, shape)) {
            band(&mut frame.selected, here(look.selection));
        }
        if flags.contains(Flags::HIDDEN) {
            continue;
        }
        let ink = if flags.contains(Flags::DIM) { fade(color(ink), 0.5) } else { color(ink) };
        for (flag, stroke) in [
            (Flags::UNDERLINE, Stroke::Under),
            (Flags::DOUBLE_UNDERLINE, Stroke::Double),
            (Flags::UNDERCURL, Stroke::Wave),
            (Flags::DOTTED_UNDERLINE, Stroke::Dots),
            (Flags::DASHED_UNDERLINE, Stroke::Dashes),
            (Flags::STRIKEOUT, Stroke::Through),
        ] {
            if flags.contains(flag) {
                let ink = cell.underline_color().filter(|_| stroke != Stroke::Through).map_or(ink, |c| color(palette.of(c, own)));
                match frame.strokes.iter_mut().rev().find(|(_, s)| *s == stroke) {
                    Some((last, _)) if (last.row, last.column + last.cells, last.color) == (row, column, ink) => last.cells += cells,
                    _ => frame.strokes.push((here(ink), stroke)),
                }
            }
        }
        let c = cell.c;
        if ('\u{2500}'..='\u{259f}').contains(&c) && !('\u{2571}'..='\u{2573}').contains(&c) {
            frame.signs.push(Sign { row, column, c, ink });
            continue;
        }
        let (bold, italic) = (flags.contains(Flags::BOLD), flags.contains(Flags::ITALIC));
        let blank = c == ' ' || c == '\t' || c.is_control();
        let marks = cell.zerowidth().unwrap_or_default();
        let plain = c.is_ascii() && marks.is_empty();
        let last = frame.runs.last_mut().filter(|run| run.row == row && run.end == Some(column) && (run.ink, run.bold, run.italic) == (ink, bold, italic));
        match last {
            _ if blank && marks.is_empty() => {
                if let Some(run) = last {
                    run.text.push(' ');
                    run.end = Some(column + 1);
                }
            }
            Some(run) if plain => {
                run.text.push(c);
                run.end = Some(column + 1);
            }
            _ => frame.runs.push(Run { row, column, text: [c].iter().chain(marks).collect(), ink, bold, italic, end: plain.then_some(column + 1) }),
        }
    }
    for run in &mut frame.runs {
        run.text.truncate(run.text.trim_end_matches(' ').len());
    }
    frame
}

// ----------------------------------------------------------- lines and boxes

/// What the signs from U+2500 to U+257F have going up, right, down and left, as Unicode names
/// them: 1 a light line, 2 a heavy one, 3 a double one.
const BOXES: &[u8; 512] = b"\
0101020210102020010102021010202001010202101020200110021001200220\
0011001200210022110012002100220010011002200120021110121021101120\
2120221012202220101110122011102120212012102220220111011202110212\
0121012202210222110111021201120221012102220122021111111212111212\
2111112121212112221111221221221212222122222122220101020210102020\
0303303003100130033000130031003313003100330010033001300313103130\
3330101330313033031301310333130331013303131331313333011000111001\
1100000000000000000110000100001000022000020000200201102001022010";

/// The parts of a cell a sign of box drawing or a block fills, from (0, 0) to (`w`, `h`), each
/// with how strong. `one` is the width of a light line.
fn parts(c: char, w: f32, h: f32, one: f32) -> Vec<(Rectangle, f32)> {
    let part = |x0: f32, y0: f32, x1: f32, y1: f32| Rectangle { x: x0, y: y0, width: x1 - x0, height: y1 - y0 };
    let code = c as usize;
    if let 0x2580..=0x259f = code {
        let eighth = |n: usize, of: f32| (of * n as f32 / 8.0).round();
        let (mx, my) = ((w / 2.0).round(), (h / 2.0).round());
        let (ul, ur, ll, lr) = (part(0.0, 0.0, mx, my), part(mx, 0.0, w, my), part(0.0, my, mx, h), part(mx, my, w, h));
        let solid = |parts: &[Rectangle]| parts.iter().map(|part| (*part, 1.0)).collect();
        return match code {
            0x2580 => solid(&[part(0.0, 0.0, w, my)]),
            0x2581..=0x2588 => solid(&[part(0.0, h - eighth(code - 0x2580, h), w, h)]),
            0x2589..=0x258f => solid(&[part(0.0, 0.0, eighth(0x2590 - code, w).max(one), h)]),
            0x2590 => solid(&[part(mx, 0.0, w, h)]),
            0x2591 => vec![(part(0.0, 0.0, w, h), 0.25)],
            0x2592 => vec![(part(0.0, 0.0, w, h), 0.5)],
            0x2593 => vec![(part(0.0, 0.0, w, h), 0.75)],
            0x2594 => solid(&[part(0.0, 0.0, w, eighth(1, h))]),
            0x2595 => solid(&[part(w - eighth(1, w).max(one), 0.0, w, h)]),
            0x2596 => solid(&[ll]),
            0x2597 => solid(&[lr]),
            0x2598 => solid(&[ul]),
            0x2599 => solid(&[ul, ll, lr]),
            0x259a => solid(&[ul, lr]),
            0x259b => solid(&[ul, ur, ll]),
            0x259c => solid(&[ul, ur, lr]),
            0x259d => solid(&[ur]),
            0x259e => solid(&[ur, ll]),
            _ => solid(&[ur, ll, lr]),
        };
    }
    let Some(arms) = code.checked_sub(0x2500).and_then(|n| BOXES.get(n * 4..n * 4 + 4)) else { return vec![] };
    let [up, right, down, left] = [0, 1, 2, 3].map(|n| arms[n] - b'0');
    // The light line down the middle; the others lie around it.
    let (x, y) = (((w - one) / 2.0).floor(), ((h - one) / 2.0).floor());
    let mut out = vec![];
    if let 0x256d..=0x2570 = code {
        // A round corner: the lines stop short of each other, with a dot between them.
        let short = one * 2.0;
        let (to_right, to_bottom) = (right > 0, down > 0);
        out.push(if to_right { part(x + short, y, w, y + one) } else { part(0.0, y, x + one - short, y + one) });
        out.push(if to_bottom { part(x, y + short, x + one, h) } else { part(x, 0.0, x + one, y + one - short) });
        let dot = |start: f32, on: bool| if on { start + one } else { start - one };
        out.push(part(dot(x, to_right), dot(y, to_bottom), dot(x, to_right) + one, dot(y, to_bottom) + one));
        return out.into_iter().map(|part| (part, 1.0)).collect();
    }
    // How far around the middle the lines across reach: a line begins at their near side, or
    // where there is none, at their far one, so that corners are closed.
    let heavy = |n: u8| if n == 2 { one } else { 0.0 };
    let across = heavy(left).max(heavy(right));
    let along = heavy(up).max(heavy(down));
    for (weight, from, to) in [(left, 0.0, x + one + along), (right, x - along, w)] {
        match weight {
            0 => {}
            3 => {
                for (at, side) in [(y - one, up), (y + one, down)] {
                    // A double line ends at the near one of those across it.
                    let near = if up == 3 || down == 3 { if side == 3 { one } else { -one } } else { 0.0 };
                    out.push(if from == 0.0 { part(0.0, at, x + one - near, at + one) } else { part(x + near, at, w, at + one) });
                }
            }
            weight => {
                // Against a double line across, a single one stops at it.
                let gap = if up == 3 && down == 3 { one } else if up == 3 || down == 3 { -one } else { 0.0 };
                let (from, to) = if from == 0.0 { (from, to - gap) } else { (from + gap, to) };
                out.push(part(from, y - heavy(weight), to, y + one + heavy(weight)));
            }
        }
    }
    for (weight, from, to) in [(up, 0.0, y + one + across), (down, y - across, h)] {
        match weight {
            0 => {}
            3 => {
                for (at, side) in [(x - one, left), (x + one, right)] {
                    let near = if left == 3 || right == 3 { if side == 3 { one } else { -one } } else { 0.0 };
                    out.push(if from == 0.0 { part(at, 0.0, at + one, y + one - near) } else { part(at, y + near, at + one, h) });
                }
            }
            weight => {
                let gap = if left == 3 && right == 3 { one } else if left == 3 || right == 3 { -one } else { 0.0 };
                let (from, to) = if from == 0.0 { (from, to - gap) } else { (from + gap, to) };
                out.push(part(x - heavy(weight), from, x + one + heavy(weight), to));
            }
        }
    }
    out.into_iter().map(|part| (part, 1.0)).collect()
}

// ------------------------------------------------------------------ the widget

/// The letters, and how large a cell is with them.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Face {
    font: Font,
    scale: f32,
    letters: f32,
    cell: Size,
}

impl Face {
    fn new(font: Font, scale: f32) -> Face {
        let letters = LETTERS * scale;
        let ten = Paragraph::with_text(content("MMMMMMMMMM", letters, letters * LINE, font));
        Face { font, scale, letters, cell: Size::new(ten.min_bounds().width / 10.0, (letters * LINE).round()) }
    }

    /// What there is room for. `None`: for nothing yet.
    fn fits(&self, room: Size) -> Option<terminal::Size> {
        let count = |length: f32, cell: f32| ((length - 2.0 * PAD) / cell + 0.01).floor();
        let (columns, rows) = (count(room.width, self.cell.width), count(room.height, self.cell.height));
        let whole = |n: f32| n.round().clamp(1.0, 1000.0) as u16;
        (columns >= 2.0 && rows >= 1.0).then(|| terminal::Size { columns: whole(columns), rows: whole(rows), cell: (whole(self.cell.width), whole(self.cell.height)) })
    }
}

/// What a terminal has room for in a window that looks like this.
pub fn fits(t: Tokens, room: Size) -> terminal::Size {
    let face = Face::new(uifont::code_font(), t.scale);
    face.fits(room).unwrap_or(terminal::Size { columns: 80, rows: 24, cell: (8, 16) })
}

fn content<C>(content: C, size: f32, line: f32, font: Font) -> text::Text<C, Font> {
    text::Text {
        content,
        bounds: Size::INFINITE,
        size: Pixels(size),
        line_height: LineHeight::Absolute(Pixels(line)),
        font,
        align_x: text::Alignment::Default,
        align_y: alignment::Vertical::Top,
        shaping: Shaping::Advanced,
        wrapping: Wrapping::None,
    }
}

/// What was shaped of the words in sight. The renderer only borrows it, so it has to be there
/// until the frame is on the screen.
#[derive(Default)]
struct Shaped {
    frame: u64,
    words: HashMap<(String, bool, bool), (Paragraph, u64)>,
}

impl Shaped {
    fn words(&mut self, run: &Run, face: Face) -> Paragraph {
        let frame = self.frame;
        let key = (run.text.clone(), run.bold, run.italic);
        let shape = || {
            let weight = if run.bold { iced::font::Weight::Bold } else { face.font.weight };
            let style = if run.italic { iced::font::Style::Italic } else { face.font.style };
            Paragraph::with_text(content(&run.text, face.letters, face.cell.height, Font { weight, style, ..face.font }))
        };
        let (words, used) = self.words.entry(key).or_insert_with(|| (shape(), frame));
        *used = frame;
        words.clone()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    /// Cells are being selected. `far`: the pointer went far enough for it to be meant.
    Cells { from: Point, far: bool, pulled: Instant },
    /// The bar, held this far below the top of its thumb.
    Bar(f32),
    /// A button that a program hears of.
    Told(u8),
}

struct State {
    id: u32,
    face: Option<Face>,
    focused: bool,
    /// Another window is in use.
    away: bool,
    /// The cursor began to blink, and it is this late now.
    since: Instant,
    now: Instant,
    /// What the program was told about the focus.
    told: bool,
    keys: keyboard::Modifiers,
    held: Option<Held>,
    click: Option<Click>,
    /// The pointer is over it, or over the bar.
    over: bool,
    over_bar: bool,
    /// The link under the pointer, while the key that opens it is held.
    link: Option<Link>,
    /// The cell a program was last told the pointer is at.
    at: Option<(usize, usize)>,
    /// What is left of a turn of the wheel that was less than a row.
    turned: f32,
    /// What is selected is to be told at this time, from here.
    offer: Option<(Instant, Point)>,
    preedit: Option<input_method::Preedit>,
    shaped: RefCell<Shaped>,
}

impl State {
    fn new(id: u32) -> State {
        let now = Instant::now();
        State {
            id,
            face: None,
            focused: false,
            away: false,
            since: now,
            now,
            told: false,
            keys: keyboard::Modifiers::empty(),
            held: None,
            click: None,
            over: false,
            over_bar: false,
            link: None,
            at: None,
            turned: 0.0,
            offer: None,
            preedit: None,
            shaped: RefCell::default(),
        }
    }

    /// The half of its blinking in which the cursor is away.
    fn off(&self) -> bool {
        self.now.saturating_duration_since(self.since).as_millis() / BLINK.as_millis() % 2 == 1
    }
}

impl Focusable for State {
    fn is_focused(&self) -> bool {
        self.focused
    }

    fn focus(&mut self) {
        self.focused = true;
        (self.since, self.now) = (Instant::now(), Instant::now());
        FOCUS.store(self.id, Ordering::Relaxed);
    }

    fn unfocus(&mut self) {
        if std::mem::take(&mut self.focused) {
            self.preedit = None;
            // Another one may have it by now.
            let _ = FOCUS.compare_exchange(self.id, 0, Ordering::Relaxed, Ordering::Relaxed);
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.unfocus();
    }
}

/// Where the cells of a screen stand in the window.
#[derive(Clone, Copy, Debug)]
struct Stand {
    /// The corner of the first cell in sight.
    from: Point,
    cell: Size,
    columns: usize,
    rows: usize,
    /// So many lines went off the top, and the first ones in sight are this many of them back.
    above: usize,
    back: usize,
}

impl Stand {
    fn new<T>(screen: &Term<T>, bounds: Rectangle, cell: Size) -> Stand {
        let (columns, rows, above) = (screen.columns(), screen.screen_lines(), screen.grid().history_size());
        // Rows begin at the top. Once there are lines above, the last one is what stays in place.
        let y = if above == 0 { bounds.y + PAD } else { bounds.y + bounds.height - PAD - rows as f32 * cell.height };
        Stand { from: Point::new(bounds.x + PAD, y), cell, columns, rows, above, back: screen.grid().display_offset() }
    }

    /// Whether a part of the row over the first one is in sight, too: 1, or 0.
    fn peek(&self, bounds: Rectangle) -> usize {
        usize::from(self.above > self.back && self.from.y - bounds.y > PAD + 1.0)
    }

    /// The cell at `p`, or the one that is next to it, counted from the first one in sight.
    fn cell_at(&self, p: Point) -> (usize, usize) {
        let count = |length: f32, cell: f32, most: usize| ((length / cell).floor().max(0.0) as usize).min(most.saturating_sub(1));
        (count(p.x - self.from.x, self.cell.width, self.columns), count(p.y - self.from.y, self.cell.height, self.rows))
    }

    /// The same as the screen counts, and the half of the cell.
    fn spot(&self, p: Point) -> (index::Point, Side) {
        let (column, row) = self.cell_at(p);
        let middle = self.from.x + (column as f32 + 0.5) * self.cell.width;
        (viewport_to_point(self.back, index::Point::new(row, Column(column))), if p.x < middle { Side::Left } else { Side::Right })
    }

    /// The bar's track and its thumb. `None`: all there is, is in sight.
    fn bar(&self, bounds: Rectangle) -> Option<(Rectangle, Rectangle)> {
        let track = Rectangle { x: bounds.x + bounds.width - BAR - 2.0, y: bounds.y + 2.0, width: BAR, height: (bounds.height - 4.0).max(0.0) };
        let height = (track.height * self.rows as f32 / (self.rows + self.above).max(1) as f32).max(THUMB).min(track.height);
        let y = track.y + (track.height - height) * (self.above - self.back.min(self.above)) as f32 / self.above.max(1) as f32;
        (self.above > 0).then_some((track, Rectangle { y, height, ..track }))
    }
}

/// Clearing a screen that has nothing on it, as shells do when they start, leaves an empty line
/// above it. That one is forgotten.
fn without_blank<T>(screen: &mut Term<T>) {
    if screen.grid().history_size() == 1 && screen.selection.is_none() && screen.grid()[index::Line(-1)].is_clear() {
        screen.grid_mut().clear_history();
    }
}

/// A terminal in the window. It takes all the room it gets.
pub struct TermView<'a, M> {
    terminal: &'a Terminal,
    id: u32,
    t: Tokens,
    tell: Box<dyn Fn(Act) -> M + 'a>,
}

/// The terminal with the number `id`.
pub fn view<'a, M: 'a>(t: Tokens, id: u32, terminal: &'a Terminal, tell: impl Fn(Act) -> M + 'a) -> Element<'a, M> {
    TermView { terminal, id, t, tell: Box::new(tell) }.into()
}

impl<'a, M: 'a> From<TermView<'a, M>> for Element<'a, M> {
    fn from(view: TermView<'a, M>) -> Self {
        Element::new(view)
    }
}

/// The key that opens links, and that keeps the mouse from a program: ⌘ on a Mac, else Ctrl.
fn opens(keys: keyboard::Modifiers) -> bool {
    keys.command()
}

impl<M> TermView<'_, M> {
    fn stand(&self, bounds: Rectangle, face: Face) -> Stand {
        Stand::new(&self.terminal.screen(), bounds, face.cell)
    }

    fn scroll(&self, by: Scroll) {
        self.terminal.screen().scroll_display(by);
    }

    /// Goes to where the thumb would begin at `y`.
    fn drag_bar(&self, stand: Stand, bounds: Rectangle, y: f32) {
        let Some((track, thumb)) = stand.bar(bounds) else { return };
        let part = ((y - track.y) / (track.height - thumb.height).max(1.0)).clamp(0.0, 1.0);
        let back = stand.above - (part * stand.above as f32).round() as usize;
        self.scroll(Scroll::Delta(back as i32 - stand.back as i32));
    }

    /// Whether the mouse is a program's: it asked for it, and no key is held that keeps it here.
    fn told(&self, mode: TermMode, keys: keyboard::Modifiers) -> bool {
        mode.intersects(TermMode::MOUSE_MODE) && !keys.shift() && !opens(keys)
    }

    fn mode(&self) -> TermMode {
        *self.terminal.screen().mode()
    }

    fn tell_mouse(&self, mouse: Mouse, cell: (usize, usize), keys: keyboard::Modifiers, mode: TermMode) {
        if let Some(report) = term_keys::report(mouse, cell, keys, mode) {
            self.terminal.report(report);
        }
    }

    /// The link under the pointer, if the key that opens it is held.
    fn look_for_link(&self, state: &mut State, stand: Stand, p: Option<Point>) -> bool {
        let found = p.filter(|_| opens(state.keys) && state.held.is_none()).and_then(|p| link_at(&self.terminal.screen(), stand.spot(p).0));
        let new = found != state.link;
        state.link = found;
        new
    }

    /// Copies what is selected. `false`: nothing is.
    fn copy(&self, clipboard: &mut dyn Clipboard, kind: clipboard::Kind) -> bool {
        let words = self.terminal.screen().selection_to_string().filter(|words| !words.is_empty());
        words.map(|words| clipboard.write(kind, words)).is_some()
    }

    /// Each frame: the size, the cursor's blinking, and what goes on by itself.
    fn beat(&self, state: &mut State, now: Instant, bounds: Rectangle, face: Face, p: Option<Point>, shell: &mut Shell<'_, M>) {
        state.now = now;
        if let Some(size) = face.fits(bounds.size()) {
            self.terminal.resize(size);
        }
        let (stand, mode, blinks, at) = {
            let mut screen = self.terminal.screen();
            without_blank(&mut screen);
            let cursor = screen.renderable_content().cursor;
            let shows = cursor.shape != CursorShape::Hidden;
            (Stand::new(&screen, bounds, face.cell), *screen.mode(), shows && screen.cursor_style().blinking, cursor.point)
        };
        let focused = state.focused && !state.away;
        if focused != state.told {
            state.told = focused;
            if mode.contains(TermMode::FOCUS_IN_OUT) {
                self.terminal.report(if focused { &b"\x1b[I"[..] } else { &b"\x1b[O"[..] });
            }
        }
        if focused {
            if blinks {
                let beats = now.saturating_duration_since(state.since).as_millis() / BLINK.as_millis() + 1;
                shell.request_redraw_at(state.since + BLINK * beats as u32);
            } else {
                state.since = now;
            }
            let row = at.line.0 + stand.back as i32;
            let corner = Point::new(stand.from.x + at.column.0 as f32 * face.cell.width, stand.from.y + row as f32 * face.cell.height);
            shell.request_input_method(&InputMethod::Enabled {
                cursor: Rectangle::new(corner, face.cell),
                purpose: input_method::Purpose::Terminal,
                preedit: state.preedit.as_ref().map(input_method::Preedit::as_ref),
            });
        }
        match state.offer {
            Some((due, _)) if now < due => shell.request_redraw_at(due),
            Some((_, p)) => {
                state.offer = None;
                shell.publish((self.tell)(Act::Selected(p)));
            }
            None => {}
        }
        // A selection that is pulled over the edge goes on there.
        if let (Some(Held::Cells { from, far: true, pulled }), Some(p)) = (state.held, p) {
            let over = if p.y < bounds.y { 1 } else if p.y > bounds.y + bounds.height { -1 } else { 0 };
            if over != 0 {
                if now.saturating_duration_since(pulled) >= PULL {
                    self.scroll(Scroll::Delta(over));
                    self.select_to(p, bounds, face);
                    state.held = Some(Held::Cells { from, far: true, pulled: now });
                }
                shell.request_redraw_at(now + PULL);
            }
        }
    }

    /// The selection goes on to `p`.
    fn select_to(&self, p: Point, bounds: Rectangle, face: Face) {
        let mut screen = self.terminal.screen();
        let (spot, side) = Stand::new(&screen, bounds, face.cell).spot(p);
        if let Some(selection) = &mut screen.selection {
            selection.update(spot, side);
        }
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for TermView<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::new(self.id))
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        if state.id != self.id {
            *state = State::new(self.id);
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, tree: &mut Tree, _renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        let (font, scale) = (uifont::code_font(), self.t.scale);
        if state.face.is_none_or(|face| (face.font, face.scale) != (font, scale)) {
            state.face = Some(Face::new(font, scale));
            state.shaped.get_mut().words.clear();
        }
        layout::Node::new(limits.max())
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, _renderer: &iced::Renderer, operation: &mut dyn Operation) {
        operation.focusable(Some(&id(self.id)), layout.bounds(), tree.state.downcast_mut::<State>());
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, _theme: &iced::Theme, _style: &renderer::Style, layout: Layout<'_>, _cursor: mouse::Cursor, viewport: &Rectangle) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_ref::<State>();
        let (Some(clip), Some(face)) = (bounds.intersection(viewport), state.face) else { return };
        let focused = state.focused && !state.away;
        // The screen is held no longer than it takes to read it.
        let (frame, stand, more) = {
            let screen = self.terminal.screen();
            let off = focused && screen.cursor_style().blinking && state.off();
            let look = Look { palette: palette(self.t), selection: selection(self.t), focused, off };
            let stand = Stand::new(&screen, bounds, face.cell);
            let more = stand.peek(bounds);
            (read(&screen, &look, more), stand, more)
        };
        let top = stand.from.y - more as f32 * face.cell.height;
        let mut pen = Pen { renderer, clip };
        // Edges are put on whole pixels, so that no line shows between two cells.
        let dots = crate::bot::scale().max(0.5);
        let snap = |v: f32| (v * dots).round() / dots;
        let place = |band: &Band| {
            let (x, y) = (stand.from.x + band.column as f32 * face.cell.width, top + band.row as f32 * face.cell.height);
            let corner = Point::new(snap(x), snap(y));
            Rectangle::new(corner, Size::new(snap(x + band.cells as f32 * face.cell.width) - corner.x, snap(y + face.cell.height) - corner.y))
        };
        let one = (self.t.scale * dots).round().max(1.0) / dots;
        for band in frame.bands.iter().chain(&frame.selected) {
            pen.fill(place(band), band.color);
        }
        for sign in &frame.signs {
            let cell = place(&Band { row: sign.row, column: sign.column, cells: 1, color: sign.ink });
            for (part, strong) in parts(sign.c, cell.width, cell.height, one) {
                pen.fill(part + Vector::new(cell.x, cell.y), fade(sign.ink, strong));
            }
        }
        for (band, stroke) in &frame.strokes {
            let cell = place(band);
            let under = Rectangle { y: cell.y + cell.height - 2.0 * one, height: one, ..cell };
            match stroke {
                Stroke::Under => pen.fill(under, band.color),
                Stroke::Double => {
                    pen.fill(under + Vector::new(0.0, one), band.color);
                    pen.fill(under - Vector::new(0.0, one), band.color);
                }
                Stroke::Through => pen.fill(Rectangle { y: snap(cell.y + cell.height * 0.55), ..under }, band.color),
                Stroke::Dots | Stroke::Dashes | Stroke::Wave => {
                    let (long, gap) = if *stroke == Stroke::Dashes { (4.0 * one, 2.0 * one) } else { (2.0 * one, if *stroke == Stroke::Dots { 2.0 * one } else { 0.0 }) };
                    let (mut x, mut high) = (cell.x, false);
                    while x < cell.x + cell.width {
                        let y = if *stroke == Stroke::Wave && high { under.y - one } else { under.y };
                        pen.fill(Rectangle { x, y, width: long.min(cell.x + cell.width - x), height: one }, band.color);
                        (x, high) = (x + long + gap, !high);
                    }
                }
            }
        }
        // What a click would open.
        if let Some(link) = &state.link {
            for line in link.from.line.0..=link.to.line.0 {
                let row = line + (stand.back + more) as i32;
                let first = if line == link.from.line.0 { link.from.column.0 } else { 0 };
                let last = if line == link.to.line.0 { link.to.column.0 } else { stand.columns - 1 };
                if row >= 0 && row < (stand.rows + more) as i32 {
                    let cell = place(&Band { row: row as usize, column: first, cells: last + 1 - first, color: Color::TRANSPARENT });
                    pen.fill(Rectangle { y: cell.y + cell.height - 2.0 * one, height: one, ..cell }, self.t.foreground);
                }
            }
        }
        let shaped = &mut *state.shaped.borrow_mut();
        shaped.frame += 1;
        for run in frame.runs.iter().filter(|run| !run.text.is_empty()) {
            let words = shaped.words(run, face);
            let at = Point::new(stand.from.x + run.column as f32 * face.cell.width, top + run.row as f32 * face.cell.height);
            pen.words(&words, at, run.ink);
        }
        if shaped.words.len() > 1500 {
            let frame = shaped.frame;
            shaped.words.retain(|_, (_, used)| *used == frame);
        }
        if let Some((band, shape)) = &frame.cursor {
            let cell = place(band);
            let thick = one.max(2.0 / dots);
            match shape {
                CursorShape::Beam => pen.fill(Rectangle { width: thick, ..cell }, band.color),
                CursorShape::Underline => pen.fill(Rectangle { y: cell.y + cell.height - thick, height: thick, ..cell }, band.color),
                _ => {
                    pen.fill(Rectangle { height: one, ..cell }, band.color);
                    pen.fill(Rectangle { y: cell.y + cell.height - one, height: one, ..cell }, band.color);
                    pen.fill(Rectangle { width: one, ..cell }, band.color);
                    pen.fill(Rectangle { x: cell.x + cell.width - one, width: one, ..cell }, band.color);
                }
            }
        }
        let held = matches!(state.held, Some(Held::Bar(_)));
        if let Some((_, thumb)) = stand.bar(bounds).filter(|_| state.over || held || stand.back > 0) {
            pen.round(thumb, BAR / 2.0, fade(self.t.foreground, if held || state.over_bar { 0.4 } else { 0.2 }));
        }
    }

    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, _renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, M>, viewport: &Rectangle) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        let Some(face) = state.face else { return };
        let inside = bounds.intersection(viewport).and_then(|seen| cursor.position_over(seen));
        match event {
            Event::Window(window::Event::RedrawRequested(now)) => self.beat(state, *now, bounds, face, cursor.position(), shell),
            Event::Window(change @ (window::Event::Focused | window::Event::Unfocused)) => {
                state.away = matches!(change, window::Event::Unfocused);
                state.keys = keyboard::Modifiers::empty();
                state.since = Instant::now();
                shell.request_redraw();
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(keys)) => {
                state.keys = *keys;
                if self.look_for_link(state, self.stand(bounds, face), inside) {
                    shell.request_redraw();
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed { key, physical_key, modifiers, text, .. }) if state.focused => {
                // The window hears its own (`hear_keys`).
                if term_keys::own(key, *modifiers).is_some() || crate::keys::everywhere(key, *modifiers, text.as_deref()).is_some() {
                    return;
                }
                let press = Press { key, physical: *physical_key, held: *modifiers, text: text.as_deref() };
                let (mode, selected) = {
                    let screen = self.terminal.screen();
                    (*screen.mode(), screen.selection.as_ref().is_some_and(|selection| !selection.is_empty()))
                };
                match term_keys::does(press, mode, selected, term_keys::HERE) {
                    Does::Send(bytes) => self.terminal.write(bytes),
                    Does::Copy { keep } => {
                        self.copy(clipboard, clipboard::Kind::Standard);
                        if !keep {
                            self.terminal.screen().selection = None;
                        }
                    }
                    Does::Paste => {
                        if let Some(words) = clipboard.read(clipboard::Kind::Standard) {
                            self.terminal.paste(&words);
                        }
                    }
                    Does::Clear => self.terminal.clear(),
                    Does::Page(up) => self.scroll(if up > 0 { Scroll::PageUp } else { Scroll::PageDown }),
                    Does::Top => self.scroll(Scroll::Top),
                    Does::Bottom => self.scroll(Scroll::Bottom),
                    Does::Nothing => {}
                }
                // The cursor stays in sight while something is typed.
                (state.since, state.now, state.offer) = (Instant::now(), Instant::now(), None);
                shell.capture_event();
                shell.request_redraw();
            }
            Event::InputMethod(event) if state.focused => {
                match event {
                    input_method::Event::Opened => state.preedit = Some(input_method::Preedit::new()),
                    input_method::Event::Closed => state.preedit = None,
                    input_method::Event::Preedit(words, range) => {
                        state.preedit = Some(input_method::Preedit { content: words.clone(), selection: range.clone(), text_size: Some(Pixels(face.letters)) });
                    }
                    input_method::Event::Commit(words) => {
                        self.terminal.write(words.clone().into_bytes());
                        shell.capture_event();
                    }
                }
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let stand = self.stand(bounds, face);
                let bar = inside.zip(stand.bar(bounds)).is_some_and(|(p, (track, _))| p.x >= track.x - 2.0);
                let over = (inside.is_some(), bar);
                if over != (state.over, state.over_bar) {
                    (state.over, state.over_bar) = over;
                    shell.request_redraw();
                }
                if self.look_for_link(state, stand, inside) {
                    shell.request_redraw();
                }
                let Some(p) = cursor.position() else { return };
                match state.held {
                    Some(Held::Cells { from, far, pulled }) => {
                        if far || from.distance(p) > SLACK {
                            state.held = Some(Held::Cells { from, far: true, pulled });
                            self.select_to(p, bounds, face);
                            shell.request_redraw();
                        }
                    }
                    Some(Held::Bar(below)) => {
                        self.drag_bar(stand, bounds, p.y - below);
                        shell.request_redraw();
                    }
                    held => {
                        let button = if let Some(Held::Told(button)) = held { Some(button) } else { None };
                        let mode = self.mode();
                        if (button.is_some() || inside.is_some() && self.told(mode, state.keys)) && state.at.replace(stand.cell_at(p)) != Some(stand.cell_at(p)) {
                            self.tell_mouse(Mouse::Move(button), stand.cell_at(p), state.keys, mode);
                        }
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                state.offer = None;
                let Some(p) = inside.filter(|_| !shell.is_event_captured()) else {
                    if state.focused {
                        state.unfocus();
                        shell.request_redraw();
                    }
                    return;
                };
                if !state.focused {
                    state.focus();
                }
                shell.publish((self.tell)(Act::Press));
                shell.capture_event();
                shell.request_redraw();
                let (stand, mode) = (self.stand(bounds, face), self.mode());
                let told = match button {
                    mouse::Button::Left => Some(0),
                    mouse::Button::Middle => Some(1),
                    mouse::Button::Right => Some(2),
                    _ => None,
                };
                if let (Some((track, thumb)), mouse::Button::Left) = (stand.bar(bounds), button)
                    && p.x >= track.x - 2.0
                {
                    // Beside the thumb it comes to the pointer first.
                    let below = if (thumb.y..thumb.y + thumb.height).contains(&p.y) { p.y - thumb.y } else { thumb.height / 2.0 };
                    self.drag_bar(stand, bounds, p.y - below);
                    state.held = Some(Held::Bar(below));
                    return;
                }
                if let Some(told) = told.filter(|_| self.told(mode, state.keys)) {
                    state.at = Some(stand.cell_at(p));
                    state.held = Some(Held::Told(told));
                    self.tell_mouse(Mouse::Down(told), stand.cell_at(p), state.keys, mode);
                    return;
                }
                match button {
                    mouse::Button::Left => {
                        let click = Click::new(p, mouse::Button::Left, state.click);
                        state.click = Some(click);
                        let kind = match click.kind() {
                            click::Kind::Single => SelectionType::Simple,
                            click::Kind::Double => SelectionType::Semantic,
                            click::Kind::Triple => SelectionType::Lines,
                        };
                        let (spot, side) = stand.spot(p);
                        let mut screen = self.terminal.screen();
                        match &mut screen.selection {
                            Some(selection) if state.keys.shift() && kind == SelectionType::Simple => selection.update(spot, side),
                            selection => *selection = Some(Selection::new(kind, spot, side)),
                        }
                        state.held = Some(Held::Cells { from: p, far: kind != SelectionType::Simple, pulled: Instant::now() });
                    }
                    mouse::Button::Right => shell.publish((self.tell)(Act::Menu(p))),
                    // Where a middle button pastes what was selected last.
                    mouse::Button::Middle if cfg!(target_os = "linux") => {
                        if let Some(words) = clipboard.read(clipboard::Kind::Primary) {
                            self.terminal.paste(&words);
                        }
                    }
                    _ => {}
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(button)) => {
                let Some(held) = state.held else { return };
                let p = cursor.position().unwrap_or(bounds.center());
                match (held, button) {
                    (Held::Told(0), mouse::Button::Left) | (Held::Told(1), mouse::Button::Middle) | (Held::Told(2), mouse::Button::Right) => {
                        let Held::Told(told) = held else { return };
                        let stand = self.stand(bounds, face);
                        self.tell_mouse(Mouse::Up(told), stand.cell_at(p), state.keys, self.mode());
                    }
                    (Held::Bar(_), mouse::Button::Left) => {}
                    (Held::Cells { far, .. }, mouse::Button::Left) => {
                        let empty = self.terminal.screen().selection.as_ref().is_none_or(Selection::is_empty);
                        if empty {
                            self.terminal.screen().selection = None;
                        }
                        state.held = None;
                        self.look_for_link(state, self.stand(bounds, face), inside);
                        if let Some(link) = state.link.take_if(|_| !far) {
                            shell.publish((self.tell)(Act::Open(link.target)));
                        } else if !empty {
                            self.copy(clipboard, clipboard::Kind::Primary);
                            let single = state.click.is_none_or(|click| click.kind() == click::Kind::Single);
                            state.offer = Some((Instant::now() + if single { Duration::ZERO } else { AGAIN }, p));
                        }
                    }
                    _ => return,
                }
                state.held = None;
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let Some(p) = inside.filter(|_| !shell.is_event_captured()) else { return };
                shell.capture_event();
                state.turned += match delta {
                    mouse::ScrollDelta::Lines { y, .. } => y * NOTCH,
                    mouse::ScrollDelta::Pixels { y, .. } => y / face.cell.height,
                };
                let rows = state.turned.trunc() as i32;
                state.turned -= rows as f32;
                if rows == 0 {
                    return;
                }
                let mode = self.mode();
                let way = u8::from(rows < 0);
                if self.told(mode, state.keys) {
                    let cell = self.stand(bounds, face).cell_at(p);
                    for _ in 0..rows.unsigned_abs() {
                        self.tell_mouse(Mouse::Wheel(way), cell, state.keys, mode);
                    }
                } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) && !state.keys.shift() {
                    // A program over the whole screen has no lines above it: it hears arrows.
                    let arrow: &[u8] = match (mode.contains(TermMode::APP_CURSOR), way) {
                        (true, 0) => b"\x1bOA",
                        (true, _) => b"\x1bOB",
                        (false, 0) => b"\x1b[A",
                        (false, _) => b"\x1b[B",
                    };
                    self.terminal.report(arrow.repeat(rows.unsigned_abs() as usize));
                } else {
                    self.scroll(Scroll::Delta(rows));
                    if matches!(state.held, Some(Held::Cells { far: true, .. })) {
                        self.select_to(p, bounds, face);
                    }
                }
                shell.request_redraw();
            }
            _ => {}
        }
    }

    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, _renderer: &iced::Renderer) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        let over = layout.bounds().intersection(viewport).is_some_and(|seen| cursor.is_over(seen));
        match state.held {
            Some(Held::Cells { .. }) => mouse::Interaction::Text,
            Some(_) => mouse::Interaction::Idle,
            None if !over => mouse::Interaction::None,
            None if state.link.is_some() => mouse::Interaction::Pointer,
            None if state.over_bar || self.told(self.mode(), state.keys) => mouse::Interaction::Idle,
            None => mouse::Interaction::Text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polaris_core::terminal::emulator::event::VoidListener;
    use polaris_core::terminal::emulator::term::Config;
    use polaris_core::terminal::emulator::vte::ansi::{Processor, StdSyncHandler};

    const CELL: Size = Size::new(7.0, 16.0);
    const BOUNDS: Rectangle = Rectangle { x: 100.0, y: 50.0, width: 90.0, height: 80.0 };

    /// A screen with this written on it.
    fn screen(columns: u16, rows: u16, text: &str) -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &terminal::Size { columns, rows, cell: (7, 16) }, VoidListener);
        Processor::<StdSyncHandler>::new().advance(&mut term, text.as_bytes());
        term
    }

    fn look(focused: bool) -> Look {
        Look { palette: palette(Tokens::dark()), selection: selection(Tokens::dark()), focused, off: false }
    }

    fn ansi(n: usize) -> Color {
        color(look(true).palette.ansi[n])
    }

    #[test]
    fn words_of_one_kind_are_drawn_together() {
        let frame = read(&screen(30, 3, "one two \x1b[31mred\x1b[1mbold\x1b[0m\r\n日本 a\r\n"), &look(true), 0);
        let runs: Vec<(usize, usize, &str)> = frame.runs.iter().map(|run| (run.row, run.column, run.text.as_str())).collect();
        // What comes from another font may be wider than its cells: nothing is hung on it.
        assert_eq!(runs, [(0, 0, "one two"), (0, 8, "red"), (0, 11, "bold"), (1, 0, "日"), (1, 2, "本"), (1, 5, "a")]);
        assert_eq!((frame.runs[1].ink, frame.runs[1].bold, frame.runs[2].bold), (ansi(1), false, true));
    }

    #[test]
    fn the_cursor_is_a_block_or_a_frame_or_away() {
        let screen = screen(10, 2, "ab\x1b[D");
        let mark = Band { row: 0, column: 1, cells: 1, color: color(look(true).palette.cursor) };
        let block = read(&screen, &look(true), 0);
        assert_eq!((&block.bands[..], block.cursor), (&[mark][..], None));
        assert_eq!(block.runs[1].ink, color(look(true).palette.background), "the letter under it");
        let elsewhere = read(&screen, &look(false), 0);
        assert_eq!((elsewhere.bands.len(), elsewhere.cursor), (0, Some((mark, CursorShape::HollowBlock))));
        let off = read(&screen, &Look { off: true, ..look(true) }, 0);
        assert_eq!((off.bands.len(), off.cursor, off.runs.len()), (0, None, 1));
    }

    #[test]
    fn cells_have_what_is_behind_and_under_them() {
        let mut screen = screen(20, 2, "\x1b[44m  x\x1b[0m\x1b[7my\x1b[0m\x1b[4:3;58;5;1mwave\x1b[0m\x1b[9mno\x1b[0m\x1b[H\x1b[?25l");
        let mut selection = Selection::new(SelectionType::Simple, index::Point::new(index::Line(0), Column(0)), Side::Left);
        selection.update(index::Point::new(index::Line(0), Column(1)), Side::Right);
        screen.selection = Some(selection);
        let frame = read(&screen, &look(true), 0);
        let band = |column, cells, color| Band { row: 0, column, cells, color };
        let ink = color(look(true).palette.foreground);
        assert_eq!(frame.bands, [band(0, 3, ansi(4)), band(3, 1, ink)]);
        assert_eq!(frame.runs[1].ink, color(look(true).palette.background), "turned around");
        assert_eq!(frame.selected, [band(0, 2, look(true).selection)]);
        assert_eq!(frame.strokes, [(band(4, 4, ansi(1)), Stroke::Wave), (band(8, 2, ink), Stroke::Through)]);
    }

    #[test]
    fn the_lines_of_boxes_meet_at_the_edges_of_their_cells() {
        let (w, h, one) = (7.0, 16.0, 1.0);
        // Where lines of each weight cross the edges: up, right, down, left.
        let mut ends: HashMap<(usize, u8), Vec<(f32, f32)>> = HashMap::new();
        for n in (0..128).filter(|n| !(0x71..=0x73).contains(n)) {
            let c = char::from_u32(0x2500 + n as u32).unwrap();
            let parts: Vec<Rectangle> = parts(c, w, h, one).into_iter().map(|(part, _)| part).collect();
            assert!(parts.iter().all(|p| p.x >= 0.0 && p.y >= 0.0 && p.x + p.width <= w && p.y + p.height <= h && p.width > 0.0 && p.height > 0.0), "{c} {parts:?}");
            let on = |side: usize, p: &Rectangle| [p.y == 0.0, p.x + p.width == w, p.y + p.height == h, p.x == 0.0][side];
            for side in 0..4 {
                let weight = BOXES[n * 4 + side] - b'0';
                let mut at: Vec<(f32, f32)> = parts.iter().filter(|p| on(side, p)).map(|p| if side % 2 == 0 { (p.x, p.width) } else { (p.y, p.height) }).collect();
                at.sort_by(|a, b| a.0.total_cmp(&b.0));
                assert_eq!(at.len(), [0, 1, 1, 2][weight as usize], "{c}, side {side}: {parts:?}");
                if weight > 0 {
                    // The same for all signs, and on the other side of the cell.
                    assert_eq!(ends.entry((side % 2, weight)).or_insert_with(|| at.clone()), &at, "{c}, side {side}");
                }
            }
        }
        let area = |c: char| parts(c, w, h, one).iter().map(|(p, strong)| p.width * p.height * strong).sum::<f32>();
        assert_eq!((area('█'), area('▀') + area('▄'), area('▚') + area('▞')), (w * h, w * h, w * h));
        assert_eq!(area('▒'), w * h / 2.0);
    }

    #[test]
    fn a_pointer_finds_its_cell() {
        let stand = Stand::new(&screen(10, 4, ""), BOUNDS, CELL);
        let cell = |x: f32, y: f32| stand.cell_at(Point::new(x, y));
        assert_eq!((cell(104.0, 54.0), cell(0.0, 0.0), cell(999.0, 999.0)), ((0, 0), (0, 0), (9, 3)));
        assert_eq!(cell(104.0 + 2.5 * 7.0, 54.0 + 1.5 * 16.0), (2, 1));
        let at = |x: f32| stand.spot(Point::new(104.0 + x * 7.0, 60.0));
        let point = |column| index::Point::new(index::Line(0), Column(column));
        assert_eq!((at(2.2), at(2.8)), ((point(2), Side::Left), (point(2), Side::Right)));
        assert!(stand.bar(BOUNDS).is_none(), "all of it is in sight");
    }

    #[test]
    fn with_lines_above_it_a_screen_stands_on_its_lower_edge() {
        let mut screen = screen(10, 4, &"x\r\n".repeat(20));
        let stand = Stand::new(&screen, BOUNDS, CELL);
        assert_eq!((stand.above, stand.back), (17, 0));
        assert_eq!(stand.from.y + 4.0 * 16.0, BOUNDS.y + BOUNDS.height - PAD);
        let (track, thumb) = stand.bar(BOUNDS).unwrap();
        assert!(thumb.height >= THUMB && (thumb.y + thumb.height - track.y - track.height).abs() < 0.01);
        screen.scroll_display(Scroll::Top);
        let stand = Stand::new(&screen, BOUNDS, CELL);
        let (track, thumb) = stand.bar(BOUNDS).unwrap();
        assert_eq!((stand.back, thumb.y), (17, track.y));
        assert_eq!(stand.spot(Point::new(0.0, 0.0)).0.line, index::Line(-17), "the first line that is kept");
        assert_eq!(stand.peek(BOUNDS), 0, "there is none over it");
    }

    #[test]
    fn a_part_of_the_row_above_is_drawn_where_there_is_room_for_it() {
        let mut screen = screen(10, 4, "a\r\nb\r\nc\r\nd\r\ne\r\nf\r\ng");
        let peek = |height: f32| {
            let bounds = Rectangle { height, ..BOUNDS };
            Stand::new(&screen, bounds, CELL).peek(bounds)
        };
        assert_eq!((peek(72.0), peek(80.0)), (0, 1));
        let rows = |screen: &Term<VoidListener>, more| -> Vec<(usize, String)> { read(screen, &look(false), more).runs.into_iter().map(|run| (run.row, run.text)).collect() };
        let kept = |words: &str| -> Vec<(usize, String)> { words.chars().map(String::from).enumerate().collect() };
        assert_eq!((rows(&screen, 0), rows(&screen, 1)), (kept("defg"), kept("cdefg")));
        screen.scroll_display(Scroll::Delta(1));
        assert_eq!((rows(&screen, 0), rows(&screen, 1)), (kept("cdef"), kept("bcdef")));
    }

    #[test]
    fn an_empty_screen_that_was_cleared_has_nothing_above_it() {
        let above = |text: &str| {
            let mut screen = screen(10, 4, text);
            let before = screen.grid().history_size();
            without_blank(&mut screen);
            (before, screen.grid().history_size())
        };
        assert_eq!((above("\x1b[2J\x1b[Hx"), above("x\r\n\r\n\r\n\r\n")), ((1, 0), (1, 1)));
    }

    #[test]
    fn a_terminal_has_the_cells_there_is_room_for() {
        let face = Face { font: Font::MONOSPACE, scale: 1.0, letters: 12.0, cell: Size::new(7.2, 16.0) };
        let fits = |w: f32, h: f32| face.fits(Size::new(w, h)).map(|size| (size.columns, size.rows));
        assert_eq!((fits(80.0, 56.0), fits(79.0, 55.0)), (Some((10, 3)), Some((9, 2))));
        assert_eq!((fits(12.0, 100.0), fits(100.0, 10.0)), (None, None), "it has the size it had");
    }

    #[test]
    fn the_keys_go_to_one_terminal_at_a_time() {
        let [mut one, mut two] = [State::new(41), State::new(42)];
        one.focus();
        assert_eq!(focused(), Some(41));
        two.focus();
        one.unfocus();
        assert_eq!(focused(), Some(42), "the other one has them already");
        drop(two);
        assert_eq!(focused(), None);
    }
}
