//! A page as it is seen and used: the pictures the browser takes of it, and the keys and the mouse
//! for it. The browser is `polaris_core::browser`; which pages there are and what stands around
//! them is `browser_tab.rs`.

use crate::browser_tab::pulled_size;
use crate::icons::icon;
use crate::page_keys;
use crate::theme::Tokens;
use crate::ui::fade;
use iced::advanced::image::{FilterMethod, Handle, Image, Renderer as _};
use iced::advanced::input_method::{self, InputMethod};
use iced::advanced::layout::{self, Layout};
use iced::advanced::mouse::click::{self, Click};
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::operation::Focusable;
use iced::advanced::widget::{Id, Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, clipboard};
use iced::{Color, Element, Event, Length, Point, Rectangle, Size, keyboard, mouse, window};
use polaris_core::browser::{Browser, Button, Held, Key, Mouse, Tool, View};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// A picture is drawn in parts of this size: where little of a page changes, little is new. One is
/// small enough for the graphics card to have it in the same frame (`MAX_SYNC_SIZE` of iced's).
const PART: (u32, u32) = (512, 256);
/// While its place is pulled larger or smaller, a page follows this often.
const FOLLOW: Duration = Duration::from_millis(100);
/// Pixels of a page that a notch of the wheel goes.
const NOTCH: f32 = if cfg!(target_os = "macos") { 40.0 } else { 100.0 };
/// This much stays free beside and under a page of a device's size, which is pulled larger or
/// smaller there (`BROWSER_VIEWPORT_RESIZE_RAIL_SIZE`).
pub const RAIL: f32 = 10.0;

/// What was done on a page, for the app to act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// The thumb buttons of a mouse.
    Back,
    Forward,
    /// One of a device's size was pulled to this one.
    Size(u32, u32),
    /// Its parts are pointed at with this now, or not any more.
    Tool(Tool),
    Unmark,
}

/// The page that has the focus, and the one under the pointer: their numbers, 0 for none. What the
/// window hears outside of the widgets (`app.rs`, `hear_keys`) can ask no widget.
static FOCUS: AtomicU32 = AtomicU32::new(0);
static UNDER: AtomicU32 = AtomicU32::new(0);

/// The page that the keys go to, if they go to one.
pub fn focused() -> Option<u32> {
    Some(FOCUS.load(Ordering::Relaxed)).filter(|id| *id != 0)
}

/// Whether the pointer is over a page.
pub fn pointed() -> bool {
    UNDER.load(Ordering::Relaxed) != 0
}

/// What the focus is given to for the page with this number.
pub fn id(n: u32) -> Id {
    Id::from(format!("page-{n}"))
}

/// How a page looks now, cut into parts.
#[derive(Default)]
pub struct Canvas {
    size: (u32, u32),
    bytes: Vec<u8>,
    parts: Vec<(Rectangle<u32>, Handle)>,
}

impl Canvas {
    /// Takes in the next picture (four bytes a pixel). The parts that look the same stay.
    pub fn show(&mut self, size: (u32, u32), bytes: Vec<u8>) {
        if bytes.len() != size.0 as usize * size.1 as usize * 4 {
            return;
        }
        let other = self.size != size;
        if other {
            self.parts.clear();
        }
        let across = size.0.div_ceil(PART.0).max(1);
        for n in 0..across * size.1.div_ceil(PART.1) {
            let (x, y) = (n % across * PART.0, n / across * PART.1);
            let at = Rectangle { x, y, width: PART.0.min(size.0 - x), height: PART.1.min(size.1 - y) };
            let row = |y: u32| {
                let from = (y as usize * size.0 as usize + x as usize) * 4;
                from..from + at.width as usize * 4
            };
            if !other && (y..y + at.height).all(|y| self.bytes[row(y)] == bytes[row(y)]) {
                continue;
            }
            let part: Vec<u8> = (y..y + at.height).flat_map(|y| &bytes[row(y)]).copied().collect();
            let handle = Handle::from_rgba(at.width, at.height, part);
            if other { self.parts.push((at, handle)) } else { self.parts[n as usize].1 = handle }
        }
        (self.size, self.bytes) = (size, bytes);
    }

    /// The color of its last corner, for room that the page is not drawn for yet.
    fn ground(&self) -> Option<Color> {
        let [r, g, b, _] = *self.bytes.last_chunk::<4>()?;
        Some(Color::from_rgb8(r, g, b))
    }
}

/// What the window and the browser's side share of a page.
#[derive(Default)]
pub struct Stage {
    pub canvas: Mutex<Canvas>,
    /// Where it stands, and how large it is, once it was in sight.
    stand: Mutex<Option<Stand>>,
}

impl Stage {
    pub fn view(&self) -> Option<View> {
        self.stand.lock().unwrap().map(|stand| stand.view)
    }

    /// Where the page is in the window.
    pub fn bounds(&self) -> Option<Rectangle> {
        self.stand.lock().unwrap().map(|stand| stand.bounds())
    }

    /// Where something of the page is in the window.
    pub fn place(&self, [x, y, width, height]: [f32; 4]) -> Option<Rectangle> {
        let stand = (*self.stand.lock().unwrap())?;
        let k = stand.view.scale / stand.dots;
        Some(Rectangle { x: stand.corner.x / stand.dots + x * k, y: stand.corner.y / stand.dots + y * k, width: width * k, height: height * k })
    }
}

/// How large a page is in its place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// The size of a device. `None`: it fills its place.
    pub device: Option<(u32, u32)>,
    /// The proportion of its sides, where that is to stay.
    pub ratio: Option<f32>,
    pub zoom: f32,
}

/// Where a page stands, in pixels of the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stand {
    corner: Point,
    view: View,
    /// Pixels of the screen for one of the window.
    dots: f32,
}

impl Stand {
    fn new(bounds: Rectangle, dots: f32, fit: Fit) -> Stand {
        let snap = |v: f32| (v * dots).round();
        let corner = Point::new(snap(bounds.x), snap(bounds.y));
        let room = Size::new(snap(bounds.x + bounds.width) - corner.x, snap(bounds.y + bounds.height) - corner.y);
        let Some((wide, high)) = fit.device else {
            return Stand { corner, view: View::filling((room.width.max(1.0) as u32, room.height.max(1.0) as u32), dots * fit.zoom), dots };
        };
        // One that is larger than the room is shown smaller.
        let whole = Size::new(wide as f32 * fit.zoom * dots, high as f32 * fit.zoom * dots);
        let rail = RAIL * dots;
        let shrink = ((room.width - 2.0 * rail) / whole.width).min((room.height - rail) / whole.height).clamp(0.01, 1.0);
        let scale = dots * fit.zoom * shrink;
        let pixels = ((wide as f32 * scale).round().max(1.0), (high as f32 * scale).round().max(1.0));
        let middle = |room: f32, part: f32| ((room - part) / 2.0).round().max(0.0);
        let corner = Point::new(corner.x + middle(room.width, pixels.0), corner.y + middle(room.height - rail, pixels.1));
        Stand { corner, view: View { page: (wide, high), pixels: (pixels.0 as u32, pixels.1 as u32), scale }, dots }
    }

    /// The page in the window.
    fn bounds(&self) -> Rectangle {
        let (width, height) = self.view.pixels;
        Rectangle { x: self.corner.x, y: self.corner.y, width: width as f32, height: height as f32 } * (1.0 / self.dots)
    }

    /// A place of the window, in the picture.
    fn at(&self, p: Point) -> (f32, f32) {
        (p.x * self.dots - self.corner.x, p.y * self.dots - self.corner.y)
    }
}

/// Where a page of a device's size can be pulled (`BrowserViewportResizeHandles.tsx`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    LowerLeft,
    LowerRight,
    Left,
    Right,
    Lower,
}

impl Edge {
    const ALL: [Edge; 5] = [Edge::LowerLeft, Edge::LowerRight, Edge::Left, Edge::Right, Edge::Lower];

    /// Which way it makes the page wider (-1: to the left) and higher. 0: it does not.
    fn pulls(self) -> (f32, f32) {
        match self {
            Edge::LowerLeft => (-1.0, 1.0),
            Edge::LowerRight => (1.0, 1.0),
            Edge::Left => (-1.0, 0.0),
            Edge::Right => (1.0, 0.0),
            Edge::Lower => (0.0, 1.0),
        }
    }

    /// Its strip beside the page.
    fn strip(self, page: Rectangle) -> Rectangle {
        let (across, down) = self.pulls();
        let (x, width) = match across {
            -1.0 => (page.x - RAIL, RAIL),
            0.0 => (page.x, page.width),
            _ => (page.x + page.width, RAIL),
        };
        let (y, height) = if down > 0.0 { (page.y + page.height, RAIL) } else { (page.y, page.height) };
        Rectangle { x, y, width, height }
    }

    fn pointer(self) -> mouse::Interaction {
        match self {
            Edge::LowerLeft => mouse::Interaction::ResizingDiagonallyUp,
            Edge::LowerRight => mouse::Interaction::ResizingDiagonallyDown,
            Edge::Left | Edge::Right => mouse::Interaction::ResizingHorizontally,
            Edge::Lower => mouse::Interaction::ResizingVertically,
        }
    }

    fn draw(self, renderer: &mut iced::Renderer, page: Rectangle, ink: Color, clip: &Rectangle) {
        let middle = self.strip(page).center();
        let mut line = |x: f32, y: f32, width: f32, height: f32| {
            if let Some(bounds) = (Rectangle { x: middle.x + x, y: middle.y + y, width, height }).intersection(clip) {
                renderer.fill_quad(renderer::Quad { bounds, ..Default::default() }, ink);
            }
        };
        let corner = match self {
            Edge::Left | Edge::Right => {
                line(-1.5, -12.0, 1.0, 24.0);
                return line(0.5, -12.0, 1.0, 24.0);
            }
            Edge::Lower => {
                line(-12.0, -1.5, 24.0, 1.0);
                return line(-12.0, 0.5, 24.0, 1.0);
            }
            Edge::LowerLeft => "corner-left",
            Edge::LowerRight => "corner-right",
        };
        icon(corner, 12.0, ink).paint(renderer, Rectangle { x: middle.x - 6.0, y: middle.y - 6.0, width: 12.0, height: 12.0 }, clip);
    }
}

/// How long a side is after its end was pulled outward this far. While it fits its room it stands
/// in the middle of that, and grows on both sides (`resizeFromEndRail`).
fn pulled(long: f32, by: f32, room: f32) -> f32 {
    let end = if long < room { (room + long) / 2.0 } else { long } + by;
    if end <= room { end * 2.0 - room } else { end }
}

/// An edge that is held.
struct Pull {
    edge: Edge,
    /// Where it was grabbed.
    from: Point,
    /// The page's size then, pixels of the window for one of the page, and the page's room.
    size: (u32, u32),
    scale: f32,
    room: Size,
}

impl Pull {
    fn to(&self, p: Point, ratio: Option<f32>) -> (u32, u32) {
        let (across, down) = self.edge.pulls();
        let side = |long: u32, by: f32, room: f32| pulled(long as f32 * self.scale, by, room) / self.scale;
        let width = (across != 0.0).then(|| side(self.size.0, (p.x - self.from.x) * across, self.room.width));
        let height = (down != 0.0).then(|| side(self.size.1, (p.y - self.from.y) * down, self.room.height));
        pulled_size(self.size, (width, height), ratio)
    }
}

struct State {
    id: u32,
    focused: bool,
    /// How large the browser was last told that the page is, and when.
    told: Option<(View, Instant)>,
    keys: keyboard::Modifiers,
    /// The keys that are down: the page hears of each that it goes up again.
    down: Vec<Key>,
    click: Option<Click>,
    /// The buttons that were pressed on the page, with the number of the click.
    held: Vec<(mouse::Button, Button, u8)>,
    /// Where it was pressed last. What an input method shows goes there.
    pressed: Point,
    /// The edge under the pointer, and the one that is held.
    edge: Option<Edge>,
    pull: Option<Pull>,
}

impl State {
    fn new(id: u32) -> State {
        State { id, focused: false, told: None, keys: keyboard::Modifiers::empty(), down: vec![], click: None, held: vec![], pressed: Point::ORIGIN, edge: None, pull: None }
    }
}

impl Focusable for State {
    fn is_focused(&self) -> bool {
        self.focused
    }

    fn focus(&mut self) {
        self.focused = true;
        FOCUS.store(self.id, Ordering::Relaxed);
    }

    fn unfocus(&mut self) {
        if std::mem::take(&mut self.focused) {
            // Another one may have it by now.
            let _ = FOCUS.compare_exchange(self.id, 0, Ordering::Relaxed, Ordering::Relaxed);
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.unfocus();
        let _ = UNDER.compare_exchange(self.id, 0, Ordering::Relaxed, Ordering::Relaxed);
    }
}

/// A page in the window. It takes all the room it gets.
pub struct PageView<'a, M> {
    pub t: Tokens,
    pub id: u32,
    /// `None`: it is still starting.
    pub browser: Option<&'a Browser>,
    pub stage: &'a Stage,
    pub fit: Fit,
    /// How the pointer looks over it.
    pub pointer: mouse::Interaction,
    /// Its parts are pointed at: the keys are for that, and the page hears of none.
    pub marks: bool,
    pub tell: fn(u32, Act) -> M,
}

impl<'a, M: 'a> From<PageView<'a, M>> for Element<'a, M> {
    fn from(view: PageView<'a, M>) -> Self {
        Element::new(view)
    }
}

fn button(b: mouse::Button) -> Option<Button> {
    match b {
        mouse::Button::Left => Some(Button::Left),
        mouse::Button::Right => Some(Button::Right),
        mouse::Button::Middle => Some(Button::Middle),
        _ => None,
    }
}

/// So far a turn of the wheel goes on the page, to the right and down.
fn rolled(delta: mouse::ScrollDelta, shift: bool) -> (f32, f32) {
    let (x, y) = match delta {
        mouse::ScrollDelta::Lines { x, y } => (x * NOTCH, y * NOTCH),
        mouse::ScrollDelta::Pixels { x, y } => (x, y),
    };
    // With Shift the wheel goes sideways. A Mac says so itself.
    if shift && x == 0.0 && !cfg!(target_os = "macos") { (-y, 0.0) } else { (-x, -y) }
}

/// The selection in a text of an input method, in the units of a page's strings.
fn units(text: &str, range: Option<&std::ops::Range<usize>>) -> (usize, usize) {
    let count = |to: usize| text.get(..to).unwrap_or(text).encode_utf16().count();
    range.map_or_else(|| (count(text.len()), count(text.len())), |r| (count(r.start), count(r.end)))
}

impl<M> PageView<'_, M> {
    fn stand(&self, bounds: Rectangle) -> Stand {
        Stand::new(bounds, crate::bot::scale().max(0.5), self.fit)
    }

    /// Each frame: the size, and the keys and buttons the page would miss.
    fn beat(&self, state: &mut State, now: Instant, bounds: Rectangle, shell: &mut Shell<'_, M>) {
        let stand = self.stand(bounds);
        *self.stage.stand.lock().unwrap() = Some(stand);
        let Some(browser) = self.browser else { return state.told = None };
        match state.told {
            Some((view, _)) if view == stand.view => {}
            Some((_, at)) if now < at + FOLLOW => shell.request_redraw_at(at + FOLLOW),
            _ => {
                browser.fit(self.id, stand.view);
                state.told = Some((stand.view, now));
            }
        }
        if state.focused {
            let line = Rectangle::new(state.pressed, Size::new(1.0, 20.0));
            shell.request_input_method::<&str>(&InputMethod::Enabled { cursor: line, purpose: input_method::Purpose::Normal, preedit: None });
        } else {
            for key in state.down.drain(..) {
                browser.key(self.id, Key { down: false, again: false, text: None, held: Held::default(), ..key });
            }
        }
    }

    fn key(&self, state: &mut State, browser: &Browser, key: Key, clipboard: &mut dyn Clipboard) {
        // The browser has a clipboard of its own: what it pastes comes from the window's, and what
        // is copied it tells (`News::Copied`).
        let command = if cfg!(target_os = "macos") { key.held.meta } else { key.held.ctrl };
        if command && !key.held.alt && !key.held.shift && key.key == "v" {
            if let Some(words) = clipboard.read(clipboard::Kind::Standard).filter(|words| !words.is_empty()) {
                browser.paste(self.id, words);
            }
            return;
        }
        state.down.retain(|k| k.code != key.code);
        state.down.push(key.clone());
        browser.key(self.id, key);
    }

    /// Whether the pointer is at an edge of the page, or has one: then the page hears nothing.
    fn pulls(&self, state: &mut State, event: &mouse::Event, stand: Stand, room: Rectangle, cursor: mouse::Cursor, shell: &mut Shell<'_, M>) -> bool {
        let Some(size) = self.fit.device else {
            (state.edge, state.pull) = (None, None);
            return false;
        };
        let page = stand.bounds();
        match event {
            mouse::Event::CursorMoved { .. } => {
                if let (Some(pull), Some(p)) = (&state.pull, cursor.position()) {
                    let to = pull.to(p, self.fit.ratio);
                    if to != size {
                        shell.publish((self.tell)(self.id, Act::Size(to.0, to.1)));
                    }
                    return true;
                }
                let edge = if state.held.is_empty() { Edge::ALL.into_iter().find(|edge| cursor.is_over(edge.strip(page))) } else { None };
                if std::mem::replace(&mut state.edge, edge) != edge {
                    shell.request_redraw();
                }
                false
            }
            mouse::Event::ButtonPressed(mouse::Button::Left) if !shell.is_event_captured() => {
                let Some((edge, p)) = state.edge.zip(cursor.position()) else { return false };
                let room = Size::new((room.width - 2.0 * RAIL).max(1.0), (room.height - RAIL).max(1.0));
                state.pull = Some(Pull { edge, from: p, size, scale: stand.view.scale / stand.dots, room });
                shell.capture_event();
                shell.request_redraw();
                true
            }
            mouse::Event::ButtonReleased(mouse::Button::Left) if state.pull.take().is_some() => {
                shell.request_redraw();
                true
            }
            _ => state.pull.is_some(),
        }
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for PageView<'_, M> {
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

    fn layout(&mut self, _tree: &mut Tree, _renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, _renderer: &iced::Renderer, operation: &mut dyn Operation) {
        operation.focusable(Some(&id(self.id)), layout.bounds(), tree.state.downcast_mut::<State>());
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, _theme: &iced::Theme, _style: &renderer::Style, layout: Layout<'_>, _cursor: mouse::Cursor, viewport: &Rectangle) {
        let bounds = layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else { return };
        let stand = self.stand(bounds);
        let (ground, parts) = {
            let canvas = self.stage.canvas.lock().unwrap();
            (canvas.ground(), canvas.parts.clone())
        };
        let fill = |renderer: &mut iced::Renderer, at: Rectangle, color: Color| {
            if let Some(bounds) = at.intersection(&clip) {
                renderer.fill_quad(renderer::Quad { bounds, ..Default::default() }, color);
            }
        };
        if self.fit.device.is_some() {
            fill(renderer, bounds, fade(self.t.muted, 0.35));
            let state = tree.state.downcast_ref::<State>();
            for edge in Edge::ALL {
                let ink = match &state.pull {
                    Some(pull) if pull.edge == edge => self.t.foreground,
                    None if state.edge == Some(edge) => fade(self.t.foreground, 0.85),
                    _ => fade(self.t.muted_foreground, 0.55),
                };
                edge.draw(renderer, stand.bounds(), ink, &clip);
            }
        }
        if let Some(ground) = ground {
            fill(renderer, stand.bounds(), ground);
        }
        let Some(clip) = stand.bounds().intersection(&clip) else { return };
        // In a layer of its own: what is drawn after it goes over it.
        renderer.with_layer(clip, |renderer| {
            for (part, handle) in parts {
                let at = Rectangle { x: stand.corner.x + part.x as f32, y: stand.corner.y + part.y as f32, width: part.width as f32, height: part.height as f32 } * (1.0 / stand.dots);
                if at.intersects(&clip) {
                    let mut picture = Image::new(handle).filter_method(FilterMethod::Nearest);
                    picture.snap = true;
                    renderer.draw_image(picture, at, clip);
                }
            }
        });
    }

    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, _renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, M>, viewport: &Rectangle) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            return self.beat(state, *now, bounds, shell);
        }
        if self.marks
            && state.focused
            && let Event::Keyboard(keyboard::Event::KeyPressed { key, physical_key, modifiers, text, .. }) = event
        {
            if page_keys::own(key, *modifiers).is_some() || crate::keys::everywhere(key, *modifiers, text.as_deref()).is_some() {
                return;
            }
            let tool = key.to_latin(*physical_key).filter(|_| modifiers.is_empty()).and_then(crate::browser_tab::tool_of);
            let does = if *key == keyboard::Key::Named(keyboard::key::Named::Escape) { Some(Act::Unmark) } else { tool.map(Act::Tool) };
            does.into_iter().for_each(|act| shell.publish((self.tell)(self.id, act)));
            return shell.capture_event();
        }
        let Some(browser) = self.browser else { return };
        let stand = self.stand(bounds);
        if let Event::Mouse(event) = event
            && self.pulls(state, event, stand, bounds, cursor, shell)
        {
            return;
        }
        let seen = stand.bounds().intersection(viewport).and_then(|seen| seen.intersection(&bounds));
        let inside = seen.and_then(|seen| cursor.position_over(seen));
        match event {
            Event::Window(window::Event::Unfocused) => {
                state.keys = keyboard::Modifiers::empty();
                for key in state.down.drain(..) {
                    browser.key(self.id, Key { down: false, again: false, text: None, held: Held::default(), ..key });
                }
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(keys)) => state.keys = *keys,
            Event::Keyboard(keyboard::Event::KeyPressed { key, modified_key, physical_key, modifiers, text, repeat, .. }) if state.focused => {
                // The window hears its own (`hear_keys`).
                if page_keys::own(key, *modifiers).is_some() || crate::keys::everywhere(key, *modifiers, text.as_deref()).is_some() {
                    return;
                }
                // With the command key held, the key itself counts, not the sign it has with Shift.
                let key = if modifiers.command() { key } else { modified_key };
                let key = page_keys::told(key, *physical_key, *modifiers, text.as_deref(), *repeat);
                self.key(state, browser, key, clipboard);
                shell.capture_event();
            }
            Event::Keyboard(keyboard::Event::KeyReleased { physical_key, modifiers, .. }) if state.focused => {
                let code = page_keys::code(*physical_key);
                if let Some(n) = state.down.iter().position(|k| k.code == code) {
                    let key = state.down.remove(n);
                    browser.key(self.id, Key { down: false, again: false, text: None, held: page_keys::held(*modifiers), ..key });
                }
            }
            Event::InputMethod(event) if state.focused && !self.marks => match event {
                input_method::Event::Preedit(words, range) => browser.compose(self.id, words, units(words, range.as_ref())),
                input_method::Event::Commit(words) => {
                    browser.write(self.id, words);
                    shell.capture_event();
                }
                input_method::Event::Opened | input_method::Event::Closed => {}
            },
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let over = inside.is_some();
                let was = UNDER.load(Ordering::Relaxed) == self.id;
                match inside.or(cursor.position().filter(|_| !state.held.is_empty())) {
                    Some(p) => browser.mouse(self.id, Mouse::Moved, stand.at(p), page_keys::held(state.keys)),
                    None if was => browser.mouse(self.id, Mouse::Left, (-1.0, -1.0), Held::default()),
                    None => {}
                }
                if over {
                    UNDER.store(self.id, Ordering::Relaxed);
                } else if was {
                    UNDER.store(0, Ordering::Relaxed);
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(pressed)) => {
                let Some(p) = inside.filter(|_| !shell.is_event_captured()) else {
                    if state.focused {
                        state.unfocus();
                        shell.request_redraw();
                    }
                    return;
                };
                match pressed {
                    mouse::Button::Back => return shell.publish((self.tell)(self.id, Act::Back)),
                    mouse::Button::Forward => return shell.publish((self.tell)(self.id, Act::Forward)),
                    _ => {}
                }
                let Some(told) = button(*pressed) else { return };
                if !state.focused {
                    state.focus();
                }
                let click = Click::new(p, *pressed, state.click);
                let clicks = match click.kind() {
                    click::Kind::Single => 1,
                    click::Kind::Double => 2,
                    click::Kind::Triple => 3,
                };
                (state.click, state.pressed) = (Some(click), p);
                state.held.push((*pressed, told, clicks));
                let (at, keys) = (stand.at(p), page_keys::held(state.keys));
                // The page may not know yet that the pointer is here.
                browser.mouse(self.id, Mouse::Moved, at, keys);
                browser.mouse(self.id, Mouse::Pressed(told, clicks), at, keys);
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonReleased(released)) => {
                let Some(n) = state.held.iter().position(|(b, ..)| b == released) else { return };
                let (_, told, clicks) = state.held.remove(n);
                let p = cursor.position().unwrap_or(state.pressed);
                browser.mouse(self.id, Mouse::Released(told, clicks), stand.at(p), page_keys::held(state.keys));
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let Some(p) = inside.filter(|_| !shell.is_event_captured()) else { return };
                let (x, y) = rolled(*delta, state.keys.shift());
                browser.mouse(self.id, Mouse::Rolled(x, y), stand.at(p), page_keys::held(state.keys));
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, _renderer: &iced::Renderer) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        if let Some(edge) = state.pull.as_ref().map(|pull| pull.edge).or(state.edge) {
            return edge.pointer();
        }
        let page = self.stand(layout.bounds()).bounds();
        let over = page.intersection(viewport).is_some_and(|seen| cursor.is_over(seen));
        if over || !state.held.is_empty() { self.pointer } else { mouse::Interaction::None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACE: Rectangle = Rectangle { x: 100.2, y: 40.0, width: 500.0, height: 400.0 };

    fn fit(device: Option<(u32, u32)>, zoom: f32) -> Fit {
        Fit { device, ratio: None, zoom }
    }

    #[test]
    fn a_page_fills_its_place_in_whole_pixels() {
        let stand = Stand::new(PLACE, 1.5, fit(None, 1.0));
        assert_eq!((stand.corner, stand.view.pixels), (Point::new(150.0, 60.0), (750, 600)));
        assert_eq!((stand.view.page, stand.view.scale), ((500, 400), 1.5));
        // Zoomed in it has less room.
        assert_eq!(Stand::new(PLACE, 1.5, fit(None, 2.0)).view.page, (250, 200));
        assert_eq!(stand.at(Point::new(200.0, 140.0)), (150.0, 150.0));
    }

    #[test]
    fn a_devices_page_is_in_the_middle_and_never_too_large() {
        let small = Stand::new(PLACE, 1.0, fit(Some((300, 200)), 1.0));
        assert_eq!((small.corner, small.view), (Point::new(200.0, 135.0), View { page: (300, 200), pixels: (300, 200), scale: 1.0 }));
        let phone = Stand::new(PLACE, 2.0, fit(Some((390, 844)), 1.0));
        assert_eq!(phone.view.page, (390, 844), "it is laid out as on the device");
        assert_eq!(phone.view.pixels.1, 780, "the free strip under it counts");
        assert!((phone.view.scale - 780.0 / 844.0).abs() < 0.001);
        assert_eq!(phone.corner.y, 80.0);
        assert!(PLACE.contains(phone.bounds().position()));
    }

    #[test]
    fn a_devices_page_is_pulled_at_its_edges() {
        // It stands in the middle: what is pulled on one side grows on both.
        assert_eq!([pulled(300.0, 20.0, 480.0), pulled(300.0, -20.0, 480.0), pulled(300.0, 90.0, 480.0)], [340.0, 260.0, 480.0]);
        // Beyond its room only as far as it is pulled, and back the same way.
        assert_eq!([pulled(300.0, 100.0, 480.0), pulled(500.0, 30.0, 480.0), pulled(500.0, -20.0, 480.0), pulled(500.0, -30.0, 480.0)], [490.0, 530.0, 480.0, 460.0]);
        let pull = |edge: Edge| Pull { edge, from: Point::new(50.0, 50.0), size: (300, 300), scale: 1.0, room: Size::new(480.0, 390.0) };
        let to = |edge: Edge, x: f32, y: f32| pull(edge).to(Point::new(50.0 + x, 50.0 + y), None);
        assert_eq!([to(Edge::Right, 10.0, 99.0), to(Edge::Left, 10.0, 99.0), to(Edge::Lower, 99.0, 10.0)], [(320, 300), (280, 300), (300, 320)]);
        assert_eq!([to(Edge::LowerLeft, -10.0, 5.0), to(Edge::LowerRight, -10.0, 5.0)], [(320, 310), (280, 310)]);
        // Where the page is shown at half its size, the pointer goes twice as far on it.
        assert_eq!(Pull { scale: 0.5, ..pull(Edge::Right) }.to(Point::new(60.0, 50.0), None), (340, 300));
        assert_eq!(pull(Edge::Right).to(Point::new(60.0, 50.0), Some(1.0)), (320, 320), "in its proportion");
    }

    #[test]
    fn the_edges_are_beside_the_page_with_the_corners_first() {
        let page = Rectangle { x: 100.0, y: 50.0, width: 200.0, height: 100.0 };
        let at = |x: f32, y: f32| Edge::ALL.into_iter().find(|edge| edge.strip(page).contains(Point::new(x, y)));
        assert_eq!([at(95.0, 60.0), at(305.0, 60.0), at(200.0, 155.0)], [Some(Edge::Left), Some(Edge::Right), Some(Edge::Lower)]);
        assert_eq!([at(95.0, 155.0), at(305.0, 155.0)], [Some(Edge::LowerLeft), Some(Edge::LowerRight)]);
        assert_eq!([at(200.0, 100.0), at(200.0, 45.0), at(80.0, 60.0)], [None; 3]);
    }

    #[test]
    fn only_the_parts_that_changed_are_new() {
        let (wide, high) = (PART.0 + 10, PART.1 + 5);
        let mut bytes = vec![255; (wide * high * 4) as usize];
        let mut canvas = Canvas::default();
        canvas.show((wide, high), bytes.clone());
        assert_eq!(canvas.parts.iter().map(|(at, _)| (at.x, at.y, at.width, at.height)).collect::<Vec<_>>(), [(0, 0, 512, 256), (512, 0, 10, 256), (0, 256, 512, 5), (512, 256, 10, 5)]);
        let before: Vec<_> = canvas.parts.iter().map(|(_, h)| h.id()).collect();
        // One point in the second one.
        bytes[(3 * wide as usize + 515) * 4] = 0;
        canvas.show((wide, high), bytes.clone());
        let same: Vec<bool> = canvas.parts.iter().zip(&before).map(|((_, h), old)| h.id() == *old).collect();
        assert_eq!(same, [true, false, true, true]);
        let Handle::Rgba { pixels, .. } = &canvas.parts[1].1 else { panic!() };
        assert_eq!(pixels[(3 * 10 + 3) * 4], 0);
        // Another size is another picture, and one with too few bytes is none.
        canvas.show((2, 1), vec![1, 2, 3, 255, 9, 8, 7, 255]);
        canvas.show((20, 10), vec![0; 7]);
        assert_eq!((canvas.size, canvas.parts.len(), canvas.ground()), ((2, 1), 1, Some(Color::from_rgb8(9, 8, 7))));
        assert_eq!(Canvas::default().ground(), None);
    }

    #[test]
    fn what_is_on_the_page_is_found_in_the_window() {
        let stage = Stage::default();
        assert!(stage.view().is_none() && stage.place([0.0; 4]).is_none());
        *stage.stand.lock().unwrap() = Some(Stand::new(PLACE, 2.0, fit(None, 1.5)));
        let at = stage.place([10.0, 20.0, 30.0, 40.0]).unwrap();
        assert_eq!((at.x, at.y, at.width, at.height), (115.0, 70.0, 45.0, 60.0));
    }

    #[test]
    fn the_wheel_goes_down_or_with_shift_sideways() {
        let notch = mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 };
        assert_eq!(rolled(notch, false), (0.0, NOTCH));
        assert_eq!(rolled(mouse::ScrollDelta::Pixels { x: 3.0, y: 4.0 }, false), (-3.0, -4.0));
        if !cfg!(target_os = "macos") {
            assert_eq!(rolled(notch, true), (NOTCH, 0.0));
        }
    }

    #[test]
    fn a_selection_is_counted_as_pages_count() {
        assert_eq!(units("a\u{1f980}b", Some(&(5..6))), (3, 4));
        assert_eq!(units("\u{fc}b", None), (2, 2));
    }

    #[test]
    fn the_keys_go_to_one_page_at_a_time() {
        let (mut one, mut other) = (State::new(901), State::new(902));
        one.focus();
        assert_eq!(focused(), Some(901));
        other.focus();
        one.unfocus();
        assert_eq!(focused(), Some(902));
        drop(other);
        assert_eq!(focused(), None);
    }
}
