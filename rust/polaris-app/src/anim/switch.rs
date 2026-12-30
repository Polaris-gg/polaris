//! The switch of the settings.

use super::*;

/// A toggle like the web app's: a pill track and a knob that slides.
pub struct Switch<M> {
    pub(super) on: bool,
    pub(super) on_toggle: Option<Box<dyn Fn(bool) -> M>>,
    pub(super) track_on: Color,
    pub(super) track_off: Color,
    pub(super) knob: Color,
}

pub(super) struct SwitchState {
    pub(super) pos: Tween,
    pub(super) hover: Tween,
    pub(super) init: bool,
}

pub fn switch<M>(on: bool, on_toggle: impl Fn(bool) -> M + 'static, track_on: Color, track_off: Color, knob: Color) -> Switch<M> {
    Switch { on, on_toggle: Some(Box::new(on_toggle)), track_on, track_off, knob }
}

pub(super) const SW: f32 = 30.0;

pub(super) const SH: f32 = 18.0;

impl<M, T, R: iced::advanced::Renderer> Widget<M, T, R> for Switch<M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<SwitchState>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(SwitchState { pos: Tween::at_rest(if self.on { 1.0 } else { 0.0 }), hover: Tween::at_rest(0.0), init: true })
    }
    fn diff(&self, tree: &mut Tree) {
        let st = tree.state.downcast_mut::<SwitchState>();
        let v = if self.on { 1.0 } else { 0.0 };
        if st.init {
            st.init = false;
            st.pos = Tween::at_rest(v);
        } else {
            st.pos.set(v, 0.2);
        }
    }
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(SW), Length::Fixed(SH))
    }
    fn layout(&mut self, _tree: &mut Tree, _renderer: &R, _limits: &layout::Limits) -> layout::Node {
        layout::Node::new(Size::new(SW, SH))
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &R,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _viewport: &Rectangle,
    ) {
        let st = tree.state.downcast_mut::<SwitchState>();
        let over = cursor.is_over(layout.bounds());
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if over => {
                if let Some(f) = &self.on_toggle {
                    shell.publish(f(!self.on));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let target = if over { 1.0 } else { 0.0 };
                if (st.hover.to - target).abs() > 0.5 {
                    st.hover.set(target, 0.12);
                    shell.request_redraw();
                }
            }
            e if is_redraw(e) && (st.pos.running() || st.hover.running()) => {
                shell.request_redraw();
            }
            _ => {}
        }
    }
    fn mouse_interaction(&self, _tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, _viewport: &Rectangle, _renderer: &R) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) { mouse::Interaction::Pointer } else { mouse::Interaction::None }
    }
    fn draw(&self, tree: &Tree, renderer: &mut R, _theme: &T, _style: &renderer::Style, layout: Layout<'_>, _cursor: mouse::Cursor, _viewport: &Rectangle) {
        let st = tree.state.downcast_ref::<SwitchState>();
        let b = layout.bounds();
        let p = st.pos.value();
        let mixc = |a: Color, c: Color, k: f32| Color::from_rgba(a.r + (c.r - a.r) * k, a.g + (c.g - a.g) * k, a.b + (c.b - a.b) * k, a.a + (c.a - a.a) * k);
        let track = mixc(self.track_off, self.track_on, p);
        let h = st.hover.value();
        let track = mixc(track, Color { a: track.a, ..Color::WHITE }, 0.06 * h);
        renderer.fill_quad(Quad { bounds: b, border: Border { radius: (SH / 2.0).into(), ..Default::default() }, snap: false, ..Default::default() }, track);
        let k = SH - 4.0;
        // The knob stretches a little mid-slide, like a pressed iOS switch.
        let stretch = (p * std::f32::consts::PI).sin() * 3.0;
        let x = b.x + 2.0 + (SW - 4.0 - k) * p - stretch * p;
        renderer.fill_quad(
            Quad {
                bounds: Rectangle { x, y: b.y + 2.0, width: k + stretch, height: k },
                border: Border { radius: (k / 2.0).into(), ..Default::default() },
                shadow: iced::Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.25), offset: Vector::new(0.0, 1.0), blur_radius: 3.0 },
                snap: false,
            },
            self.knob,
        );
    }
}
