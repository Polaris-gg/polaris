//! The one who writes: the focus, the caret, and what is selected by the keys and the pointer, with
//! the input method. The words can be laid out by anything that knows where they stand
//! ([`Ground`]): the page of a document, or the numbered lines of a file
//! (`diff_view/writing.rs`).

use super::keys::{self, Does, Paper};
use super::Tell;
use iced::advanced::input_method::{self, InputMethod};
use iced::advanced::mouse::click::{self, Click};
use iced::advanced::widget::operation::Focusable;
use iced::advanced::{Clipboard, Shell, clipboard};
use iced::keyboard::{self, Key, Modifiers};
use iced::{Event, Pixels, Point, Rectangle, mouse, window};
use polaris_core::docs::{Act, At, Reach, Sheet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// So long is the caret there and away.
const BLINK: Duration = Duration::from_millis(500);

/// So often a selection goes on that is pulled over the edge of the page.
const PULL: Duration = Duration::from_millis(50);

/// Who has the focus, and in what: the keys go there before they are the app's shortcuts.
static FOCUS: Mutex<Option<(u64, Paper)>> = Mutex::new(None);

/// Whether a key belongs to the text that is being written.
pub fn takes(key: &Key, physical: keyboard::key::Physical, held: Modifiers, text: Option<&str>) -> bool {
    let paper = *FOCUS.lock().unwrap();
    paper.is_some_and(|(_, paper)| keys::does(paper, key, physical, held, text).is_some())
}

/// Where the words stand. A place comes with whether it is the end of a line that goes on in the
/// next one, or, for a press, whether the letter before it was hit.
pub trait Ground {
    fn hit(&self, p: Point) -> (At, bool);
    /// The line of the caret: how high it is, and how far in the caret stands.
    fn caret(&self, at: At, back: bool) -> Rectangle;
    /// The place above or below the caret, as far in as `goal`.
    fn beside(&self, at: At, back: bool, down: bool, goal: f32) -> Option<(At, bool)>;
    /// The beginning or the end of the caret's line.
    fn edge(&self, at: At, back: bool, end: bool) -> (At, bool);
    /// The word there, as a double click takes it.
    fn word(&self, at: At, back: bool) -> (At, At);
    fn height(&self) -> f32;
    /// How far the lines are moved to the side.
    fn aside(&self) -> f32 {
        0.0
    }
}

/// What is written, and who is told what to do with it.
pub struct Desk<'a, M> {
    pub sheet: &'a Sheet,
    pub paper: Paper,
    pub tell: &'a dyn Fn(Tell) -> M,
    /// The size of the words.
    pub size: f32,
}

impl<M> Desk<'_, M> {
    fn act(&self, act: Act, shell: &mut Shell<'_, M>) {
        shell.publish((self.tell)(Tell::Act(act)));
    }

    fn end(&self) -> At {
        let block = self.sheet.blocks().len().saturating_sub(1);
        At { block, byte: self.sheet.blocks().get(block).map_or(0, |b| b.len()) }
    }

    /// The block around a place.
    fn whole(&self, at: At) -> (At, At) {
        (At { byte: 0, ..at }, At { byte: self.sheet.blocks().get(at.block).map_or(0, |b| b.len()), ..at })
    }
}

/// What a drag selects by, and what it began with.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    Letters,
    /// Whole words or blocks: from here to there at least.
    Pieces { block: bool, from: At, to: At },
}

pub struct Writer {
    /// Tells it from the others.
    id: u64,
    paper: Paper,
    focused: bool,
    /// Another window is in front.
    away: bool,
    since: Instant,
    now: Instant,
    pub keys: Modifiers,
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

impl Default for Writer {
    fn default() -> Self {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let now = Instant::now();
        Writer {
            id: COUNT.fetch_add(1, Ordering::Relaxed),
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
}

impl Focusable for Writer {
    fn is_focused(&self) -> bool {
        self.focused
    }

    fn focus(&mut self) {
        self.focused = true;
        self.beat();
        *FOCUS.lock().unwrap() = Some((self.id, self.paper));
    }

    fn unfocus(&mut self) {
        if std::mem::take(&mut self.focused) {
            (self.preedit, self.held) = (None, None);
            // (Another one may have it by now.)
            FOCUS.lock().unwrap().take_if(|(id, _)| *id == self.id);
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.unfocus();
    }
}

impl Writer {
    /// The caret is there for the next half second.
    pub fn beat(&mut self) {
        (self.since, self.now) = (Instant::now(), Instant::now());
    }

    /// The words were laid out, for this kind of text.
    pub fn laid(&mut self, paper: Paper) {
        self.ahead = None;
        if self.paper != paper {
            self.paper = paper;
            if self.focused {
                self.focus();
            }
        }
    }

    /// The half of its blinking in which the caret is away.
    fn off(&self) -> bool {
        self.now.saturating_duration_since(self.since).as_millis() / BLINK.as_millis() % 2 == 1
    }

    /// Whether the caret is to be drawn.
    pub fn shows(&self) -> bool {
        self.focused && !self.away && !self.off() && self.paper != Paper::Fixed
    }

    /// Something is being put together with the input method.
    pub fn composes(&self) -> bool {
        self.preedit.as_ref().is_some_and(|p| !p.content.is_empty())
    }

    /// Where the caret stands on the ground.
    pub fn caret(&self, ground: &impl Ground, at: At) -> Rectangle {
        ground.caret(at, self.back == Some(at))
    }

    /// The place on the ground of the window's point `p`.
    fn within(&self, p: Point, bounds: Rectangle, viewport: &Rectangle) -> Point {
        Point::new(p.x - bounds.x, p.y + viewport.y - self.lift - bounds.y)
    }

    /// The caret goes to a place it was seen at.
    fn go<M>(&mut self, desk: &Desk<'_, M>, (at, back): (At, bool), mark: bool, shell: &mut Shell<'_, M>) {
        (self.back, self.ahead) = (back.then_some(at), Some(at));
        desk.act(Act::To { at, mark }, shell);
    }

    /// What was pressed; whether that was for the text.
    #[allow(clippy::too_many_arguments)]
    fn press<M>(&mut self, desk: &Desk<'_, M>, ground: &impl Ground, key: &Key, physical: keyboard::key::Physical, held: Modifiers, text: Option<&str>, height: f32, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, M>) -> bool {
        let Some(does) = keys::does(desk.paper, key, physical, held, text) else { return false };
        let at = self.ahead.unwrap_or(desk.sheet.caret());
        let line = self.caret(ground, at);
        let aside = ground.aside();
        if !matches!(does, Does::Line { .. } | Does::Page { .. }) {
            self.goal = None;
        }
        match does {
            Does::Act(act) => {
                (self.back, self.ahead) = (None, None);
                desk.act(act, shell);
            }
            Does::Copy | Does::Cut => {
                if let Some(words) = desk.sheet.copied() {
                    clipboard.write(clipboard::Kind::Standard, words);
                    if does == Does::Cut {
                        desk.act(Act::Erase { back: true, reach: Reach::Letter }, shell);
                    }
                }
            }
            Does::Paste { plain } => {
                if let Some(text) = clipboard.read(clipboard::Kind::Standard) {
                    desk.act(Act::Paste { text, plain }, shell);
                }
            }
            Does::Line { down, mark } => {
                let goal = *self.goal.get_or_insert(line.x + aside) - aside;
                match ground.beside(at, self.back == Some(at), down, goal) {
                    Some(place) => self.go(desk, place, mark, shell),
                    None if down => self.go(desk, (desk.end(), false), mark, shell),
                    None if mark => self.go(desk, (At::default(), false), mark, shell),
                    None => shell.publish((desk.tell)(Tell::Above)),
                }
            }
            Does::Page { down, mark } => {
                let goal = *self.goal.get_or_insert(line.x + aside) - aside;
                let y = line.center_y() + if down { height } else { -height };
                let place = if y < 0.0 { (At::default(), false) } else if y > ground.height() { (desk.end(), false) } else { ground.hit(Point::new(goal, y)) };
                self.go(desk, place, mark, shell);
            }
            Does::Edge { end, mark } => {
                let place = ground.edge(at, self.back == Some(at), end);
                self.go(desk, place, mark, shell);
            }
            Does::Whole { end, mark } => self.go(desk, (if end { desk.end() } else { At::default() }, false), mark, shell),
            Does::Clear => {
                if desk.sheet.marked().is_none() {
                    let (from, _) = ground.edge(at, self.back == Some(at), false);
                    if from != at {
                        desk.act(Act::To { at: from, mark: true }, shell);
                    }
                }
                desk.act(Act::Erase { back: true, reach: Reach::Letter }, shell);
            }
            Does::Save => shell.publish((desk.tell)(Tell::Save)),
            Does::Leave => self.unfocus(),
        }
        true
    }

    /// A press on the ground at `p`.
    fn click<M>(&mut self, desk: &Desk<'_, M>, ground: &impl Ground, p: Point, shell: &mut Shell<'_, M>) {
        self.goal = None;
        let click = Click::new(p, mouse::Button::Left, self.click);
        self.click = Some(click);
        // Under the last block it is the end.
        let (at, back) = if p.y > ground.height() { (desk.end(), false) } else { ground.hit(p) };
        let piece = match click.kind() {
            click::Kind::Single => None,
            click::Kind::Double => Some((false, ground.word(at, back))),
            click::Kind::Triple => Some((true, desk.whole(at))),
        };
        match piece {
            Some((block, (from, to))) if from != to => {
                self.held = Some(Held::Pieces { block, from, to });
                (self.back, self.ahead) = (None, None);
                desk.act(Act::Mark { from, to }, shell);
            }
            _ => {
                self.held = Some(Held::Letters);
                self.go(desk, (at, back), self.keys.shift(), shell);
            }
        }
    }

    /// A selection is pulled on to `p`.
    fn pull<M>(&mut self, desk: &Desk<'_, M>, ground: &impl Ground, held: Held, p: Point, shell: &mut Shell<'_, M>) {
        let (at, back) = ground.hit(p);
        match held {
            Held::Letters => {
                if at != self.ahead.unwrap_or(desk.sheet.caret()) {
                    self.go(desk, (at, back), true, shell);
                }
            }
            Held::Pieces { block, from, to } => {
                let (first, last) = if block { desk.whole(at) } else { ground.word(at, back) };
                let (from, to) = if first < from { (to, first) } else { (from, last.max(to)) };
                if Some((from.min(to), from.max(to))) != desk.sheet.marked() || desk.sheet.caret() != to {
                    desk.act(Act::Mark { from, to }, shell);
                }
            }
        }
    }

    /// Something happened in the window. `over`: the point of the ground under the pointer, unless
    /// what is there is no part of the text. `bounds`: where the ground is.
    #[allow(clippy::too_many_arguments)]
    pub fn hears<M>(&mut self, desk: &Desk<'_, M>, ground: &impl Ground, event: &Event, over: Option<Point>, cursor: mouse::Cursor, bounds: Rectangle, viewport: &Rectangle, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, M>) {
        match event {
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                self.pointer = Some(*position);
                if let Some(p) = cursor.position() {
                    self.lift = viewport.y - (p.y - position.y);
                }
                if let Some(held) = self.held {
                    self.pull(desk, ground, held, self.within(*position, bounds, viewport), shell);
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => match over {
                Some(p) => {
                    if !self.focused {
                        self.focus();
                    }
                    self.click(desk, ground, p, shell);
                    shell.capture_event();
                    shell.request_redraw();
                }
                None => {
                    if self.focused {
                        self.unfocus();
                        shell.request_redraw();
                    }
                }
            },
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => self.held = None,
            Event::Keyboard(keyboard::Event::ModifiersChanged(held)) => self.keys = *held,
            Event::Keyboard(keyboard::Event::KeyPressed { key, physical_key, modifiers, text, .. }) if self.focused => {
                if self.press(desk, ground, key, *physical_key, *modifiers, text.as_deref(), 0.9 * viewport.height, clipboard, shell) {
                    self.beat();
                    shell.capture_event();
                    shell.request_redraw();
                }
            }
            Event::InputMethod(event) if self.focused && desk.paper != Paper::Fixed => {
                match event {
                    input_method::Event::Opened => self.preedit = Some(input_method::Preedit::new()),
                    input_method::Event::Closed => self.preedit = None,
                    input_method::Event::Preedit(words, range) => {
                        self.preedit = Some(input_method::Preedit { content: words.clone(), selection: range.clone(), text_size: Some(Pixels(desk.size)) });
                    }
                    input_method::Event::Commit(words) => {
                        (self.goal, self.back, self.ahead) = (None, None, None);
                        desk.act(Act::Type(words.clone()), shell);
                        shell.capture_event();
                    }
                }
                shell.request_redraw();
            }
            Event::Window(window::Event::Unfocused) => {
                self.away = true;
                self.keys = Modifiers::empty();
                shell.request_redraw();
            }
            Event::Window(window::Event::Focused) => {
                self.away = false;
                self.beat();
                shell.request_redraw();
            }
            Event::Window(window::Event::RedrawRequested(now)) => {
                self.now = *now;
                if self.moves != desk.sheet.moves() {
                    (self.moves, self.since) = (desk.sheet.moves(), *now);
                }
                if self.focused && !self.away && desk.paper != Paper::Fixed {
                    let beats = now.saturating_duration_since(self.since).as_millis() / BLINK.as_millis() + 1;
                    shell.request_redraw_at(self.since + BLINK * beats as u32);
                    let caret = self.caret(ground, desk.sheet.caret()) + (bounds.position() - Point::ORIGIN);
                    shell.request_input_method(&InputMethod::Enabled {
                        cursor: Rectangle { width: 1.0, ..caret },
                        purpose: input_method::Purpose::Normal,
                        preedit: self.preedit.as_ref().map(input_method::Preedit::as_ref),
                    });
                }
                // A selection that is pulled over the edge goes on there.
                if let (Some(held), Some(position)) = (self.held, self.pointer) {
                    let p = self.within(position, bounds, viewport);
                    let y = p.y + bounds.y;
                    if y < viewport.y || y > viewport.y + viewport.height {
                        if now.saturating_duration_since(self.pulled) >= PULL {
                            self.pulled = *now;
                            self.pull(desk, ground, held, p, shell);
                        }
                        shell.request_redraw_at(*now + PULL);
                    }
                }
            }
            _ => {}
        }
    }
}
