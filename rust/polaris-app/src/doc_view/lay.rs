//! Where the blocks of a document stand, and how their words look (`workspace.css` of the
//! Electron app).

use crate::select::{cursor, line_starts};
use crate::theme::{Tokens, mix_pub};
use crate::uifont;
use iced::advanced::graphics::text::Paragraph;
use iced::advanced::text::{self, LineHeight, Paragraph as _, Shaping, Span, Wrapping};
use iced::{Color, Font, Point, Rectangle, Size, font};
use polaris_core::docs::{At, Block, Kind, bars, numbers};
use std::collections::HashMap;
use std::sync::Arc;

/// The size of the words of a paragraph. Everything else is told in it.
const EM: f32 = 16.0;

/// How far the words of an item stand in, and those behind the bar of a quote.
const ITEM: f32 = 1.5;
pub(super) const BAR: f32 = 3.0;

/// The box of a to-do, and the room behind it.
pub(super) const BOX: f32 = 16.0;
const BOX_GAP: f32 = 0.6;

/// The size of a plain text, and how high its lines are.
const PLAIN: f32 = 12.0;
const LINE: f32 = 1.625;

/// What the looks of a document are made of. With another one its words are laid out anew.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Face {
    /// It is a plain text: nothing but lines, all of them alike.
    plain: bool,
    pub em: f32,
    pub ink: Color,
    pub quote: Color,
    pub muted: Color,
    pub link: Color,
    words: Font,
    heading: Font,
    code: Font,
}

impl Face {
    pub fn of(t: Tokens) -> Face {
        Face {
            plain: false,
            em: t.s(EM),
            ink: t.foreground,
            quote: mix_pub(t.muted_foreground, t.foreground, 0.8),
            muted: t.muted_foreground,
            link: t.primary_text,
            words: uifont::current(),
            heading: uifont::semibold(),
            code: uifont::code_font(),
        }
    }

    pub fn plain(t: Tokens) -> Face {
        Face { plain: true, em: t.s(PLAIN), words: uifont::code_font(), ..Face::of(t) }
    }
}

/// How the words of one block look: their size, how high a line is, and their color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Cast {
    pub size: f32,
    pub line: f32,
    pub ink: Color,
    font: Font,
}

/// What stands in front of the words of an item.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Sign {
    None,
    Dot,
    Number(u32),
    Box(Rectangle),
}

/// A block that is laid out. All places are those in the document.
pub(super) struct Laid {
    pub block: Arc<Block>,
    pub cast: Cast,
    width: f32,
    pub words: Paragraph,
    pub text: String,
    pub starts: Vec<usize>,
    /// The corner of its words.
    pub corner: Point,
    /// All of it, for code with its frame.
    pub area: Rectangle,
    /// The room above it.
    gap: f32,
    pub sign: Sign,
    /// It is a to-do that is done, or stands under one.
    pub done: bool,
}

#[derive(Default)]
pub(super) struct Page {
    pub blocks: Vec<Laid>,
    /// The bars of the quotes.
    pub bars: Vec<Rectangle>,
    pub height: f32,
    width: f32,
    face: Option<Face>,
}

impl Page {
    /// The page for these blocks. What is laid out already is not done again.
    pub fn lay(&mut self, face: Face, blocks: &[Arc<Block>], width: f32) {
        let same = self.face == Some(face) && self.width == width && self.blocks.len() == blocks.len();
        if same && self.blocks.iter().zip(blocks).all(|(laid, block)| Arc::ptr_eq(&laid.block, block)) {
            return;
        }
        let old = std::mem::take(&mut self.blocks);
        let mut old: HashMap<*const Block, Laid> = if self.face == Some(face) { old.into_iter().map(|laid| (Arc::as_ptr(&laid.block), laid)).collect() } else { HashMap::new() };
        (self.face, self.width) = (Some(face), width);
        self.bars.clear();
        let em = face.em;
        let (numbers, quotes) = (numbers(blocks), bars(blocks));
        // For the items around a block: where their words begin, and whether they are done.
        let mut items: Vec<(f32, bool, bool)> = Vec::new();
        let mut y = 0.0;
        for (i, block) in blocks.iter().enumerate() {
            items.truncate(block.depth);
            let (mut base, under_done, in_todo) = items.last().copied().unwrap_or((0.0, false, false));
            let above = i.checked_sub(1);
            let gap = above.filter(|_| !face.plain).map_or(0.0, |k| em * room(blocks, &quotes, k, i));
            y += gap;
            if quotes[i] == Some(block.depth) {
                base += BAR + em;
            }
            let done = under_done || block.kind == Kind::Todo(true);
            let code = matches!(block.kind, Kind::Code(_));
            let size = em * match block.kind {
                Kind::Heading(1) => 1.75,
                Kind::Heading(2) => 1.4,
                Kind::Heading(_) => 1.15,
                Kind::Code(_) => 0.875,
                _ => 1.0,
            };
            let line = size * match block.kind {
                Kind::Heading(_) => 1.3,
                Kind::Code(_) => 1.6,
                _ if face.plain => LINE,
                _ => 1.7,
            };
            let cast = Cast {
                size,
                line,
                ink: if done { face.muted } else if block.quote { face.quote } else { face.ink },
                font: match block.kind {
                    Kind::Heading(_) => face.heading,
                    Kind::Code(_) => face.code,
                    _ => face.words,
                },
            };
            // The frame of code is as wide as the page, and its words stand in it.
            let inset = if code { Size::new(size + 1.0, 0.85 * size + 1.0) } else { Size::ZERO };
            let x = base + match block.kind {
                Kind::Bullet | Kind::Number(_) => ITEM * em,
                Kind::Todo(_) => (if in_todo { ITEM } else { 0.125 } + BOX / EM + BOX_GAP) * em,
                _ => inset.width,
            };
            let room = (width - x - inset.width).max(2.0 * em);
            let mut laid = match old.remove(&Arc::as_ptr(block)) {
                Some(laid) if laid.cast == cast => laid,
                _ => Laid::new(block.clone(), cast, face, room),
            };
            if laid.width != room {
                laid.words.resize(Size::new(room, f32::INFINITY));
                laid.width = room;
            }
            let height = if block.kind == Kind::Divider { 1.0 } else { laid.words.min_bounds().height.max(line) + 2.0 * inset.height };
            laid.corner = Point::new(x, y + inset.height);
            laid.area = Rectangle { x: if block.kind.is_item() { x } else { base }, y, width: width - base, height };
            (laid.gap, laid.done) = (gap, done);
            laid.sign = match block.kind {
                Kind::Bullet => Sign::Dot,
                Kind::Number(_) => Sign::Number(numbers[i]),
                Kind::Todo(_) => {
                    let side = BOX / EM * em;
                    Sign::Box(Rectangle { x: x - side - BOX_GAP * em, y: y + (line - side) / 2.0, width: side, height: side })
                }
                _ => Sign::None,
            };
            if quotes[i].is_some() {
                match self.bars.last_mut().filter(|_| above.is_some_and(|k| quotes[k] == quotes[i])) {
                    Some(bar) => bar.height = y + height - bar.y,
                    None => self.bars.push(Rectangle { x: base - BAR - em, y, width: BAR, height }),
                }
            }
            if block.kind.is_item() {
                items.push((x, done, matches!(block.kind, Kind::Todo(_))));
            }
            y += height;
            self.blocks.push(laid);
        }
        self.height = y;
    }

    /// The block at this height; one half of the room between two belongs to each.
    fn block_at(&self, y: f32) -> usize {
        self.blocks.partition_point(|b| b.area.y - b.gap / 2.0 <= y).saturating_sub(1)
    }

    /// The place in the text that is nearest to a point, and whether the caret stands at the end
    /// of a line there, instead of at the beginning of the next.
    pub fn hit(&self, p: Point) -> (At, bool) {
        let block = self.block_at(p.y);
        let Some(laid) = self.blocks.get(block) else { return (At::default(), false) };
        let (byte, back) = laid.hit(p);
        (At { block, byte }, back)
    }

    /// The line of the caret: how high it is, and how far in the caret stands.
    pub fn caret(&self, at: At, back: bool) -> Rectangle {
        self.blocks.get(at.block).map_or(Rectangle::with_size(Size::ZERO), |laid| laid.caret(at.byte, back))
    }

    /// The box of a to-do under a point.
    pub fn tick(&self, p: Point) -> Option<usize> {
        let k = self.block_at(p.y);
        matches!(self.blocks.get(k)?.sign, Sign::Box(side) if side.expand(3.0).contains(p)).then_some(k)
    }

    /// The address of the link under a point.
    pub fn link(&self, p: Point) -> Option<String> {
        let laid = self.blocks.get(self.block_at(p.y))?;
        let mut at = 0;
        for run in &laid.block.runs {
            let end = at + run.text.len();
            if let Some(link) = &run.look.link
                && laid.marks(at, end).iter().any(|mark| mark.contains(p))
            {
                return Some(link.to_string());
            }
            at = end;
        }
        None
    }

    /// The word there, as a double click takes it.
    pub fn word(&self, at: At, back: bool) -> (At, At) {
        let Some(laid) = self.blocks.get(at.block) else { return (at, at) };
        // The letter that was hit stands before the caret when its right half was.
        let on = if back { laid.text[..at.byte].char_indices().next_back().map_or(0, |(i, _)| i) } else { at.byte };
        let (from, to) = crate::select::word(&laid.text, on);
        (At { byte: from, ..at }, At { byte: to, ..at })
    }

    /// The place above or below the caret, as far in as `goal`.
    pub fn beside(&self, at: At, back: bool, down: bool, goal: f32) -> Option<(At, bool)> {
        let laid = self.blocks.get(at.block)?;
        let line = laid.caret(at.byte, back);
        let y = if down { line.y + line.height + 1.0 } else { line.y - 1.0 };
        let end = laid.corner.y + laid.words.min_bounds().height;
        let (block, y) = if (laid.corner.y..end).contains(&y) {
            (at.block, y)
        } else {
            let next = |k: &usize| self.blocks[*k].block.kind != Kind::Divider;
            let k = if down { (at.block + 1..self.blocks.len()).find(next) } else { (0..at.block).rev().find(next) }?;
            (k, if down { f32::MIN } else { f32::MAX })
        };
        let (byte, back) = self.blocks[block].hit(Point::new(goal, y));
        Some((At { block, byte }, back))
    }

    /// The beginning or the end of the caret's line.
    pub fn edge(&self, at: At, back: bool, end: bool) -> (At, bool) {
        let line = self.caret(at, back);
        let Some(laid) = self.blocks.get(at.block) else { return (at, back) };
        let (byte, back) = laid.hit(Point::new(if end { f32::MAX } else { f32::MIN }, line.center_y()));
        (At { byte, ..at }, back)
    }
}

impl Laid {
    fn new(block: Arc<Block>, cast: Cast, face: Face, width: f32) -> Laid {
        let code = matches!(block.kind, Kind::Code(_));
        let spans: Vec<Span<'_, (), Font>> = block
            .runs
            .iter()
            .map(|run| {
                // (Code fonts seldom have slanted letters; those of another font would come instead.)
                let mut font = if run.look.code { face.code } else { cast.font };
                if run.look.bold {
                    font.weight = font::Weight::Bold;
                }
                if run.look.italic && !run.look.code {
                    font.style = font::Style::Italic;
                }
                let span = Span::new(run.text.as_str()).font(font).color(if run.look.link.is_some() { face.link } else { cast.ink });
                if run.look.code && !code { span.size(0.88 * cast.size).line_height(LineHeight::Absolute(cast.line.into())) } else { span }
            })
            .collect();
        let words = Paragraph::with_spans(text::Text {
            content: spans.as_slice(),
            bounds: Size::new(width, f32::INFINITY),
            size: cast.size.into(),
            line_height: LineHeight::Absolute(cast.line.into()),
            font: cast.font,
            align_x: text::Alignment::Default,
            align_y: iced::alignment::Vertical::Top,
            shaping: Shaping::Advanced,
            wrapping: Wrapping::WordOrGlyph,
        });
        let text = block.text();
        let starts = line_starts(words.buffer(), &text);
        Laid { block, cast, width, words, text, starts, corner: Point::ORIGIN, area: Rectangle::with_size(Size::ZERO), gap: 0.0, sign: Sign::None, done: false }
    }

    /// The byte nearest to a point of the document.
    fn hit(&self, p: Point) -> (usize, bool) {
        let y = (p.y - self.corner.y).clamp(0.5, (self.words.min_bounds().height - 0.5).max(0.5));
        let Some(hit) = self.words.buffer().hit((p.x - self.corner.x).max(0.0), y) else { return (0, false) };
        let byte = self.starts.get(hit.line).copied().unwrap_or(0) + hit.index;
        (byte.min(self.text.len()), hit.affinity == cosmic_text::Affinity::Before)
    }

    fn caret(&self, byte: usize, back: bool) -> Rectangle {
        let at = cursor(&self.starts, byte);
        let place = |run: &cosmic_text::LayoutRun, x: f32| Rectangle { x: self.corner.x + x, y: self.corner.y + run.line_top, width: 0.0, height: run.line_height };
        // The end of the line before, while the place may be the beginning of the next.
        let mut last = None;
        for run in self.words.buffer().layout_runs().filter(|run| run.line_i == at.line) {
            let ends = run.glyphs.iter().map(|g| (g.start, g.end)).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
            let Some((start, end)) = ends else { return place(&run, 0.0) };
            // (The blank a line ends with is not laid out.)
            if let Some(last) = last.filter(|_| at.index < start || (back && at.index == start)) {
                return last;
            }
            if at.index < end || (at.index == end && back) {
                return place(&run, x_in(&run, at.index.max(start)));
            }
            last = Some(place(&run, x_in(&run, end)));
        }
        last.unwrap_or(Rectangle { x: self.corner.x, y: self.corner.y, width: 0.0, height: self.cast.line })
    }

    /// What covers bytes `from..to`, line by line.
    pub fn marks(&self, from: usize, to: usize) -> Vec<Rectangle> {
        let corner = self.corner - Point::ORIGIN;
        crate::select::marks(self.words.buffer(), &self.starts, from, to).into_iter().map(|mark| mark + corner).collect()
    }
}

/// How far in a caret before byte `index` stands in its line.
fn x_in(run: &cosmic_text::LayoutRun, index: usize) -> f32 {
    if let Some(glyph) = run.glyphs.iter().find(|g| (g.start..g.end).contains(&index)) {
        // Some letters are drawn as one.
        let letters = |text: &str| text.chars().count() as f32;
        let part = run.text.get(glyph.start..index).map_or(0.0, letters) / run.text.get(glyph.start..glyph.end).map_or(1.0, letters).max(1.0);
        return glyph.x + glyph.w * if glyph.level.is_rtl() { 1.0 - part } else { part };
    }
    run.glyphs.iter().max_by_key(|g| g.end).map_or(0.0, |g| if g.level.is_rtl() { g.x } else { g.x + g.w })
}

/// The room between block `above` and block `i`, the next one.
fn room(blocks: &[Arc<Block>], quotes: &[Option<usize>], above: usize, i: usize) -> f32 {
    let (up, block) = (&blocks[above], &blocks[i]);
    let same = quotes[above] == quotes[i];
    let before = || (0..i).rev().find(|k| blocks[*k].depth <= block.depth);
    let own: f32 = match block.kind {
        // (The first of a quote stands at its top.)
        _ if !same && quotes[i].is_some() => if block.depth == 0 { 0.5 } else { 0.25 },
        Kind::Divider => 1.5,
        Kind::Heading(1) => 1.75 * 1.4,
        Kind::Heading(2) => 1.4 * 1.2,
        Kind::Heading(_) => 1.15,
        // The items of a list stand close.
        _ if same && block.kind.is_item() && before().is_some_and(|k| blocks[k].depth == block.depth && blocks[k].kind.is_like(&block.kind)) => 0.0,
        _ if block.depth > quotes[i].unwrap_or(0) => 0.25,
        _ if same && block.quote => 0.0,
        _ => 0.5,
    };
    if up.kind == Kind::Divider { own.max(1.5) } else { own }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polaris_core::docs::Sheet;

    /// A page of this Markdown, 1 em = 16 px.
    fn page(text: &str, width: f32) -> (Sheet, Page) {
        let sheet = Sheet::new(text);
        let mut page = Page::default();
        page.lay(Face { em: 16.0, ..Face::of(Tokens::dark()) }, sheet.blocks(), width);
        (sheet, page)
    }

    /// Where the words of each block begin, and how far it is from the one before. The empty
    /// paragraph that is always at the end is left out.
    fn corners(text: &str) -> Vec<(f32, f32)> {
        let (_, page) = page(text, 672.0);
        let mut end = 0.0;
        let gap = |laid: &Laid, end: &mut f32| {
            let gap = laid.area.y - *end;
            *end = laid.area.y + laid.area.height;
            ((laid.corner.x * 100.0).round() / 100.0, (gap * 100.0).round() / 100.0)
        };
        let last = page.blocks.last().is_some_and(|laid| laid.text.is_empty());
        page.blocks[..page.blocks.len() - usize::from(last)].iter().map(|laid| gap(laid, &mut end)).collect()
    }

    #[test]
    fn blocks_stand_as_the_electron_app_has_them() {
        // The first one at the top; paragraphs half an em apart; more over a heading.
        assert_eq!(corners("# One\n\ntext\n\nmore\n\n## Two\n\n### Three"), [(0.0, 0.0), (0.0, 8.0), (0.0, 8.0), (0.0, 26.88), (0.0, 18.4)]);
        // Items close together, a list in a list 4 px under its item.
        assert_eq!(corners("- a\n- b\n  - c\n  - d\n- e\n\ntext"), [(24.0, 0.0), (24.0, 0.0), (48.0, 4.0), (48.0, 0.0), (24.0, 0.0), (0.0, 8.0)]);
        // The box of a to-do is 2 px in, and that of one under it where its words begin.
        assert_eq!(corners("- [ ] a\n- [x] b\n  - [ ] c\n    1. d"), [(27.6, 0.0), (27.6, 0.0), (77.2, 4.0), (101.2, 4.0)]);
        // A quote keeps its paragraphs together, behind a bar and an em.
        assert_eq!(corners("text\n\n> a\n>\n> b\n>\n> - c\n\ntext"), [(0.0, 0.0), (19.0, 8.0), (19.0, 0.0), (43.0, 0.0), (0.0, 8.0)]);
        // Code stands in its frame, and a line has room on both sides.
        assert_eq!(corners("```\nlet a;\n```\n\n---\n\n# One"), [(15.0, 0.0), (0.0, 24.0), (0.0, 39.2)]);
    }

    #[test]
    fn a_plain_text_is_nothing_but_lines() {
        let sheet = Sheet::plain("# One\n\n  - two\n> a line that is longer than the page is wide");
        let mut page = Page::default();
        let face = Face { em: 16.0, ..Face::plain(Tokens::dark()) };
        page.lay(face, sheet.blocks(), 260.0);
        // Close together, all in one font and at the left, and the long one goes on below.
        assert_eq!(page.blocks.iter().map(|laid| (laid.area.y, laid.corner.x, laid.sign, laid.cast.size)).collect::<Vec<_>>(), [0.0, 26.0, 52.0, 78.0].map(|y| (y, 0.0, Sign::None, 16.0)));
        assert!(page.blocks.iter().all(|laid| laid.cast.font == uifont::code_font()) && page.bars.is_empty());
        let end = page.caret(At { block: 3, byte: sheet.blocks()[3].len() }, false);
        assert!(page.height > 104.0 && end.y + end.height == page.height, "{end:?} {}", page.height);
    }

    #[test]
    fn signs_bars_and_what_is_done() {
        let (_, lists) = page("3. a\n4. b\n\n- c\n\n- [x] d\n  - e\n- [ ] f", 672.0);
        let signs: Vec<Sign> = lists.blocks.iter().map(|laid| laid.sign).collect();
        assert_eq!([signs[0], signs[1], signs[2], signs[4]], [Sign::Number(3), Sign::Number(4), Sign::Dot, Sign::Dot]);
        let Sign::Box(side) = signs[3] else { panic!("no box: {:?}", signs[3]) };
        // In the middle of its line of 27.2 px, 2 px in.
        assert!((side.x - 2.0).abs() < 0.01 && (side.y - lists.blocks[3].area.y - 5.6).abs() < 0.01 && side.width == 16.0, "{side:?}");
        assert_eq!(lists.blocks.iter().map(|laid| laid.done).collect::<Vec<_>>(), [false, false, false, true, true, false, false]);
        assert_eq!(lists.tick(side.center()), Some(3));
        assert_eq!([lists.tick(Point::new(60.0, side.center_y())), lists.tick(Point::new(8.0, 10.0))], [None, None]);

        // One bar for all of a quote, another one for the next quote.
        let (_, quotes) = page("> a\n>\n> b\n\ntext\n\n> c", 672.0);
        assert_eq!(quotes.bars.iter().map(|bar| (bar.x, bar.width, (bar.height * 10.0).round() / 10.0)).collect::<Vec<_>>(), [(0.0, 3.0, 54.4), (0.0, 3.0, 27.2)]);
        assert_eq!(quotes.bars[0].y, 0.0);
    }

    const LONG: &str = "# A harbor in the evening\n\nThe boats come back one after another, and the light on the pier turns slowly while the *gulls* argue about `fish.tar.gz` and **whatever else** there is.\n\n- Größe, naïve café, 東京の港, and a [link](https://example.com/a/long/address)\n- short\n\n```\nfn main() {\n\n    println!(\"hello\");\n}\n```\n\nأهلا بالعالم الواسع\n\nthe end";

    #[test]
    fn a_place_that_is_pressed_is_where_the_caret_comes_to_stand() {
        for width in [672.0, 260.0, 120.0] {
            let (sheet, page) = page(LONG, width);
            for (block, laid) in page.blocks.iter().enumerate() {
                for (byte, _) in laid.text.char_indices().chain([(laid.text.len(), ' ')]) {
                    let at = At { block, byte };
                    let line = page.caret(at, false);
                    assert!(line.height > 0.0 && line.y >= laid.corner.y - 0.01 && line.y + line.height <= laid.corner.y + laid.words.min_bounds().height + 0.5, "{at:?} {line:?}");
                    let (hit, back) = page.hit(line.center());
                    // The same letter's edge, or one that is drawn at the same place.
                    let seen = page.caret(hit, back);
                    assert!(hit.block == block && (seen.x - line.x).abs() < 0.6 && seen.y == line.y, "{width}: {at:?} at {line:?} became {hit:?} at {seen:?}");
                }
            }
            assert_eq!(page.hit(Point::new(9999.0, 9999.0)).0.block, sheet.blocks().len() - 1);
        }
    }

    #[test]
    fn down_and_up_pass_every_line_once() {
        for width in [672.0, 200.0] {
            let (_, page) = page(LONG, width);
            let lines = |page: &Page| -> usize { page.blocks.iter().map(|laid| laid.words.buffer().layout_runs().count()).sum() };
            let mut way = vec![(At::default(), false)];
            while let Some(next) = page.beside(way[way.len() - 1].0, way[way.len() - 1].1, true, 0.0) {
                way.push(next);
                assert!(way.len() < 200, "it goes round");
            }
            let tops: Vec<f32> = way.iter().map(|(at, back)| page.caret(*at, *back).y).collect();
            assert!(tops.is_sorted_by(|a, b| a < b), "{tops:?}");
            assert_eq!(way.len(), lines(&page));
            let mut back = vec![way[way.len() - 1]];
            while let Some(next) = page.beside(back[back.len() - 1].0, back[back.len() - 1].1, false, 0.0) {
                back.push(next);
            }
            back.reverse();
            let again: Vec<f32> = back.iter().map(|(at, back)| page.caret(*at, *back).y).collect();
            assert_eq!(tops, again);
        }
        // A line that divides is stepped over.
        let (_, page) = page("a\n\n---\n\nb", 672.0);
        assert_eq!(page.beside(At::default(), false, true, 0.0).map(|(at, _)| at.block), Some(2));
    }

    #[test]
    fn a_line_has_two_ends_of_its_own() {
        let at = At { block: 0, byte: 1 };
        // Before the blank it is the first line's end, and behind it the second one's beginning.
        let (_, words) = page("one two three four five six seven eight nine ten", 120.0);
        let (end, back) = words.edge(at, false, true);
        assert!(end.byte > 4 && words.caret(end, back).y == 0.0 && words.caret(end, false).y == 0.0, "{end:?}");
        assert_eq!(words.edge(end, back, false).0.byte, 0);
        let next = At { byte: end.byte + 1, ..end };
        assert!(words.blocks[0].text[..next.byte].ends_with(' ') && words.caret(next, false).y > 0.0 && words.caret(next, false).x == 0.0);
        assert_eq!(words.edge(next, false, false).0, next);
        // In a word that is broken it is the same place: which is meant is told.
        let (_, long) = page(&"harbor".repeat(12), 120.0);
        let (end, back) = long.edge(at, false, true);
        assert!(back && long.caret(end, true).y == 0.0 && long.caret(end, false).y > 0.0, "{end:?}");
        assert_eq!([long.edge(end, true, false).0.byte, long.edge(end, false, false).0.byte], [0, end.byte]);
        // A double click on either half of a letter has the same word.
        assert_eq!([words.word(At { block: 0, byte: 5 }, false), words.word(At { block: 0, byte: 7 }, true)], [(At { block: 0, byte: 4 }, At { block: 0, byte: 7 }); 2]);
    }

    #[test]
    fn the_address_of_a_link_is_found_by_its_place() {
        let (_, page) = page("see [the harbor](https://example.com) there", 672.0);
        let over = |byte| page.link(page.caret(At { block: 0, byte }, false).center() + iced::Vector::new(1.0, 0.0));
        assert_eq!([over(0), over(6), over(16)], [None, Some("https://example.com".into()), None]);
    }

    #[test]
    fn only_what_changed_is_laid_out_again() {
        let (mut sheet, mut page) = page("one\n\ntwo\n\nthree", 672.0);
        let face = page.face.unwrap();
        let before: Vec<*const Block> = page.blocks.iter().map(|laid| Arc::as_ptr(&laid.block)).collect();
        page.blocks.iter_mut().for_each(|laid| laid.text.push('!'));
        let now = std::time::Instant::now();
        sheet.act(polaris_core::docs::Act::To { at: At { block: 1, byte: 3 }, mark: false }, now);
        sheet.act(polaris_core::docs::Act::Type("s".into()), now);
        page.lay(face, sheet.blocks(), 672.0);
        assert_eq!(page.blocks.iter().map(|laid| laid.text.as_str()).collect::<Vec<_>>(), ["one!", "twos", "three!"]);
        assert_eq!(page.blocks.iter().zip(&before).map(|(laid, old)| Arc::as_ptr(&laid.block) == *old).collect::<Vec<_>>(), [true, false, true]);
        // A narrower page only breaks them anew.
        page.lay(face, sheet.blocks(), 60.0);
        assert_eq!(page.blocks[0].text, "one!");
    }
}
