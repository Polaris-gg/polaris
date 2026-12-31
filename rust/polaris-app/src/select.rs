//! Selecting text in the chat with the mouse, as on a web page: drag to select, double-click a
//! word, triple-click a block, Shift+click to extend, Ctrl+C (⌘C) to copy.
//!
//! iced's texts cannot be selected. Here an [`area`] around a list follows the pointer and keeps
//! the selection as two points in the list. Every [`Rich`] text inside paints the part of itself
//! that lies between the two, and hands that part over when it is copied. A text does not have
//! to know its neighbours for that, and scrolling does not move the selection.
//!
//! The same texts mark a quote in the reply it was taken from ([`go_to`], [`hold`]): the area
//! asks a reply's texts for their words, finds the quote in them and has the list go there.
//!
//! A text may have [`Chip`]s among its words, which are pressed and have a tip.
//!
//! [`Rich`] is adapted from `iced_widget` 0.14.2, `src/text/rich.rs` (MIT, Copyright 2019 Héctor
//! Ramón, Iced contributors; the license is in `assets/iced-NOTICE.md`).

use iced::advanced::graphics::text::Paragraph;
use iced::advanced::layout::{self, Layout};
use iced::advanced::mouse::click::{self, Click};
use iced::advanced::text::{self, LineHeight, Paragraph as _, Renderer as _, Shaping, Span, Wrapping};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, clipboard, overlay, renderer};
use iced::{Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Size, Vector, keyboard, mouse, window};
use crate::anim::{self, Track};
use crate::chips::{Chip, Press, REST, Tip};
use std::cell::RefCell;
use std::time::{Duration, Instant};

mod area;
mod seek;

pub use area::*;
pub use seek::*;

// ------------------------------------------------------------------ the selection

/// What a click selects by: a drag by letters, a double click by words, a triple click by blocks.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Grain {
    #[default]
    Letter,
    Word,
    Block,
}

/// How a text's part joins what was gathered before it when the selection is copied.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sep {
    /// A block of its own, after an empty line.
    Block,
    /// The next line.
    Line,
    /// The next cell of a table's row.
    Cell,
}

#[derive(Default)]
struct Selection {
    /// The list the selection is in.
    key: u64,
    /// Where it was started and where it ends now, in the list's own coordinates.
    ends: Option<(Point, Point)>,
    grain: Grain,
    dragging: bool,
    /// The texts are asked for their parts.
    gathering: bool,
    pieces: Vec<Piece>,
}

/// One text's part of the selection.
#[derive(Clone, Debug, PartialEq)]
struct Piece {
    sep: Sep,
    text: String,
    /// What the text belongs to (a message), if it says.
    source: Option<u64>,
}

/// What was selected when a drag ended.
#[derive(Clone, Debug, PartialEq)]
pub struct Selected {
    pub text: String,
    /// Where the pointer let go, in the window.
    pub at: Point,
    /// What all of it belongs to, when every part names the same thing.
    pub source: Option<u64>,
}

thread_local! {
    // The interface runs on one thread, and at most one list holds a selection.
    static SEL: RefCell<Selection> = RefCell::new(Selection::default());
    /// The list whose texts are at work: two can stand side by side, and only the one that was
    /// pressed holds the selection.
    static HERE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The two ends of the selection in the list `key`, if it holds one.
fn ends_in(key: u64) -> Option<(Point, Point, Grain)> {
    SEL.with(|s| {
        let s = s.borrow();
        s.ends.filter(|_| s.key == key).map(|(a, b)| (a, b, s.grain))
    })
}

/// Forgets the selection (the list changed under it).
pub fn clear() {
    SEL.with(|s| {
        let mut s = s.borrow_mut();
        s.ends = None;
        s.dragging = false;
    });
}

// ------------------------------------------------------------------ a quote in its reply

thread_local! {
    static SPOT: RefCell<Option<Spot>> = const { RefCell::new(None) };
}

// ------------------------------------------------------------------ where a point falls

/// Where a point lies for a text: before all of it, after all of it, or at a place in it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    Before,
    After,
    At(Point),
}

/// Lines decide: a point above the text is before it, one below is after it. A text with
/// neighbours at its sides (`beside`: a table's cell) also has the point before it when the
/// point is to its left, and after it when to its right, which is the order the cells read in.
/// Any other text takes a point beside one of its lines as the nearest end of that line, so a
/// drag may end in the margin.
fn side(p: Point, bounds: Rectangle, beside: bool) -> Side {
    if p.y < bounds.y {
        Side::Before
    } else if p.y >= bounds.y + bounds.height {
        Side::After
    } else if beside && p.x < bounds.x {
        Side::Before
    } else if beside && p.x > bounds.x + bounds.width {
        Side::After
    } else {
        Side::At(Point::new(p.x - bounds.x, p.y - bounds.y))
    }
}

/// A place between two letters: its byte in the text, and whether the pointer was on the letter
/// before it (its right half) rather than on the one after.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Caret {
    at: usize,
    back: bool,
}

/// Where each of the buffer's lines starts in `whole`, the text they were split from.
pub(crate) fn line_starts(buffer: &cosmic_text::Buffer, whole: &str) -> Vec<usize> {
    let mut starts = Vec::with_capacity(buffer.lines.len());
    let mut at = 0;
    for line in &buffer.lines {
        starts.push(at.min(whole.len()));
        at += line.text().len();
        // The line's ending is not part of it: one character, or a carriage return and a feed.
        let rest = whole.get(at..).unwrap_or("");
        at += if rest.starts_with("\r\n") { 2 } else { rest.chars().next().map_or(0, char::len_utf8) };
    }
    if starts.is_empty() {
        starts.push(0);
    }
    starts
}

fn caret(buffer: &cosmic_text::Buffer, starts: &[usize], len: usize, side: Side) -> Caret {
    match side {
        Side::Before => Caret { at: 0, back: false },
        Side::After => Caret { at: len, back: true },
        Side::At(p) => match buffer.hit(p.x, p.y) {
            Some(c) => Caret { at: (starts.get(c.line).copied().unwrap_or(len) + c.index).min(len), back: c.affinity == cosmic_text::Affinity::Before },
            None => Caret { at: len, back: true },
        },
    }
}

/// The buffer's own name for byte `at` of the whole text.
pub(crate) fn cursor(starts: &[usize], at: usize) -> cosmic_text::Cursor {
    let line = starts.partition_point(|s| *s <= at).saturating_sub(1);
    cosmic_text::Cursor::new(line, at - starts.get(line).copied().unwrap_or(0))
}

// ------------------------------------------------------------------ words

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Word,
    Blank,
    Mark,
}

fn class(c: char) -> Class {
    if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else if c.is_whitespace() {
        Class::Blank
    } else {
        Class::Mark
    }
}

/// `at` moved back to the start of a character.
fn floor(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// What a double click on the character at byte `at` takes: the word it is in, the blanks
/// between two words, or that one mark.
pub(crate) fn word(text: &str, at: usize) -> (usize, usize) {
    let at = floor(text, at);
    let Some(c) = text[at..].chars().next() else { return (at, at) };
    let kind = class(c);
    if kind == Class::Mark {
        return (at, at + c.len_utf8());
    }
    let start = text[..at].char_indices().rev().take_while(|(_, c)| class(*c) == kind).last().map_or(at, |(i, _)| i);
    let end = text[at..].char_indices().find(|(_, c)| class(*c) != kind).map_or(text.len(), |(i, _)| at + i);
    (start, end)
}

/// The part of `text` between two carets, by `grain`. `inside`: one of the two points is on
/// this text itself, not only level with it.
fn range(text: &str, a: Caret, b: Caret, grain: Grain, inside: bool) -> Option<(usize, usize)> {
    let (low, high) = if a.at <= b.at { (a, b) } else { (b, a) };
    let (mut start, mut end) = (floor(text, low.at), floor(text, high.at));
    match grain {
        Grain::Letter => {}
        Grain::Block if inside => (start, end) = (0, text.len()),
        Grain::Block => {}
        Grain::Word if start == end => {
            if !inside {
                return None;
            }
            // The word under the pointer: the letter it was on, which lies before the caret
            // when its right half was hit.
            let on = if low.back { text[..start].char_indices().next_back().map_or(start, |(i, _)| i) } else { start };
            (start, end) = word(text, on);
        }
        Grain::Word => {
            start = word(text, start).0;
            // An end inside a word takes the rest of the word; one between two words stays.
            let (from, to) = word(text, end);
            if from != end {
                end = to;
            }
        }
    }
    (start < end).then_some((start, end))
}

/// The selected part as it is copied: the no-break spaces that pad inline code are ours.
fn cut(text: &str, start: usize, end: usize) -> String {
    text.get(start..end).unwrap_or("").replace('\u{a0}', "")
}

fn join(pieces: &[Piece]) -> String {
    let mut out = String::new();
    for (k, piece) in pieces.iter().enumerate() {
        if k > 0 {
            out.push_str(match piece.sep {
                Sep::Block => "\n\n",
                Sep::Line => "\n",
                Sep::Cell => "\t",
            });
        }
        out.push_str(&piece.text);
    }
    out
}

/// What all the pieces belong to, if that is one thing.
fn one_source(pieces: &[Piece]) -> Option<u64> {
    let first = pieces.first()?.source?;
    pieces.iter().all(|p| p.source == Some(first)).then_some(first)
}

/// The rectangles that cover bytes `start..end` of a laid out text, one for each of its lines.
pub(crate) fn marks(buffer: &cosmic_text::Buffer, starts: &[usize], start: usize, end: usize) -> Vec<Rectangle> {
    let (from, to) = (cursor(starts, start), cursor(starts, end));
    buffer
        .layout_runs()
        .filter_map(|run| {
            let (x, width) = run.highlight(from, to)?;
            (width > 0.5).then(|| Rectangle::new(Point::new(x, run.line_top), Size::new(width, run.line_height)))
        })
        .collect()
}

// ------------------------------------------------------------------ the text

/// Rich text that takes part in the selection of the [`area`] around it.
pub struct Rich<'a, Link, Message>
where
    Link: Clone + 'static,
{
    spans: Box<dyn AsRef<[Span<'a, Link, Font>]> + 'a>,
    size: Option<Pixels>,
    line_height: LineHeight,
    width: Length,
    font: Option<Font>,
    wrapping: Wrapping,
    color: Option<Color>,
    /// The fill behind selected text.
    mark: Color,
    sep: Sep,
    beside: bool,
    source: Option<u64>,
    /// The span under the pointer that can be pressed.
    hovered_link: Option<usize>,
    on_link_click: Option<Box<dyn Fn(Link) -> Message + 'a>>,
    chips: Vec<Chip<'a, Message>>,
}

/// Selectable rich text; `mark` is the fill behind what is selected.
pub fn rich<'a, Link: Clone + 'static, Message>(spans: impl AsRef<[Span<'a, Link, Font>]> + 'a, mark: Color) -> Rich<'a, Link, Message> {
    Rich {
        spans: Box::new(spans),
        size: None,
        line_height: LineHeight::default(),
        width: Length::Shrink,
        font: None,
        wrapping: Wrapping::default(),
        color: None,
        mark,
        sep: Sep::Block,
        beside: false,
        source: None,
        hovered_link: None,
        on_link_click: None,
        chips: Vec::new(),
    }
}

/// Selectable text in one style.
pub fn plain<'a, Message>(content: impl Into<std::borrow::Cow<'a, str>>, mark: Color) -> Rich<'a, std::convert::Infallible, Message> {
    rich(vec![Span::new(content.into())], mark)
}

impl<'a, Link: Clone + 'static, Message> Rich<'a, Link, Message> {
    pub fn size(mut self, size: impl Into<Pixels>) -> Self {
        self.size = Some(size.into());
        self
    }

    pub fn line_height(mut self, line_height: impl Into<LineHeight>) -> Self {
        self.line_height = line_height.into();
        self
    }

    pub fn font(mut self, font: impl Into<Font>) -> Self {
        self.font = Some(font.into());
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    pub fn wrapping(mut self, wrapping: Wrapping) -> Self {
        self.wrapping = wrapping;
        self
    }

    pub fn color(mut self, color: impl Into<Color>) -> Self {
        self.color = Some(color.into());
        self
    }

    /// How the text joins what is copied before it.
    pub fn sep(mut self, sep: Sep) -> Self {
        self.sep = sep;
        self
    }

    /// The text is a cell with others at its sides: see [`side`].
    pub fn beside(mut self, beside: bool) -> Self {
        self.beside = beside;
        self
    }

    /// What the text belongs to, told to the app with a selection ([`Selected::source`]).
    pub fn source(mut self, source: Option<u64>) -> Self {
        self.source = source;
        self
    }

    pub fn on_link_click(mut self, on_link_click: impl Fn(Link) -> Message + 'a) -> Self {
        self.on_link_click = Some(Box::new(on_link_click));
        self
    }

    /// Some of the spans are chips.
    pub fn chips(mut self, chips: Vec<Chip<'a, Message>>) -> Self {
        self.chips = chips;
        self
    }

    /// Which chip a span is part of.
    fn chip(&self, span: usize) -> Option<usize> {
        self.chips.iter().position(|chip| chip.spans.contains(&span))
    }

    /// The link or the chip at a place in this text: its span, and of a chip the first one.
    fn pressable(&self, state: &State<Link>, at: Point) -> Option<usize> {
        let span = state.paragraph.hit_span(at)?;
        let chip = self.chip(span);
        let is_link = || self.on_link_click.is_some() && self.spans.as_ref().as_ref().get(span).is_some_and(|span| span.link.is_some());
        // Beside the end of a line, that line's last span is the one that is hit.
        let hit = (chip.is_some() || is_link()) && state.paragraph.span_bounds(span).iter().any(|piece| piece.contains(at));
        hit.then(|| chip.map_or(span, |chip| self.chips[chip].spans.start))
    }

    /// The spans with a line of dots under them: a link's words, under the pointer.
    fn dotted(&self) -> std::ops::Range<usize> {
        match self.hovered_link.map(|span| (span, self.chip(span))) {
            None => 0..0,
            Some((span, None)) => span..span + 1,
            Some((_, Some(chip))) => {
                let chip = &self.chips[chip];
                if chip.faces.is_some() { 0..0 } else { chip.spans.start + 1..chip.spans.end }
            }
        }
    }

    /// The bytes from `start` to `end` as they are copied: a chip of which some letters are
    /// selected is what it stands for, and the room for a link's picture is nothing.
    fn copied(&self, state: &State<Link>, start: usize, end: usize) -> String {
        if self.chips.is_empty() {
            return cut(&state.text, start, end);
        }
        let mut out = String::new();
        let mut at = 0;
        for (k, span) in state.spans.iter().enumerate() {
            let (from, to) = (start.max(at), end.min(at + span.text.len()));
            at += span.text.len();
            let chip = self.chip(k).map(|chip| &self.chips[chip]);
            match chip {
                _ if from >= to => {}
                Some(Chip { copy: Some(copy), .. }) => {
                    if state.text.get(from..to).is_some_and(|words| words.contains(char::is_alphanumeric)) {
                        out.push_str(copy);
                    }
                }
                Some(chip) if chip.spans.start == k => {}
                _ => out.push_str(&cut(&state.text, from, to)),
            }
        }
        out
    }

    /// The bytes of this text that a quote covers, for the place it is laid out at, and how
    /// strongly they are marked.
    fn quoted(&self, bounds: Rectangle) -> Option<(usize, usize, f32)> {
        SPOT.with(|s| {
            let s = s.borrow();
            let spot = s.as_ref().filter(|s| self.source == Some(s.source))?;
            let (_, start, end) = *spot.found.iter().find(|(at, ..)| at.position() == bounds.position())?;
            let level = match spot.stage {
                Stage::Going(..) => 0.0,
                Stage::There(since) => strength(since.elapsed().as_secs_f32(), spot.still).unwrap_or(0.0),
                Stage::Held => PEAK,
            };
            Some((start, end, level))
        })
    }

    /// The bytes of this text that are selected, for the place it is laid out at.
    fn selected(&self, state: &State<Link>, bounds: Rectangle) -> Option<(usize, usize)> {
        let (a, b, grain) = ends_in(HERE.get())?;
        let (a_side, b_side) = (side(a, bounds, self.beside), side(b, bounds, self.beside));
        if matches!((a_side, b_side), (Side::Before, Side::Before) | (Side::After, Side::After)) {
            return None;
        }
        let buffer = state.paragraph.buffer();
        let len = state.text.len();
        let on = |p: Point, side: Side| matches!(side, Side::At(_)) && p.x >= bounds.x && p.x <= bounds.x + bounds.width;
        range(&state.text, caret(buffer, &state.starts, len, a_side), caret(buffer, &state.starts, len, b_side), grain, on(a, a_side) || on(b, b_side))
    }
}

/// `content` as the paragraph is shaped: from the top left, in the width there is.
fn shaped<C>(content: C, bounds: Size, size: Pixels, line_height: LineHeight, font: Font, wrapping: Wrapping) -> text::Text<C, Font> {
    text::Text { content, bounds, size, line_height, font, align_x: text::Alignment::Default, align_y: iced::alignment::Vertical::Top, shaping: Shaping::Advanced, wrapping }
}

struct State<Link> {
    spans: Vec<Span<'static, Link, Font>>,
    span_pressed: Option<usize>,
    paragraph: Paragraph,
    /// All of the spans' text, and where each of the paragraph's lines starts in it.
    text: String,
    starts: Vec<usize>,
    hover: Hover,
    modifiers: keyboard::Modifiers,
}

/// The pointer and the text's chips.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Hover {
    /// On none.
    #[default]
    Away,
    /// On this one since then.
    Rests(usize, Instant),
    /// The tip of this one is shown.
    Tells(usize),
    /// This one was pressed, so its tip stays away until the pointer comes back to it.
    Done(usize),
}

impl Hover {
    /// The pointer is on this chip now.
    fn on(self, chip: Option<usize>, now: Instant) -> Hover {
        match (self, chip) {
            (_, None) => Hover::Away,
            (Hover::Rests(k, since), Some(chip)) if k == chip => if now.saturating_duration_since(since) < REST { self } else { Hover::Tells(k) },
            (Hover::Tells(k) | Hover::Done(k), Some(chip)) if k == chip => self,
            (_, Some(chip)) => Hover::Rests(chip, now),
        }
    }

    /// The chip whose tip is shown.
    fn tip(self) -> Option<usize> {
        if let Hover::Tells(chip) = self { Some(chip) } else { None }
    }
}

impl<Link, Message> Widget<Message, iced::Theme, iced::Renderer> for Rich<'_, Link, Message>
where
    Link: Clone + 'static,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State<Link>>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::<Link> { spans: Vec::new(), span_pressed: None, paragraph: Paragraph::default(), text: String::new(), starts: vec![0], hover: Hover::default(), modifiers: Default::default() })
    }

    fn children(&self) -> Vec<Tree> {
        self.chips.iter().map(|chip| Tree::new(&chip.tip)).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children_custom(&self.chips, |tree, chip| tree.diff(&chip.tip), |chip| Tree::new(&chip.tip));
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let state = tree.state.downcast_mut::<State<Link>>();
        let spans = self.spans.as_ref().as_ref();
        let size = self.size.unwrap_or_else(|| renderer.default_size());
        let font = self.font.unwrap_or_else(|| renderer.default_font());
        let (line_height, wrapping) = (self.line_height, self.wrapping);
        layout::sized(limits, self.width, Length::Shrink, |limits| {
            let bounds = limits.max();
            let fresh = state.spans != spans;
            if fresh {
                state.paragraph = Paragraph::with_spans(shaped(spans, bounds, size, line_height, font, wrapping));
                state.spans = spans.iter().cloned().map(Span::to_static).collect();
                state.text = spans.iter().map(|s| s.text.as_ref()).collect();
            } else {
                match state.paragraph.compare(shaped((), bounds, size, line_height, font, wrapping)) {
                    text::Difference::None => {}
                    text::Difference::Bounds => state.paragraph.resize(bounds),
                    text::Difference::Shape => state.paragraph = Paragraph::with_spans(shaped(spans, bounds, size, line_height, font, wrapping)),
                }
            }
            if fresh || state.starts.len() != state.paragraph.buffer().lines.len() {
                state.starts = line_starts(state.paragraph.buffer(), &state.text);
            }
            state.paragraph.min_bounds()
        })
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, _renderer: &iced::Renderer, operation: &mut dyn Operation) {
        operation.text(None, layout.bounds(), &tree.state.downcast_ref::<State<Link>>().text);
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, _theme: &iced::Theme, defaults: &renderer::Style, layout: Layout<'_>, _cursor: mouse::Cursor, viewport: &Rectangle) {
        let bounds = layout.bounds();
        if !bounds.intersects(viewport) {
            return;
        }
        let state = tree.state.downcast_ref::<State<Link>>();
        let translation = bounds.position() - Point::ORIGIN;

        for chip in &self.chips {
            let pieces: Vec<Rectangle> = state.paragraph.span_bounds(chip.spans.start).into_iter().map(|piece| piece + translation).collect();
            chip.paint(renderer, &pieces, self.hovered_link == Some(chip.spans.start), viewport);
        }
        let dotted = self.dotted();
        let mut dots_from = None;
        for (index, span) in self.spans.as_ref().as_ref().iter().enumerate() {
            let is_hovered_link = dotted.contains(&index);
            if span.highlight.is_none() && !span.underline && !span.strikethrough && !is_hovered_link {
                continue;
            }
            let regions = state.paragraph.span_bounds(index);
            if let Some(highlight) = span.highlight {
                for region in &regions {
                    let region = Rectangle::new(region.position() - Vector::new(span.padding.left, span.padding.top), region.size() + Size::new(span.padding.x(), span.padding.y()));
                    renderer.fill_quad(renderer::Quad { bounds: region + translation, border: highlight.border, ..Default::default() }, highlight.background);
                }
            }
            if span.underline || span.strikethrough || is_hovered_link {
                let size = span.size.or(self.size).unwrap_or(renderer.default_size());
                let line_height = span.line_height.unwrap_or(self.line_height).to_absolute(size);
                let color = span.color.or(self.color).unwrap_or(defaults.text_color);
                let baseline = translation + Vector::new(0.0, size.0 + (line_height.0 - size.0) / 2.0);
                if is_hovered_link {
                    for region in regions.iter().map(|region| *region + translation) {
                        crate::chips::dotted(renderer, region, *dots_from.get_or_insert(region.x), size.0, color);
                    }
                }
                if span.underline {
                    for region in &regions {
                        renderer.fill_quad(
                            renderer::Quad { bounds: Rectangle::new(region.position() + baseline - Vector::new(0.0, size.0 * 0.08), Size::new(region.width, 1.0)), ..Default::default() },
                            color,
                        );
                    }
                }
                if span.strikethrough {
                    for region in &regions {
                        renderer.fill_quad(
                            renderer::Quad { bounds: Rectangle::new(region.position() + baseline - Vector::new(0.0, size.0 / 2.0), Size::new(region.width, 1.0)), ..Default::default() },
                            color,
                        );
                    }
                }
            }
        }

        // A quote's mark, then the selection: over the chips of inline code, under the letters.
        if let Some((start, end, level)) = self.quoted(bounds).filter(|q| q.2 > 0.0 && q.1 <= state.text.len()) {
            for mark in marks(state.paragraph.buffer(), &state.starts, start, end) {
                renderer.fill_quad(renderer::Quad { bounds: mark + translation, ..Default::default() }, Color { a: level, ..self.mark });
            }
        }
        if let Some((start, end)) = self.selected(state, bounds) {
            for mark in marks(state.paragraph.buffer(), &state.starts, start, end) {
                renderer.fill_quad(renderer::Quad { bounds: mark + translation, ..Default::default() }, self.mark);
            }
        }

        iced::advanced::widget::text::draw(renderer, defaults, bounds, &state.paragraph, iced::widget::text::Style { color: self.color }, viewport);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        // Asked for its words, to find a quote in them: with where its part of the quote begins.
        if self.source.is_some() && SPOT.with(|s| s.borrow().as_ref().is_some_and(|s| s.asking && self.source == Some(s.source))) {
            let state = tree.state.downcast_ref::<State<Link>>();
            let bounds = layout.bounds();
            let top = self.quoted(bounds).filter(|q| q.1 <= state.text.len()).and_then(|(start, end, _)| marks(state.paragraph.buffer(), &state.starts, start, end).first().map(|m| bounds.y + m.y));
            let chips = self.chips.iter().filter_map(|chip| Some((chip.copy.clone()?, state.spans.get(chip.spans.start)?.text.to_string()))).collect();
            let heard = Heard { bounds, text: state.text.clone(), chips, top };
            SPOT.with(|s| {
                if let Some(spot) = s.borrow_mut().as_mut() {
                    spot.heard.push(heard);
                }
            });
        }
        // Asked for the selected part: hand it over, in the order the texts are drawn in.
        if SEL.with(|s| s.borrow().gathering) {
            let state = tree.state.downcast_ref::<State<Link>>();
            if let Some((start, end)) = self.selected(state, layout.bounds()) {
                let piece = Piece { sep: self.sep, text: self.copied(state, start, end), source: self.source };
                SEL.with(|s| s.borrow_mut().pieces.push(piece));
            }
        }

        if self.on_link_click.is_none() && self.chips.is_empty() {
            return;
        }
        let state = tree.state.downcast_mut::<State<Link>>();
        let was_hovered = self.hovered_link;
        self.hovered_link = cursor.position_in(layout.bounds()).and_then(|at| self.pressable(state, at));
        if was_hovered != self.hovered_link {
            shell.request_redraw();
        }
        let chip = self.hovered_link.and_then(|span| self.chip(span));
        let hover = match event {
            Event::Mouse(mouse::Event::ButtonPressed(_)) => chip.map_or(Hover::Away, Hover::Done),
            Event::Mouse(_) | Event::Window(window::Event::RedrawRequested(_)) => state.hover.on(chip, Instant::now()),
            _ => state.hover,
        };
        if hover.tip() != state.hover.tip() {
            shell.invalidate_layout();
            shell.request_redraw();
        }
        if let Hover::Rests(_, since) = hover {
            shell.request_redraw_at(since + REST);
        }
        state.hover = hover;
        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => state.modifiers = *modifiers,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if self.hovered_link.is_some() {
                    state.span_pressed = self.hovered_link;
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                if let Some(chip) = chip {
                    shell.publish((self.chips[chip].on_press)(Press::Right));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some(span) = state.span_pressed.take().filter(|span| Some(*span) == self.hovered_link) {
                    if let Some(chip) = chip {
                        shell.publish((self.chips[chip].on_press)(if state.modifiers.command() { Press::Command } else { Press::Click }));
                    } else if let Some(on_link_clicked) = &self.on_link_click
                        && let Some(link) = self.spans.as_ref().as_ref().get(span).and_then(|span| span.link.clone())
                    {
                        shell.publish(on_link_clicked(link));
                    }
                }
            }
            _ => {}
        }
    }

    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, _renderer: &iced::Renderer, _viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
        let state = tree.state.downcast_ref::<State<Link>>();
        let told = state.hover.tip()?;
        let chip = self.chips.get_mut(told)?;
        let pieces = chip.spans.clone().flat_map(|span| state.paragraph.span_bounds(span)).map(|piece| chip.pill(piece));
        let whole = pieces.reduce(|all, piece| all.union(&piece))? + (layout.position() - Point::ORIGIN) + translation;
        Some(overlay::Element::new(Box::new(Tip { content: &mut chip.tip, tree: tree.children.get_mut(told)?, chip: whole })))
    }

    fn mouse_interaction(&self, _tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, _viewport: &Rectangle, _renderer: &iced::Renderer) -> mouse::Interaction {
        if self.hovered_link.is_some() {
            mouse::Interaction::Pointer
        } else if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::None
        }
    }
}

impl<'a, Link, Message> From<Rich<'a, Link, Message>> for Element<'a, Message>
where
    Message: 'a,
    Link: Clone + 'static,
{
    fn from(text: Rich<'a, Link, Message>) -> Self {
        Element::new(text)
    }
}

// ------------------------------------------------------------------ the area

impl<'a, Message: 'a> From<Area<'a, Message>> for Element<'a, Message> {
    fn from(area: Area<'a, Message>) -> Self {
        Element::new(area)
    }
}

#[cfg(test)]
mod tests;
