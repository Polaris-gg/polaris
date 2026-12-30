//! Where one selection goes over several texts, and what copying it gives.

use super::*;

/// The part of a scrolled list in which text can be selected. It has to be what the list
/// scrolls, so that the pointer it is given is a place in the list.
pub struct Area<'a, Message> {
    pub(super) content: Element<'a, Message>,
    /// Another key (another thread) starts without a selection.
    pub(super) key: u64,
    pub(super) on_select: Option<Box<dyn Fn(Option<Selected>) -> Message + 'a>>,
}

pub fn area<'a, Message: 'a>(key: u64, content: impl Into<Element<'a, Message>>) -> Area<'a, Message> {
    Area { content: content.into(), key, on_select: None }
}

impl<'a, Message> Area<'a, Message> {
    /// Tells the app what was selected when a drag ends, and `None` once that no longer
    /// stands: the selection is gone, or the list moved under it.
    pub fn on_select(mut self, on_select: impl Fn(Option<Selected>) -> Message + 'a) -> Self {
        self.on_select = Some(Box::new(on_select));
        self
    }
}

impl<Message> Area<'_, Message> {
    /// Before the texts see an event: whether they are asked for their words, to mark a quote in
    /// them. Escape takes a mark away that would go by itself; moving the list, or a click, ends
    /// the way to one.
    fn mark_quote(&self, event: &Event, over: bool, shell: &mut Shell<'_, Message>) -> bool {
        SPOT.with(|s| {
            let mut s = s.borrow_mut();
            let Some(spot) = s.as_mut() else { return false };
            // One in the list beside this one is that one's.
            if spot.key != self.key {
                return false;
            }
            let going = matches!(spot.stage, Stage::Going(..));
            let end = match event {
                Event::Keyboard(keyboard::Event::KeyPressed { key: keyboard::Key::Named(keyboard::key::Named::Escape), .. }) => spot.stage != Stage::Held,
                Event::Mouse(mouse::Event::WheelScrolled { .. }) => going && over,
                Event::Mouse(mouse::Event::ButtonPressed(_)) => going,
                _ => false,
            };
            if end {
                *s = None;
                shell.request_redraw();
                return false;
            }
            spot.asking = matches!(event, Event::Window(window::Event::RedrawRequested(_)));
            spot.asking
        })
    }
}

#[derive(Default)]
pub(super) struct AreaState {
    pub(super) click: Option<Click>,
    pub(super) modifiers: keyboard::Modifiers,
    /// Where the pointer is in the window, and how far the list is scrolled under it.
    pub(super) pointer: Option<Point>,
    pub(super) scrolled: f32,
    pub(super) width: f32,
    /// The app was told of a selection and not yet that it is over.
    pub(super) told: bool,
}

/// Ctrl+C, or ⌘C on a Mac, on any keyboard layout.
pub(crate) fn is_copy(event: &Event) -> bool {
    matches!(event, Event::Keyboard(keyboard::Event::KeyPressed { key, physical_key, modifiers, .. })
        if modifiers.command() && !modifiers.alt() && key.to_latin(*physical_key) == Some('c'))
}

impl<Message> Widget<Message, iced::Theme, iced::Renderer> for Area<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<AreaState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(AreaState::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let node = self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits);
        let state = tree.state.downcast_mut::<AreaState>();
        let width = node.size().width;
        // At another width its lines broke anew: the two points no longer mean the text they were
        // put on.
        let moved = (state.width - width).abs() > 0.5;
        state.width = width;
        if moved && ends_in(self.key).is_some() {
            clear();
        }
        node
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, operation: &mut dyn Operation) {
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        // The texts hand over their selected parts while they see the event that asks for them:
        // the copy keys, and the end of a drag (on Linux what is selected is also what the middle
        // button pastes).
        let selected = || ends_in(self.key).is_some();
        let dragged = || selected() && SEL.with(|s| s.borrow().dragging);
        let copying = is_copy(event) && selected();
        let dropped = matches!(event, Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))) && dragged();
        if copying || dropped {
            SEL.with(|s| {
                let mut s = s.borrow_mut();
                s.gathering = true;
                s.pieces.clear();
            });
        }
        let marking = self.mark_quote(event, cursor.is_over(bounds), shell);
        let before = HERE.replace(self.key);
        self.content.as_widget_mut().update(&mut tree.children[0], event, layout, cursor, renderer, clipboard, shell, viewport);
        HERE.set(before);
        if marking {
            let track = anim::track(self.key);
            let again = SPOT.with(|s| {
                let mut s = s.borrow_mut();
                let (on, again) = s.as_mut().map_or((false, false), |spot| spot.step(track, |goal| anim::go(self.key, goal.max(0.0))));
                if !on {
                    *s = None;
                }
                again
            });
            if again {
                shell.request_redraw();
            }
        }
        let state = tree.state.downcast_mut::<AreaState>();
        if copying || dropped {
            let pieces = SEL.with(|s| {
                let mut s = s.borrow_mut();
                s.gathering = false;
                std::mem::take(&mut s.pieces)
            });
            let selected = join(&pieces);
            if !selected.is_empty() {
                clipboard.write(if copying { clipboard::Kind::Standard } else { clipboard::Kind::Primary }, selected.clone());
                if copying {
                    shell.capture_event();
                } else if let Some(on_select) = &self.on_select
                    && let Some(at) = state.pointer.or(cursor.position())
                {
                    state.told = true;
                    shell.publish(on_select(Some(Selected { text: selected, at, source: one_source(&pieces) })));
                }
            }
            if copying {
                return;
            }
        }
        // What the app was told no longer stands once the list moves or a new press begins.
        let over = match event {
            Event::Mouse(mouse::Event::WheelScrolled { .. }) => cursor.is_over(bounds),
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => true,
            _ => false,
        };
        if state.told && over {
            state.told = false;
            if let Some(on_select) = &self.on_select {
                shell.publish(on_select(None));
            }
        }

        // A pointer outside the list still drags the selection, as far as what is in sight.
        let reach = |window: Point, scrolled: f32| Point::new(window.x, (window.y + scrolled).clamp(viewport.y, viewport.y + viewport.height));
        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => state.modifiers = *modifiers,
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some(here) = cursor.position() {
                    state.scrolled = here.y - position.y;
                }
                state.pointer = Some(*position);
                let to = reach(*position, state.scrolled);
                if dragged() {
                    SEL.with(|s| {
                        if let Some((_, end)) = &mut s.borrow_mut().ends && *end != to {
                            *end = to;
                            shell.request_redraw();
                        }
                    });
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => match cursor.position_over(bounds) {
                Some(here) if !shell.is_event_captured() => {
                    let click = Click::new(state.pointer.unwrap_or(here), mouse::Button::Left, state.click);
                    state.click = Some(click);
                    let grain = match click.kind() {
                        click::Kind::Single => Grain::Letter,
                        click::Kind::Double => Grain::Word,
                        click::Kind::Triple => Grain::Block,
                    };
                    let extend = state.modifiers.shift() && grain == Grain::Letter && selected();
                    SEL.with(|s| {
                        let mut s = s.borrow_mut();
                        s.key = self.key;
                        s.ends = match s.ends {
                            Some((start, _)) if extend => Some((start, here)),
                            _ => Some((here, here)),
                        };
                        s.grain = if extend { s.grain } else { grain };
                        s.dragging = true;
                    });
                    shell.request_redraw();
                }
                // A button or a link took the press: what is selected stays.
                Some(_) => {}
                None => {
                    if selected() {
                        clear();
                        shell.request_redraw();
                    }
                }
            },
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if dragged() => {
                SEL.with(|s| {
                    let mut s = s.borrow_mut();
                    s.dragging = false;
                    // A click that went nowhere selects nothing.
                    if s.grain == Grain::Letter && s.ends.is_some_and(|(a, b)| a == b) {
                        s.ends = None;
                    }
                });
                shell.request_redraw();
            }
            // The list may scroll under a pointer that stays where it is.
            Event::Window(window::Event::RedrawRequested(_)) => {
                if let (Some(here), Some(window)) = (cursor.position(), state.pointer) {
                    state.scrolled = here.y - window.y;
                    if dragged() {
                        SEL.with(|s| {
                            if let Some((_, end)) = &mut s.borrow_mut().ends {
                                *end = here;
                            }
                        });
                    }
                }
            }
            _ => {}
        }
        // Gone, however that came about (a click, another thread, the app): the app hears it.
        if state.told && !selected() {
            state.told = false;
            if let Some(on_select) = &self.on_select {
                shell.publish(on_select(None));
            }
        }
    }

    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &iced::Renderer) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let before = HERE.replace(self.key);
        self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
        HERE.set(before);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
}
