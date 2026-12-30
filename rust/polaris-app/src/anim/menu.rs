//! Menus that take the keyboard.

use super::*;

/// A menu the keyboard can walk: the down and up arrows light its rows one after the other
/// (round and round, as the Electron app's menus do) and Enter runs the lit one. A row is a
/// [`Hover`] that was told what it runs; a list that scrolls follows the lit row. Moving the mouse
/// hands the highlight back to it. While it is on screen it takes those keys before anything
/// under it, so it belongs around pop-ups only.
pub struct Keys<'a, M, T, R> {
    pub(super) content: Element<'a, M, T, R>,
    /// What the left arrow does.
    pub(super) left: Option<M>,
}

pub fn keys<'a, M: Clone + 'static, T: 'a, R: iced::advanced::Renderer + 'a>(content: impl Into<Element<'a, M, T, R>>) -> Element<'a, M, T, R> {
    keys_left(content, None)
}

/// The same, with something to do for the left arrow.
pub fn keys_left<'a, M: Clone + 'static, T: 'a, R: iced::advanced::Renderer + 'a>(content: impl Into<Element<'a, M, T, R>>, left: Option<M>) -> Element<'a, M, T, R> {
    Element::new(Keys { content: content.into(), left })
}

/// The menu rows under `tree` in the order they are laid out, each with the scrolling list it is
/// in (its place in `scrolls`).
pub(super) fn gather<'t>(tree: &'t mut Tree, mut within: Option<usize>, rows: &mut Vec<(&'t mut HoverState, Option<usize>)>, scrolls: &mut Vec<&'t mut ScrollState>) {
    if tree.tag == tree::Tag::of::<HoverState>() {
        let st = tree.state.downcast_mut::<HoverState>();
        if st.row {
            rows.push((st, within));
            return;
        }
    } else if tree.tag == tree::Tag::of::<ScrollState>() {
        scrolls.push(tree.state.downcast_mut::<ScrollState>());
        within = Some(scrolls.len() - 1);
    }
    for child in &mut tree.children {
        gather(child, within, rows, scrolls);
    }
}

/// The row an arrow key lights among `n`: one on from `at` (the row lit, under the mouse or
/// chosen), round the ends; with none to start from, the first going down and the last going up.
pub(super) fn next_row(at: Option<usize>, n: usize, by: i32) -> Option<usize> {
    if n == 0 {
        return None;
    }
    Some(match at {
        Some(i) => (i as i32 + by).rem_euclid(n as i32) as usize,
        None if by > 0 => 0,
        None => n - 1,
    })
}

/// Lights the next row under `tree` and brings it into sight. `false`: there are no rows.
pub(super) fn light(tree: &mut Tree, by: i32) -> bool {
    let (mut rows, mut scrolls) = (Vec::new(), Vec::new());
    gather(tree, None, &mut rows, &mut scrolls);
    let at = rows.iter().position(|(r, _)| r.lit).or_else(|| rows.iter().position(|(r, _)| r.over && !r.mute)).or_else(|| rows.iter().position(|(r, _)| r.chosen));
    let Some(next) = next_row(at, rows.len(), by) else { return false };
    for (row, _) in &mut rows {
        (row.lit, row.mute) = (false, true);
    }
    let (row, scroll) = &mut rows[next];
    row.lit = true;
    if let Some(scroll) = *scroll {
        scrolls[scroll].show(row.bounds.y, row.bounds.height);
    }
    true
}

/// Gives the highlight back to the mouse. `true`: the keyboard had it.
pub(super) fn unlight(tree: &mut Tree) -> bool {
    let (mut rows, mut scrolls) = (Vec::new(), Vec::new());
    gather(tree, None, &mut rows, &mut scrolls);
    let had = rows.iter().any(|(r, _)| r.lit || r.mute);
    for (row, _) in &mut rows {
        (row.lit, row.mute) = (false, false);
    }
    had
}

impl<M: Clone + 'static, T, R: iced::advanced::Renderer> Widget<M, T, R> for Keys<'_, M, T, R> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }
    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }
    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }
    fn layout(&mut self, tree: &mut Tree, renderer: &R, limits: &layout::Limits) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &R, op: &mut dyn Operation) {
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, op);
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &R,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        use keyboard::key::Named;
        if let Event::Keyboard(keyboard::Event::KeyPressed { key: keyboard::Key::Named(key), modifiers, .. }) = event
            && !shell.is_event_captured()
            && !modifiers.command()
            && !modifiers.alt()
        {
            match key {
                Named::ArrowDown | Named::ArrowUp => {
                    if light(&mut tree.children[0], if *key == Named::ArrowDown { 1 } else { -1 }) {
                        shell.request_redraw();
                        shell.capture_event();
                        return;
                    }
                }
                Named::ArrowLeft => {
                    if let Some(msg) = &self.left {
                        shell.publish(msg.clone());
                        shell.capture_event();
                        return;
                    }
                }
                Named::Enter => {
                    let (mut rows, mut scrolls) = (Vec::new(), Vec::new());
                    gather(&mut tree.children[0], None, &mut rows, &mut scrolls);
                    let runs = rows.iter().find(|(r, _)| r.lit).and_then(|(r, _)| r.runs.as_ref()).and_then(|m| m.downcast_ref::<M>()).cloned();
                    if let Some(msg) = runs {
                        shell.publish(msg);
                        shell.capture_event();
                        return;
                    }
                }
                _ => {}
            }
        }
        self.content.as_widget_mut().update(&mut tree.children[0], event, layout, cursor, renderer, clipboard, shell, viewport);
        if matches!(event, Event::Mouse(mouse::Event::CursorMoved { .. })) && unlight(&mut tree.children[0]) {
            shell.request_redraw();
        }
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &R) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }
    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &R,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, T, R>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
    fn draw(&self, tree: &Tree, renderer: &mut R, theme: &T, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
    }
}

#[cfg(test)]
mod menu_tests {
    use super::*;

    fn row(chosen: bool) -> Tree {
        let state = HoverState { over: false, hover: Tween::at_rest(0.0), active: Tween::at_rest(0.0), init: false, row: true, lit: false, mute: false, chosen, bounds: Rectangle::default(), runs: None };
        Tree { tag: tree::Tag::of::<HoverState>(), state: tree::State::new(state), children: Vec::new() }
    }

    fn plain(children: Vec<Tree>) -> Tree {
        Tree { tag: tree::Tag::stateless(), state: tree::State::None, children }
    }

    fn lit(tree: &mut Tree) -> Vec<bool> {
        let (mut rows, mut scrolls) = (Vec::new(), Vec::new());
        gather(tree, None, &mut rows, &mut scrolls);
        rows.iter().map(|(r, _)| r.lit).collect()
    }

    #[test]
    fn the_arrows_go_round_the_rows() {
        assert_eq!([next_row(None, 3, 1), next_row(None, 3, -1)], [Some(0), Some(2)], "from nowhere: the first going down, the last going up");
        assert_eq!([next_row(Some(0), 3, 1), next_row(Some(2), 3, 1), next_row(Some(0), 3, -1)], [Some(1), Some(0), Some(2)]);
        assert_eq!(next_row(None, 0, 1), None, "an empty menu lights nothing");
    }

    #[test]
    fn the_keyboard_lights_one_row_at_a_time_and_the_mouse_takes_it_back() {
        // Three rows, the second inside something else (a button, a tooltip): order is as laid out.
        let mut menu = plain(vec![row(false), plain(vec![plain(vec![row(false)])]), row(false)]);
        assert!(light(&mut menu, 1));
        assert_eq!(lit(&mut menu), [true, false, false]);
        assert!(light(&mut menu, 1));
        assert_eq!(lit(&mut menu), [false, true, false]);
        assert!(light(&mut menu, -1) && light(&mut menu, -1));
        assert_eq!(lit(&mut menu), [false, false, true], "up from the first is the last");
        assert!(unlight(&mut menu), "the keyboard had it");
        assert_eq!(lit(&mut menu), [false, false, false]);
        assert!(!unlight(&mut menu), "nothing to give back twice");
        assert!(!light(&mut plain(Vec::new()), 1), "no rows: the key is not the menu's");
    }

    #[test]
    fn the_keyboard_starts_from_the_choice_in_effect() {
        let mut menu = plain(vec![row(false), row(true), row(false)]);
        assert!(light(&mut menu, 1));
        assert_eq!(lit(&mut menu), [false, false, true], "down from the chosen row");
        // A row under the mouse comes before the chosen one.
        let mut menu = plain(vec![row(false), row(true), row(false)]);
        menu.children[0].state.downcast_mut::<HoverState>().over = true;
        assert!(light(&mut menu, 1));
        assert_eq!(lit(&mut menu), [false, true, false]);
    }

    #[test]
    fn a_list_at_its_end_leaves_the_wheel_to_the_one_around_it() {
        assert!(turns(0.0, 100.0, 1.0) && turns(50.0, 100.0, -1.0) && turns(100.0, 100.0, -1.0));
        assert!(!turns(100.0, 100.0, 1.0), "down at the bottom");
        assert!(!turns(0.0, 100.0, -1.0), "up at the top");
    }

    #[test]
    fn a_lit_row_out_of_sight_scrolls_into_it() {
        // A list 100 tall showing 0..100 of its rows, 28 each.
        assert_eq!(nearest(0.0, 100.0, 28.0, 28.0), None, "in sight already");
        assert_eq!(nearest(0.0, 100.0, 84.0, 28.0), Some(12.0), "cut off below: just far enough");
        assert_eq!(nearest(50.0, 100.0, 28.0, 28.0), Some(28.0), "above: to its top");
        let mut scroll = ScrollState::default();
        (scroll.content_h, scroll.view_h, scroll.top) = (280.0, 100.0, 40.0);
        scroll.show(40.0 + 196.0, 28.0);
        assert_eq!(scroll.offset(), 124.0, "a row laid out at 236 in a list that starts at 40");
        // Rows in a scrolling list know which list it is.
        let mut rows = row(false);
        rows.state.downcast_mut::<HoverState>().bounds = Rectangle { x: 0.0, y: 40.0 + 252.0, width: 10.0, height: 28.0 };
        let mut tree = plain(vec![row(false), Tree { tag: tree::Tag::of::<ScrollState>(), state: tree::State::new(scroll), children: vec![plain(vec![rows])] }]);
        assert!(light(&mut tree, -1), "up from nowhere is the last row");
        assert_eq!(tree.children[1].state.downcast_ref::<ScrollState>().offset(), 180.0, "scrolled to the end to show it");
    }

    #[test]
    fn pop_ups_grow_on_the_stylesheets_curve() {
        assert_eq!([ease_css(0.0), ease_css(1.0), ease_css(-1.0), ease_css(2.0)], [0.0, 1.0, 0.0, 1.0]);
        // CSS `ease-out`: 0.685 of the way at half time, where the cube is at 0.875 already.
        assert!((ease_out_css(0.5) - 0.685).abs() < 2e-3, "{}", ease_out_css(0.5));
        assert!((0..=20).map(|k| ease_out_css(k as f32 / 20.0)).is_sorted());
        assert_eq!([ease_out_css(0.0), ease_out_css(1.0)], [0.0, 1.0]);
        // cubic-bezier(0.4, 0, 0.2, 1) at a quarter, a half and three quarters of the time.
        for (x, y) in [(0.25, 0.2366), (0.5, 0.7756), (0.75, 0.9594)] {
            assert!((ease_css(x) - y).abs() < 2e-4, "{x}: {}", ease_css(x));
        }
        // A box grown from 98 % about its bottom left corner keeps that corner in place.
        let b = Rectangle { x: 300.0, y: 400.0, width: 200.0, height: 100.0 };
        let grow = grown(b, (0.0, 1.0), 0.98);
        let corner = Point::new(b.x, b.y + b.height) * grow;
        assert!((corner.x - 300.0).abs() < 1e-3 && (corner.y - 500.0).abs() < 1e-3, "{corner:?}");
        let far = Point::new(b.x + b.width, b.y) * grow;
        assert!((far.x - 496.0).abs() < 1e-3 && (far.y - 402.0).abs() < 1e-3, "2 % in from the far corner: {far:?}");
    }
}
