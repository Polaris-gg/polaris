//! The editor of a document (`DocPage.tsx` of the Electron app, which uses Tiptap): blocks one
//! under another, written and formatted in place.
//!
//! What a document is and what is done to it is `polaris_core::docs`. Here its blocks are laid
//! out (`lay`) and drawn, and the keys (`keys`) and the pointer turned into acts, which the page
//! around it hands to the sheet. The same editor writes plain texts, such as the file of a skill,
//! and shows those that can only be read.

use crate::theme::Tokens;
use crate::uifont;
use iced::advanced::layout::{self, Layout};
use iced::advanced::text::{self, LineHeight, Renderer as _, Shaping, Wrapping};
use iced::advanced::widget::operation::{Focusable, Operation};
use iced::advanced::widget::{self, Tree, tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, overlay, renderer};
use iced::keyboard::{self, Key, Modifiers, key::Named};
use iced::{Border, Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Size, Vector, mouse};
use lay::{BAR, Face, Laid, Page, Sign};
use polaris_core::docs::{Act, At, Kind, Sheet};

mod keys;
mod lay;
mod writer;

pub use keys::Paper;
pub use writer::{Desk, Ground, Writer, takes};

/// The name of the editor, for giving it the focus, and that of its caret, for the list the
/// document scrolls in.
pub const ID: widget::Id = widget::Id::new("doc-text");
pub const CARET: widget::Id = widget::Id::new("doc-caret");

/// The room between the caret and the list of blocks, and between that and the window's edge.
const GAP: f32 = 6.0;
const EDGE: f32 = 8.0;

/// What the one who writes asks of the page around.
pub enum Tell {
    Act(Act),
    /// Another row of the list of blocks is lit, so many further on.
    Choose(i32),
    /// The row that is lit is taken.
    Pick,
    /// The caret leaves the first line upwards.
    Above,
    /// The address of a link that was pressed with Ctrl.
    Open(String),
    /// A plain text is to be saved.
    Save,
}

pub struct DocView<'a, M> {
    sheet: &'a Sheet,
    t: Tokens,
    face: Face,
    tell: Box<dyn Fn(Tell) -> M + 'a>,
    /// The list of blocks, and how many rows it has.
    list: Option<(Element<'a, M>, usize)>,
    paper: Paper,
    below: f32,
    least: f32,
}

impl<'a, M> DocView<'a, M> {
    pub fn new(t: Tokens, sheet: &'a Sheet, tell: impl Fn(Tell) -> M + 'a) -> Self {
        let (face, paper) = if sheet.is_plain() { (Face::plain(t), Paper::Plain) } else { (Face::of(t), Paper::Document) };
        DocView { sheet, t, face, tell: Box::new(tell), list: None, paper, below: 0.0, least: 0.0 }
    }

    /// It can only be read, selected and copied.
    pub fn fixed(mut self) -> Self {
        self.paper = Paper::Fixed;
        self
    }

    /// It is at least so high.
    pub fn least(mut self, least: f32) -> Self {
        self.least = least;
        self
    }

    /// The list of blocks under the "/" that was typed.
    pub fn list(mut self, list: Option<(Element<'a, M>, usize)>) -> Self {
        self.list = list;
        self
    }

    /// Free room under the last block. A click there goes to the end.
    pub fn below(mut self, below: f32) -> Self {
        self.below = below;
        self
    }
}

/// What the editor keeps between two frames.
#[derive(Default)]
struct State {
    page: Page,
    writer: Writer,
}

impl Ground for Page {
    fn hit(&self, p: Point) -> (At, bool) {
        self.hit(p)
    }

    fn caret(&self, at: At, back: bool) -> Rectangle {
        self.caret(at, back)
    }

    fn beside(&self, at: At, back: bool, down: bool, goal: f32) -> Option<(At, bool)> {
        self.beside(at, back, down, goal)
    }

    fn edge(&self, at: At, back: bool, end: bool) -> (At, bool) {
        self.edge(at, back, end)
    }

    fn word(&self, at: At, back: bool) -> (At, At) {
        self.word(at, back)
    }

    fn height(&self) -> f32 {
        self.height
    }
}

impl<M> DocView<'_, M> {
    fn desk(&self) -> Desk<'_, M> {
        Desk { sheet: self.sheet, paper: self.paper, tell: &*self.tell, size: self.face.em }
    }

    /// What a key does in the list of blocks, while that is there.
    fn listed(&self, key: &Key, held: Modifiers) -> Option<Tell> {
        let (Some((_, rows)), Key::Named(named), true) = (&self.list, key, held.is_empty()) else { return None };
        match named {
            Named::ArrowDown => Some(Tell::Choose(1)),
            Named::ArrowUp => Some(Tell::Choose(-1)),
            Named::Enter | Named::Tab if *rows > 0 => Some(Tell::Pick),
            Named::Escape => Some(Tell::Act(Act::Shut)),
            _ => None,
        }
    }

    /// What a press at `p` does, if that is no place in the text: a box is ticked, a link opened.
    fn thing(&self, state: &State, p: Point) -> Option<Tell> {
        let tick = state.page.tick(p).map(|block| Tell::Act(Act::Tick(block)));
        tick.or_else(|| state.page.link(p).filter(|_| state.writer.keys.command()).map(Tell::Open))
    }

    /// Everything of one block but its caret.
    fn block(&self, laid: &Laid, chosen: Option<(usize, usize, bool)>, origin: Vector, renderer: &mut iced::Renderer, viewport: &Rectangle) {
        let (t, em) = (self.t, self.face.em);
        let (size, line) = (laid.cast.size, laid.cast.line);
        let area = laid.area + origin;
        let fill = |renderer: &mut iced::Renderer, bounds: Rectangle, border: Border, color: Color| {
            renderer.fill_quad(renderer::Quad { bounds: bounds + origin, border, ..Default::default() }, color);
        };
        let round = |radius: f32| Border { radius: radius.into(), ..Border::default() };
        match &laid.block.kind {
            Kind::Code(_) => {
                let border = Border { radius: (0.6 * em).into(), width: 1.0, color: Color { a: 0.7 * t.border.a, ..t.border } };
                renderer.fill_quad(renderer::Quad { bounds: area, border, ..Default::default() }, Color { a: 0.1, ..t.muted_foreground });
            }
            Kind::Divider => {
                if chosen.is_some() {
                    fill(renderer, laid.area.expand(iced::Padding::from([0.5 * em, 0.0])), round(0.0), t.primary_subtle);
                }
                return fill(renderer, laid.area, round(0.0), t.border);
            }
            _ => {}
        }
        match laid.sign {
            Sign::None => {}
            Sign::Dot => {
                let side = (0.35 * em).round();
                let place = Point::new(laid.corner.x - 0.56 * em - side, laid.corner.y + (line - side) / 2.0);
                fill(renderer, Rectangle::new(place, Size::new(side, side)), round(side / 2.0), t.muted_foreground);
            }
            Sign::Number(n) => {
                let words = self.label(format!("{n}."), size, line, text::Alignment::Right);
                renderer.fill_text(words, laid.corner + origin - Vector::new(0.28 * em, 0.0), t.muted_foreground, *viewport);
            }
            Sign::Box(place) => {
                let on = laid.block.kind == Kind::Todo(true);
                let bg = if on { t.primary } else if t.dark { Color { a: 0.32 * t.input.a, ..t.input } } else { t.background };
                let edge = if on { t.primary } else { crate::theme::edge(bg, t.input) };
                fill(renderer, place, Border { radius: (em / 4.0).into(), width: 1.0, color: edge }, bg);
                if on {
                    let room = place.shrink(place.width / 8.0) + origin;
                    crate::icons::icon("check", room.width, t.primary_foreground).paint(renderer, room, viewport);
                }
            }
        }
        // The grounds of code between words, then what is selected, then the words.
        let code = matches!(laid.block.kind, Kind::Code(_));
        let mut at = 0;
        let mut lines = Vec::new();
        for run in &laid.block.runs {
            let (from, to) = (at, at + run.text.len());
            at = to;
            let look = &run.look;
            if look.code && !code {
                let high = 1.35 * 0.88 * size;
                for mark in laid.marks(from, to) {
                    let mark = Rectangle { x: mark.x - 0.2 * size, y: mark.y + (mark.height - high) / 2.0, width: mark.width + 0.4 * size, height: high };
                    fill(renderer, mark, round(0.26 * size), Color { a: 0.14, ..t.muted_foreground });
                }
            }
            if look.link.is_some() {
                lines.push((from, to, 0.55, if laid.done { t.muted_foreground } else { self.face.link }));
            }
            if look.strike && !laid.done {
                lines.push((from, to, 0.09, laid.cast.ink));
            }
        }
        if laid.done && at > 0 {
            lines.push((0, at, 0.09, Color { a: 0.6 * t.muted_foreground.a, ..t.muted_foreground }));
        }
        if let Some((from, to, on)) = chosen {
            for mark in laid.marks(from, to) {
                fill(renderer, mark, round(0.0), t.primary_subtle);
            }
            if on && laid.text.is_empty() {
                fill(renderer, Rectangle::new(laid.corner, Size::new(0.35 * em, line)), round(0.0), t.primary_subtle);
            }
        }
        for (from, to, under, color) in lines {
            for mark in laid.marks(from, to) {
                let y = mark.y + mark.height / 2.0 + under * size;
                fill(renderer, Rectangle { y, height: (size / 16.0).max(1.0), ..mark }, round(0.0), color);
            }
        }
        renderer.fill_paragraph(&laid.words, laid.corner + origin, laid.cast.ink, *viewport);
    }

    fn label(&self, content: String, size: f32, line: f32, align_x: text::Alignment) -> text::Text<String, Font> {
        text::Text {
            content,
            bounds: Size::new(f32::INFINITY, line),
            size: Pixels(size),
            line_height: LineHeight::Absolute(Pixels(line)),
            font: uifont::current(),
            align_x,
            align_y: iced::alignment::Vertical::Top,
            shaping: Shaping::Advanced,
            wrapping: Wrapping::None,
        }
    }

    /// What stands in an empty block the caret is in.
    fn hint(&self) -> Option<(usize, &'static str)> {
        if self.paper != Paper::Document {
            return None;
        }
        let at = self.sheet.caret();
        let block = self.sheet.blocks().get(at.block).filter(|b| b.is_empty() && b.depth == 0 && !b.quote)?;
        match block.kind {
            Kind::Heading(_) => Some((at.block, "Heading")),
            Kind::Text => Some((at.block, "Write, or type “/” for blocks")),
            _ => None,
        }
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for DocView<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        self.list.iter().map(|(list, _)| Tree::new(list)).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        match &self.list {
            Some((list, _)) => tree.diff_children(std::slice::from_ref(list)),
            None => tree.children.clear(),
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, _renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let State { page, writer } = tree.state.downcast_mut::<State>();
        let width = limits.max().width;
        page.lay(self.face, self.sheet.blocks(), width);
        writer.laid(self.paper);
        layout::Node::new(Size::new(width, (page.height + self.below).max(self.least).max(limits.min().height)))
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, _renderer: &iced::Renderer, operation: &mut dyn Operation) {
        let State { page, writer } = tree.state.downcast_mut::<State>();
        let caret = writer.caret(page, self.sheet.caret()) + (layout.bounds().position() - Point::ORIGIN);
        operation.focusable(Some(&ID), layout.bounds(), writer);
        operation.container(Some(&CARET), Rectangle { y: caret.y - 12.0, height: caret.height + 24.0, ..caret });
    }

    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, _renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, M>, viewport: &Rectangle) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        let over = cursor.position_in(bounds);
        // The list of blocks, and what is no place in the text, come before that.
        let first = match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => over.and_then(|p| self.thing(state, p)),
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) if state.writer.is_focused() => self.listed(key, *modifiers),
            _ => None,
        };
        if let Some(tell) = first {
            state.writer.focus();
            shell.publish((self.tell)(tell));
            shell.capture_event();
            shell.request_redraw();
            return;
        }
        state.writer.hears(&self.desk(), &state.page, event, over, cursor, bounds, viewport, clipboard, shell);
    }

    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, _viewport: &Rectangle, _renderer: &iced::Renderer) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        match cursor.position_in(layout.bounds()) {
            None => mouse::Interaction::None,
            Some(p) if self.thing(state, p).is_some() => mouse::Interaction::Pointer,
            Some(_) => mouse::Interaction::Text,
        }
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, _theme: &iced::Theme, _style: &renderer::Style, layout: Layout<'_>, _cursor: mouse::Cursor, viewport: &Rectangle) {
        let state = tree.state.downcast_ref::<State>();
        let (t, page) = (self.t, &state.page);
        let origin = layout.bounds().position() - Point::ORIGIN;
        let (top, end) = (viewport.y - origin.y, viewport.y + viewport.height - origin.y);
        for bar in page.bars.iter().filter(|bar| bar.y < end && bar.y + bar.height > top) {
            renderer.fill_quad(renderer::Quad { bounds: *bar + origin, border: Border { radius: (BAR / 2.0).into(), ..Border::default() }, ..Default::default() }, t.border);
        }
        let marked = self.sheet.marked();
        for (i, laid) in page.blocks.iter().enumerate() {
            if laid.area.y > end || laid.area.y + laid.area.height < top {
                continue;
            }
            let chosen = marked.filter(|(from, to)| (from.block..=to.block).contains(&i)).map(|(from, to)| {
                let start = if i == from.block { from.byte } else { 0 };
                (start, if i == to.block { to.byte } else { laid.text.len() }, i < to.block)
            });
            self.block(laid, chosen, origin, renderer, viewport);
        }
        if !state.writer.composes()
            && let Some((block, words)) = self.hint()
            && let Some(laid) = page.blocks.get(block)
        {
            let mut words = self.label(words.into(), laid.cast.size, laid.cast.line, text::Alignment::Default);
            if matches!(laid.block.kind, Kind::Heading(_)) {
                words.font = uifont::semibold();
            }
            renderer.fill_text(words, laid.corner + origin, Color { a: 0.65 * t.muted_foreground.a, ..t.muted_foreground }, *viewport);
        }
        if state.writer.shows() && marked.is_none() {
            let at = self.sheet.caret();
            let line = state.writer.caret(page, at);
            let size = page.blocks.get(at.block).map_or(self.face.em, |laid| laid.cast.size);
            let (width, height) = ((size / 11.0).max(1.0), 1.21 * size);
            let caret = Rectangle { x: line.x - width / 2.0, y: line.y + (line.height - height) / 2.0, width, height };
            renderer.fill_quad(renderer::Quad { bounds: caret + origin, ..Default::default() }, t.primary);
        }
    }

    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, _renderer: &iced::Renderer, _viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        let state = tree.state.downcast_ref::<State>();
        let slash = self.sheet.slash().filter(|_| state.writer.is_focused())?;
        let line = state.writer.caret(&state.page, slash.at) + (layout.bounds().position() - Point::ORIGIN) + translation;
        let (content, _) = self.list.as_mut()?;
        Some(overlay::Element::new(Box::new(List { content, tree: tree.children.first_mut()?, line })))
    }
}

impl<'a, M: 'a> From<DocView<'a, M>> for Element<'a, M> {
    fn from(view: DocView<'a, M>) -> Self {
        Element::new(view)
    }
}

/// The list of blocks, under the line it was asked for in.
struct List<'a, 'b, M> {
    content: &'b mut Element<'a, M>,
    tree: &'b mut Tree,
    line: Rectangle,
}

impl<M> overlay::Overlay<M, iced::Theme, iced::Renderer> for List<'_, '_, M> {
    fn layout(&mut self, renderer: &iced::Renderer, window: Size) -> layout::Node {
        let limits = layout::Limits::new(Size::ZERO, Size::new((window.width - 2.0 * EDGE).max(0.0), (window.height - 2.0 * EDGE).max(0.0)));
        let node = self.content.as_widget_mut().layout(self.tree, renderer, &limits);
        let at = place(self.line, node.size(), window);
        node.move_to(at)
    }

    fn draw(&self, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor) {
        self.content.as_widget().draw(self.tree, renderer, theme, style, layout, cursor, &layout.bounds());
    }

    fn operate(&mut self, layout: Layout<'_>, renderer: &iced::Renderer, operation: &mut dyn Operation) {
        self.content.as_widget_mut().operate(self.tree, layout, renderer, operation);
    }

    fn update(&mut self, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, M>) {
        self.content.as_widget_mut().update(self.tree, event, layout, cursor, renderer, clipboard, shell, &layout.bounds());
        // The document keeps the focus.
        if matches!(event, Event::Mouse(mouse::Event::ButtonPressed(_))) && cursor.is_over(layout.bounds()) {
            shell.capture_event();
        }
    }

    fn mouse_interaction(&self, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &iced::Renderer) -> mouse::Interaction {
        let inner = self.content.as_widget().mouse_interaction(self.tree, layout, cursor, &layout.bounds(), renderer);
        if inner == mouse::Interaction::None && cursor.is_over(layout.bounds()) { mouse::Interaction::Idle } else { inner }
    }
}

/// Under the line, or over it where there is more room.
fn place(line: Rectangle, list: Size, window: Size) -> Point {
    let x = line.x.min(window.width - list.width - EDGE).max(EDGE);
    let (under, over) = (line.y + line.height + GAP, line.y - GAP - list.height);
    let fits = under + list.height <= window.height - EDGE;
    let y = if fits || line.y < window.height - line.y - line.height { under } else { over };
    Point::new(x, y.min(window.height - list.height - EDGE).max(EDGE))
}
