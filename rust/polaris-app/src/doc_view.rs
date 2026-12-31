//! The editor of a document (`DocPage.tsx` of the Electron app, which uses Tiptap): blocks one
//! under another, written and formatted in place.
//!
//! What a document is and what is done to it is `polaris_core::docs`. Here its blocks are laid
//! out (`lay`) and drawn, and the keys (`keys`) and the pointer turned into acts, which the page
//! around it hands to the sheet. The same editor writes plain texts, such as the file of a skill,
//! and shows those that can only be read.

use crate::theme::Tokens;
use crate::uifont;
use iced::advanced::input_method::{self, InputMethod};
use iced::advanced::layout::{self, Layout};
use iced::advanced::mouse::click::{self, Click};
use iced::advanced::text::{self, LineHeight, Renderer as _, Shaping, Wrapping};
use iced::advanced::widget::operation::{Focusable, Operation};
use iced::advanced::widget::{self, Tree, tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, clipboard, overlay, renderer};
use iced::keyboard::{self, Key, Modifiers, key::Named};
use iced::{Border, Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Size, Vector, mouse, window};
use keys::Paper;
use lay::{BAR, Face, Laid, Page, Sign};
use polaris_core::docs::{Act, At, Kind, Reach, Sheet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

mod keys;
mod lay;

/// The name of the editor, for giving it the focus, and that of its caret, for the list the
/// document scrolls in.
pub const ID: widget::Id = widget::Id::new("doc-text");
pub const CARET: widget::Id = widget::Id::new("doc-caret");

/// So long is the caret there and away.
const BLINK: Duration = Duration::from_millis(500);

/// So often a selection goes on that is pulled over the edge of the page.
const PULL: Duration = Duration::from_millis(50);

/// The room between the caret and the list of blocks, and between that and the window's edge.
const GAP: f32 = 6.0;
const EDGE: f32 = 8.0;

/// What has the focus here: its keys go before the app's shortcuts.
static FOCUS: Mutex<Option<Paper>> = Mutex::new(None);

/// Whether a key belongs to the document that is being written.
pub fn takes(key: &Key, physical: keyboard::key::Physical, held: Modifiers, text: Option<&str>) -> bool {
    let paper = *FOCUS.lock().unwrap();
    paper.is_some_and(|paper| keys::does(paper, key, physical, held, text).is_some())
}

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

/// What a drag selects by, and what it began with.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    Letters,
    /// Whole words or blocks: from here to there at least.
    Pieces { block: bool, from: At, to: At },
}

struct State {
    page: Page,
    paper: Paper,
    focused: bool,
    /// Another window is in front.
    away: bool,
    since: Instant,
    now: Instant,
    keys: Modifiers,
    click: Option<Click>,
    held: Option<Held>,
    pulled: Instant,
    /// Where the pointer was last, in the window, and how far the page is from there.
    pointer: Option<Point>,
    lift: f32,
    /// How far in the caret wants to be on its way over short lines.
    goal: Option<f32>,
    /// The caret is at this place, but at the end of the line before.
    back: Option<At>,
    /// Where it will be when what was told is done.
    ahead: Option<At>,
    /// The sheet's moves that were seen.
    moves: u64,
    preedit: Option<input_method::Preedit>,
}

impl State {
    fn new() -> State {
        let now = Instant::now();
        State {
            page: Page::default(),
            paper: Paper::Document,
            focused: false,
            away: false,
            since: now,
            now,
            keys: Modifiers::empty(),
            click: None,
            held: None,
            pulled: now,
            pointer: None,
            lift: 0.0,
            goal: None,
            back: None,
            ahead: None,
            moves: 0,
            preedit: None,
        }
    }

    /// The half of its blinking in which the caret is away.
    fn off(&self) -> bool {
        self.now.saturating_duration_since(self.since).as_millis() / BLINK.as_millis() % 2 == 1
    }

    /// Where the caret stands on the page.
    fn caret(&self, at: At) -> Rectangle {
        self.page.caret(at, self.back == Some(at))
    }

    /// The place in the document of the window's point `p`.
    fn within(&self, p: Point, bounds: Rectangle, viewport: &Rectangle) -> Point {
        Point::new(p.x - bounds.x, p.y + viewport.y - self.lift - bounds.y)
    }
}

impl Focusable for State {
    fn is_focused(&self) -> bool {
        self.focused
    }

    fn focus(&mut self) {
        self.focused = true;
        (self.since, self.now) = (Instant::now(), Instant::now());
        *FOCUS.lock().unwrap() = Some(self.paper);
    }

    fn unfocus(&mut self) {
        if std::mem::take(&mut self.focused) {
            (self.preedit, self.held) = (None, None);
            *FOCUS.lock().unwrap() = None;
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.unfocus();
    }
}

impl<M> DocView<'_, M> {
    fn act(&self, act: Act, shell: &mut Shell<'_, M>) {
        shell.publish((self.tell)(Tell::Act(act)));
    }

    /// The caret goes to a place it was seen at.
    fn go(&self, state: &mut State, (at, back): (At, bool), mark: bool, shell: &mut Shell<'_, M>) {
        (state.back, state.ahead) = (back.then_some(at), Some(at));
        self.act(Act::To { at, mark }, shell);
    }

    fn end(&self) -> At {
        let block = self.sheet.blocks().len().saturating_sub(1);
        At { block, byte: self.sheet.blocks().get(block).map_or(0, |b| b.len()) }
    }

    /// What was pressed; whether that was for the document.
    fn press(&self, state: &mut State, key: &Key, physical: keyboard::key::Physical, held: Modifiers, text: Option<&str>, height: f32, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, M>) -> bool {
        use keys::Does;
        if let (Some((_, rows)), Key::Named(named), true) = (&self.list, key, held.is_empty()) {
            let tell = match named {
                Named::ArrowDown => Some(Tell::Choose(1)),
                Named::ArrowUp => Some(Tell::Choose(-1)),
                Named::Enter | Named::Tab if *rows > 0 => Some(Tell::Pick),
                Named::Escape => Some(Tell::Act(Act::Shut)),
                _ => None,
            };
            if let Some(tell) = tell {
                shell.publish((self.tell)(tell));
                return true;
            }
        }
        let Some(does) = keys::does(self.paper, key, physical, held, text) else { return false };
        let at = state.ahead.unwrap_or(self.sheet.caret());
        let line = state.caret(at);
        if !matches!(does, Does::Line { .. } | Does::Page { .. }) {
            state.goal = None;
        }
        match does {
            Does::Act(act) => {
                (state.back, state.ahead) = (None, None);
                self.act(act, shell);
            }
            Does::Copy | Does::Cut => {
                if let Some(words) = self.sheet.copied() {
                    clipboard.write(clipboard::Kind::Standard, words);
                    if does == Does::Cut {
                        self.act(Act::Erase { back: true, reach: Reach::Letter }, shell);
                    }
                }
            }
            Does::Paste { plain } => {
                if let Some(text) = clipboard.read(clipboard::Kind::Standard) {
                    self.act(Act::Paste { text, plain }, shell);
                }
            }
            Does::Line { down, mark } => {
                let goal = *state.goal.get_or_insert(line.x);
                match state.page.beside(at, state.back == Some(at), down, goal) {
                    Some(place) => self.go(state, place, mark, shell),
                    None if down => self.go(state, (self.end(), false), mark, shell),
                    None if mark => self.go(state, (At::default(), false), mark, shell),
                    None => shell.publish((self.tell)(Tell::Above)),
                }
            }
            Does::Page { down, mark } => {
                let goal = *state.goal.get_or_insert(line.x);
                let y = line.center_y() + if down { height } else { -height };
                let place = if y < 0.0 { (At::default(), false) } else if y > state.page.height { (self.end(), false) } else { state.page.hit(Point::new(goal, y)) };
                self.go(state, place, mark, shell);
            }
            Does::Edge { end, mark } => {
                let place = state.page.edge(at, state.back == Some(at), end);
                self.go(state, place, mark, shell);
            }
            Does::Whole { end, mark } => self.go(state, (if end { self.end() } else { At::default() }, false), mark, shell),
            Does::Clear => {
                if self.sheet.marked().is_none() {
                    let (from, _) = state.page.edge(at, state.back == Some(at), false);
                    if from != at {
                        self.act(Act::To { at: from, mark: true }, shell);
                    }
                }
                self.act(Act::Erase { back: true, reach: Reach::Letter }, shell);
            }
            Does::Save => shell.publish((self.tell)(Tell::Save)),
            Does::Leave => state.unfocus(),
        }
        true
    }

    /// A press on the page at `p`.
    fn click(&self, state: &mut State, p: Point, shell: &mut Shell<'_, M>) {
        state.goal = None;
        if let Some(block) = state.page.tick(p) {
            return self.act(Act::Tick(block), shell);
        }
        if state.keys.command()
            && let Some(link) = state.page.link(p)
        {
            return shell.publish((self.tell)(Tell::Open(link)));
        }
        let click = Click::new(p, mouse::Button::Left, state.click);
        state.click = Some(click);
        // Under the last block it is the end.
        let (at, back) = if p.y > state.page.height { (self.end(), false) } else { state.page.hit(p) };
        let piece = match click.kind() {
            click::Kind::Single => None,
            click::Kind::Double => Some((false, state.page.word(at, back))),
            click::Kind::Triple => Some((true, self.whole(at))),
        };
        match piece {
            Some((block, (from, to))) if from != to => {
                state.held = Some(Held::Pieces { block, from, to });
                (state.back, state.ahead) = (None, None);
                self.act(Act::Mark { from, to }, shell);
            }
            _ => {
                state.held = Some(Held::Letters);
                self.go(state, (at, back), state.keys.shift(), shell);
            }
        }
    }

    /// The block around a place.
    fn whole(&self, at: At) -> (At, At) {
        (At { byte: 0, ..at }, At { byte: self.sheet.blocks().get(at.block).map_or(0, |b| b.len()), ..at })
    }

    /// A selection is pulled on to `p`.
    fn pull(&self, state: &mut State, held: Held, p: Point, shell: &mut Shell<'_, M>) {
        let (at, back) = state.page.hit(p);
        match held {
            Held::Letters => {
                if at != state.ahead.unwrap_or(self.sheet.caret()) {
                    self.go(state, (at, back), true, shell);
                }
            }
            Held::Pieces { block, from, to } => {
                let (first, last) = if block { self.whole(at) } else { state.page.word(at, back) };
                let (from, to) = if first < from { (to, first) } else { (from, last.max(to)) };
                if Some((from.min(to), from.max(to))) != self.sheet.marked() || self.sheet.caret() != to {
                    self.act(Act::Mark { from, to }, shell);
                }
            }
        }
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
        tree::State::new(State::new())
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
        let state = tree.state.downcast_mut::<State>();
        let width = limits.max().width;
        state.page.lay(self.face, self.sheet.blocks(), width);
        state.ahead = None;
        if state.paper != self.paper {
            state.paper = self.paper;
            if state.focused {
                state.focus();
            }
        }
        layout::Node::new(Size::new(width, (state.page.height + self.below).max(self.least).max(limits.min().height)))
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, _renderer: &iced::Renderer, operation: &mut dyn Operation) {
        let state = tree.state.downcast_mut::<State>();
        let origin = layout.bounds().position() - Point::ORIGIN;
        let caret = state.caret(self.sheet.caret()) + origin;
        operation.focusable(Some(&ID), layout.bounds(), state);
        operation.container(Some(&CARET), Rectangle { y: caret.y - 12.0, height: caret.height + 24.0, ..caret });
    }

    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, _renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, M>, viewport: &Rectangle) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        match event {
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                state.pointer = Some(*position);
                if let Some(p) = cursor.position() {
                    state.lift = viewport.y - (p.y - position.y);
                }
                if let Some(held) = state.held {
                    self.pull(state, held, state.within(*position, bounds, viewport), shell);
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => match cursor.position_in(bounds) {
                Some(p) => {
                    if !state.focused {
                        state.focus();
                    }
                    self.click(state, p, shell);
                    shell.capture_event();
                    shell.request_redraw();
                }
                None => {
                    if state.focused {
                        state.unfocus();
                        shell.request_redraw();
                    }
                }
            },
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => state.held = None,
            Event::Keyboard(keyboard::Event::ModifiersChanged(held)) => state.keys = *held,
            Event::Keyboard(keyboard::Event::KeyPressed { key, physical_key, modifiers, text, .. }) if state.focused => {
                if self.press(state, key, *physical_key, *modifiers, text.as_deref(), 0.9 * viewport.height, clipboard, shell) {
                    (state.since, state.now) = (Instant::now(), Instant::now());
                    shell.capture_event();
                    shell.request_redraw();
                }
            }
            Event::InputMethod(event) if state.focused && self.paper != Paper::Fixed => {
                match event {
                    input_method::Event::Opened => state.preedit = Some(input_method::Preedit::new()),
                    input_method::Event::Closed => state.preedit = None,
                    input_method::Event::Preedit(words, range) => {
                        state.preedit = Some(input_method::Preedit { content: words.clone(), selection: range.clone(), text_size: Some(Pixels(self.face.em)) });
                    }
                    input_method::Event::Commit(words) => {
                        (state.goal, state.back, state.ahead) = (None, None, None);
                        self.act(Act::Type(words.clone()), shell);
                        shell.capture_event();
                    }
                }
                shell.request_redraw();
            }
            Event::Window(window::Event::Unfocused) => {
                state.away = true;
                state.keys = Modifiers::empty();
                shell.request_redraw();
            }
            Event::Window(window::Event::Focused) => {
                state.away = false;
                (state.since, state.now) = (Instant::now(), Instant::now());
                shell.request_redraw();
            }
            Event::Window(window::Event::RedrawRequested(now)) => {
                state.now = *now;
                if state.moves != self.sheet.moves() {
                    (state.moves, state.since) = (self.sheet.moves(), *now);
                }
                if state.focused && !state.away && self.paper != Paper::Fixed {
                    let beats = now.saturating_duration_since(state.since).as_millis() / BLINK.as_millis() + 1;
                    shell.request_redraw_at(state.since + BLINK * beats as u32);
                    let caret = state.caret(self.sheet.caret()) + (bounds.position() - Point::ORIGIN);
                    shell.request_input_method(&InputMethod::Enabled {
                        cursor: Rectangle { width: 1.0, ..caret },
                        purpose: input_method::Purpose::Normal,
                        preedit: state.preedit.as_ref().map(input_method::Preedit::as_ref),
                    });
                }
                // A selection that is pulled over the edge goes on there.
                if let (Some(held), Some(position)) = (state.held, state.pointer) {
                    let p = state.within(position, bounds, viewport);
                    let y = p.y + bounds.y;
                    if y < viewport.y || y > viewport.y + viewport.height {
                        if now.saturating_duration_since(state.pulled) >= PULL {
                            state.pulled = *now;
                            self.pull(state, held, p, shell);
                        }
                        shell.request_redraw_at(*now + PULL);
                    }
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, _viewport: &Rectangle, _renderer: &iced::Renderer) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        match cursor.position_in(layout.bounds()) {
            None => mouse::Interaction::None,
            Some(p) if state.page.tick(p).is_some() || (state.keys.command() && state.page.link(p).is_some()) => mouse::Interaction::Pointer,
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
        if state.preedit.as_ref().is_none_or(|p| p.content.is_empty())
            && let Some((block, words)) = self.hint()
            && let Some(laid) = page.blocks.get(block)
        {
            let mut words = self.label(words.into(), laid.cast.size, laid.cast.line, text::Alignment::Default);
            if matches!(laid.block.kind, Kind::Heading(_)) {
                words.font = uifont::semibold();
            }
            renderer.fill_text(words, laid.corner + origin, Color { a: 0.65 * t.muted_foreground.a, ..t.muted_foreground }, *viewport);
        }
        if state.focused && !state.away && !state.off() && marked.is_none() && self.paper != Paper::Fixed {
            let at = self.sheet.caret();
            let line = state.caret(at);
            let size = page.blocks.get(at.block).map_or(self.face.em, |laid| laid.cast.size);
            let (width, height) = ((size / 11.0).max(1.0), 1.21 * size);
            let caret = Rectangle { x: line.x - width / 2.0, y: line.y + (line.height - height) / 2.0, width, height };
            renderer.fill_quad(renderer::Quad { bounds: caret + origin, ..Default::default() }, t.primary);
        }
    }

    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, _renderer: &iced::Renderer, _viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        let state = tree.state.downcast_ref::<State>();
        let slash = self.sheet.slash().filter(|_| state.focused)?;
        let line = state.caret(slash.at) + (layout.bounds().position() - Point::ORIGIN) + translation;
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
