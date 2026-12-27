//! The windows agents open while they test an app: each thread has a screen of its own
//! (`polaris_core::screen`), and the panel's "Tests" tab shows it and passes on the pointer
//! and the keys.

use crate::app::*;
use crate::fit::fit;
use crate::theme::Tokens;
use crate::ui::{self, IconBtn, Position, fade};
use crate::uifont::{Wrapping, text};
use crate::view::*;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, overlay, renderer};
use iced::keyboard::key::Named;
use iced::widget::image::{self, Allocation, Handle};
use iced::widget::{Row, column, container, row, space};
use iced::{Alignment, Border, Color, Element, Event, Length, Padding, Point, Rectangle, Size, Task, Vector, keyboard, mouse};
use polaris_core::model::{TestWindows, Thread};
use polaris_core::screen::{self, Act, HEIGHT, Look, Screen, Seat, WIDTH, Window};
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub enum TestMsg {
    /// A thread's screen looks different.
    Look(String, Look),
    /// Its new picture is ready to be drawn.
    Drawn(String, Result<Allocation, image::Error>),
    Act(String, Act),
    Set(TestWindows),
}

/// A thread's screen as it was last seen.
pub struct Test {
    screen: Screen,
    windows: Vec<Window>,
    picture: Option<Allocation>,
    /// The tab was opened for it once: closed since, it stays closed.
    shown: bool,
}

pub type Tests = HashMap<String, Test>;

impl App {
    /// Where the windows go that this thread's agent opens, `None` for the user's own screen.
    /// The screen is made at the first turn that may need it.
    pub(crate) fn test_seat(&mut self, thread_id: &str) -> (Option<Seat>, Task<Msg>) {
        if self.settings().test_windows == TestWindows::Screen || !screen::supported() {
            return (None, Task::none());
        }
        if let Some(test) = self.tests.get(thread_id) {
            return (Some(test.screen.seat.clone()), Task::none());
        }
        // Without one the windows open where they always did.
        let Ok(screen) = Screen::open(&polaris_core::store::home_dir().join("screens")) else { return (None, Task::none()) };
        let (seat, mut look, id) = (screen.seat.clone(), screen.follow(), thread_id.to_owned());
        self.tests.insert(thread_id.to_owned(), Test { screen, windows: vec![], picture: None, shown: false });
        let follow = iced::stream::channel(1, async move |mut out: iced::futures::channel::mpsc::Sender<Msg>| {
            use iced::futures::SinkExt;
            while look.changed().await.is_ok() {
                let now = look.borrow_and_update().clone();
                if out.send(Msg::Tests(TestMsg::Look(id.clone(), now))).await.is_err() {
                    return;
                }
            }
        });
        (Some(seat), Task::run(follow, |m| m))
    }

    pub fn tests_update(&mut self, msg: TestMsg) -> Task<Msg> {
        match msg {
            TestMsg::Look(id, look) => {
                let in_view = self.active_thread.as_deref() == Some(id.as_str()) && self.page == Page::Chat;
                let opens = self.settings().test_windows == TestWindows::Tab && in_view;
                let Some(test) = self.tests.get_mut(&id) else { return Task::none() };
                test.windows = look.windows;
                let opens = opens && !test.windows.is_empty() && !test.shown;
                test.shown |= opens;
                let picture = match look.picture {
                    Some(p) => image::allocate(Handle::from_rgba(WIDTH, HEIGHT, p.to_vec())).map(move |done| Msg::Tests(TestMsg::Drawn(id.clone(), done))),
                    None => {
                        test.picture = None;
                        Task::none()
                    }
                };
                if !opens {
                    return picture;
                }
                if !self.settings().show_right_panel {
                    self.store.state.settings.show_right_panel = true;
                    self.save_soon = true;
                }
                return Task::batch([picture, self.panel_update(crate::panel::PanelMsg::Open(crate::panel::Surface::Tests))]);
            }
            TestMsg::Drawn(id, done) => {
                if let (Some(test), Ok(picture)) = (self.tests.get_mut(&id), done)
                    && !test.windows.is_empty()
                {
                    test.picture = Some(picture);
                }
            }
            TestMsg::Act(id, act) => {
                if let Some(test) = self.tests.get(&id) {
                    test.screen.act(act);
                }
            }
            TestMsg::Set(to) => {
                self.store.state.settings.test_windows = to;
                let r = self.store.save();
                self.report(r);
            }
        }
        Task::none()
    }

    /// Whether a thread's agent has windows open there.
    pub(crate) fn tests_open(&self, thread_id: &str) -> bool {
        self.tests.get(thread_id).is_some_and(|t| !t.windows.is_empty())
    }

    pub(crate) fn tests_view<'a>(&'a self, t: Tokens, thread: &'a Thread) -> El<'a> {
        let note = |s: &'static str| -> El<'a> { container(text(s).size(t.s(12.0)).color(t.muted_foreground).wrapping(Wrapping::WordOrGlyph)).padding([4, 12]).into() };
        if let Some(test) = self.tests.get(&thread.id) {
            test.screen.looked_at();
        }
        let Some(test) = self.tests.get(&thread.id).filter(|t| !t.windows.is_empty()) else {
            return note(if !screen::supported() {
                "Install Xwayland to have the windows agents open while testing show up here."
            } else if self.settings().test_windows == TestWindows::Screen {
                "Windows open on your screen. Settings → General → Test windows brings them here."
            } else {
                "No test windows are open. An app this thread's agent starts shows up here."
            });
        };
        let act = |a: Act| Msg::Tests(TestMsg::Act(thread.id.clone(), a));
        let mut chips = Row::new().spacing(4);
        let front = test.windows.last().map(|w| w.id);
        // In the order they were made, so that a click on one does not shuffle them.
        let mut listed: Vec<&Window> = test.windows.iter().collect();
        listed.sort_by_key(|w| w.id);
        for w in listed {
            let name = if w.title.is_empty() { "Window" } else { w.title.as_str() };
            let name = container(fit(name, t.s(12.0)).color(t.foreground)).max_width(t.s(180.0));
            let close = IconBtn::new("x").small().on(act(Act::Close(w.id))).el(t, "Close window", None, Position::Bottom);
            let face = container(row![name, close].spacing(2).align_y(Alignment::Center)).padding(Padding { left: 8.0, ..Padding::ZERO });
            chips = chips.push(crate::chat::quiet(face, act(Act::Raise(w.id)), fade(t.accent, 0.6), 8.0).selected(front == Some(w.id), t.accent, None));
        }
        let picture: El<'a> = match &test.picture {
            Some(p) => {
                let id = thread.id.clone();
                let picture = iced::widget::image(p.handle().clone()).width(Length::Fill);
                Element::new(Touch { picture: picture.into(), ink: t.primary, edge: t.border, on_act: Box::new(move |a| Msg::Tests(TestMsg::Act(id.clone(), a))) })
            }
            None => space().into(),
        };
        column![container(chips.wrap()).padding([6, 8]), ui::rule_of(fade(t.border, 0.6)), container(picture).padding(8).width(Length::Fill).height(Length::Fill)].into()
    }
}

/// Where the picture stands in `bounds`: as large as fits, in the middle.
fn fitted(bounds: Rectangle) -> Rectangle {
    let k = (bounds.width / WIDTH as f32).min(bounds.height / HEIGHT as f32);
    let size = Size::new(WIDTH as f32 * k, HEIGHT as f32 * k);
    Rectangle::new(Point::new(bounds.center_x() - size.width / 2.0, bounds.center_y() - size.height / 2.0), size)
}

/// The place on the screen under a point of the window.
fn spot(picture: Rectangle, p: Point) -> (i16, i16) {
    let along = |at: f32, from: f32, long: f32, all: u32| ((at - from) / long.max(1.0) * all as f32).clamp(0.0, all as f32 - 1.0) as i16;
    (along(p.x, picture.x, picture.width, WIDTH), along(p.y, picture.y, picture.height, HEIGHT))
}

/// The X11 name of a key that is not a character.
fn named(key: Named) -> Option<u32> {
    Some(match key {
        Named::Backspace => 0xff08,
        Named::Tab => 0xff09,
        Named::Enter => 0xff0d,
        Named::Escape => 0xff1b,
        Named::Home => 0xff50,
        Named::ArrowLeft => 0xff51,
        Named::ArrowUp => 0xff52,
        Named::ArrowRight => 0xff53,
        Named::ArrowDown => 0xff54,
        Named::PageUp => 0xff55,
        Named::PageDown => 0xff56,
        Named::End => 0xff57,
        Named::Insert => 0xff63,
        Named::Delete => 0xffff,
        Named::Space => 0x20,
        _ => return None,
    })
}

/// The picture of a screen: the pointer over it is the pointer on it, and after a click on it
/// so are the keys. Keys with Ctrl, Alt or the logo key stay Polaris's.
struct Touch<'a> {
    picture: El<'a>,
    ink: Color,
    edge: Color,
    on_act: Box<dyn Fn(Act) -> Msg + 'a>,
}

#[derive(Default)]
struct Held {
    /// The keys go to it.
    focused: bool,
    button: Option<u8>,
    /// Touchpads scroll by parts of a notch.
    wheel: f32,
}

impl Widget<Msg, iced::Theme, iced::Renderer> for Touch<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Held>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Held::default())
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.picture)]
    }
    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.picture));
    }
    fn size(&self) -> Size<Length> {
        self.picture.as_widget().size()
    }
    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        self.picture.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, op: &mut dyn Operation) {
        self.picture.as_widget_mut().operate(&mut tree.children[0], layout, renderer, op);
    }
    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, _: &iced::Renderer, _: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>, _: &Rectangle) {
        let st = tree.state.downcast_mut::<Held>();
        let picture = fitted(layout.bounds());
        let over = cursor.position_over(picture);
        let mut act = |a: Act| shell.publish((self.on_act)(a));
        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                // While a button is held the pointer still counts beside the picture.
                if let Some(p) = over.or(cursor.land().position().filter(|_| st.button.is_some())) {
                    let (x, y) = spot(picture, p);
                    act(Act::Move(x, y));
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                let was = std::mem::replace(&mut st.focused, over.is_some());
                let n = match button {
                    mouse::Button::Left => 1,
                    mouse::Button::Middle => 2,
                    mouse::Button::Right => 3,
                    _ => 0,
                };
                if let Some(p) = over.filter(|_| n > 0 && st.button.is_none()) {
                    let (x, y) = spot(picture, p);
                    act(Act::Move(x, y));
                    act(Act::Button(n, true));
                    st.button = Some(n);
                    shell.capture_event();
                }
                if was != st.focused {
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(_)) => {
                if let Some(n) = st.button.take() {
                    act(Act::Button(n, false));
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if over.is_some() => {
                st.wheel += match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y,
                    mouse::ScrollDelta::Pixels { y, .. } => y / 40.0,
                };
                let notches = st.wheel.trunc();
                st.wheel -= notches;
                if notches != 0.0 {
                    act(Act::Wheel(notches as i32));
                }
                shell.capture_event();
            }
            Event::Keyboard(keyboard::Event::KeyPressed { key, text, modifiers, .. }) if st.focused && !modifiers.control() && !modifiers.alt() && !modifiers.logo() => {
                let typed = text.as_ref().and_then(|s| s.chars().next()).filter(|c| !c.is_control()).map(screen::sym_of);
                let sym = match key {
                    keyboard::Key::Named(k) => named(*k),
                    _ => typed,
                };
                if let Some(sym) = sym {
                    act(Act::Key(sym, modifiers.shift() && matches!(key, keyboard::Key::Named(_))));
                    shell.capture_event();
                }
            }
            _ => {}
        }
    }
    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        self.picture.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
        let color = if tree.state.downcast_ref::<Held>().focused { self.ink } else { self.edge };
        // Around the picture, not on it.
        let bounds = fitted(layout.bounds()).expand(1.0);
        renderer.fill_quad(renderer::Quad { bounds, border: Border { color, width: 1.0, radius: 0.0.into() }, ..Default::default() }, Color::TRANSPARENT);
    }
    fn overlay<'b>(&'b mut self, _: &'b mut Tree, _: Layout<'b>, _: &iced::Renderer, _: &Rectangle, _: Vector) -> Option<overlay::Element<'b, Msg, iced::Theme, iced::Renderer>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_on_the_picture_is_one_on_the_screen() {
        let wide = fitted(Rectangle::new(Point::new(100.0, 50.0), Size::new(740.0, 400.0)));
        assert_eq!(wide, Rectangle::new(Point::new(150.0, 50.0), Size::new(640.0, 400.0)));
        assert_eq!(spot(wide, Point::new(150.0, 50.0)), (0, 0));
        assert_eq!(spot(wide, Point::new(470.0, 250.0)), (640, 400));
        assert_eq!(spot(wide, Point::new(9999.0, -20.0)), (1279, 0), "a drag past the edge stays on it");
    }
}
