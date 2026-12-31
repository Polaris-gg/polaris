//! Small shapes as pictures. The graphics library smooths the edges of drawn shapes in a pass over
//! the whole window, one for each layer that has any, every time the window is drawn. A graphics
//! card hardly notices. Without one it was nine tenths of the work (240 of 270 ms for a window of
//! 940 by 640 with a composer in it). So what stands on every page is drawn here, by the processor
//! and as smooth, once for each way it looks, and costs no more than an icon after that.

use crate::app::Msg;
use crate::view::El;
use iced::advanced::renderer::Headless;
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, image, layout, renderer};
use iced::widget::canvas;
use iced::{Color, Element, Event, Length, Pixels, Rectangle, Size, Vector, event, mouse, window};
use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};

/// A canvas program that can say when it looks different.
pub trait Shape: canvas::Program<Msg> {
    /// All that its picture depends on, but for its size, as a number (`look_of`). `over`: the
    /// pointer is on it.
    fn look(&self, state: &Self::State, over: bool) -> u64;

    /// How far it is drawn beyond its box, which is `size`.
    fn spill(&self, _size: Size) -> f32 {
        0.0
    }
}

pub fn look_of(parts: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

/// A colour as something that can be compared exactly.
pub fn ink(c: Color) -> [u32; 4] {
    [c.r, c.g, c.b, c.a].map(f32::to_bits)
}

/// A `canvas` for a [`Shape`].
pub struct Still<P> {
    shape: P,
    size: Size<Length>,
    /// The pointer's look over it, as of the last picture of the window.
    pointer: Option<mouse::Interaction>,
}

pub fn still<P: Shape>(shape: P) -> Still<P> {
    Still { shape, size: Size::new(Length::Fill, Length::Fill), pointer: None }
}

impl<P> Still<P> {
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.size.width = width.into();
        self
    }

    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.size.height = height.into();
        self
    }
}

struct Kept<S> {
    state: S,
    /// The picture, with the look and the pixels it was made for.
    made: RefCell<Option<((u64, u32, u32), image::Handle)>>,
}

impl<P: Shape> Widget<Msg, iced::Theme, iced::Renderer> for Still<P>
where
    P::State: 'static,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Kept<P::State>>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Kept { state: P::State::default(), made: RefCell::default() })
    }

    fn size(&self) -> Size<Length> {
        self.size
    }

    fn layout(&mut self, _: &mut Tree, _: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, self.size.width, self.size.height)
    }

    // As `iced::widget::Canvas` does it.
    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, _: &iced::Renderer, _: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>, _: &Rectangle) {
        let (bounds, kept) = (layout.bounds(), tree.state.downcast_mut::<Kept<P::State>>());
        if let Some(action) = self.shape.update(&mut kept.state, event, bounds, cursor) {
            let (message, redraw, heard) = action.into_inner();
            shell.request_redraw_at(redraw);
            if let Some(message) = message {
                shell.publish(message);
            }
            if heard == event::Status::Captured {
                shell.capture_event();
            }
        }
        if shell.redraw_request() != window::RedrawRequest::NextFrame {
            let pointer = self.shape.mouse_interaction(&kept.state, bounds, cursor);
            if matches!(event, Event::Window(window::Event::RedrawRequested(_))) {
                self.pointer = Some(pointer);
            } else if self.pointer.is_some_and(|last| last != pointer) {
                shell.request_redraw();
            }
        }
    }

    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, _: &Rectangle, _: &iced::Renderer) -> mouse::Interaction {
        self.shape.mouse_interaction(&tree.state.downcast_ref::<Kept<P::State>>().state, layout.bounds(), cursor)
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, _: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let b = layout.bounds();
        let spill = self.shape.spill(b.size());
        let all = b.expand(spill);
        if b.width < 1.0 || b.height < 1.0 || !all.intersects(viewport) {
            return;
        }
        let kept = tree.state.downcast_ref::<Kept<P::State>>();
        // Whole pixels of the screen, so that nothing of it is smeared.
        let k = crate::bot::scale();
        let (x, y) = ((all.x * k).round(), (all.y * k).round());
        let (wide, high) = ((all.width * k).ceil(), (all.height * k).ceil());
        let look = (self.shape.look(&kept.state, cursor.is_over(b)), wide as u32, high as u32);
        let mut made = kept.made.borrow_mut();
        if made.as_ref().is_none_or(|(of, _)| *of != look) {
            *made = paint(|pen| self.shape.draw(&kept.state, pen, theme, b, cursor), spill, Size::new(look.1, look.2), k).map(|picture| (look, picture));
        }
        if let Some((_, picture)) = &*made {
            let mut picture = image::Image::new(picture.clone());
            picture.snap = true;
            image::Renderer::draw_image(renderer, picture, Rectangle { x: x / k, y: y / k, width: wide / k, height: high / k }, *viewport);
        }
    }
}

impl<'a, P: Shape + 'a> From<Still<P>> for El<'a>
where
    P::State: 'static,
{
    fn from(still: Still<P>) -> Self {
        Element::new(still)
    }
}

/// What `shapes` draws, `spill` further in, as a picture of `size` pixels at `k` pixels a unit.
fn paint(shapes: impl FnOnce(&iced::Renderer) -> Vec<canvas::Geometry>, spill: f32, size: Size<u32>, k: f32) -> Option<image::Handle> {
    use iced::advanced::graphics::geometry::Renderer as _;
    thread_local!(static PEN: RefCell<Option<iced::Renderer>> = const { RefCell::new(None) });
    PEN.with_borrow_mut(|pen| {
        if pen.is_none() {
            // The renderer that draws without a graphics card is there at once: asked a single time,
            // as the window may be drawn by a program that waits for others itself.
            let made = std::pin::pin!(<iced::Renderer as Headless>::new(iced::Font::DEFAULT, Pixels(16.0), Some("tiny-skia")));
            if let std::task::Poll::Ready(made) = made.poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
                *pen = made;
            }
        }
        let pen = pen.as_mut()?;
        pen.reset(Rectangle::with_size(Size::new(size.width as f32 / k, size.height as f32 / k)));
        let drawn = shapes(pen);
        pen.with_translation(Vector::new(spill, spill), |pen| drawn.into_iter().for_each(|one| pen.draw_geometry(one)));
        let mut pixels = pen.screenshot(size, k, Color::TRANSPARENT);
        // It gives colours that are multiplied with their alpha, and a picture is to have them plain.
        for pixel in pixels.as_chunks_mut::<4>().0 {
            let a = u16::from(pixel[3]);
            if a != 0 && a != 255 {
                pixel[..3].iter_mut().for_each(|c| *c = ((u16::from(*c) * 255 + a / 2) / a).min(255) as u8);
            }
        }
        Some(image::Handle::from_rgba(size.width, size.height, pixels))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::Point;

    /// A bar over the lower half, with a dot that sticks out at the top left.
    struct Bar(Color);

    impl canvas::Program<Msg> for Bar {
        type State = ();

        fn draw(&self, _: &(), renderer: &iced::Renderer, _: &iced::Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<canvas::Geometry> {
            let mut frame = canvas::Frame::with_bounds(renderer, Rectangle::with_size(bounds.size()).expand(2.0));
            frame.fill_rectangle(Point::new(0.0, bounds.height / 2.0), Size::new(bounds.width, bounds.height / 2.0), self.0);
            frame.fill_rectangle(Point::new(-2.0, -2.0), Size::new(1.0, 1.0), Color::WHITE);
            vec![frame.into_geometry()]
        }
    }

    impl Shape for Bar {
        fn look(&self, _: &(), over: bool) -> u64 {
            look_of((ink(self.0), over))
        }

        fn spill(&self, _: Size) -> f32 {
            2.0
        }
    }

    fn pixels(picture: &image::Handle) -> &[u8] {
        let image::Handle::Rgba { pixels, .. } = picture else { panic!("{picture:?}") };
        pixels
    }

    #[test]
    fn a_shape_is_painted_with_plain_colours_and_what_sticks_out() {
        let bar = Bar(Color::from_rgba8(200, 100, 40, 0.5));
        let bounds = Rectangle::new(Point::new(70.0, 30.0), Size::new(8.0, 6.0));
        let draw = |pen: &iced::Renderer| canvas::Program::draw(&bar, &(), pen, &iced::Theme::Dark, bounds, mouse::Cursor::Unavailable);
        // 8 by 6 with two on each side, at twice the size.
        let picture = paint(draw, 2.0, Size::new(24, 20), 2.0).expect("there is always this renderer");
        let at = |x: usize, y: usize| -> [u8; 4] { pixels(&picture)[(y * 24 + x) * 4..][..4].try_into().unwrap() };
        assert_eq!((at(0, 0), at(1, 1), at(2, 2)), ([255; 4], [255; 4], [0; 4]));
        assert_eq!((at(10, 9)[3], at(3, 12)[3], at(20, 12)[3]), (0, 0, 0), "above and beside the bar");
        let [r, g, b, a] = at(10, 12);
        assert!((127..=128).contains(&a) && r.abs_diff(200) < 2 && g.abs_diff(100) < 2 && b.abs_diff(40) < 2, "{r} {g} {b} {a}");
    }

    #[test]
    fn it_is_painted_again_only_when_it_looks_different() {
        let (theme, style, mut renderer) = (iced::Theme::Dark, renderer::Style { text_color: Color::WHITE }, iced::futures::executor::block_on(<iced::Renderer as Headless>::new(iced::Font::DEFAULT, Pixels(16.0), Some("tiny-skia"))).unwrap());
        let mut tree = Tree::new(&still(Bar(Color::BLACK)) as &dyn Widget<Msg, iced::Theme, iced::Renderer>);
        let mut picture = |color: Color, size: f32, pointer: Point| {
            let mut bar = still(Bar(color)).width(size).height(size);
            let node = Widget::layout(&mut bar, &mut tree, &renderer, &layout::Limits::new(Size::ZERO, Size::new(100.0, 100.0)));
            Widget::draw(&bar, &tree, &mut renderer, &theme, &style, Layout::new(&node), mouse::Cursor::Available(pointer), &Rectangle::with_size(Size::new(100.0, 100.0)));
            tree.state.downcast_ref::<Kept<()>>().made.borrow().as_ref().map(|(_, picture)| picture.id()).unwrap()
        };
        let (away, on) = (Point::new(90.0, 90.0), Point::new(5.0, 5.0));
        let first = picture(Color::BLACK, 20.0, away);
        assert_eq!(picture(Color::BLACK, 20.0, Point::new(80.0, 90.0)), first);
        let second = picture(Color::BLACK, 20.0, on);
        assert!(second != first && picture(Color::WHITE, 20.0, on) != second && picture(Color::BLACK, 21.0, on) != second);
    }
}
