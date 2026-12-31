//! The composer's "+", off at first (`GooeyPlusMenu.tsx`): what can be put into a prompt pops out of it
//! as drops that part from it, and runs back into it.
//!
//! The processor draws them, so that they look the same without a graphics card: each point knows how
//! far it is from the edge of each drop, and near each other these distances run together. That look
//! is the one of the library `liquid-gooey` (MIT, Jakub).

use std::cell::RefCell;
use std::sync::OnceLock;
use std::time::Instant;

use iced::advanced::text::Paragraph as _;
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, image, layout, overlay, renderer, text};
use iced::widget::text_editor::{Action, Edit};
use iced::{Color, Element, Event, Font, Length, Point, Rectangle, Size, Task, Vector, keyboard, mouse, window};

use crate::app::{App, COMPOSER_ID, Msg};
use crate::theme::Tokens;
use crate::view::El;
use crate::{icons, uifont};

/// The button and the height of a drop, how far one drop is from the next, and how wide one can get.
const SIZE: f32 = 32.0;
const STEP: f32 = 40.0;
const WIDEST: f32 = 224.0;
/// What is in a drop: its icon after this room, its words after that, and the room behind them.
const BEFORE: f32 = 10.0;
const ICON: f32 = 14.0;
const GAP: f32 = 6.0;
const AFTER: f32 = 12.0;
/// From how far drops reach for each other.
const REACH: f32 = 13.5;
/// Room for the shadow around all of it.
const AROUND: f32 = 28.0;
/// The spring they hang on, how much later each of them starts, and how long its words take (seconds).
const STIFF: f32 = 320.0;
const DAMP: f32 = 17.0;
const LATER: f32 = 0.035;
const WORDS: f32 = 0.2;

/// What the drops do to the prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Put {
    /// Nothing: they come out of the button, or go back into it.
    Out(bool),
    /// The list of commands and skills opens.
    Command,
    /// The list of files.
    Mention,
}

impl App {
    pub(crate) fn put_sign(&mut self, put: Put) -> Task<Msg> {
        self.drops_out = put == Put::Out(true);
        let at = self.editor.cursor().position;
        let line = self.editor.line(at.line).map(|line| line.text.into_owned()).unwrap_or_default();
        let before = line.get(..at.column).unwrap_or(&line);
        let sign = match put {
            // The prompt keeps the keyboard, unless something else was pressed.
            Put::Out(true) => return iced::widget::operation::focus(COMPOSER_ID),
            Put::Out(false) => return Task::none(),
            Put::Mention => "@",
            // Commands open a line. Skills are listed anywhere.
            Put::Command if before.is_empty() => "/",
            Put::Command => "$",
        };
        let gap = if before.ends_with(|c: char| !c.is_whitespace()) { " " } else { "" };
        let typed = self.update_inner(Msg::Editor(Action::Edit(Edit::Paste(std::sync::Arc::new(format!("{gap}{sign}"))))));
        Task::batch([typed, iced::widget::operation::focus(COMPOSER_ID)])
    }
}

/// The user has told the system that things should move less. Not known at once everywhere: until
/// then they move.
pub(crate) fn less_motion() -> bool {
    static STILL: OnceLock<bool> = OnceLock::new();
    static ASKED: OnceLock<()> = OnceLock::new();
    // Tests and scripted pictures do not depend on what the computer they are made on is set to.
    let asks = || !cfg!(test) && std::env::var_os("POLARIS_SHOT").is_none() && polaris_core::platform::less_motion();
    ASKED.get_or_init(|| drop(std::thread::spawn(move || STILL.set(asks()))));
    STILL.get().copied().unwrap_or_default()
}

/// The "+" of the composer. `out`: what it offers is to be seen.
pub fn plus<'a>(t: Tokens, out: bool) -> El<'a> {
    let one = |icon, words, on| Choice { icon, words, on };
    let choices = [one("paperclip", "Attach files", Msg::PickAttachments), one("slash", "Commands & skills", Msg::PutSign(Put::Command)), one("at-sign", "Mention a file", Msg::PutSign(Put::Mention))];
    Element::new(Plus { t, out, choices, still: less_motion() })
}

struct Choice {
    icon: &'static str,
    words: &'static str,
    on: Msg,
}

struct Plus {
    t: Tokens,
    out: bool,
    choices: [Choice; 3],
    still: bool,
}

/// What the pointer can be on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Spot {
    Button,
    Drop(usize),
}

/// How far a drop has come: 0 in the button, 1 at its place. It swings past that.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Drop {
    at: f32,
    speed: f32,
    words: f32,
}

impl Drop {
    /// So many seconds pass on the way to `to`. Says whether it is there.
    fn go(&mut self, to: f32, secs: f32) -> bool {
        const STEP: f32 = 0.004;
        let mut left = secs.min(2.0);
        while left > 0.0 {
            let step = left.min(STEP);
            self.speed += (STIFF * (to - self.at) - DAMP * self.speed) * step;
            self.at += self.speed * step;
            left -= STEP;
        }
        self.words = (self.words + if to > 0.0 { secs } else { -secs } / WORDS).clamp(0.0, 1.0);
        let there = (self.at - to).abs() < 0.002 && self.speed.abs() < 0.03;
        if there {
            (self.at, self.speed) = (to, 0.0);
        }
        there && self.words == to
    }
}

#[derive(Default)]
struct State {
    open: bool,
    /// When that changed, and until when the drops have gone on.
    turned: Option<Instant>,
    seen: Option<Instant>,
    drops: [Drop; 3],
    /// How far the plus has turned into a cross.
    turn: f32,
    /// How wide the drops are, for words that look like this.
    wide: [f32; 3],
    face: Option<(Font, f32)>,
    over: bool,
    pressed: Option<Spot>,
    drawn: RefCell<Option<(Scene, image::Handle)>>,
}

impl State {
    /// At rest.
    fn new(open: bool) -> State {
        let far = if open { 1.0 } else { 0.0 };
        State { open, turn: far, drops: [Drop { at: far, speed: 0.0, words: far }; 3], ..State::default() }
    }

    /// Whether there is more to see than the button.
    fn is_out(&self) -> bool {
        self.open || self.turn > 0.0 || self.drops.iter().any(|drop| *drop != Drop::default())
    }

    fn turn_to(&mut self, open: bool) {
        self.open = open;
        let now = Instant::now();
        (self.turned, self.seen) = (Some(now), Some(now));
    }

    /// Time passes. Says whether anything still moves.
    fn beat(&mut self, now: Instant, still: bool) -> bool {
        let (Some(turned), Some(seen)) = (self.turned, self.seen.replace(now)) else { return false };
        let to = if self.open { 1.0 } else { 0.0 };
        if still {
            (self.drops, self.turn, self.turned) = ([Drop { at: to, speed: 0.0, words: to }; 3], to, None);
            return false;
        }
        let secs = |from: Instant| now.saturating_duration_since(from).as_secs_f32();
        let mut moves = false;
        for (n, drop) in self.drops.iter_mut().enumerate() {
            let late = if self.open { LATER * n as f32 } else { 0.0 };
            let passed = secs(seen).min(secs(turned) - late);
            moves |= passed <= 0.0 || !drop.go(to, passed);
        }
        self.turn = (self.turn + if self.open { secs(seen) } else { -secs(seen) } / WORDS).clamp(0.0, 1.0);
        moves |= self.turn != to;
        if !moves {
            self.turned = None;
        }
        moves
    }

    /// The drops as they are, measured from the button's corner: the first is the one next to it.
    fn shapes(&self) -> [Rectangle; 3] {
        std::array::from_fn(|n| {
            let drop = self.drops[n];
            let (width, scale) = (self.wide[n].min(SIZE + (WIDEST - SIZE) * eased(drop.words)), (0.35 + 0.65 * drop.at).max(0.05));
            let middle = Point::new(SIZE - width / 2.0, SIZE / 2.0 - STEP * (n + 1) as f32 * drop.at);
            Rectangle { x: middle.x - width * scale / 2.0, y: middle.y - SIZE * scale / 2.0, width: width * scale, height: SIZE * scale }
        })
    }

    /// All the room there is a picture of, measured from the button's corner.
    fn room(&self) -> Rectangle {
        let (wide, high) = if self.is_out() { (self.wide.iter().copied().fold(SIZE, f32::max), STEP * 3.0) } else { (SIZE, 0.0) };
        // They swing past their places, and get a bit larger than they are.
        let (left, top) = (1.1 * wide - SIZE + AROUND, 1.2 * high + AROUND);
        Rectangle { x: -left, y: -top, width: left + SIZE + 0.1 * wide + AROUND, height: top + SIZE + AROUND }
    }

    fn spot(&self, at: Point) -> Option<Spot> {
        if away(at, &BUTTON) <= 0.0 {
            return Some(Spot::Button);
        }
        self.open.then(|| self.shapes().iter().position(|drop| away(at, drop) <= 0.0).map(Spot::Drop)).flatten()
    }

    /// What the pointer and the keys do. `at`: where the pointer is, measured from the button's corner.
    fn heard(&mut self, event: &Event, at: Option<Point>, choices: &[Choice; 3], shell: &mut Shell<'_, Msg>) {
        let spot = at.and_then(|at| self.spot(at));
        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft) if self.over != (spot == Some(Spot::Button)) => {
                self.over = !self.over;
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonPressed(button)) => match spot {
                Some(spot) => {
                    self.pressed = (*button == mouse::Button::Left).then_some(spot);
                    shell.capture_event();
                }
                // Whatever lies there is pressed, too.
                None if self.open => shell.publish(Msg::PutSign(Put::Out(false))),
                None => {}
            },
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let Some(pressed) = self.pressed.take() else { return };
                shell.capture_event();
                if spot == Some(pressed) {
                    shell.publish(Msg::PutSign(Put::Out(!self.open)));
                    if let Spot::Drop(n) = pressed {
                        shell.publish(choices[n].on.clone());
                    }
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed { key: keyboard::Key::Named(keyboard::key::Named::Escape), .. }) if self.open => {
                shell.publish(Msg::PutSign(Put::Out(false)));
                shell.capture_event();
            }
            _ => {}
        }
    }

    /// The button and the drops. `corner`: the button's, in the window.
    fn draw(&self, t: &Tokens, corner: Point, renderer: &mut iced::Renderer) {
        let k = crate::bot::scale();
        let room = self.room() + (corner - Point::ORIGIN);
        // On whole points of the screen, so that no edge is drawn twice.
        let (left, top) = ((room.x * k).floor(), (room.y * k).floor());
        let size = ((room.width * k).ceil() as u32, (room.height * k).ceil() as u32);
        let shapes = if self.is_out() { self.shapes().to_vec() } else { vec![] };
        let scene = Scene { size, k, corner: Point::new(left / k - corner.x, top / k - corner.y), shapes, turn: eased(self.turn), body: t.popover, ink: if self.over { t.foreground } else { t.muted_foreground } };
        let mut drawn = self.drawn.borrow_mut();
        if drawn.as_ref().is_none_or(|(was, _)| *was != scene) {
            let handle = image::Handle::from_rgba(size.0, size.1, scene.paint());
            *drawn = Some((scene, handle));
        }
        let Some((_, handle)) = drawn.as_ref() else { return };
        let mut picture = image::Image::new(handle.clone());
        picture.filter_method = image::FilterMethod::Nearest;
        picture.snap = true;
        let place = Rectangle { x: left / k, y: top / k, width: size.0 as f32 / k, height: size.1 as f32 / k };
        image::Renderer::draw_image(renderer, picture, place, place);
    }
}

const BUTTON: Rectangle = Rectangle { x: 0.0, y: 0.0, width: SIZE, height: SIZE };

/// Slow at both ends (`cubic-bezier(0.4, 0, 0.2, 1)`, near enough).
fn eased(x: f32) -> f32 {
    x * x * (3.0 - 2.0 * x)
}

/// How far a point is from the edge of a pill: less than nothing inside.
fn away(at: Point, pill: &Rectangle) -> f32 {
    let round = pill.width.min(pill.height) / 2.0;
    let out = |far: f32, half: f32| (far.abs() - half + round).max(0.0);
    out(at.x - pill.center_x(), pill.width / 2.0).hypot(out(at.y - pill.center_y(), pill.height / 2.0)) - round
}

/// Two such distances, which run together where they are nearly the same.
fn together(a: f32, b: f32) -> f32 {
    let near = (REACH - (a - b).abs()).max(0.0) / REACH;
    a.min(b) - near * near * REACH / 4.0
}

/// All that the picture shows.
#[derive(PartialEq)]
struct Scene {
    /// Its points, how many of them make one of the window's, and where its corner is from the button's.
    size: (u32, u32),
    k: f32,
    corner: Point,
    shapes: Vec<Rectangle>,
    turn: f32,
    body: Color,
    ink: Color,
}

impl Scene {
    /// Its points, the colors not multiplied by how much there is of them.
    fn paint(&self) -> Vec<u8> {
        let (wide, high, k) = (self.size.0 as usize, self.size.1 as usize, self.k);
        let place = |x: usize, y: usize| Point::new((x as f32 + 0.5) / k + self.corner.x, (y as f32 + 0.5) / k + self.corner.y);
        let far: Vec<f32> = (0..wide * high)
            .map(|n| {
                let at = place(n % wide, n / wide);
                self.shapes.iter().fold(away(at, &BUTTON), |far, drop| together(far, away(at, drop)))
            })
            .collect();
        // How much of a point is inside, and how dark a shadow is there that is cast so far down.
        let inside = |far: f32| (0.5 - far * k).clamp(0.0, 1.0);
        let over = |n: usize, down: f32| far[n.saturating_sub((down * k).round() as usize * wide)];
        let shade = |far: f32, soft: f32| 1.0 / (1.0 + (1.7 * far / soft).exp());
        let (sin, cos) = (self.turn * std::f32::consts::FRAC_PI_4).sin_cos();
        let mut points = Vec::with_capacity(far.len() * 4);
        for (n, here) in far.iter().enumerate() {
            let body = inside(*here) * self.body.a;
            let shadow = 1.0 - (1.0 - 0.14 * shade(over(n, 6.0), 9.0)) * (1.0 - 0.08 * shade(over(n, 1.0), 1.0));
            // A bright edge at the top.
            let bright = 0.12 * (inside(*here) - inside(over(n, 1.0))).max(0.0);
            let from = place(n % wide, n / wide) - Point::new(SIZE / 2.0, SIZE / 2.0);
            let ink = if from.x.hypot(from.y) < 8.0 {
                let (x, y) = ((from.x * cos + from.y * sin).abs(), (from.y * cos - from.x * sin).abs());
                let arm = |along: f32, beside: f32| (along - 4.75).max(0.0).hypot(beside) - 0.8;
                inside(arm(x, y).min(arm(y, x))) * self.ink.a
            } else {
                0.0
            };
            let all = body + shadow * (1.0 - body);
            for (body_of, ink_of) in [(self.body.r, self.ink.r), (self.body.g, self.ink.g), (self.body.b, self.ink.b)] {
                let color = body_of + (1.0 - body_of) * bright;
                let color = color + (ink_of - color) * ink;
                points.push((255.0 * color * body / all.max(1e-4)).round().clamp(0.0, 255.0) as u8);
            }
            points.push((255.0 * all).round() as u8);
        }
        points
    }
}

impl Plus {
    fn label(&self, n: usize) -> text::Text<String, Font> {
        text::Text { content: self.choices[n].words.to_owned(), bounds: Size::new(2.0 * WIDEST, SIZE), size: self.t.s(12.0).into(), line_height: 1.0.into(), font: uifont::medium(), align_x: text::Alignment::Default, align_y: iced::alignment::Vertical::Center, shaping: text::Shaping::Advanced, wrapping: text::Wrapping::None }
    }
}

impl Widget<Msg, iced::Theme, iced::Renderer> for Plus {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::new(self.out))
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        if state.open != self.out {
            state.turn_to(self.out);
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(SIZE.into(), SIZE.into())
    }

    fn layout(&mut self, tree: &mut Tree, _renderer: &iced::Renderer, _limits: &layout::Limits) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        let face = (uifont::medium(), self.t.s(12.0));
        if state.face != Some(face) {
            state.face = Some(face);
            state.wide = std::array::from_fn(|n| {
                let words = <iced::Renderer as text::Renderer>::Paragraph::with_text(self.label(n).as_ref());
                (BEFORE + ICON + GAP + words.min_width().ceil() + AFTER).min(WIDEST)
            });
        }
        layout::Node::new(BUTTON.size())
    }

    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, _renderer: &iced::Renderer, _clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>, _viewport: &Rectangle) {
        let state = tree.state.downcast_mut::<State>();
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            if state.beat(*now, self.still) {
                shell.request_redraw();
            }
        } else if !state.is_out() && !shell.is_event_captured() {
            state.heard(event, cursor.position_from(layout.position()), &self.choices, shell);
        }
    }

    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, _viewport: &Rectangle, _renderer: &iced::Renderer) -> mouse::Interaction {
        let on = cursor.position_from(layout.position()).is_some_and(|at| tree.state.downcast_ref::<State>().spot(at).is_some());
        if on { mouse::Interaction::Pointer } else { mouse::Interaction::None }
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, _theme: &iced::Theme, _style: &renderer::Style, layout: Layout<'_>, _cursor: mouse::Cursor, _viewport: &Rectangle) {
        let state = tree.state.downcast_ref::<State>();
        if !state.is_out() {
            state.draw(&self.t, layout.position(), renderer);
        }
    }

    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, _renderer: &iced::Renderer, _viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, Msg, iced::Theme, iced::Renderer>> {
        let state = tree.state.downcast_mut::<State>();
        state.is_out().then(|| overlay::Element::new(Box::new(Drops { corner: layout.position() + translation, plus: self, state })))
    }
}

/// The drops while they are out, over all else.
struct Drops<'a> {
    corner: Point,
    plus: &'a Plus,
    state: &'a mut State,
}

impl overlay::Overlay<Msg, iced::Theme, iced::Renderer> for Drops<'_> {
    fn layout(&mut self, _renderer: &iced::Renderer, _window: Size) -> layout::Node {
        let room = self.state.room() + (self.corner - Point::ORIGIN);
        layout::Node::new(room.size()).move_to(room.position())
    }

    fn draw(&self, renderer: &mut iced::Renderer, _theme: &iced::Theme, _style: &renderer::Style, _layout: Layout<'_>, _cursor: mouse::Cursor) {
        let t = &self.plus.t;
        self.state.draw(t, self.corner, renderer);
        for (n, shape) in self.state.shapes().into_iter().enumerate() {
            let seen = eased(self.state.drops[n].words);
            if seen <= 0.0 {
                continue;
            }
            let drop = shape + (self.corner - Point::ORIGIN);
            let faint = |ink: Color| Color { a: ink.a * seen, ..ink };
            renderer.with_layer(drop, |renderer| {
                let scale = drop.height / SIZE;
                let icon = Rectangle { x: drop.x + BEFORE * scale, y: drop.center_y() - ICON / 2.0, width: ICON, height: ICON };
                icons::icon(self.plus.choices[n].icon, ICON, faint(t.muted_foreground)).paint(renderer, icon, &drop);
                text::Renderer::fill_text(renderer, self.plus.label(n), Point::new(icon.x + ICON + GAP, drop.center_y()), faint(t.foreground), drop);
            });
        }
    }

    fn update(&mut self, event: &Event, _layout: Layout<'_>, cursor: mouse::Cursor, _renderer: &iced::Renderer, _clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>) {
        self.state.heard(event, cursor.position_from(self.corner), &self.plus.choices, shell);
    }

    fn mouse_interaction(&self, _layout: Layout<'_>, cursor: mouse::Cursor, _renderer: &iced::Renderer) -> mouse::Interaction {
        let on = cursor.position_from(self.corner).is_some_and(|at| self.state.spot(at).is_some());
        if on { mouse::Interaction::Pointer } else { mouse::Interaction::None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drop_swings_past_its_place_and_comes_to_rest() {
        for secs in [0.008, 0.0167, 0.05] {
            let (mut drop, mut most, mut passed) = (Drop::default(), 0.0f32, 0.0);
            while !drop.go(1.0, secs) {
                most = most.max(drop.at);
                passed += secs;
                assert!(passed < 1.5, "{drop:?}");
            }
            assert!((1.1..1.25).contains(&most) && passed > 0.4, "{most} after {passed}");
            assert_eq!(drop, Drop { at: 1.0, speed: 0.0, words: 1.0 });
        }
        // However long nobody looked.
        let mut drop = Drop { at: 1.0, speed: 0.0, words: 1.0 };
        assert!(drop.go(0.0, 60.0) && drop == Drop::default());
    }

    #[test]
    fn they_come_out_one_after_the_other_and_run_back_together() {
        let mut state = State::new(false);
        assert!(!state.is_out() && State::new(true).shapes()[2].y == SIZE / 2.0 - 3.0 * STEP - SIZE / 2.0);
        state.turn_to(true);
        let from = state.turned.unwrap();
        let at = |ms: u64| from + std::time::Duration::from_millis(ms);
        assert!(state.beat(at(30), false));
        assert!(state.drops[0].at > 0.0 && state.drops[1..].iter().all(|drop| *drop == Drop::default()));
        assert!(state.beat(at(100), false));
        assert!(state.drops[0].at > state.drops[1].at && state.drops[1].at > state.drops[2].at && state.drops[2].at > 0.0);
        assert!(!state.beat(at(5000), false) && state.is_out() && state.drops.iter().all(|drop| drop.at == 1.0));
        state.turn_to(false);
        let from = state.turned.unwrap();
        assert!(state.beat(from + std::time::Duration::from_millis(50), false) && state.drops[0] == state.drops[2]);
        assert!(!state.beat(from + std::time::Duration::from_secs(5), false) && !state.is_out());
        // Where things are not to move they are there at once.
        state.turn_to(true);
        assert!(!state.beat(Instant::now(), true) && state.drops[2].at == 1.0);
    }

    #[test]
    fn drops_near_each_other_run_together() {
        let above = |gap: f32| Rectangle { x: 0.0, y: -SIZE - gap, width: SIZE, height: SIZE };
        let scene = |gap: f32| Scene { size: (96, 136), k: 1.0, corner: Point::new(-32.0, -72.0), shapes: vec![above(gap)], turn: 0.0, body: Color::WHITE, ink: Color::BLACK };
        // How much there is in the middle between them.
        let between = |gap: f32| {
            let points = scene(gap).paint();
            let (x, y) = (48, (72.0 - gap / 2.0) as usize);
            points[(y * 96 + x) * 4 + 3]
        };
        assert_eq!(between(4.0), 255);
        assert!(between(8.0) < 160 && between(20.0) < 60, "{} {}", between(8.0), between(20.0));
        // The plus is dark on the light button, and there is nothing in the far corner.
        let points = scene(8.0).paint();
        let point = |x: usize, y: usize| <[u8; 4]>::try_from(&points[(y * 96 + x) * 4..][..4]).unwrap();
        assert!(point(48, 88)[0] < 60 && point(48, 88)[3] == 255, "{:?}", point(48, 88));
        assert_eq!(point(40, 80), [255, 255, 255, 255]);
        assert!(point(1, 1)[3] < 4);
    }

    #[test]
    fn a_sign_goes_into_the_prompt_and_its_list_opens() {
        crate::alone::run("plus::tests::a_sign_goes_into_the_prompt_as_a_process_of_its_own");
    }

    #[ignore = "a_sign_goes_into_the_prompt_and_its_list_opens runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_sign_goes_into_the_prompt_as_a_process_of_its_own() {
        use polaris_core::model::ProviderKind;
        let Some(dir) = crate::alone::folder() else { return };
        let (mut app, _) = App::new();
        app.window = Size::new(1366.0, 768.0);
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let project = app.store.add_project(&work).unwrap();
        let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        drop(app.update(Msg::SelectThread(id)));
        drop(app.update(Msg::Toggle(crate::app::Flag::LiquidMenu)));
        let kind = |app: &App| app.mention_word().map(|(_, found)| found.kind);

        // Commands open a line, skills are listed in the middle of one.
        drop(app.update(Msg::PutSign(Put::Out(true))));
        assert_eq!((app.editor.text().trim_end(), app.drops_out), ("", true));
        drop(app.update(Msg::PutSign(Put::Command)));
        assert_eq!((app.editor.text().trim_end(), kind(&app), app.drops_out), ("/", Some(crate::mention::Kind::Command), false));
        drop(app.update(Msg::Editor(Action::SelectAll)));
        drop(app.update(Msg::Editor(Action::Edit(Edit::Paste(std::sync::Arc::new("look at".into()))))));
        drop(app.update(Msg::PutSign(Put::Mention)));
        assert_eq!((app.editor.text().trim_end(), kind(&app)), ("look at @", Some(crate::mention::Kind::Path)));
        drop(app.update(Msg::Editor(Action::Edit(Edit::Paste(std::sync::Arc::new("a.rs and use ".into()))))));
        drop(app.update(Msg::PutSign(Put::Command)));
        assert_eq!((app.editor.text().trim_end(), kind(&app)), ("look at @a.rs and use $", Some(crate::mention::Kind::Skill)));
    }
}
