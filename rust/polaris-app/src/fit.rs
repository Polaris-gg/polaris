//! One line of text that ends in "…" when it does not fit (CSS `text-overflow: ellipsis`).
//!
//! iced only clips, which cuts a letter in half. This widget measures the line in its own font,
//! so titles, paths and branch names use all the room they have. A name that says as much at
//! its end can keep that and lose its middle (the Electron app's `MiddleTruncate`). Two lines
//! side by side can give way together ([`pair`]).

use crate::app::Msg;
use crate::view::El;
use iced::advanced::layout::{self, Layout};
use iced::advanced::text::{self, Hit, LineHeight, Paragraph as _, Shaping, Wrapping, paragraph::Plain};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, overlay, renderer};
use iced::{Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Size, Vector, mouse};
use std::borrow::Cow;

type Line = Plain<<iced::Renderer as text::Renderer>::Paragraph>;

pub struct Fit<'a> {
    content: Cow<'a, str>,
    size: f32,
    font: Font,
    color: Option<Color>,
    width: Length,
    line_height: LineHeight,
    /// How many bytes of the end stay where the line is cut.
    tail: usize,
}

/// One line of `content` in the interface font.
pub fn fit<'a>(content: impl Into<Cow<'a, str>>, size: f32) -> Fit<'a> {
    let content = content.into();
    // A title can hold a line break; only its first line shows.
    let content = match content.find(['\n', '\r']) {
        Some(end) => Cow::Owned(content[..end].to_owned()),
        None => content,
    };
    Fit { content, size, font: crate::uifont::current(), color: None, width: Length::Shrink, line_height: LineHeight::Relative(1.3), tail: 0 }
}

impl Fit<'_> {
    pub fn font(mut self, font: Font) -> Self {
        self.font = font;
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    /// The line's height in pixels.
    pub fn line(mut self, px: f32) -> Self {
        self.line_height = LineHeight::Absolute(Pixels(px));
        self
    }

    /// Cut in its middle: "a-long-na….test.rs".
    pub fn keep_end(mut self) -> Self {
        self.tail = tail(&self.content);
        self
    }

    fn text<'b>(&self, content: &'b str) -> text::Text<&'b str, Font> {
        text::Text {
            content,
            bounds: Size::INFINITE,
            size: Pixels(self.size),
            line_height: self.line_height,
            font: self.font,
            align_x: text::Alignment::Default,
            align_y: iced::alignment::Vertical::Top,
            shaping: Shaping::default(),
            wrapping: Wrapping::None,
        }
    }
}

#[derive(Default)]
struct State {
    full: Line,
    dots: Line,
    cut: Line,
    /// The width the line was cut for, when it did not fit.
    cut_for: Option<f32>,
}

/// How many bytes of the end of `s` stay where its middle is cut (`splitForMiddleTruncate`): the
/// last part of a path when that is short, else ten characters; none where hardly more than
/// that would be left.
fn tail(s: &str) -> usize {
    let all = s.chars().count();
    let last = s.rfind('/').filter(|at| *at > 0 && at + 1 < s.len()).map(|at| s[at + 1..].chars().count());
    let keep = last.filter(|n| *n <= 16).unwrap_or(10);
    if all <= keep + 4 { 0 } else { s.chars().rev().take(keep).map(char::len_utf8).sum() }
}

/// `s` up to byte `at`, moved back to a whole character, without the spaces before the dots.
fn head(s: &str, at: usize) -> &str {
    let mut end = at.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].trim_end()
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Fit<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, _renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        layout::sized(limits, self.width, Length::Shrink, |limits| {
            let room = limits.max().width;
            let changed = state.full.update(self.text(&self.content));
            let whole = state.full.min_bounds();
            if whole.width <= room + 0.5 {
                state.cut_for = None;
                return whole;
            }
            if changed || state.cut_for != Some(room) {
                let (start, end_kept) = self.content.split_at(self.content.len() - self.tail);
                state.dots.update(self.text(&format!("…{end_kept}")));
                let at = Point::new((room - state.dots.min_width()).max(0.0), whole.height / 2.0);
                let mut end = match state.full.raw().hit_test(at) {
                    Some(Hit::CharOffset(i)) => i,
                    None => 0,
                };
                // The nearest letter boundary may lie just past the edge.
                loop {
                    let shown = head(start, end);
                    state.cut.update(self.text(&format!("{shown}…{end_kept}")));
                    if state.cut.min_width() <= room || shown.is_empty() {
                        break;
                    }
                    end = shown.char_indices().next_back().map_or(0, |(i, _)| i);
                }
                state.cut_for = Some(room);
            }
            Size::new(state.cut.min_width().min(room), whole.height)
        })
    }

    fn operate(&mut self, _tree: &mut Tree, layout: Layout<'_>, _renderer: &iced::Renderer, operation: &mut dyn Operation) {
        operation.text(None, layout.bounds(), &self.content);
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, _theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, _cursor: mouse::Cursor, viewport: &Rectangle) {
        let state = tree.state.downcast_ref::<State>();
        let line = if state.cut_for.is_some() { &state.cut } else { &state.full };
        let bounds = layout.bounds();
        let Some(visible) = bounds.intersection(viewport) else { return };
        renderer.with_layer(visible.expand(1.0), |renderer| {
            iced::advanced::widget::text::draw(renderer, style, bounds, line.raw(), iced::widget::text::Style { color: self.color }, viewport);
        });
    }
}

impl<'a, M: 'a> From<Fit<'a>> for Element<'a, M> {
    fn from(fit: Fit<'a>) -> Self {
        Element::new(fit)
    }
}

/// Two lines side by side, `gap` apart. Where there is no room for both, each gives up as much
/// of its width in proportion (two `truncate` spans in a flexbox).
pub struct Pair<'a> {
    lines: [Fit<'a>; 2],
    gap: f32,
}

pub fn pair<'a>(first: Fit<'a>, second: Fit<'a>, gap: f32) -> Pair<'a> {
    Pair { lines: [first, second], gap }
}

/// The widths of two lines that would take `wanted`, in a place `room` wide.
fn parts(wanted: [f32; 2], room: f32) -> [f32; 2] {
    let all = wanted[0] + wanted[1];
    if all <= room { wanted } else { wanted.map(|w| w * room.max(0.0) / all) }
}

type Child<'a> = dyn Widget<(), iced::Theme, iced::Renderer> + 'a;

impl<'a> Pair<'a> {
    fn each(&self) -> [&Child<'a>; 2] {
        let [first, second] = &self.lines;
        [first, second]
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Pair<'_> {
    fn children(&self) -> Vec<Tree> {
        self.each().map(Tree::new).into()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.each());
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let width = limits.max().width;
        let mut lay = |i: usize, width: f32| {
            let line: &mut Child<'_> = &mut self.lines[i];
            line.layout(&mut tree.children[i], renderer, &layout::Limits::new(Size::ZERO, Size::new(width, f32::INFINITY)))
        };
        // Once with all the room there is, to learn what each would take.
        let wanted = [lay(0, f32::INFINITY), lay(1, f32::INFINITY)].map(|n| n.size().width);
        let [first, second] = parts(wanted, width - self.gap);
        let (first, second) = (lay(0, first), lay(1, second));
        let height = first.size().height.max(second.size().height);
        let at = first.size().width + self.gap;
        layout::Node::with_children(Size::new(width, height), vec![first, second.move_to(Point::new(at, 0.0))])
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, operation: &mut dyn Operation) {
        for ((line, state), layout) in self.lines.iter_mut().zip(&mut tree.children).zip(layout.children()) {
            let line: &mut Child<'_> = line;
            line.operate(state, layout, renderer, operation);
        }
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        for ((line, state), layout) in self.each().into_iter().zip(&tree.children).zip(layout.children()) {
            line.draw(state, renderer, theme, style, layout, cursor, viewport);
        }
    }
}

impl<'a, M: 'a> From<Pair<'a>> for Element<'a, M> {
    fn from(pair: Pair<'a>) -> Self {
        Element::new(pair)
    }
}

/// A row, centered, in which the child `which` gives way: the others keep their widths and it has
/// what they leave, as far as it needs that (`min-w-0 shrink` beside `shrink-0`).
pub fn giving<'a>(all: Vec<El<'a>>, which: usize, gap: f32) -> El<'a> {
    Element::new(Giving { all, which, gap })
}

struct Giving<'a> {
    all: Vec<El<'a>>,
    which: usize,
    gap: f32,
}

impl Widget<Msg, iced::Theme, iced::Renderer> for Giving<'_> {
    fn children(&self) -> Vec<Tree> {
        self.all.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.all);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let (n, which, gap) = (self.all.len(), self.which, self.gap);
        let mut room = limits.max().width - gap * n.saturating_sub(1) as f32;
        let mut nodes = vec![layout::Node::default(); n];
        for i in (0..n).filter(|i| *i != which).chain([which]) {
            let own = layout::Limits::new(Size::ZERO, Size::new(room.max(0.0), limits.max().height));
            nodes[i] = self.all[i].as_widget_mut().layout(&mut tree.children[i], renderer, &own);
            room -= nodes[i].size().width;
        }
        let height = nodes.iter().map(|node| node.size().height).fold(0.0, f32::max);
        let mut x = 0.0;
        for node in &mut nodes {
            let size = node.size();
            node.move_to_mut(Point::new(x, (height - size.height) / 2.0));
            x += size.width + gap;
        }
        layout::Node::with_children(Size::new(x - gap, height), nodes)
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, operation: &mut dyn Operation) {
        for ((child, state), layout) in self.all.iter_mut().zip(&mut tree.children).zip(layout.children()) {
            child.as_widget_mut().operate(state, layout, renderer, operation);
        }
    }

    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>, viewport: &Rectangle) {
        for ((child, state), layout) in self.all.iter_mut().zip(&mut tree.children).zip(layout.children()) {
            child.as_widget_mut().update(state, event, layout, cursor, renderer, clipboard, shell, viewport);
        }
    }

    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &iced::Renderer) -> mouse::Interaction {
        self.all.iter().zip(&tree.children).zip(layout.children()).map(|((child, state), layout)| child.as_widget().mouse_interaction(state, layout, cursor, viewport, renderer)).max().unwrap_or_default()
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        for ((child, state), layout) in self.all.iter().zip(&tree.children).zip(layout.children()) {
            child.as_widget().draw(state, renderer, theme, style, layout, cursor, viewport);
        }
    }

    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, renderer: &iced::Renderer, viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, Msg, iced::Theme, iced::Renderer>> {
        overlay::from_children(&mut self.all, tree, layout, renderer, viewport, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_on_whole_characters_without_a_trailing_space() {
        assert_eq!(head("Fix the build", 4), "Fix");
        // "é" is two bytes: a cut inside it keeps what is before.
        assert_eq!(head("caf\u{e9} au lait", 4), "caf");
        assert_eq!(head("abc", 99), "abc");
    }

    #[test]
    fn a_name_can_keep_its_end() {
        // The Electron app's rule: ten characters, or the last part of a path up to sixteen.
        let kept = |s: &'static str| &s[s.len() - tail(s)..];
        assert_eq!(kept("DiffPanelToolbar.logic.test.ts"), "ic.test.ts");
        assert_eq!(kept("apps/web/src/components/Row.tsx"), "Row.tsx");
        assert_eq!(kept("fix/cache-main-20260918-180825"), "918-180825", "the last part is a long one");
        // Hardly anything would be cut, or there is no name after the last slash.
        assert_eq!((kept("Cargo.toml"), kept("src/fourteen.rs"), kept("a/very/long/folder/")), ("", "", "ng/folder/"));
        // Whole characters only.
        assert_eq!(kept("übersicht-über-äöü"), "t-über-äöü");
    }

    #[test]
    fn two_lines_give_way_together() {
        assert_eq!(parts([100.0, 50.0], 200.0), [100.0, 50.0], "room for both");
        assert_eq!(parts([300.0, 100.0], 200.0), [150.0, 50.0]);
        assert_eq!(parts([300.0, 100.0], -6.0), [0.0, 0.0]);
    }

    #[test]
    fn only_the_first_line_shows() {
        assert_eq!(fit("One\nTwo", 14.0).content, "One");
        assert_eq!(fit("One", 14.0).content, "One");
    }
}
