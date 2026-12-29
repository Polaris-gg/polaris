//! A picture of the chat, large (`ExpandedImageDialog.tsx`, `ZoomableImage.tsx`): over the
//! darkened window, with the others of its message a step to the left or right. A click zooms in
//! where it lands and back out, the wheel zooms around the pointer, and dragging moves a picture
//! that is larger than its place.

use crate::app::*;
use crate::file_picture::Picture as Pixels;
use crate::fit::fit;
use crate::icons::icon;
use crate::theme::Tokens;
use crate::ui::fade;
use crate::uifont::text;
use crate::view::*;
use iced::advanced::image::Renderer as _;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget};
use iced::keyboard::{self, key::Named};
use iced::widget::image::Handle;
use iced::widget::{button, column, container, markdown, mouse_area, opaque, row, space, stack};
use iced::{Alignment, Border, Color, Event, Length, Padding, Point, Rectangle, Shadow, Size, Task, Vector, mouse};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How far a picture zooms in (`MAX_ZOOM`).
const MOST: f32 = 8.0;
/// Farther than this a press is a drag, not a click.
const SLACK: f32 = 4.0;
/// An arrow key moves a zoomed picture by this much.
const STEP: f32 = 40.0;
/// One notch of the wheel, as a browser counts it.
const NOTCH: f32 = 100.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub path: PathBuf,
    pub name: String,
}

impl Picture {
    /// The picture a Markdown image shows, when it is a file on this machine (named from `folder`
    /// on, if there is one): anything remote stays a link.
    pub fn of_url(url: &str, alt: &str, folder: Option<&Path>) -> Option<Self> {
        let named = Path::new(url.split(['?', '#']).next()?);
        named.extension().and_then(|x| x.to_str()).filter(|x| ["png", "jpg", "jpeg", "gif", "webp"].contains(&x.to_ascii_lowercase().as_str()))?;
        let path = polaris_core::files::linked(url, folder)?;
        let name = if alt.trim().is_empty() { path.file_name()?.to_string_lossy().into_owned() } else { alt.trim().to_owned() };
        Some(Self { path, name })
    }
}

#[derive(Clone, Debug)]
pub enum ViewerMsg {
    /// These pictures, the one at this place first.
    Open(Vec<Picture>, usize),
    /// A picture of the reply at this place of the thread, with the reply's others.
    OpenIn(Picture, Option<u64>),
    /// One that is in no file, and what to call it.
    Made(Pixels, &'static str),
    /// To the next picture, or the one before.
    Step(i32),
    Close,
}

pub struct Viewer {
    pictures: Vec<Picture>,
    at: usize,
    /// The size its file says it has; none when the file is gone or no picture.
    size: Option<Size>,
    /// The one picture, when it is in no file.
    made: Option<Pixels>,
}

impl Viewer {
    fn new(pictures: Vec<Picture>, at: usize) -> Option<Self> {
        let size = file_size(&pictures.get(at)?.path);
        Some(Self { pictures, at, size, made: None })
    }

    fn made(made: Pixels, name: &str) -> Self {
        Self { pictures: vec![Picture { path: PathBuf::new(), name: name.to_owned() }], at: 0, size: Some(made.size), made: Some(made) }
    }

    fn step(&mut self, by: i32) {
        self.at = (self.at as i32 + by).rem_euclid(self.pictures.len() as i32) as usize;
        self.size = file_size(&self.pictures[self.at].path);
    }

    /// "map.png (2/3)", or only the name of a single picture.
    fn caption(&self) -> String {
        let name = &self.pictures[self.at].name;
        if self.pictures.len() > 1 { format!("{name} ({}/{})", self.at + 1, self.pictures.len()) } else { name.clone() }
    }
}

fn file_size(path: &Path) -> Option<Size> {
    image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_dimensions().ok().map(|(w, h)| Size::new(w as f32, h as f32))
}

/// The pictures among `items` that can be shown, in reading order. `folder`: see [`Picture::of_url`].
fn pictures(items: &[markdown::Item], folder: Option<&Path>, out: &mut Vec<Picture>) {
    for item in items {
        match item {
            markdown::Item::Image { url, alt, .. } => {
                let (_, name) = crate::html::before_picture(alt.spans(markdown::Style::from(iced::Theme::Dark)).to_vec());
                out.extend(Picture::of_url(url, &joined(&name), folder));
            }
            markdown::Item::List { bullets, .. } => {
                for bullet in bullets {
                    let (markdown::Bullet::Point { items } | markdown::Bullet::Task { items, .. }) = bullet;
                    pictures(items, folder, out);
                }
            }
            markdown::Item::Quote(items) => pictures(items, folder, out),
            _ => {}
        }
    }
}

/// The plain words of a text.
pub fn joined(spans: &[crate::named::Span]) -> String {
    spans.iter().map(|s| s.text.as_ref()).collect()
}

/// How much room a picture has in a window (`--media-width`, `--media-height`): the steps keep
/// to its sides, the button that closes and the name over and under it.
fn room(window: Size) -> Size {
    Size::new((window.width * 0.92 - 96.0).max(1.0), (window.height * 0.86).min(window.height - 160.0).max(1.0))
}

impl App {
    pub fn viewer_update(&mut self, msg: ViewerMsg) -> Task<Msg> {
        match msg {
            ViewerMsg::Open(pictures, at) => self.viewer = Viewer::new(pictures, at),
            ViewerMsg::OpenIn(picture, reply) => {
                let mut all = Vec::new();
                let shown = self.active_thread.as_ref().and_then(|id| self.md.get(id)).zip(reply).and_then(|(replies, i)| replies.get(i as usize)?.as_ref());
                if let Some(reply) = shown {
                    let folder = self.active_thread.as_ref().and_then(|id| self.thread_dir(id));
                    pictures(reply.content.items(), folder.as_deref(), &mut all);
                }
                self.viewer = match all.iter().position(|p| *p == picture) {
                    Some(at) => Viewer::new(all, at),
                    None => Viewer::new(vec![picture], 0),
                };
            }
            ViewerMsg::Made(made, name) => self.viewer = Some(Viewer::made(made, name)),
            ViewerMsg::Step(by) => {
                if let Some(v) = &mut self.viewer {
                    v.step(by);
                }
            }
            ViewerMsg::Close => self.viewer = None,
        }
        Task::none()
    }

    pub fn viewer_overlay<'a>(&'a self, t: Tokens, v: &'a Viewer) -> El<'a> {
        let close = || Msg::Viewer(ViewerMsg::Close);
        let room = room(self.window);
        let picture = &v.pictures[v.at];
        let many = v.pictures.len() > 1;
        let shown: El<'a> = match v.size {
            Some(size) => {
                let from = v.made.clone().map_or_else(|| Source::File(Handle::from_path(&picture.path)), Source::Made);
                Zoomable { from, key: key_of(&(v.at, &picture.path)), size, room, many, paper: t.background, ring: fade(t.border, t.border.a * 0.7) }.into()
            }
            None => {
                let words = text("Image unavailable. The file may have been moved or deleted.").size(t.s(14.0)).color(Color::WHITE).align_x(Alignment::Center);
                let card = container(words).center_x(room.width.min(512.0)).center_y(192.0).padding(24).style(move |_| surface(Color::BLACK, fade(t.border, t.border.a * 0.7), 8.0));
                Lone { card: card.into(), many }.into()
            }
        };
        let white = |a: f32| Color { a, ..Color::WHITE };
        let shut = button(container(icon("x", 14.0, Color::WHITE)).center(24.0)).padding(0).on_press(close()).flat(Some(Color::from_rgba(0.0, 0.0, 0.0, 0.65)), white(0.12), Color::WHITE, 8.0);
        let name = container(fit(v.caption(), t.s(12.0)).color(white(0.8))).max_width(room.width);
        // The close button hangs over the picture's corner, and as much room under the name keeps
        // the picture in the middle.
        let middle = column![
            container(shut).align_right(Length::Fill).height(40.0),
            shown,
            container(name).center_x(Length::Fill).padding(Padding { top: 8.0, bottom: 40.0, ..Padding::ZERO }),
        ]
        .width(Length::Shrink);
        let dark = opaque(mouse_area(container(space()).width(Length::Fill).height(Length::Fill).style(|_| surface(Color::from_rgba(0.0, 0.0, 0.0, 0.75), Color::TRANSPARENT, 0.0))).on_press(close()));
        let mut layers = stack![dark, container(middle).center(Length::Fill)];
        if many {
            let step = |name: &'static str, by: i32| button(container(icon(name, 20.0, white(0.9))).center(32.0)).padding(0).on_press(Msg::Viewer(ViewerMsg::Step(by))).flat(None, white(0.1), Color::WHITE, 8.0);
            let sides = row![step("chevron-left", -1), space::horizontal(), step("chevron-right", 1)];
            layers = layers.push(container(sides).center_y(Length::Fill).padding([0.0, self.window.width * 0.04]));
        }
        layers.into()
    }
}

// -------------------------------------------------------------------------- Zoom

/// How a picture is magnified and which part of it is in sight. All in pixels of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Zoom {
    by: f32,
    /// The part in sight starts here.
    from: Vector,
}

impl Default for Zoom {
    fn default() -> Self {
        Self { by: 1.0, from: Vector::ZERO }
    }
}

/// `size` made to fit into `room`; a small picture keeps its size.
fn fitted(size: Size, room: Size) -> Size {
    let k = (room.width / size.width.max(1.0)).min(room.height / size.height.max(1.0)).min(1.0);
    Size::new(size.width * k, size.height * k)
}

impl Zoom {
    /// The whole picture as it is magnified; `whole` is what it measures at rest.
    fn picture(&self, whole: Size) -> Size {
        Size::new(whole.width * self.by, whole.height * self.by)
    }

    /// The frame it is seen through: it grows with the picture until the room runs out.
    fn frame(&self, whole: Size, room: Size) -> Size {
        let p = self.picture(whole);
        Size::new(p.width.min(room.width), p.height.min(room.height))
    }

    fn pan(&mut self, whole: Size, room: Size, to: Vector) {
        let (p, f) = (self.picture(whole), self.frame(whole, room));
        self.from = Vector::new(to.x.clamp(0.0, (p.width - f.width).max(0.0)), to.y.clamp(0.0, (p.height - f.height).max(0.0)));
    }

    /// Magnifies so that what is under `point` stays under it. The point counts from the middle
    /// of the frame, which stays where it is while the frame grows.
    fn to(&mut self, by: f32, whole: Size, room: Size, point: Vector) {
        let old = self.frame(whole, room);
        let spot = Vector::new((self.from.x + point.x + old.width / 2.0) / self.by, (self.from.y + point.y + old.height / 2.0) / self.by);
        self.by = by.clamp(1.0, MOST);
        let new = self.frame(whole, room);
        self.pan(whole, room, Vector::new(spot.x * self.by - point.x - new.width / 2.0, spot.y * self.by - point.y - new.height / 2.0));
    }

    /// An arrow key's step; nothing when the picture fits that way, so that the key can go to
    /// the next picture instead.
    fn arrow(&mut self, key: Named, whole: Size, room: Size) -> bool {
        let (p, f) = (self.picture(whole), self.frame(whole, room));
        let by = match key {
            Named::ArrowLeft | Named::ArrowRight if p.width <= f.width => return false,
            _ if self.by <= 1.0 => return false,
            Named::ArrowLeft => Vector::new(-STEP, 0.0),
            Named::ArrowRight => Vector::new(STEP, 0.0),
            Named::ArrowUp => Vector::new(0.0, -STEP),
            Named::ArrowDown => Vector::new(0.0, STEP),
            _ => return false,
        };
        self.pan(whole, room, self.from + by);
        true
    }
}

enum Source {
    File(Handle),
    Made(Pixels),
}

/// The picture itself. While it is there it takes every key, so nothing is typed into the
/// composer behind it; the window's shortcuts and Escape are heard elsewhere (`hear_keys`).
struct Zoomable {
    from: Source,
    key: u64,
    /// As its file says; the renderer knows better where the file asks to be turned.
    size: Size,
    room: Size,
    many: bool,
    paper: Color,
    ring: Color,
}

#[derive(Default)]
struct Hold {
    key: u64,
    room: Size,
    whole: Size,
    zoom: Zoom,
    /// Where the button went down, what was in sight then, and whether it was a drag since.
    press: Option<(Point, Vector, bool)>,
    /// The second click of a double click does not undo the first.
    clicked: Option<Instant>,
}

/// The step a key asks for, when there are several pictures.
fn step_key(key: &keyboard::Key) -> Option<i32> {
    match key {
        keyboard::Key::Named(Named::ArrowLeft) => Some(-1),
        keyboard::Key::Named(Named::ArrowRight) => Some(1),
        _ => None,
    }
}

impl Widget<Msg, iced::Theme, iced::Renderer> for Zoomable {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Hold>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Hold::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, _: &layout::Limits) -> layout::Node {
        let st = tree.state.downcast_mut::<Hold>();
        // Another picture, or another window: whole again.
        if st.key != self.key || st.room != self.room {
            *st = Hold { key: self.key, room: self.room, ..Hold::default() };
        }
        let size = match &self.from {
            Source::File(handle) => renderer.measure_image(handle).map_or(self.size, |s| Size::new(s.width as f32, s.height as f32)),
            Source::Made(_) => self.size,
        };
        st.whole = fitted(size, self.room);
        layout::Node::new(st.zoom.frame(st.whole, self.room))
    }

    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, _: &iced::Renderer, _: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>, _: &Rectangle) {
        let st = tree.state.downcast_mut::<Hold>();
        let bounds = layout.bounds();
        let (whole, room, was) = (st.whole, self.room, st.zoom);
        let from_middle = |p: Point| p - bounds.center();
        match event {
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let Some(at) = cursor.position_over(bounds) else { return };
                let up = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => y * NOTCH,
                    mouse::ScrollDelta::Pixels { y, .. } => *y,
                };
                st.zoom.to(was.by * (up * 0.002).exp(), whole, room, from_middle(at));
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let Some(at) = cursor.position_over(bounds) else { return };
                st.press = Some((at, was.from, false));
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let Some((at, from, dragged)) = &mut st.press else { return };
                let way = *position - *at;
                *dragged |= way.x.hypot(way.y) > SLACK;
                let to = *from - way;
                st.zoom.pan(whole, room, to);
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let Some((_, _, dragged)) = st.press.take() else { return };
                shell.capture_event();
                shell.request_redraw();
                let twice = st.clicked.is_some_and(|at| at.elapsed() < Duration::from_millis(400));
                if let Some(at) = cursor.position_over(bounds).filter(|_| !dragged && !twice) {
                    st.clicked = Some(Instant::now());
                    st.zoom.to(if was.by > 1.0 { 1.0 } else { 2.0 }, whole, room, from_middle(at));
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, repeat, .. }) => {
                shell.capture_event();
                if modifiers.command() || modifiers.alt() {
                    return;
                }
                let middle = Vector::ZERO;
                match key.as_ref() {
                    keyboard::Key::Named(Named::Enter | Named::Space) if !repeat => st.zoom.to(if was.by > 1.0 { 1.0 } else { 2.0 }, whole, room, middle),
                    keyboard::Key::Character("+" | "=") => st.zoom.to(was.by * 1.5, whole, room, middle),
                    keyboard::Key::Character("-") => st.zoom.to(was.by / 1.5, whole, room, middle),
                    keyboard::Key::Character("0") => st.zoom.to(1.0, whole, room, middle),
                    keyboard::Key::Named(named) if st.zoom.arrow(named, whole, room) => {}
                    _ => {
                        if let Some(by) = step_key(key).filter(|_| self.many) {
                            shell.publish(Msg::Viewer(ViewerMsg::Step(by)));
                        }
                    }
                }
            }
            _ => {}
        }
        if st.zoom != was {
            shell.invalidate_layout();
            shell.request_redraw();
        }
    }

    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, _: &Rectangle, _: &iced::Renderer) -> mouse::Interaction {
        let st = tree.state.downcast_ref::<Hold>();
        if st.zoom.by > 1.0 && st.press.is_some() {
            mouse::Interaction::Grabbing
        } else if !cursor.is_over(layout.bounds()) {
            mouse::Interaction::None
        } else if st.zoom.by > 1.0 {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::ZoomIn
        }
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, _: &iced::Theme, _: &renderer::Style, layout: Layout<'_>, _: mouse::Cursor, _: &Rectangle) {
        let st = tree.state.downcast_ref::<Hold>();
        let bounds = layout.bounds();
        let edge = Border { radius: 8.0.into(), ..Border::default() };
        // What shows through a picture that is not solid all over.
        renderer.fill_quad(Quad { bounds, border: edge, shadow: Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.4), offset: Vector::new(0.0, 16.0), blur_radius: 40.0 }, snap: false }, self.paper);
        let picture = Rectangle::new(bounds.position() - st.zoom.from, st.zoom.picture(st.whole));
        let handle = match &self.from {
            Source::File(handle) => handle.clone(),
            Source::Made(made) => made.at(picture.width * crate::bot::scale()),
        };
        renderer.with_layer(bounds, |renderer| {
            renderer.draw_image(iced::advanced::image::Image { border_radius: 8.0.into(), ..iced::advanced::image::Image::new(handle) }, picture, bounds);
        });
        renderer.with_layer(bounds.expand(1.0), |renderer| {
            renderer.fill_quad(Quad { bounds: bounds.expand(1.0), border: Border { color: self.ring, width: 1.0, radius: 9.0.into() }, shadow: Shadow::default(), snap: false }, Color::TRANSPARENT);
        });
    }
}

impl<'a> From<Zoomable> for El<'a> {
    fn from(z: Zoomable) -> El<'a> {
        iced::Element::new(z)
    }
}

/// What stands in a missing picture's place. It takes the keys as a picture does, and the arrows
/// go on to the others.
struct Lone<'a> {
    card: El<'a>,
    many: bool,
}

impl Widget<Msg, iced::Theme, iced::Renderer> for Lone<'_> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.card)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.card));
    }

    fn size(&self) -> Size<Length> {
        self.card.as_widget().size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        self.card.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }

    fn update(&mut self, _: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, _: &iced::Renderer, _: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>, _: &Rectangle) {
        match event {
            Event::Keyboard(keyboard::Event::KeyPressed { key, .. }) => {
                shell.capture_event();
                if let Some(by) = step_key(key).filter(|_| self.many) {
                    shell.publish(Msg::Viewer(ViewerMsg::Step(by)));
                }
            }
            // A click on it is not one beside it.
            Event::Mouse(mouse::Event::ButtonPressed(_)) if cursor.is_over(layout.bounds()) => shell.capture_event(),
            _ => {}
        }
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        self.card.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
    }
}

impl<'a> From<Lone<'a>> for El<'a> {
    fn from(l: Lone<'a>) -> El<'a> {
        iced::Element::new(l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Size = Size::new(1000.0, 600.0);

    #[test]
    fn a_picture_fits_its_room_and_is_never_blown_up() {
        assert_eq!(fitted(Size::new(2000.0, 600.0), ROOM), Size::new(1000.0, 300.0));
        assert_eq!(fitted(Size::new(600.0, 1200.0), ROOM), Size::new(300.0, 600.0));
        assert_eq!(fitted(Size::new(16.0, 16.0), ROOM), Size::new(16.0, 16.0));
    }

    #[test]
    fn zooming_keeps_what_is_under_the_pointer() {
        let whole = Size::new(1000.0, 500.0);
        let spot = |z: &Zoom, p: Vector| {
            let f = z.frame(whole, ROOM);
            ((z.from.x + p.x + f.width / 2.0) / z.by, (z.from.y + p.y + f.height / 2.0) / z.by)
        };
        let at = Vector::new(200.0, 50.0);
        let mut z = Zoom::default();
        let before = spot(&z, at);
        z.to(2.0, whole, ROOM, at);
        assert_eq!(z.frame(whole, ROOM), ROOM, "it grows until the room runs out");
        assert_eq!(spot(&z, at), before);
        z.to(5.0, whole, ROOM, at);
        let after = spot(&z, at);
        assert!((after.0 - before.0).abs() < 0.01 && (after.1 - before.1).abs() < 0.01, "{after:?} {before:?}");
        // No farther than eight times, and back out it is whole again.
        z.to(50.0, whole, ROOM, at);
        assert_eq!(z.by, MOST);
        z.to(0.2, whole, ROOM, at);
        assert_eq!(z, Zoom::default());
    }

    #[test]
    fn dragging_stops_at_the_edges() {
        let whole = Size::new(1000.0, 500.0);
        let mut z = Zoom::default();
        z.pan(whole, ROOM, Vector::new(50.0, 50.0));
        assert_eq!(z.from, Vector::ZERO, "all of it is in sight");
        z.to(2.0, whole, ROOM, Vector::ZERO);
        z.pan(whole, ROOM, Vector::new(-10.0, 9999.0));
        assert_eq!(z.from, Vector::new(0.0, 400.0));
    }

    #[test]
    fn arrows_move_a_zoomed_picture_and_else_go_to_the_next() {
        let (tall, mut z) = (Size::new(100.0, 600.0), Zoom::default());
        assert!(!z.arrow(Named::ArrowDown, tall, ROOM));
        z.to(2.0, tall, ROOM, Vector::ZERO);
        let was = z.from;
        assert!(z.arrow(Named::ArrowDown, tall, ROOM));
        assert_eq!(z.from.y, was.y + STEP);
        // Twice as wide it still fits: left and right are for the other pictures.
        assert!(!z.arrow(Named::ArrowRight, tall, ROOM));
        z.to(8.0, Size::new(400.0, 600.0), ROOM, Vector::ZERO);
        assert!(z.arrow(Named::ArrowRight, Size::new(400.0, 600.0), ROOM));
    }

    #[test]
    fn a_reply_shows_its_pictures_in_reading_order() {
        let dir = std::env::temp_dir().join(format!("polaris-viewer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str| {
            let path = dir.join(name);
            image::RgbaImage::new(3, 2).save(&path).unwrap();
            path.to_string_lossy().replace('\\', "/")
        };
        let (a, b) = (file("a.png"), file("b.png"));
        let text = format!("Before: ![The map]({a})\n\n![](https://example.com/far.png)\n\n![gone]({a}.png)\n\n> ![](b.png)\n");
        let mut found = Vec::new();
        pictures(markdown::Content::parse(&crate::html::read(&text)).items(), Some(&dir), &mut found);
        assert_eq!(found[1].path, polaris_core::files::linked(&b, None).unwrap());
        assert_eq!(found.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["The map", "b.png"], "neither the remote one nor the missing one");

        let mut v = Viewer::new(found, 1).unwrap();
        assert_eq!((v.caption().as_str(), v.size), ("b.png (2/2)", Some(Size::new(3.0, 2.0))));
        v.step(1);
        assert_eq!(v.caption(), "The map (1/2)", "after the last comes the first");
        std::fs::remove_file(&v.pictures[1].path).unwrap();
        v.step(-1);
        assert_eq!(v.size, None, "gone since");
        assert_eq!(Viewer::new(vec![v.pictures[0].clone()], 0).unwrap().caption(), "The map");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_diagram_is_seen_large_without_a_file() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20"/></svg>"#;
        let v = Viewer::made(Pixels::vector(svg, 4.0, 4096).unwrap(), "Mermaid diagram");
        // As large as it is in the text, whatever number of pixels it is drawn with.
        assert_eq!((v.caption().as_str(), v.size, v.pictures.len()), ("Mermaid diagram", Some(Size::new(40.0, 20.0)), 1));
    }
}
