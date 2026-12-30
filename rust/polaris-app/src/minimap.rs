//! The minimap at the chat's left edge (`TimelineMinimap` in `MessagesTimeline.tsx`): a short
//! dash for each message of the user's, the ones in sight bright. Pointing at one shows what was
//! asked and answered, a click goes there, and the arrows over and under them step from turn to
//! turn. It stands in the margin beside the conversation, never on it.

use crate::anim::{self, Tween};
use crate::app::Msg;
use crate::fit::fit;
use crate::icons::icon;
use crate::theme::Tokens;
use crate::ui::{self, Position, fade};
use crate::uifont::{self, Wrapping, text};
use crate::view::El;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay};
use iced::widget::{Column, container};
use iced::{Border, Color, Event, Length, Point, Rectangle, Size, Vector, mouse, window};
use polaris_core::model::Message;
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Fewer messages need no map (`TIMELINE_MINIMAP_MIN_ITEMS`).
const LEAST: usize = 2;
/// From one dash to the next, while there is room.
const STEP: f32 = 8.0;
/// The map leaves this much of the window's height free (`calc(100vh - 18rem)`).
const FREE: f32 = 288.0;
/// From the chat's left edge to the dashes.
const LEFT: f32 = 12.0;
/// A margin this wide shows the map always; in a narrower one it comes when pointed at.
const MARGIN: f32 = 48.0;
/// The pointer finds the map in a strip up to this wide, which ends where the text begins.
const STRIP: f32 = 40.0;
/// The arrows reach this far into the strip: with less of it they stay away.
const ARROWS: f32 = 14.0;
const ARROW: f32 = 20.0;
const DASH: f32 = 24.0;
/// Between a message gone to and the top of the chat.
const ABOVE: f32 = 24.0;
const PREVIEW: f32 = 320.0;
/// About what three lines of the preview hold.
const ANSWER: usize = 120;
/// A dash gone to that never shows up (its thread was left, say) is given up after this.
const PATIENCE: Duration = Duration::from_secs(1);

/// Where the messages of a list are laid out: the place of each in its thread, to its top and
/// height.
type Marks = HashMap<usize, (f32, f32)>;

thread_local! {
    /// By the keys of the lists on screen.
    static MARKS: RefCell<HashMap<u64, Marks>> = RefCell::default();
}

/// These lists are on screen now: where the messages of others were is forgotten.
pub fn shown(keys: &[u64]) {
    MARKS.with_borrow_mut(|marks| marks.retain(|key, _| keys.contains(key)));
}

// ------------------------------------------------------------------- The rules

/// The dash nearest to `y` on a map `height` tall.
fn dash_at(count: usize, y: f32, height: f32) -> usize {
    if count < 2 || height <= 0.0 {
        return 0;
    }
    ((y / height).clamp(0.0, 1.0) * (count - 1) as f32).round() as usize
}

fn dash_y(count: usize, i: usize, height: f32) -> f32 {
    if count < 2 { 0.0 } else { i as f32 / (count - 1) as f32 * height }
}

fn in_sight(mark: (f32, f32), from: f32, to: f32) -> bool {
    mark.0 < to && mark.0 + mark.1.max(1.0) > from
}

/// The turn the reader is at: the first message in sight, or else the last one above it. A
/// message without a place is one of the earlier ones that the list does not show yet.
fn current(marks: &[Option<(f32, f32)>], from: f32, to: f32) -> Option<usize> {
    let mut above = None;
    for (i, mark) in marks.iter().enumerate() {
        match mark {
            Some(m) if in_sight(*m, from, to) => return Some(i),
            Some(m) if m.0 > from => {}
            _ => above = Some(i),
        }
    }
    above
}

/// How wide a dash is, by how many it is away from the one pointed at.
fn dash_width(away: Option<usize>) -> f32 {
    DASH * match away {
        Some(0) => 1.0,
        Some(1) => 0.667,
        Some(2) => 0.417,
        _ => 0.333,
    }
}

/// What was asked with the message at `at`, and the last thing said to it before the next one.
fn preview(messages: &[Message], at: usize) -> (String, Option<String>) {
    let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let asked = match messages.get(at) {
        Some(Message::User { text, .. }) => {
            let (quotes, words) = polaris_core::context::split_quotes(text);
            Some(flat(words)).filter(|w| !w.is_empty()).or_else(|| quotes.first().map(|q| flat(q.label())))
        }
        _ => None,
    };
    let rest = messages.get(at + 1..).unwrap_or_default();
    let answer = rest.iter().take_while(|m| !matches!(m, Message::User { .. }) && !m.starts_turn()).filter_map(|m| if let Message::Assistant { text, .. } = m { Some(text) } else { None }).last();
    (asked.filter(|w| !w.is_empty()).unwrap_or_else(|| "User message".to_owned()), answer.map(|a| crate::chat::clip_chars(&flat(a), ANSWER)).filter(|a| !a.is_empty()))
}

// ------------------------------------------------------------- A message's mark

struct Mark<'a> {
    row: El<'a>,
    key: u64,
    at: usize,
}

/// A row of the list that the map has a dash for.
pub fn mark<'a>(row: El<'a>, key: u64, at: usize) -> El<'a> {
    El::new(Mark { row, key, at })
}

impl Widget<Msg, iced::Theme, iced::Renderer> for Mark<'_> {
    fn tag(&self) -> tree::Tag {
        self.row.as_widget().tag()
    }
    fn state(&self) -> tree::State {
        self.row.as_widget().state()
    }
    fn children(&self) -> Vec<Tree> {
        self.row.as_widget().children()
    }
    fn diff(&self, tree: &mut Tree) {
        self.row.as_widget().diff(tree);
    }
    fn size(&self) -> Size<Length> {
        self.row.as_widget().size()
    }
    fn size_hint(&self) -> Size<Length> {
        self.row.as_widget().size_hint()
    }
    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        self.row.as_widget_mut().layout(tree, renderer, limits)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, op: &mut dyn Operation) {
        self.row.as_widget_mut().operate(tree, layout, renderer, op);
    }
    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>, viewport: &Rectangle) {
        if let Event::Window(window::Event::RedrawRequested(_)) = event {
            let b = layout.bounds();
            MARKS.with_borrow_mut(|marks| marks.entry(self.key).or_default().insert(self.at, (b.y, b.height)));
        }
        self.row.as_widget_mut().update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &iced::Renderer) -> mouse::Interaction {
        self.row.as_widget().mouse_interaction(tree, layout, cursor, viewport, renderer)
    }
    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        self.row.as_widget().draw(tree, renderer, theme, style, layout, cursor, viewport);
    }
    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, renderer: &iced::Renderer, viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, Msg, iced::Theme, iced::Renderer>> {
        self.row.as_widget_mut().overlay(tree, layout, renderer, viewport, translation)
    }
}

// --------------------------------------------------------------------- The map

struct Minimap<'a> {
    t: Tokens,
    chat: El<'a>,
    /// To the turn before, and the one after.
    arrows: [El<'a>; 2],
    card: Option<El<'a>>,
    thread: &'a str,
    key: u64,
    messages: &'a [Message],
    /// The user's messages: their places in the thread.
    items: Vec<usize>,
    margin: f32,
    window: Size,
    /// Nothing is open over the chat.
    on: bool,
}

#[derive(Default)]
struct State {
    key: u64,
    /// The dash pointed at.
    active: Option<usize>,
    /// The arrow pointed at.
    arrow: Option<usize>,
    /// The turn the reader is at.
    at: Option<usize>,
    /// Each dash: its width, and how bright it is for being in sight.
    dashes: Vec<(Tween, Tween)>,
    shown: Option<Tween>,
    /// The message to go to as soon as the list has it.
    want: Option<(usize, Instant)>,
}

/// `chat` with the map in its left margin, `margin` px wide. `key`: the list's own.
pub fn minimap<'a>(t: Tokens, chat: El<'a>, thread: &'a polaris_core::model::Thread, key: u64, margin: f32, window: Size, on: bool) -> El<'a> {
    let items: Vec<usize> = thread.messages.iter().enumerate().filter(|(_, m)| matches!(m, Message::User { .. })).map(|(i, _)| i).collect();
    let arrow = |name: &'static str, hint: &'static str, side: Position| -> El<'a> {
        let face = container(icon(name, 16.0, fade(t.foreground, 0.9))).center(ARROW).style(move |_| container::Style { background: Some(t.accent.into()), border: Border { radius: 4.0.into(), ..Default::default() }, ..Default::default() });
        ui::tip(t, face, hint, None, side)
    };
    let arrows = [arrow("chevron-up", "Previous turn", Position::Top), arrow("chevron-down", "Next turn", Position::Bottom)];
    El::new(Minimap { t, chat, arrows, card: None, thread: &thread.id, key, messages: &thread.messages, items, margin, window, on })
}

impl<'a> Minimap<'a> {
    fn strip(&self) -> f32 {
        (self.margin.floor() - LEFT).clamp(0.0, STRIP)
    }

    /// Where the dashes stand: from the first one's middle to the last one's.
    fn rail(&self, chat: Rectangle) -> Option<Rectangle> {
        let height = ((self.items.len().saturating_sub(1)) as f32 * STEP).min(self.window.height - FREE);
        let there = self.items.len() >= LEAST && height > 0.0 && self.strip() > 0.0;
        there.then(|| Rectangle { x: chat.x + LEFT, y: (chat.y + (chat.height - height) / 2.0).round(), width: self.strip(), height })
    }

    fn arrow_at(&self, rail: Rectangle, i: usize) -> Rectangle {
        let y = if i == 0 { rail.y - 2.0 - ARROW } else { rail.y + rail.height + 2.0 };
        Rectangle { x: rail.x + 4.0 - ARROW / 2.0, y, width: ARROW, height: ARROW }
    }

    /// The dash an arrow leads to.
    fn beside(&self, at: Option<usize>, arrow: usize) -> Option<usize> {
        let at = at?;
        if arrow == 0 { at.checked_sub(1) } else { Some(at + 1).filter(|i| *i < self.items.len()) }
    }

    fn preview_card(&self, i: usize) -> El<'a> {
        let t = self.t;
        let (asked, answer) = preview(self.messages, self.items[i]);
        let mut all = Column::new().spacing(4).push(fit(asked, t.s(14.0)).font(uifont::medium()).line(t.s(20.0)).color(t.foreground).width(Length::Fill));
        if let Some(answer) = answer {
            let words = text(answer).size(t.s(14.0)).line_height(20.0 / 14.0).color(t.muted_foreground).wrapping(Wrapping::WordOrGlyph).width(Length::Fill);
            all = all.push(container(words).max_height(t.s(60.0)).clip(true));
        }
        container(all).padding(12).width(t.s(PREVIEW)).style(ui::popover(t, 12.0)).into()
    }

    /// Brings the dashes in step with where the list is. `true`: something moves.
    fn follow(&self, st: &mut State) -> bool {
        let track = anim::track(self.key);
        let marks: Vec<Option<(f32, f32)>> = MARKS.with_borrow(|marks| {
            let list = marks.get(&self.key);
            self.items.iter().map(|at| list?.get(at).map(|(y, h)| (y - track.top, *h))).collect()
        });
        let (from, to) = (track.offset, track.offset + track.view);
        let known = track.key == self.key;
        st.at = current(&marks, from, to).filter(|_| known);
        if let Some((i, since)) = st.want {
            match marks.get(i) {
                Some(Some((y, _))) if known => {
                    anim::go(self.key, y - ABOVE);
                    st.want = None;
                }
                Some(_) if since.elapsed() < PATIENCE => {}
                _ => st.want = None,
            }
        }
        let fresh = st.dashes.len() != self.items.len() || st.key != self.key;
        if fresh {
            st.key = self.key;
            st.dashes.resize(self.items.len(), (Tween::at_rest(dash_width(None)), Tween::at_rest(0.0)));
        }
        let mut moving = st.want.is_some() || anim::track(self.key).goal.is_some();
        for (i, (width, bright)) in st.dashes.iter_mut().enumerate() {
            width.set(dash_width(st.active.map(|a| a.abs_diff(i))), 0.15);
            let seen = known && marks[i].is_some_and(|m| in_sight(m, from, to));
            bright.set(if seen { 1.0 } else { 0.0 }, 0.15);
            moving |= width.running() || bright.running();
        }
        let show = if self.margin >= MARGIN || st.active.is_some() || st.arrow.is_some() { 1.0 } else { 0.0 };
        let shown = st.shown.get_or_insert(Tween::at_rest(show));
        shown.set(show, 0.15);
        moving || shown.running()
    }

    fn go(&self, st: &mut State, i: usize, shell: &mut Shell<'_, Msg>) {
        let Some(&at) = self.items.get(i) else { return };
        st.want = Some((i, Instant::now()));
        if MARKS.with_borrow(|marks| marks.get(&self.key).is_none_or(|list| !list.contains_key(&at))) {
            // One of the earlier messages: the list has to show them first.
            shell.publish(Msg::ShowFrom(self.thread.to_owned(), at));
        }
        shell.request_redraw();
    }
}

impl Widget<Msg, iced::Theme, iced::Renderer> for Minimap<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.chat), Tree::new(&self.arrows[0]), Tree::new(&self.arrows[1]), Tree::empty()]
    }

    fn diff(&self, tree: &mut Tree) {
        // The preview's own tree is brought up to date when it is built.
        for (child, tree) in [&self.chat, &self.arrows[0], &self.arrows[1]].into_iter().zip(&mut tree.children) {
            tree.diff(child);
        }
    }

    fn size(&self) -> Size<Length> {
        self.chat.as_widget().size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let chat = self.chat.as_widget_mut().layout(&mut tree.children[0], renderer, limits);
        let size = chat.size();
        let mut nodes = vec![chat];
        let rail = self.rail(Rectangle::with_size(size)).unwrap_or_default();
        for i in 0..2 {
            let node = self.arrows[i].as_widget_mut().layout(&mut tree.children[1 + i], renderer, &layout::Limits::new(Size::ZERO, Size::new(ARROW, ARROW)));
            nodes.push(node.move_to(self.arrow_at(rail, i).position()));
        }
        layout::Node::with_children(size, nodes)
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, op: &mut dyn Operation) {
        if let Some(chat) = layout.children().next() {
            self.chat.as_widget_mut().operate(&mut tree.children[0], chat, renderer, op);
        }
    }

    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>, viewport: &Rectangle) {
        let rail = self.rail(layout.bounds()).filter(|_| self.on);
        if let Some(rail) = rail
            && let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event
        {
            // Ahead of the chat: a press on the map is not the start of a selection.
            let st = tree.state.downcast_mut::<State>();
            let goal = match (st.arrow, st.active) {
                (Some(arrow), _) => self.beside(st.at, arrow),
                (_, Some(_)) => cursor.position().map(|p| dash_at(self.items.len(), p.y - rail.y, rail.height)),
                _ => None,
            };
            if st.arrow.is_some() || goal.is_some() {
                if let Some(i) = goal {
                    self.go(st, i, shell);
                }
                shell.capture_event();
                return;
            }
        }
        for ((child, tree), layout) in [&mut self.chat].into_iter().chain(&mut self.arrows).zip(&mut tree.children).zip(layout.children()) {
            child.as_widget_mut().update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
        }
        let st = tree.state.downcast_mut::<State>();
        if let Event::Mouse(_) | Event::Window(window::Event::RedrawRequested(_)) = event {
            let p = cursor.position().filter(|_| !matches!(event, Event::Mouse(mouse::Event::CursorLeft)));
            let over = rail.zip(p).map(|(rail, p)| {
                let arrow = (0..2).find(|i| rail.width >= ARROWS && self.arrow_at(rail, *i).contains(p) && self.beside(st.at, *i).is_some());
                // The first and the last dash are as easy to point at as the others.
                let active = rail.expand([STEP / 2.0, 0.0]).contains(p).then(|| dash_at(self.items.len(), p.y - rail.y, rail.height));
                (active.filter(|_| arrow.is_none()), arrow)
            });
            let (active, arrow) = over.unwrap_or_default();
            if (active, arrow) != (st.active, st.arrow) {
                if active != st.active {
                    self.card = None;
                    shell.invalidate_layout();
                }
                (st.active, st.arrow) = (active, arrow);
                shell.request_redraw();
            }
        }
        if let Event::Window(window::Event::RedrawRequested(_)) = event
            && self.follow(st)
        {
            shell.request_redraw();
        }
    }

    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &iced::Renderer) -> mouse::Interaction {
        let st = tree.state.downcast_ref::<State>();
        if st.active.is_some() || st.arrow.is_some() {
            return mouse::Interaction::Pointer;
        }
        layout.children().next().map(|chat| self.chat.as_widget().mouse_interaction(&tree.children[0], chat, cursor, viewport, renderer)).unwrap_or_default()
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let mut parts = layout.children();
        if let Some(chat) = parts.next() {
            self.chat.as_widget().draw(&tree.children[0], renderer, theme, style, chat, cursor, viewport);
        }
        let st = tree.state.downcast_ref::<State>();
        let Some(rail) = self.rail(layout.bounds()) else { return };
        let shown = st.shown.map_or(0.0, |s| s.value());
        if shown <= 0.0 {
            return;
        }
        let (t, count) = (self.t, st.dashes.len());
        renderer.with_layer(layout.bounds(), |renderer| {
            let mut dash = |bounds: Rectangle, ink: Color, alpha: f32| {
                let radius = (bounds.width.min(bounds.height) / 2.0).into();
                renderer.fill_quad(Quad { bounds, border: Border { radius, ..Default::default() }, snap: false, ..Default::default() }, Color { a: ink.a * alpha * shown, ..ink });
            };
            dash(Rectangle { x: rail.x + 12.0, width: 1.0, ..rail }, t.border, 0.15);
            for (i, (width, bright)) in st.dashes.iter().enumerate() {
                let bounds = Rectangle { x: rail.x, y: rail.y + dash_y(count, i, rail.height) - 1.0, width: width.value(), height: 2.0 };
                dash(bounds, t.muted_foreground, if st.active == Some(i) { 0.75 } else { 0.35 });
                dash(bounds, t.foreground, 0.9 * bright.value());
            }
        });
        for (i, layout) in parts.enumerate() {
            if st.arrow == Some(i) {
                self.arrows[i].as_widget().draw(&tree.children[1 + i], renderer, theme, style, layout, cursor, viewport);
            }
        }
    }

    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, renderer: &iced::Renderer, viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, Msg, iced::Theme, iced::Renderer>> {
        let rail = self.rail(layout.bounds()).filter(|_| self.on);
        let active = tree.state.downcast_ref::<State>().active.filter(|i| *i < self.items.len());
        if let Some(i) = active.filter(|_| self.card.is_none()) {
            let card = self.preview_card(i);
            tree.children[3].diff(&card);
            self.card = Some(card);
        }
        let count = self.items.len();
        let [chat_tree, up_tree, down_tree, card_tree] = tree.children.as_mut_slice() else { return None };
        let [up, down] = &mut self.arrows;
        let parts = [(&mut self.chat, chat_tree), (up, up_tree), (down, down_tree)].into_iter().zip(layout.children());
        let mut all: Vec<_> = parts.filter_map(|((child, tree), layout)| child.as_widget_mut().overlay(tree, layout, renderer, viewport, translation)).collect();
        if let (Some(i), Some(rail), Some(card)) = (active, rail, &mut self.card) {
            let y = rail.y + dash_y(count, i, rail.height);
            // Level with its dash; at the ends it does not reach past the map.
            let over = if i == 0 { 0.0 } else if i + 1 == count { 1.0 } else { 0.5 };
            all.push(overlay::Element::new(Box::new(Preview { card, tree: card_tree, at: Point::new(rail.x + 32.0, y) + translation, over, window: self.window })));
        }
        (!all.is_empty()).then(|| overlay::Group::with_children(all).overlay())
    }
}

struct Preview<'a, 'b> {
    card: &'b mut El<'a>,
    tree: &'b mut Tree,
    at: Point,
    /// How much of its height lies over `at`.
    over: f32,
    window: Size,
}

impl overlay::Overlay<Msg, iced::Theme, iced::Renderer> for Preview<'_, '_> {
    fn layout(&mut self, renderer: &iced::Renderer, _bounds: Size) -> layout::Node {
        let node = self.card.as_widget_mut().layout(self.tree, renderer, &layout::Limits::new(Size::ZERO, self.window));
        let (x, y) = ui::place_in(self.window, Point::new(self.at.x, self.at.y - node.size().height * self.over), node.size());
        node.move_to(Point::new(x, y))
    }

    fn draw(&self, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor) {
        self.card.as_widget().draw(self.tree, renderer, theme, style, layout, cursor, &layout.bounds());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(text: &str) -> Message {
        Message::User { text: text.into(), attachments: vec![], at: None, steer: false }
    }

    fn reply(text: &str) -> Message {
        Message::Assistant { text: text.into(), at: None }
    }

    #[test]
    fn the_pointer_finds_the_nearest_dash() {
        assert_eq!((dash_at(5, -20.0, 32.0), dash_at(5, 0.0, 32.0), dash_at(5, 90.0, 32.0)), (0, 0, 4));
        assert_eq!((dash_at(5, 11.0, 32.0), dash_at(5, 13.0, 32.0)), (1, 2));
        assert_eq!((dash_at(1, 5.0, 0.0), dash_at(0, 5.0, 10.0)), (0, 0));
        for i in 0..7 {
            assert_eq!(dash_at(7, dash_y(7, i, 100.0), 100.0), i);
        }
    }

    #[test]
    fn the_reader_is_at_the_first_message_in_sight_or_the_last_above() {
        let marks = [Some((0.0, 40.0)), Some((500.0, 40.0)), Some((700.0, 40.0))];
        assert_eq!(current(&marks, 0.0, 300.0), Some(0));
        assert_eq!(current(&marks, 100.0, 400.0), Some(0), "in the answer to it");
        assert_eq!(current(&marks, 450.0, 800.0), Some(1));
        assert_eq!(current(&marks, 540.0, 690.0), Some(1), "its last pixel is just over the edge");
        // The first two are earlier messages, not in the list yet.
        assert_eq!(current(&[None, None, Some((90.0, 40.0))], 0.0, 50.0), Some(1));
        assert_eq!(current(&[Some((90.0, 40.0))], 0.0, 50.0), None);
        assert_eq!(current(&[], 0.0, 50.0), None);
    }

    #[test]
    fn a_preview_has_the_question_and_the_last_answer_to_it() {
        let all = [user("Add\n  a clamp "), reply("Looking."), Message::Thinking { text: "hm".into() }, reply("Done.\n\nIt is in."), user(""), user("> Assistant quote:\n> It is in."), reply("  ")];
        assert_eq!(preview(&all, 0), ("Add a clamp".into(), Some("Done. It is in.".into())));
        assert_eq!(preview(&all, 4), ("User message".into(), None), "only files");
        assert_eq!(preview(&all, 5), ("It is in.".into(), None), "only a quote");
        assert_eq!(preview(&all, 99).1, None);
    }
}
