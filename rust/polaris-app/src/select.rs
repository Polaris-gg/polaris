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

/// How long the list may take to show a reply before the way to its quote is given up.
const PATIENCE: Duration = Duration::from_millis(1500);
/// The mark on a quote that was gone to (`AssistantCitationSource.tsx`): two pulses of this many
/// seconds, the second of which stays at its height, then it fades.
const PULSE: f32 = 0.65;
const HOLD: f32 = 1.575;
const FADE: f32 = 0.45;
const PEAK: f32 = 0.45;
/// A quote gone to stands this far below the list's top, or a third of the way down in a low one.
const BELOW_TOP: f32 = 120.0;

/// What the mark on a quote is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    /// On the way there since then, and whether the list was told where to.
    Going(Instant, bool),
    /// In sight since then: it pulses, and goes by itself.
    There(Instant),
    /// It stays until [`unmark`].
    Held,
}

/// A quote that is marked in the reply it was taken from.
struct Spot {
    key: u64,
    /// The reply ([`Rich::source`]).
    source: u64,
    quote: String,
    stage: Stage,
    /// Motion is not wanted: no pulses.
    still: bool,
    /// The reply's texts are asked for their words and places.
    asking: bool,
    heard: Vec<Heard>,
    /// The marked bytes of the text at each place in the list.
    found: Vec<(Rectangle, usize, usize)>,
}

struct Heard {
    bounds: Rectangle,
    text: String,
    /// What is copied for each of its chips, and what is seen of it.
    chips: Vec<(String, String)>,
    /// Where its marked words begin, if it has any.
    top: Option<f32>,
}

thread_local! {
    static SPOT: RefCell<Option<Spot>> = const { RefCell::new(None) };
}

fn spot(key: u64, source: u64, quote: &str, stage: Stage, still: bool) {
    let new = Spot { key, source, quote: quote.to_owned(), stage, still, asking: false, heard: vec![], found: vec![] };
    SPOT.with(|s| *s.borrow_mut() = Some(new));
}

/// Brings the quote in the reply `source` of the list `key` in sight and marks it for a moment.
pub fn go_to(key: u64, source: u64, quote: &str, still: bool) {
    spot(key, source, quote, Stage::Going(Instant::now(), false), still);
}

/// Marks a quote where it stands, until [`unmark`].
pub fn hold(key: u64, source: u64, quote: &str) {
    spot(key, source, quote, Stage::Held, true);
}

pub fn unmark() {
    SPOT.with(|s| *s.borrow_mut() = None);
}

/// These lists are on screen now: a mark or a selection in another one goes. The way to a quote in
/// one of these goes on.
pub fn shown(keys: &[u64]) {
    SPOT.with(|s| drop(s.borrow_mut().take_if(|spot| !keys.contains(&spot.key))));
    if SEL.with(|s| !keys.contains(&s.borrow().key)) {
        clear();
    }
}

/// How strong the mark on a quote is after `secs`; `None` once it is over.
fn strength(secs: f32, still: bool) -> Option<f32> {
    let all = 1.5 * PULSE + HOLD + FADE;
    if secs >= all {
        return None;
    }
    // The whole of it runs on one curve, the pulses too.
    let at = crate::anim::ease_in_out_css(secs / all) * all;
    let pulse = |s: f32| if still { PEAK } else { PEAK * (1.0 - (s / PULSE * 2.0 - 1.0).abs()) };
    Some(match at {
        s if s < 1.5 * PULSE => pulse(s % PULSE),
        s if s < all - FADE => PEAK,
        s => PEAK * (all - s) / FADE,
    })
}

/// The bytes that a quote covers in each of a reply's texts, which come in the order they are
/// read in. A selection has their letters exactly; a quote of the reply's Markdown only what is
/// seen of it ([`polaris_core::context::bare`]).
fn covered(texts: &[&str], quote: &str) -> Vec<Option<(usize, usize)>> {
    // The room for a link's picture ends in a character that nobody sees.
    let seen = |c: char| !c.is_whitespace() && c != crate::named::JOIN;
    let exact: String = quote.chars().filter(|c| seen(*c)).collect();
    let ends = find(texts, &exact, seen).or_else(|| find(texts, &polaris_core::context::bare(quote), char::is_alphanumeric));
    let Some(((first, from), (last, to))) = ends else { return vec![None; texts.len()] };
    // With a chip's letters goes the room around them.
    let edge = ['\u{a0}', crate::named::JOIN];
    let from = texts[first][..from].trim_end_matches(edge).len();
    let to = texts[last].len() - texts[last][to..].trim_start_matches(edge).len();
    let part = |k: usize, text: &str| ((first..=last).contains(&k)).then_some((if k == first { from } else { 0 }, if k == last { to } else { text.len() })).filter(|(a, b)| a < b);
    texts.iter().enumerate().map(|(k, text)| part(k, text)).collect()
}

/// Where `needle` begins and ends in the texts when only the characters that `counts` counts are
/// compared: the text and the byte in it. Whole words go before a part of a longer one.
fn find(texts: &[&str], needle: &str, counts: fn(char) -> bool) -> Option<((usize, usize), (usize, usize))> {
    if needle.is_empty() {
        return None;
    }
    let mut hay = String::new();
    // For each character that counts: where it is in `hay`, its text, and its bytes there.
    let mut at: Vec<(usize, usize, usize, usize)> = vec![];
    for (k, text) in texts.iter().enumerate() {
        for (i, c) in text.char_indices().filter(|(_, c)| counts(*c)) {
            at.push((hay.len(), k, i, i + c.len_utf8()));
            hay.push(c);
        }
    }
    let place = |start: usize| {
        let first = at.partition_point(|(h, ..)| *h < start);
        let last = at.partition_point(|(h, ..)| *h < start + needle.len()) - 1;
        ((at[first].1, at[first].2), (at[last].1, at[last].3))
    };
    let letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let whole = |&((k, from), (l, to)): &((usize, usize), (usize, usize))| {
        let (before, after) = (texts[k][..from].chars().next_back(), texts[l][to..].chars().next());
        !(letter(before) && letter(needle.chars().next()) || letter(after) && letter(needle.chars().next_back()))
    };
    let mut all = hay.match_indices(needle).map(|(start, _)| place(start));
    let one = all.next()?;
    Some(if whole(&one) { one } else { all.find(whole).unwrap_or(one) })
}

/// A quote as its reply shows it: what is copied for a chip is not what is seen of it.
fn as_shown<'a>(quote: &str, chips: impl Iterator<Item = &'a (String, String)>) -> String {
    let mut chips: Vec<_> = chips.collect();
    // The longest first, as one may be the beginning of another.
    chips.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.cmp(b)));
    chips.dedup();
    chips.into_iter().fold(quote.to_owned(), |quote, (copy, seen)| quote.replace(copy, seen))
}

impl Spot {
    /// The reply's texts have answered: finds the quote in them and brings it in sight. `false`
    /// once the mark is over. The list has to be drawn again unless the mark is held and stands
    /// where it did.
    fn step(&mut self, track: Track, go: impl FnOnce(f32)) -> (bool, bool) {
        self.asking = false;
        let heard = std::mem::take(&mut self.heard);
        let texts: Vec<&str> = heard.iter().map(|h| h.text.as_str()).collect();
        let quote = as_shown(&self.quote, heard.iter().flat_map(|h| &h.chips));
        let found: Vec<_> = covered(&texts, &quote).into_iter().zip(&heard).filter_map(|(part, h)| part.map(|(a, b)| (h.bounds, a, b))).collect();
        let moved = found != self.found;
        self.found = found;
        match self.stage {
            Stage::Held => (true, moved),
            Stage::There(since) => (strength(since.elapsed().as_secs_f32(), self.still).is_some(), true),
            Stage::Going(since, told) => {
                // Its first line; or where the reply begins, when none of it is found there.
                let top = match self.found.is_empty() {
                    true => heard.first().map(|h| h.bounds.y),
                    false => heard.iter().filter_map(|h| h.top).reduce(f32::min).filter(|_| !moved),
                };
                match top {
                    Some(top) if !told && track.key == self.key => {
                        go(top - track.top - BELOW_TOP.min(track.view / 3.0));
                        // However long it took to show the list, it has its time to get there.
                        self.stage = Stage::Going(Instant::now(), true);
                        return (true, true);
                    }
                    Some(_) if told && (track.offset - track.to).abs() < 1.0 => {
                        self.stage = Stage::There(Instant::now());
                        return (!self.found.is_empty(), true);
                    }
                    _ => {}
                }
                // A long thread may take its time to be drawn first: found is soon gone to.
                let patience = if told || self.found.is_empty() { PATIENCE } else { 4 * PATIENCE };
                (since.elapsed() < patience, true)
            }
        }
    }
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
fn line_starts(buffer: &cosmic_text::Buffer, whole: &str) -> Vec<usize> {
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
fn cursor(starts: &[usize], at: usize) -> cosmic_text::Cursor {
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
fn marks(buffer: &cosmic_text::Buffer, starts: &[usize], start: usize, end: usize) -> Vec<Rectangle> {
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

/// The part of a scrolled list in which text can be selected. It has to be what the list
/// scrolls, so that the pointer it is given is a place in the list.
pub struct Area<'a, Message> {
    content: Element<'a, Message>,
    /// Another key (another thread) starts without a selection.
    key: u64,
    on_select: Option<Box<dyn Fn(Option<Selected>) -> Message + 'a>>,
}

pub fn area<'a, Message: 'a>(key: u64, content: impl Into<Element<'a, Message>>) -> Area<'a, Message> {
    Area { content: content.into(), key, on_select: None }
}

impl<'a, Message> Area<'a, Message> {
    /// Tells the app what was selected when a drag ends, and `None` once that no longer
    /// stands: the selection is gone, or the list moved under it.
    pub fn on_select(mut self, on_select: impl Fn(Option<Selected>) -> Message + 'a) -> Self {
        self.on_select = Some(Box::new(on_select));
        self
    }
}

impl<'a, Message: 'a> From<Area<'a, Message>> for Element<'a, Message> {
    fn from(area: Area<'a, Message>) -> Self {
        Element::new(area)
    }
}

impl<Message> Area<'_, Message> {
    /// Before the texts see an event: whether they are asked for their words, to mark a quote in
    /// them. Escape takes a mark away that would go by itself; moving the list, or a click, ends
    /// the way to one.
    fn mark_quote(&self, event: &Event, over: bool, shell: &mut Shell<'_, Message>) -> bool {
        SPOT.with(|s| {
            let mut s = s.borrow_mut();
            let Some(spot) = s.as_mut() else { return false };
            // One in the list beside this one is that one's.
            if spot.key != self.key {
                return false;
            }
            let going = matches!(spot.stage, Stage::Going(..));
            let end = match event {
                Event::Keyboard(keyboard::Event::KeyPressed { key: keyboard::Key::Named(keyboard::key::Named::Escape), .. }) => spot.stage != Stage::Held,
                Event::Mouse(mouse::Event::WheelScrolled { .. }) => going && over,
                Event::Mouse(mouse::Event::ButtonPressed(_)) => going,
                _ => false,
            };
            if end {
                *s = None;
                shell.request_redraw();
                return false;
            }
            spot.asking = matches!(event, Event::Window(window::Event::RedrawRequested(_)));
            spot.asking
        })
    }
}

#[derive(Default)]
struct AreaState {
    click: Option<Click>,
    modifiers: keyboard::Modifiers,
    /// Where the pointer is in the window, and how far the list is scrolled under it.
    pointer: Option<Point>,
    scrolled: f32,
    width: f32,
    /// The app was told of a selection and not yet that it is over.
    told: bool,
}

/// Ctrl+C, or ⌘C on a Mac, on any keyboard layout.
pub(crate) fn is_copy(event: &Event) -> bool {
    matches!(event, Event::Keyboard(keyboard::Event::KeyPressed { key, physical_key, modifiers, .. })
        if modifiers.command() && !modifiers.alt() && key.to_latin(*physical_key) == Some('c'))
}

impl<Message> Widget<Message, iced::Theme, iced::Renderer> for Area<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<AreaState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(AreaState::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let node = self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits);
        let state = tree.state.downcast_mut::<AreaState>();
        let width = node.size().width;
        // At another width its lines broke anew: the two points no longer mean the text they were
        // put on.
        let moved = (state.width - width).abs() > 0.5;
        state.width = width;
        if moved && ends_in(self.key).is_some() {
            clear();
        }
        node
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, operation: &mut dyn Operation) {
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        // The texts hand over their selected parts while they see the event that asks for them:
        // the copy keys, and the end of a drag (on Linux what is selected is also what the middle
        // button pastes).
        let selected = || ends_in(self.key).is_some();
        let dragged = || selected() && SEL.with(|s| s.borrow().dragging);
        let copying = is_copy(event) && selected();
        let dropped = matches!(event, Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))) && dragged();
        if copying || dropped {
            SEL.with(|s| {
                let mut s = s.borrow_mut();
                s.gathering = true;
                s.pieces.clear();
            });
        }
        let marking = self.mark_quote(event, cursor.is_over(bounds), shell);
        let before = HERE.replace(self.key);
        self.content.as_widget_mut().update(&mut tree.children[0], event, layout, cursor, renderer, clipboard, shell, viewport);
        HERE.set(before);
        if marking {
            let track = anim::track(self.key);
            let again = SPOT.with(|s| {
                let mut s = s.borrow_mut();
                let (on, again) = s.as_mut().map_or((false, false), |spot| spot.step(track, |goal| anim::go(self.key, goal.max(0.0))));
                if !on {
                    *s = None;
                }
                again
            });
            if again {
                shell.request_redraw();
            }
        }
        let state = tree.state.downcast_mut::<AreaState>();
        if copying || dropped {
            let pieces = SEL.with(|s| {
                let mut s = s.borrow_mut();
                s.gathering = false;
                std::mem::take(&mut s.pieces)
            });
            let selected = join(&pieces);
            if !selected.is_empty() {
                clipboard.write(if copying { clipboard::Kind::Standard } else { clipboard::Kind::Primary }, selected.clone());
                if copying {
                    shell.capture_event();
                } else if let Some(on_select) = &self.on_select
                    && let Some(at) = state.pointer.or(cursor.position())
                {
                    state.told = true;
                    shell.publish(on_select(Some(Selected { text: selected, at, source: one_source(&pieces) })));
                }
            }
            if copying {
                return;
            }
        }
        // What the app was told no longer stands once the list moves or a new press begins.
        let over = match event {
            Event::Mouse(mouse::Event::WheelScrolled { .. }) => cursor.is_over(bounds),
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => true,
            _ => false,
        };
        if state.told && over {
            state.told = false;
            if let Some(on_select) = &self.on_select {
                shell.publish(on_select(None));
            }
        }

        // A pointer outside the list still drags the selection, as far as what is in sight.
        let reach = |window: Point, scrolled: f32| Point::new(window.x, (window.y + scrolled).clamp(viewport.y, viewport.y + viewport.height));
        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => state.modifiers = *modifiers,
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some(here) = cursor.position() {
                    state.scrolled = here.y - position.y;
                }
                state.pointer = Some(*position);
                let to = reach(*position, state.scrolled);
                if dragged() {
                    SEL.with(|s| {
                        if let Some((_, end)) = &mut s.borrow_mut().ends && *end != to {
                            *end = to;
                            shell.request_redraw();
                        }
                    });
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => match cursor.position_over(bounds) {
                Some(here) if !shell.is_event_captured() => {
                    let click = Click::new(state.pointer.unwrap_or(here), mouse::Button::Left, state.click);
                    state.click = Some(click);
                    let grain = match click.kind() {
                        click::Kind::Single => Grain::Letter,
                        click::Kind::Double => Grain::Word,
                        click::Kind::Triple => Grain::Block,
                    };
                    let extend = state.modifiers.shift() && grain == Grain::Letter && selected();
                    SEL.with(|s| {
                        let mut s = s.borrow_mut();
                        s.key = self.key;
                        s.ends = match s.ends {
                            Some((start, _)) if extend => Some((start, here)),
                            _ => Some((here, here)),
                        };
                        s.grain = if extend { s.grain } else { grain };
                        s.dragging = true;
                    });
                    shell.request_redraw();
                }
                // A button or a link took the press: what is selected stays.
                Some(_) => {}
                None => {
                    if selected() {
                        clear();
                        shell.request_redraw();
                    }
                }
            },
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if dragged() => {
                SEL.with(|s| {
                    let mut s = s.borrow_mut();
                    s.dragging = false;
                    // A click that went nowhere selects nothing.
                    if s.grain == Grain::Letter && s.ends.is_some_and(|(a, b)| a == b) {
                        s.ends = None;
                    }
                });
                shell.request_redraw();
            }
            // The list may scroll under a pointer that stays where it is.
            Event::Window(window::Event::RedrawRequested(_)) => {
                if let (Some(here), Some(window)) = (cursor.position(), state.pointer) {
                    state.scrolled = here.y - window.y;
                    if dragged() {
                        SEL.with(|s| {
                            if let Some((_, end)) = &mut s.borrow_mut().ends {
                                *end = here;
                            }
                        });
                    }
                }
            }
            _ => {}
        }
        // Gone, however that came about (a click, another thread, the app): the app hears it.
        if state.told && !selected() {
            state.told = false;
            if let Some(on_select) = &self.on_select {
                shell.publish(on_select(None));
            }
        }
    }

    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &iced::Renderer) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let before = HERE.replace(self.key);
        self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
        HERE.set(before);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: Rectangle = Rectangle { x: 100.0, y: 50.0, width: 200.0, height: 40.0 };

    #[test]
    fn a_point_is_before_after_or_in_a_text() {
        assert_eq!(side(Point::new(150.0, 10.0), BOX, false), Side::Before);
        assert_eq!(side(Point::new(150.0, 90.0), BOX, false), Side::After);
        assert_eq!(side(Point::new(150.0, 60.0), BOX, false), Side::At(Point::new(50.0, 10.0)));
        // In the margin beside a line: the nearest end of that line, which the hit test finds.
        assert_eq!(side(Point::new(20.0, 60.0), BOX, false), Side::At(Point::new(-80.0, 10.0)));
        // A cell reads after the cells to its left and before those to its right.
        assert_eq!(side(Point::new(20.0, 60.0), BOX, true), Side::Before);
        assert_eq!(side(Point::new(320.0, 60.0), BOX, true), Side::After);
        assert_eq!(side(Point::new(150.0, 60.0), BOX, true), Side::At(Point::new(50.0, 10.0)));
    }

    #[test]
    fn a_double_click_takes_a_word_the_blanks_or_one_mark() {
        let text = "let total_ms = sum(a, b);";
        assert_eq!(word(text, 5), (4, 12), "an underscore is part of the word");
        assert_eq!(word(text, 4), (4, 12));
        assert_eq!(word(text, 3), (3, 4), "the blank between two words");
        assert_eq!(word(text, 18), (18, 19), "one mark, not the run of them");
        assert_eq!(word(text, text.len()), (text.len(), text.len()));
        // "é" is two bytes: a place inside it counts as its start.
        assert_eq!(word("caf\u{e9} au lait", 4), (0, 5));
    }

    fn at(at: usize) -> Caret {
        Caret { at, back: false }
    }

    #[test]
    fn a_drag_selects_letters_and_a_double_click_whole_words() {
        let text = "one two three";
        assert_eq!(range(text, at(2), at(9), Grain::Letter, true), Some((2, 9)));
        assert_eq!(range(text, at(9), at(2), Grain::Letter, true), Some((2, 9)), "dragged backwards");
        assert_eq!(range(text, at(5), at(5), Grain::Letter, true), None);
        // A double click: the word under the pointer, also when its last letter's right half was hit.
        assert_eq!(range(text, at(5), at(5), Grain::Word, true), Some((4, 7)));
        assert_eq!(range(text, Caret { at: 7, back: true }, Caret { at: 7, back: true }, Grain::Word, true), Some((4, 7)));
        assert_eq!(range(text, at(7), at(7), Grain::Word, true), Some((7, 8)), "on the blank after it");
        // Dragged on from a double click: whole words at both ends, and no blank after the last.
        assert_eq!(range(text, at(5), at(9), Grain::Word, true), Some((4, 13)));
        assert_eq!(range(text, at(5), at(7), Grain::Word, true), Some((4, 7)));
        // A text the pointer is only level with takes no word of its own.
        assert_eq!(range(text, at(0), at(0), Grain::Word, false), None);
        assert_eq!(range(text, at(13), at(13), Grain::Word, false), None);
    }

    #[test]
    fn a_triple_click_selects_the_block_it_is_on() {
        let text = "one two three";
        assert_eq!(range(text, at(5), at(5), Grain::Block, true), Some((0, 13)));
        assert_eq!(range(text, at(0), at(0), Grain::Block, false), None, "the block above stays out");
        // Dragged on over the next block: all of this one, from where it started.
        assert_eq!(range(text, at(0), at(13), Grain::Block, false), Some((0, 13)));
    }

    #[test]
    fn a_quote_is_found_in_the_texts_of_its_reply() {
        let texts = ["Two ways", "Use a mutex, see the docs.", "Or a channel.", "let a = 1;", "let b = 2;"];
        let parts = |quote: &str| covered(&texts, quote).into_iter().zip(texts).map(|(part, text)| part.map(|(a, b)| &text[a..b])).collect::<Vec<_>>();
        assert_eq!(parts("a mutex"), [None, Some("a mutex"), None, None, None]);
        // Over several texts, however they were joined when they were copied.
        assert_eq!(parts("the docs.\nOr a channel.\n\nlet a"), [None, Some("the docs."), Some("Or a channel."), Some("let a"), None]);
        // What "Reply" quotes is the Markdown.
        assert_eq!(parts("## Two ways\n\n1. Use a **mutex**, see [the docs](https://example.com).\n2. Or…"), [Some("Two ways"), Some("Use a mutex, see the docs."), Some("Or"), None, None]);
        // The word itself before the same letters in a longer one, wherever that stands.
        let texts = ["the latest", "a test"];
        assert_eq!(covered(&texts, "test"), [None, Some((2, 6))]);
        assert_eq!(covered(&texts, "lat"), [Some((4, 7)), None], "a part of a word when there is nothing else");
        assert_eq!(covered(&texts, "tests"), [None, None]);
        assert_eq!(covered(&["a => b"], "=>"), [Some((2, 4))], "signs");
        assert_eq!(covered(&["caf\u{e9} \u{a0}au\u{a0} lait"], "caf\u{e9} au"), [Some((0, 12))], "the blanks that pad code are not in a selection, but marked with it");
        assert!(covered(&[], "a").is_empty() && covered(&["a"], " ") == [None]);
    }

    #[test]
    fn a_quote_that_was_gone_to_pulses_twice_and_fades() {
        let at = |s: f32| strength(s, false).unwrap();
        assert_eq!(at(0.0), 0.0);
        let all = 1.5 * PULSE + HOLD + FADE;
        assert!((all - 3.0).abs() < 0.001);
        // Up, down, up again, and there it stays until it fades.
        let (up, down) = (at(0.62), at(0.92));
        assert!(up > 0.3 && down < 0.1, "{up} {down}");
        assert!((at(1.5) - PEAK).abs() < 0.001 && (at(2.0) - PEAK).abs() < 0.001);
        assert!(at(2.8) < PEAK && at(2.99) < 0.05);
        assert_eq!(strength(all, false), None);
        // Without motion it is there at once.
        assert_eq!(strength(0.0, true), Some(PEAK));
        assert_eq!(strength(1.0, true), Some(PEAK));
    }

    #[test]
    fn the_list_goes_to_a_quote_once_its_reply_is_laid_out() {
        let area = |y: f32| Rectangle { x: 0.0, y, width: 100.0, height: 20.0 };
        let heard = |spot: &mut Spot, top: Option<f32>| spot.heard = vec![Heard { bounds: area(900.0), text: "Use a mutex".into(), chips: vec![], top }];
        let mut spot = Spot { key: 7, source: 3, quote: "mutex".into(), stage: Stage::Going(Instant::now(), false), still: false, asking: true, heard: vec![], found: vec![] };
        let track = Track { key: 7, top: 40.0, offset: 0.0, view: 600.0, to: 0.0, goal: None, ..Default::default() };
        // Nothing is laid out yet: it waits.
        assert_eq!(spot.step(track, |_| panic!()), (true, true));
        // Found, but where its line is comes with the next answer.
        heard(&mut spot, None);
        assert_eq!(spot.step(track, |_| panic!()), (true, true));
        assert_eq!(spot.found, [(area(900.0), 6, 11)]);
        let mut goal = 0.0;
        heard(&mut spot, Some(904.0));
        assert_eq!(spot.step(track, |g| goal = g), (true, true));
        assert_eq!(goal, 904.0 - 40.0 - 120.0, "120 px below the top of the list");
        // On its way, then there.
        heard(&mut spot, Some(904.0));
        spot.step(Track { offset: 300.0, to: 744.0, ..track }, |_| panic!());
        assert!(matches!(spot.stage, Stage::Going(_, true)));
        heard(&mut spot, Some(904.0));
        assert_eq!(spot.step(Track { offset: 744.0, to: 744.0, ..track }, |_| panic!()), (true, true));
        assert!(matches!(spot.stage, Stage::There(_)));
        // A held mark asks for another drawing only when it moved.
        spot.stage = Stage::Held;
        heard(&mut spot, None);
        assert_eq!(spot.step(track, |_| panic!()), (true, false));
        // A reply that shows other words is gone to, and nothing is marked.
        let mut other = Spot { quote: "semaphore".into(), stage: Stage::Going(Instant::now(), false), found: vec![], ..spot };
        heard(&mut other, None);
        other.step(track, |g| goal = g);
        assert_eq!(goal, 900.0 - 40.0 - 120.0);
        heard(&mut other, None);
        assert_eq!(other.step(track, |_| panic!()), (false, true));
    }

    fn text_with_a_chip() -> (Rich<'static, (), ()>, State<()>) {
        let spans: Vec<Span<'static, (), Font>> = vec![Span::new("See "), Span::new("\u{a0}\u{a0}queue\u{2060}.\u{2060}ts\u{a0}\u{2060}"), Span::new(" now")];
        let icon = crate::file_icons::file_icon(crate::theme::Tokens::dark(), "queue.ts", 14.0);
        let face = text::Highlight { background: Color::BLACK.into(), border: Default::default() };
        let chip = Chip { spans: 1..2, icon, side: 14.0, inset: 6.0, height: 17.0, faces: Some([face; 2]), copy: Some("src/queue.ts:3".into()), tip: iced::widget::space().into(), on_press: Box::new(|_| ()) };
        text_with(spans, chip)
    }

    fn text_with(spans: Vec<Span<'static, (), Font>>, chip: Chip<'static, ()>) -> (Rich<'static, (), ()>, State<()>) {
        let text = spans.iter().map(|s| s.text.as_ref()).collect();
        let state = State { spans: spans.clone(), span_pressed: None, paragraph: Paragraph::default(), text, starts: vec![0], hover: Hover::Away, modifiers: Default::default() };
        (rich(spans, Color::BLACK).chips(vec![chip]), state)
    }

    #[test]
    fn a_link_is_copied_as_its_words() {
        let spans: Vec<Span<'static, (), Font>> = vec![Span::new("See "), Span::new("\u{a0}\u{a0}\u{2060}"), Span::new("the "), Span::new("docs"), Span::new(" now")];
        let icon = crate::icons::icon("globe", 14.0, Color::BLACK);
        let chip = Chip { spans: 1..4, icon, side: 14.0, inset: 3.0, height: 18.0, faces: None, copy: None, tip: iced::widget::space().into(), on_press: Box::new(|_| ()) };
        let (mut rich, state) = text_with(spans, chip);
        let at = |words: &str| state.text.find(words).unwrap();
        assert_eq!(rich.copied(&state, 0, state.text.len()), "See the docs now");
        assert_eq!(rich.copied(&state, at("e docs"), at("cs now")), "e do");
        assert_eq!(covered(&[&state.text], "See the docs"), [Some((0, at(" now")))]);
        // All its words have the dots under the pointer, and the room for its picture none.
        assert_eq!(rich.dotted(), 0..0);
        rich.hovered_link = Some(1);
        assert_eq!(rich.dotted(), 2..4);
    }

    #[test]
    fn a_chip_is_copied_as_what_it_stands_for() {
        let (rich, state) = text_with_a_chip();
        let at = |words: &str| state.text.find(words).unwrap();
        assert_eq!(rich.copied(&state, 0, state.text.len()), "See src/queue.ts:3 now");
        // Some of its letters stand for all of it, its edge for nothing.
        assert_eq!(rich.copied(&state, at("eue"), state.text.len()), "src/queue.ts:3 now");
        assert_eq!(rich.copied(&state, 0, at("queue")), "See ");
        assert_eq!(rich.copied(&state, at(" now"), state.text.len()), " now");
        // And a quote with it is found where it is seen, all of the chip with it.
        let chips = [("src/queue.ts:3".to_owned(), state.spans[1].text.to_string()), ("src/queue.ts".to_owned(), "other.ts".to_owned())];
        let quote = as_shown("See src/queue.ts:3", chips.iter());
        assert_eq!(covered(&[&state.text], &quote), [Some((0, at(" now")))]);
    }

    #[test]
    fn a_chip_tells_after_a_rest_and_not_once_it_was_pressed() {
        let start = Instant::now();
        let later = start + REST;
        let on = Hover::Away.on(Some(1), start);
        assert_eq!((on, on.tip()), (Hover::Rests(1, start), None));
        assert_eq!(on.on(Some(1), start + REST / 2), on, "still resting");
        let told = on.on(Some(1), later);
        assert_eq!((told.tip(), told.on(Some(1), later).tip()), (Some(1), Some(1)));
        // The next one rests anew, and beside them there is nothing.
        assert_eq!(told.on(Some(0), later), Hover::Rests(0, later));
        assert_eq!(told.on(None, later), Hover::Away);
        assert_eq!(Hover::Done(1).on(Some(1), later).tip(), None);
        assert_eq!(Hover::Done(1).on(None, later).on(Some(1), later), Hover::Rests(1, later));
    }

    #[test]
    fn copied_parts_join_as_they_are_laid_out() {
        let piece = |sep, text: &str, source| Piece { sep, text: text.to_owned(), source };
        let pieces = [piece(Sep::Block, "Title", Some(4)), piece(Sep::Block, "First line", Some(4)), piece(Sep::Line, "second", Some(4)), piece(Sep::Line, "a", Some(4)), piece(Sep::Cell, "b", Some(4))];
        assert_eq!(join(&pieces), "Title\n\nFirst line\nsecond\na\tb");
        assert_eq!(join(&[]), "");
        // All of one message: it can be cited. Of two, or with a text that names none: not.
        assert_eq!(one_source(&pieces), Some(4));
        assert_eq!(one_source(&[piece(Sep::Block, "a", Some(4)), piece(Sep::Block, "b", Some(6))]), None);
        assert_eq!(one_source(&[piece(Sep::Block, "a", Some(4)), piece(Sep::Block, "b", None)]), None);
        assert_eq!(one_source(&[]), None);
        // The padding of an inline code chip is not part of what is copied.
        assert_eq!(cut("run \u{a0}cargo test\u{a0} now", 0, 22), "run cargo test now");
        assert_eq!(cut("abc", 2, 9), "", "out of range");
    }

    #[test]
    fn bytes_map_to_the_lines_of_the_buffer() {
        // Three lines of 3, 0 and 2 bytes behind line feeds, the second ending in "\r\n".
        let starts = [0, 4, 6];
        assert_eq!(cursor(&starts, 0), cosmic_text::Cursor::new(0, 0));
        assert_eq!(cursor(&starts, 3), cosmic_text::Cursor::new(0, 3));
        assert_eq!(cursor(&starts, 4), cosmic_text::Cursor::new(1, 0));
        assert_eq!(cursor(&starts, 7), cosmic_text::Cursor::new(2, 1));
    }
}
