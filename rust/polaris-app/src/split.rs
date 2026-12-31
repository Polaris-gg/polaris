//! Two threads side by side. One is dragged in from the sidebar and dropped on the left or the
//! right half of the chat, or opened beside the one on screen from its menu. (Dropped on a part of
//! the sidebar it is filed there: `landing.rs`.)
//!
//! The one with the focus is [`App::active_thread`], as ever: its composer takes the keys, and the
//! right panel is its own. A press in the other pane moves the focus there first and then does
//! what it was for, so a button takes one click in either. Whatever else brings that thread on
//! screen (the sidebar, a notification, the back arrow) moves the focus too.

use crate::anim::Tween;
use crate::app::*;
use crate::icons::icon;
use crate::landing::Landing;
use crate::theme::Tokens;
use crate::ui::{self, fade};
use crate::uifont::{self, text};
use crate::view::*;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::widget::{Operation, Tree, operation, tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay};
use iced::widget::{container, mouse_area, row, stack, text_editor};
use iced::{Alignment, Border, Color, Event, Length, Padding, Point, Rectangle, Size, Task, Vector, keyboard, mouse, touch, window};
use polaris_core::attachment::Attachment;
use polaris_core::model::{SplitView, Thread};
use std::collections::HashMap;

/// A pane is at least this wide, as a chat beside the right panel is. Where two have no room, only
/// the one with the focus shows.
const LEAST: f32 = crate::panel::CHAT_MIN;
/// Two threads that are put side by side get this much each: the right panel closes for it.
const WANTED: f32 = 440.0;
/// A press on a row of the sidebar that moves less than this is a click.
const SLACK: f32 = 5.0;
/// How long the pane that gets the focus takes to light up, and one that comes beside another to
/// appear.
const LIGHT: f32 = 0.15;
const COME: f32 = 0.22;
/// How much of the paper lies over the pane without the focus.
const DIM: f32 = 0.38;

/// The thread beside the one with the focus.
pub struct Beside {
    /// Its first agent: which of several is in view is `App::crew_tab`'s matter.
    pub lead: String,
    /// It stands at the left.
    pub left: bool,
    /// What is written in its composer.
    pub words: text_editor::Content,
    /// Where its buttons that open a pop-up are, and its composer: `App::pill_at` and
    /// `App::composer_at` once it has the focus.
    pills: HashMap<PopupKind, Rectangle>,
    composer_at: Option<Rectangle>,
}

impl Beside {
    fn new(lead: String, left: bool) -> Self {
        Self { lead, left, words: text_editor::Content::new(), pills: HashMap::new(), composer_at: None }
    }

    /// Takes what is typed for this very text if it has it: the caret is where the user left it,
    /// and a click finds its lines laid out.
    pub fn words_if(&mut self, draft: &str) -> Option<&mut text_editor::Content> {
        same(&self.words.text(), draft).then_some(&mut self.words)
    }
}

/// The field adds a line's end to what is typed in it.
fn same(a: &str, b: &str) -> bool {
    a.trim_end_matches('\n') == b.trim_end_matches('\n')
}

#[derive(Clone, Debug)]
pub enum SplitMsg {
    /// A thread's row is dragged. Letting go of the mouse button drops it, see
    /// [`App::split_drop`].
    Drag(String),
    /// It is over a part of the sidebar that takes it, or over one that takes none.
    Over(Option<Landing>),
    Cancel,
    /// Beside the thread on screen, from the menu of this one.
    Open(String),
    /// The other pane was pressed.
    Focus,
    /// The key for the other pane.
    Other,
    /// The pane with the focus goes; the other one stays.
    Close,
    /// Where a button is in the pane without the focus, and the composer.
    Pill(PopupKind, Rectangle),
    ComposerAt(Rectangle),
    /// The wheel over what is typed there.
    Scroll(i32),
}

/// A pop-up whose button stands in a pane: with two of them there are two of it.
fn in_pane(kind: PopupKind) -> bool {
    use PopupKind::*;
    matches!(kind, DraftProject | Access | Usage | Context | Model | Tune | Checkout | Branch | Approval | Implement | Details | Thread)
}

/// How wide the first of two panes is in `room`; a line of 1 px and the other one follow.
pub fn half(room: f32) -> f32 {
    ((room - 1.0) / 2.0).floor().max(0.0)
}

/// Where a dragged thread would go in a chat that starts at `x`: `Some(true)` to its left half.
fn aim(at: Point, x: f32, width: f32) -> Option<bool> {
    (at.x >= x && at.x < x + width).then_some(at.x < x + width / 2.0)
}

/// The thread that keeps the other side when `goes` is dropped on the left or on the right.
/// `now`: the ones on screen, from the left. `None`: nothing changes.
fn stays<'a>(now: &[&'a str], goes: &str, left: bool) -> Option<&'a str> {
    match *now {
        [a, b] => {
            let other = if left { b } else { a };
            // One of the two, dropped on the side it is not on, changes places with the other.
            Some(if other != goes { other } else if left { a } else { b })
        }
        [a] => Some(a).filter(|a| *a != goes),
        _ => None,
    }
}

impl App {
    /// Two panes have room in the main area without the right panel.
    fn two_fit(&self) -> bool {
        self.main_row() > 2.0 * LEAST
    }

    /// A thread can be put beside the one on screen.
    pub(crate) fn takes_beside(&self) -> bool {
        self.page == Page::Chat && self.active_thread.is_some()
    }

    /// This one can: the only one on screen has nowhere to go.
    fn takes(&self, id: &str) -> bool {
        self.takes_beside() && (self.split_shown() || self.active_lead() != Some(id))
    }

    /// Both threads are on screen, side by side.
    pub(crate) fn split_shown(&self) -> bool {
        self.beside.is_some() && self.page == Page::Chat && self.active_thread.is_some() && !self.panel_alone() && self.chat_area() > 2.0 * LEAST
    }

    /// The agent of a thread that was in view last.
    pub(crate) fn tab_of(&self, lead: &str) -> String {
        let tab = self.crew_tab.get(lead).filter(|tab| self.thread(tab).is_some_and(|th| th.lead.as_deref() == Some(lead)));
        tab.cloned().unwrap_or_else(|| lead.to_owned())
    }

    /// The thread beside the one with the focus, while it is on screen.
    pub(crate) fn beside_thread(&self) -> Option<&Thread> {
        self.thread(&self.tab_of(self.beside_lead()?))
    }

    /// The same as the sidebar lists it.
    pub(crate) fn beside_lead(&self) -> Option<&str> {
        self.beside.as_ref().filter(|_| self.split_shown()).map(|b| b.lead.as_str())
    }

    /// The threads on screen by the agent in view, the one with the focus first.
    pub(crate) fn sight(&self) -> Vec<String> {
        let here = self.active_thread.as_ref().filter(|_| self.page == Page::Chat);
        here.cloned().into_iter().chain(self.beside_thread().map(|th| th.id.clone())).collect()
    }

    /// The thread is on screen, as the sidebar lists it.
    pub(crate) fn in_sight(&self, lead: &str) -> bool {
        self.sight().iter().any(|id| self.store.state.lead_of(id) == lead)
    }

    /// The thread has the focus, or would have it on the chat's page.
    pub(crate) fn has_focus(&self, thread: &Thread) -> bool {
        self.active_thread.as_deref() == Some(thread.id.as_str())
    }

    /// What is typed in the composer of a thread on screen.
    pub(crate) fn words_of(&self, thread: &Thread) -> &text_editor::Content {
        match &self.beside {
            Some(beside) if !self.has_focus(thread) => &beside.words,
            _ => &self.editor,
        }
    }

    /// The files that go with it.
    pub(crate) fn files_of(&self, thread: &Thread) -> &[Attachment] {
        if self.has_focus(thread) { &self.attachments } else { self.attachments_of.get(&thread.id).map_or(&[], Vec::as_slice) }
    }

    pub(crate) fn split_update(&mut self, msg: SplitMsg) -> Task<Msg> {
        match msg {
            SplitMsg::Drag(id) => {
                (self.dragged, self.popup, self.hover_thread) = (Some(id), None, None);
                (self.landing, self.picked_up) = (None, self.cursor);
            }
            SplitMsg::Over(landing) => self.landing = landing,
            SplitMsg::Cancel => (self.dragged, self.sweep) = (None, None),
            SplitMsg::Open(id) => {
                self.thread_menu = None;
                // The one with the focus stays where it is.
                let left = self.beside.as_ref().filter(|_| self.split_shown()).is_some_and(|b| b.left);
                return self.put(&id, left);
            }
            SplitMsg::Focus => {
                if let Some(lead) = self.beside.as_ref().map(|b| b.lead.clone()) {
                    return self.update_inner(Msg::SelectThread(lead));
                }
            }
            SplitMsg::Other => {
                let there = self.split_update(SplitMsg::Focus);
                return Task::batch([there, iced::widget::operation::focus(COMPOSER_ID)]);
            }
            SplitMsg::Close => {
                if let Some(beside) = self.beside.take() {
                    return self.update_inner(Msg::SelectThread(beside.lead));
                }
            }
            SplitMsg::Pill(kind, at) => {
                if let Some(beside) = &mut self.beside {
                    beside.pills.insert(kind, at);
                }
            }
            SplitMsg::ComposerAt(at) => {
                if let Some(beside) = &mut self.beside {
                    beside.composer_at = Some(at);
                }
            }
            SplitMsg::Scroll(lines) => {
                if let Some(beside) = &mut self.beside {
                    beside.words.perform(text_editor::Action::Scroll { lines });
                }
            }
        }
        Task::none()
    }

    /// The mouse button is let go of, wherever the pointer is.
    pub(crate) fn split_drop(&mut self) -> Task<Msg> {
        let lands = self.lands();
        let Some(id) = self.dragged.take() else { return self.sweep_end() };
        if let Some(lands) = lands {
            return self.land(&id, lands);
        }
        let (x, width) = self.chat_span();
        let side = aim(self.cursor, x, width).filter(|_| self.takes(&id));
        side.map_or(Task::none(), |left| self.put(&id, left))
    }

    /// Shows a thread at the left or at the right, with the focus, and what was there on the other
    /// side.
    fn put(&mut self, id: &str, left: bool) -> Task<Msg> {
        let lead = self.store.state.lead_of(id).to_owned();
        let Some(here) = self.active_lead().map(str::to_owned) else { return self.update_inner(Msg::SelectThread(lead)) };
        let now = match self.beside.as_ref().filter(|_| self.split_shown()) {
            Some(b) if b.left => vec![b.lead.as_str(), &here],
            Some(b) => vec![&here, b.lead.as_str()],
            None => vec![here.as_str()],
        };
        let Some(other) = stays(&now, &lead, left).map(str::to_owned) else { return Task::none() };
        if !self.two_fit() {
            self.say(crate::notes::Tone::Info, "No room for two threads", "Make the window wider, or fold the sidebar away.");
            return Task::none();
        }
        self.beside = Some(match self.beside.take() {
            Some(beside) if beside.lead == other => Beside { left: !left, ..beside },
            // The one with the focus stays, and hands that to the one that comes.
            before => self.hand_over(other, !left, before),
        });
        self.panel.maximized = false;
        if self.settings().show_right_panel && self.chat_area() < 2.0 * WANTED {
            self.store.state.settings.show_right_panel = false;
            self.persist();
        }
        self.update_inner(Msg::SelectThread(lead))
    }

    /// The thread with the focus becomes the one beside: `lead`, at the left or not. What is known
    /// of the panes' buttons goes with the focus.
    fn hand_over(&mut self, lead: String, left: bool, before: Option<Beside>) -> Beside {
        let mut mine = Beside::new(lead, left);
        mine.pills = self.pill_at.extract_if(|kind, _| in_pane(*kind)).collect();
        if let Some(theirs) = before {
            mine.composer_at = std::mem::replace(&mut self.composer_at, theirs.composer_at);
            self.pill_at.extend(theirs.pills);
            // `App::swap_draft` puts these into the composer.
            mine.words = theirs.words;
        }
        mine
    }

    /// Follows what a message did to the threads on screen: the focus went to the other one, or
    /// one of them is gone. `before`: the one that had the focus.
    pub(crate) fn split_sync(&mut self, before: Option<&str>) -> Task<Msg> {
        let Some(beside) = &self.beside else { return Task::none() };
        if self.thread(&beside.lead).is_none() {
            self.beside = None;
            return Task::none();
        }
        let Some(now) = self.active_lead().map(str::to_owned) else {
            // The one with the focus was deleted: the other one has the chat.
            return if self.page == Page::Chat { self.split_update(SplitMsg::Close) } else { Task::none() };
        };
        if now != beside.lead {
            return Task::none();
        }
        let old = before.map(|id| self.store.state.lead_of(id).to_owned()).filter(|old| *old != now && self.thread(old).is_some());
        let theirs = self.beside.take();
        if let Some(old) = old {
            let left = theirs.as_ref().is_some_and(|b| !b.left);
            self.beside = Some(self.hand_over(old, left, theirs));
            // Going from one to the other is no step for the back arrow.
            self.nav.turn((Page::Chat, Some(now)));
        }
        Task::none()
    }

    /// The composer without the focus shows what is written there. Runs once the drafts are where
    /// they belong.
    pub(crate) fn split_words(&mut self) {
        let Some(draft) = self.beside_thread().map(|th| th.draft.clone()) else { return };
        if let Some(beside) = self.beside.as_mut().filter(|b| !same(&b.words.text(), &draft)) {
            beside.words = crate::app::to_go_on(&draft);
        }
    }

    /// The two threads as the state file keeps them.
    pub(crate) fn split_saved(&self) -> Option<SplitView> {
        let beside = self.beside.as_ref()?;
        Some(SplitView { thread: self.active_lead()?.to_owned(), beside: beside.lead.clone(), left: beside.left })
    }

    /// Puts them back at the start.
    pub(crate) fn split_restore(&mut self, saved: &SplitView) {
        let lives = |id: &String| self.thread(id).is_some_and(|th| self.listed(th));
        if saved.thread != saved.beside && lives(&saved.thread) && lives(&saved.beside) {
            self.active_thread = Some(saved.thread.clone());
            self.beside = Some(Beside::new(saved.beside.clone(), saved.left));
            self.markdown_for(&saved.beside);
        }
    }

    /// Where the chat is in the window: its left edge and its width, for one thread or both.
    fn chat_span(&self) -> (f32, f32) {
        (1.0 + if self.sidebar_hidden() { 0.0 } else { SIDEBAR_WIDTH + 1.0 }, self.chat_width())
    }

    /// While a thread is dragged: the two halves of the chat it can go to, and at the pointer its
    /// name and what the sidebar would do to it there.
    pub(crate) fn split_layer(&self, t: Tokens) -> Option<El<'_>> {
        if self.sweep.is_some() {
            return Some(mouse_area(iced::widget::space().width(Length::Fill).height(Length::Fill)).interaction(mouse::Interaction::Pointer).into());
        }
        let thread = self.thread(self.dragged.as_deref()?)?;
        let (x, width) = self.chat_span();
        let aimed = aim(self.cursor, x, width);
        let side = |left: bool| -> El<'_> {
            let hot = aimed == Some(left);
            let words = if left { "Show on the left" } else { "Show on the right" };
            let ink = if hot { t.primary_text } else { fade(t.muted_foreground, 0.8) };
            let label = row![icon("columns-2", t.s(16.0), ink), text(words).size(t.s(14.0)).font(uifont::medium()).color(ink)].spacing(8).align_y(Alignment::Center);
            // What is under it still shows, but not so much that the words get lost in it.
            let (back, line) = if hot { (fade(crate::theme::mix_pub(t.background, t.primary, 0.16), 0.82), t.primary) } else { (fade(t.background, 0.66), t.border) };
            let zone = container(label).center(Length::Fill).style(move |_| container::Style { background: Some(back.into()), border: Border { color: line, width: if hot { 1.5 } else { 1.0 }, radius: ui::CARD_RADIUS.into() }, ..Default::default() });
            container(zone).padding(8).width(Length::Fill).height(Length::Fill).into()
        };
        let zones = self.takes(&thread.id).then(|| container(container(row![side(true), side(false)]).width(width).height(Length::Fill)).padding(Padding { left: x, top: 1.0, bottom: 1.0, ..Padding::ZERO }));
        let mut held: Vec<El<'_>> = vec![project_bot(t, self.project(&thread.project_id), t.s(18.0), crate::bot::Mood::Idle, false), crate::fit::fit(&thread.title, t.s(13.0)).font(uifont::medium()).color(t.foreground).into()];
        held.extend(self.lands().and_then(|(_, verb)| crate::landing::badge(t, verb)));
        let held = container(crate::fit::giving(held, 1, 8.0)).padding([8, 10]).max_width(t.s(260.0)).style(ui::popover(t, 10.0));
        // Beside the pointer, and all of it in the window.
        let at = Point::new((self.cursor.x + 14.0).min(self.window.width - t.s(270.0)), (self.cursor.y + 10.0).min(self.window.height - t.s(50.0)));
        let held = container(held).padding(Padding { left: at.x.max(0.0), top: at.y.max(0.0), ..Padding::ZERO });
        let all = stack![].push(zones).push(held).width(Length::Fill).height(Length::Fill);
        Some(mouse_area(all).interaction(mouse::Interaction::Grabbing).into())
    }
}

// ------------------------------------------------------------------------ The panes

/// How the panes tell which of them has the focus.
#[derive(Clone, Copy)]
pub struct Look {
    /// What the pane without it is dimmed with.
    pub paper: Color,
    /// The line between the two, and the one under the title bar of the pane with it.
    pub line: Color,
    pub mark: Color,
    /// How high the title bars are.
    pub bar: f32,
    /// A pane that comes beside another fades in: not over a picture, on which the paper would
    /// show.
    pub fades: bool,
}

/// One thread or two beside each other, each by the key of its thread and with whether it has the
/// focus.
pub fn panes<'a>(sides: Vec<(u64, bool, El<'a>)>, look: Look) -> El<'a> {
    let here = sides.iter().position(|(_, here, _)| *here).unwrap_or(0);
    let (keys, sides) = sides.into_iter().map(|(key, _, side)| (key, side)).unzip();
    El::new(Panes { keys, sides, here, look })
}

struct Panes<'a> {
    keys: Vec<u64>,
    sides: Vec<El<'a>>,
    here: usize,
    look: Look,
}

/// What is known of the panes, in their order.
struct Lit(Vec<Pane>);

struct Pane {
    key: u64,
    /// How much it is lit, and how much of it is there.
    light: Tween,
    there: Tween,
}

/// A button of the mouse goes down, or a finger. The thumb's lead back and forward.
fn pressed(event: &Event) -> bool {
    match event {
        Event::Mouse(mouse::Event::ButtonPressed(button)) => !matches!(button, mouse::Button::Back | mouse::Button::Forward),
        Event::Touch(touch::Event::FingerPressed { .. }) => true,
        _ => false,
    }
}

impl Panes<'_> {
    fn light(&self, i: usize) -> f32 {
        if i == self.here { 1.0 } else { 0.0 }
    }

    fn pane(&self, i: usize) -> Pane {
        Pane { key: self.keys[i], light: Tween::at_rest(self.light(i)), there: Tween::at_rest(1.0) }
    }
}

impl Widget<Msg, iced::Theme, iced::Renderer> for Panes<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Lit>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Lit((0..self.keys.len()).map(|i| self.pane(i)).collect()))
    }
    fn children(&self) -> Vec<Tree> {
        self.sides.iter().map(Tree::new).collect()
    }
    fn diff(&self, tree: &mut Tree) {
        let lit = tree.state.downcast_mut::<Lit>();
        if !lit.0.iter().map(|pane| &pane.key).eq(&self.keys) {
            // Each thread takes its state along (how far it is scrolled, say) when another comes
            // beside it or goes. One that takes the place of another has that one's, as when there
            // is only one pane.
            let mut old: Vec<_> = lit.0.drain(..).zip(tree.children.drain(..)).collect();
            let mut found: Vec<_> = self.keys.iter().map(|key| old.iter().position(|(pane, _)| pane.key == *key).map(|at| old.remove(at))).collect();
            // Where one stays the page does not come in anew: only the other pane does.
            let comes = self.look.fades && found.iter().any(Option::is_some);
            for (i, slot) in found.iter_mut().enumerate() {
                let (pane, child) = slot.take().unwrap_or_else(|| {
                    let (was, child) = old.pop().unwrap_or_else(|| (self.pane(i), Tree::empty()));
                    (Pane { key: self.keys[i], there: Tween::at_rest(if comes { 0.0 } else { 1.0 }), ..was }, child)
                });
                lit.0.push(pane);
                tree.children.push(child);
            }
        }
        tree.diff_children(&self.sides);
    }
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }
    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let size = limits.max();
        let first = if self.sides.len() > 1 { half(size.width) } else { size.width };
        let mut nodes = vec![];
        for (i, (side, tree)) in self.sides.iter_mut().zip(&mut tree.children).enumerate() {
            let (x, width) = if i == 0 { (0.0, first) } else { (first + 1.0, (size.width - first - 1.0).max(0.0)) };
            let node = side.as_widget_mut().layout(tree, renderer, &layout::Limits::new(Size::ZERO, Size::new(width, size.height)));
            nodes.push(node.move_to(Point::new(x, 0.0)));
        }
        layout::Node::with_children(size, nodes)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, op: &mut dyn Operation) {
        for ((side, tree), layout) in self.sides.iter_mut().zip(&mut tree.children).zip(layout.children()) {
            side.as_widget_mut().operate(tree, layout, renderer, op);
        }
    }
    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>, viewport: &Rectangle) {
        if pressed(event) && layout.children().enumerate().any(|(i, side)| i != self.here && cursor.is_over(side.bounds())) {
            // Ahead of what the press is for.
            shell.publish(Msg::Split(SplitMsg::Focus));
        }
        for ((side, tree), layout) in self.sides.iter_mut().zip(&mut tree.children).zip(layout.children()) {
            side.as_widget_mut().update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
        }
        if let Event::Window(window::Event::RedrawRequested(_)) = event {
            let lit = tree.state.downcast_mut::<Lit>();
            for (i, pane) in lit.0.iter_mut().enumerate() {
                pane.light.set(self.light(i), LIGHT);
                pane.there.set(1.0, COME);
                if pane.light.running() || pane.there.running() {
                    shell.request_redraw();
                }
            }
        }
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &iced::Renderer) -> mouse::Interaction {
        self.sides.iter().zip(&tree.children).zip(layout.children()).map(|((side, tree), layout)| side.as_widget().mouse_interaction(tree, layout, cursor, viewport, renderer)).max().unwrap_or_default()
    }
    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let parts = || self.sides.iter().zip(&tree.children).zip(layout.children());
        if self.sides.len() < 2 {
            for ((side, tree), layout) in parts() {
                side.as_widget().draw(tree, renderer, theme, style, layout, cursor, viewport);
            }
            return;
        }
        let lit = tree.state.downcast_ref::<Lit>();
        let flat = |bounds: Rectangle| Quad { bounds, ..Default::default() };
        for (((side, tree), layout), pane) in parts().zip(&lit.0) {
            let (bounds, light) = (layout.bounds(), pane.light.value());
            let Some(seen) = bounds.intersection(viewport) else { continue };
            renderer.with_layer(seen, |renderer| side.as_widget().draw(tree, renderer, theme, style, layout, cursor, &seen));
            renderer.with_layer(seen, |renderer| {
                let Look { paper, mark, bar, .. } = self.look;
                let veil = 1.0 - (1.0 - DIM * (1.0 - light)) * pane.there.value();
                if veil > 0.0 {
                    renderer.fill_quad(flat(bounds), Color { a: veil, ..paper });
                }
                if light > 0.0 {
                    renderer.fill_quad(flat(Rectangle { y: bounds.y + bar - 2.0, height: 2.0, ..bounds }), Color { a: mark.a * light, ..mark });
                }
            });
        }
        if let Some(first) = layout.children().next().map(|side| side.bounds()) {
            renderer.fill_quad(flat(Rectangle { x: first.x + first.width, width: 1.0, ..first }), self.look.line);
        }
    }
    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, renderer: &iced::Renderer, viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, Msg, iced::Theme, iced::Renderer>> {
        overlay::from_children(&mut self.sides, tree, layout, renderer, viewport, translation)
    }
}

// --------------------------------------------------------------- What is asleep in one

/// The composer of a pane. `asleep`: another one has the focus. It looks the same then, but does
/// not light up under the pointer, hears no keys, and only answers a press, which wakes it.
pub fn resting<'a>(content: impl Into<El<'a>>, asleep: bool) -> El<'a> {
    El::new(Resting { content: content.into(), asleep })
}

struct Resting<'a> {
    content: El<'a>,
    asleep: bool,
}

/// It was asleep when the last event came.
struct Slept(bool);

impl Widget<Msg, iced::Theme, iced::Renderer> for Resting<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Slept>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Slept(self.asleep))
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
    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }
    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, op: &mut dyn Operation) {
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, op);
    }
    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>, viewport: &Rectangle) {
        let slept = &mut tree.state.downcast_mut::<Slept>().0;
        let dozes = self.asleep && !*slept;
        *slept = self.asleep;
        let (content, tree) = (self.content.as_widget_mut(), &mut tree.children[0]);
        if !self.asleep {
            return content.update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
        }
        if dozes {
            // The field is no longer the one that is written in.
            content.operate(tree, layout, renderer, &mut operation::focusable::unfocus::<()>());
        }
        let key = matches!(event, Event::Keyboard(keyboard::Event::KeyPressed { .. } | keyboard::Event::KeyReleased { .. }) | Event::InputMethod(_));
        if key {
            return;
        }
        let felt = pressed(event) || matches!(event, Event::Mouse(mouse::Event::WheelScrolled { .. }));
        let mut said = vec![];
        let mut inner = Shell::new(&mut said);
        content.update(tree, event, layout, if felt { cursor } else { mouse::Cursor::Unavailable }, renderer, clipboard, &mut inner, viewport);
        shell.merge(inner, |msg| match msg {
            Msg::PillAt(kind, at) => Msg::Split(SplitMsg::Pill(kind, at)),
            Msg::ComposerAt(at) => Msg::Split(SplitMsg::ComposerAt(at)),
            Msg::Editor(text_editor::Action::Scroll { lines }) => Msg::Split(SplitMsg::Scroll(lines)),
            msg => msg,
        });
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &iced::Renderer) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }
    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let cursor = if self.asleep { mouse::Cursor::Unavailable } else { cursor };
        self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
    }
    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, renderer: &iced::Renderer, viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, Msg, iced::Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
}

// --------------------------------------------------------------- A row that can be dragged

/// A thread's row in the sidebar: dragged further than a click moves, it is on its way to a pane,
/// or to another part of the sidebar.
pub fn draggable<'a>(content: impl Into<El<'a>>, thread: &str, on: bool) -> El<'a> {
    pulled(content, on.then(|| Msg::Split(SplitMsg::Drag(thread.to_owned()))))
}

/// Pressed and pulled further than a click moves, it says so.
pub fn pulled<'a>(content: impl Into<El<'a>>, says: Option<Msg>) -> El<'a> {
    El::new(Draggable { content: content.into(), says })
}

struct Draggable<'a> {
    content: El<'a>,
    says: Option<Msg>,
}

/// Where it was pressed.
#[derive(Default)]
struct Press(Option<Point>);

impl Widget<Msg, iced::Theme, iced::Renderer> for Draggable<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Press>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Press::default())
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
    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }
    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, op: &mut dyn Operation) {
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, op);
    }
    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>, viewport: &Rectangle) {
        let press = tree.state.downcast_mut::<Press>();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => press.0 = cursor.position_over(layout.bounds()).filter(|_| self.says.is_some()),
            Event::Mouse(mouse::Event::ButtonReleased(_)) => press.0 = None,
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let (Some(from), Some(now)) = (press.0, cursor.land().position())
                    && from.distance(now) > SLACK
                {
                    // From here on the layer over the window has the pointer: letting go is no click.
                    press.0 = None;
                    self.says.iter().for_each(|msg| shell.publish(msg.clone()));
                }
            }
            _ => {}
        }
        self.content.as_widget_mut().update(&mut tree.children[0], event, layout, cursor, renderer, clipboard, shell, viewport);
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &iced::Renderer) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }
    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
    }
    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, renderer: &iced::Renderer, viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, Msg, iced::Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polaris_core::model::{Message, ProviderKind};

    #[test]
    fn a_dropped_thread_takes_a_side() {
        // One on screen keeps the other side.
        assert_eq!(stays(&["a"], "b", true), Some("a"));
        assert_eq!(stays(&["a"], "a", true), None, "there is nothing to put beside it");
        // The new one takes the place it is dropped on.
        assert_eq!(stays(&["a", "b"], "c", true), Some("b"));
        assert_eq!(stays(&["a", "b"], "c", false), Some("a"));
        // One of the two changes places with the other.
        assert_eq!(stays(&["a", "b"], "a", false), Some("b"));
        assert_eq!(stays(&["a", "b"], "b", true), Some("a"));
        assert_eq!(stays(&["a", "b"], "b", false), Some("a"), "it stays there");
        assert_eq!(stays(&[], "a", false), None);
    }

    #[test]
    fn the_pointer_says_which_half() {
        let half = |x| aim(Point::new(x, 300.0), 257.0, 1108.0);
        assert_eq!([half(100.0), half(257.0), half(810.0), half(812.0), half(1364.0), half(1365.0)], [None, Some(true), Some(true), Some(false), Some(false), None]);
    }

    #[test]
    fn two_share_the_room() {
        assert_eq!((half(1108.0), half(1109.0)), (553.0, 554.0));
        assert_eq!(half(2.0 * LEAST + 1.0), LEAST);
    }

    #[test]
    fn two_threads_side_by_side() {
        crate::alone::run("split::tests::side_by_side");
    }

    /// The threads on screen from the left; a star marks the one with the focus.
    fn seen(app: &App) -> String {
        let title = |id: &str| app.thread(id).unwrap().title.clone();
        let here = app.active_thread.as_deref().map(|id| format!("{}*", title(id))).unwrap_or_default();
        match (&app.beside, app.beside_thread()) {
            (Some(beside), Some(other)) if beside.left => format!("{} {here}", other.title),
            (Some(_), Some(other)) => format!("{here} {}", other.title),
            _ => here,
        }
    }

    #[ignore = "two_threads_side_by_side runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn side_by_side() {
        let Some(dir) = crate::alone::folder() else { return };
        let (mut app, _) = App::new();
        let app = &mut app;
        app.window = Size::new(1366.0, 768.0);
        let work = dir.join("harbor");
        std::fs::create_dir_all(&work).unwrap();
        let project = app.store.add_project(&work).unwrap();
        let ids = ["a", "b", "c"].map(|title| {
            let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
            let th = app.store.thread_mut(&id).unwrap();
            th.title = title.into();
            th.messages.push(Message::User { text: "Hello.".into(), attachments: vec![], at: None, steer: false });
            id
        });
        let [a, b, c] = ids.each_ref().map(String::as_str);
        fn tell(app: &mut App, msg: Msg) {
            drop(app.update(msg));
        }
        let select = |app: &mut App, id: &str| tell(app, Msg::SelectThread(id.to_owned()));
        let split = |app: &mut App, msg| tell(app, Msg::Split(msg));
        let write = |app: &mut App, words: &str| tell(app, Msg::Editor(text_editor::Action::Edit(text_editor::Edit::Paste(std::sync::Arc::new(words.to_owned())))));
        // Dragged out of the sidebar and let go of at `x`.
        let drag = |app: &mut App, id: &str, x: f32| {
            tell(app, Msg::Split(SplitMsg::Drag(id.to_owned())));
            tell(app, Msg::CursorMoved(Point::new(x, 400.0)));
            tell(app, Msg::Panel(crate::panel::PanelMsg::Drag(false)));
        };
        let words = |app: &App| (app.editor.text().trim_end().to_owned(), app.beside.as_ref().map(|b| b.words.text().trim_end().to_owned()).unwrap_or_default());
        const LEFT: f32 = 400.0;
        const RIGHT: f32 = 1000.0;

        select(app, a);
        write(app, "to a");
        drag(app, b, 100.0);
        assert_eq!((seen(app).as_str(), &app.dragged), ("a*", &None), "let go of over the sidebar");
        split(app, SplitMsg::Drag(b.to_owned()));
        tell(app, Msg::Escape);
        assert!(app.dragged.is_none());
        drag(app, a, RIGHT);
        assert_eq!(seen(app), "a*", "it is there already");

        // The new one has the focus, and each keeps what is typed in its composer.
        drag(app, b, RIGHT);
        assert_eq!((seen(app).as_str(), words(app)), ("a b*", (String::new(), "to a".into())));
        write(app, "to b");
        split(app, SplitMsg::Focus);
        assert_eq!((seen(app).as_str(), words(app)), ("a* b", ("to a".into(), "to b".into())));
        select(app, b);
        assert_eq!((seen(app).as_str(), words(app)), ("a b*", ("to b".into(), "to a".into())), "the sidebar leads there too");
        tell(app, Msg::Shortcut(crate::keys::Action::OtherSide));
        assert_eq!(seen(app), "a* b");

        // One press in the other pane is enough: the focus goes there, and the button does what it
        // is for.
        let mut hand = crate::alone::Hand::new().await;
        hand.look(app);
        let there = app.beside.as_ref().unwrap().pills[&PopupKind::Model].center();
        hand.press(app, there);
        assert_eq!((seen(app).as_str(), app.popup.is_none()), ("a b*", true));
        hand.release(app, there);
        assert_eq!(app.popup.as_ref().map(|p| p.kind), Some(PopupKind::Model));
        tell(app, Msg::ClosePopup);
        // In the narrowest one the buttons end before the round one, which ends 17 px before the
        // composer: it is 32 px wide, and the paper clip has 36.
        app.window.width -= app.chat_area() - (2.0 * LEAST + 1.0);
        hand.look(app);
        let (model, access, composer) = (app.pill_at[&PopupKind::Model], app.pill_at[&PopupKind::Access], app.composer_at.unwrap());
        assert_eq!((app.split_shown(), composer.width < 330.0), (true, true), "{composer:?}");
        assert!(access.x + access.width <= composer.x + composer.width - 17.0 - 32.0 - 36.0, "{access:?} in {composer:?}");
        assert!(model.width > 60.0, "its name is cut, but there: {model:?}");
        app.window.width = 1366.0;
        select(app, a);

        // Any other takes the place of the one with the focus.
        select(app, c);
        assert_eq!((seen(app).as_str(), words(app)), ("c* b", (String::new(), "to b".into())));
        drag(app, c, RIGHT);
        assert_eq!(seen(app), "b c*", "they change places");
        drag(app, a, LEFT);
        assert_eq!((seen(app).as_str(), words(app)), ("a* c", ("to a".into(), String::new())));

        // News of a thread on screen are none.
        app.finish_turn(c, false);
        app.finish_turn(b, false);
        assert_eq!(ids.each_ref().map(|id| app.thread(id).unwrap().unread), [false, true, false]);
        select(app, b);
        assert!(!app.thread(b).unwrap().unread);
        // What was on screen up to now is known, what comes later is not.
        let known = |app: &App| ids.each_ref().map(|id| app.thread(id).unwrap().seen == Some(app.thread(id).unwrap().messages.len()));
        assert_eq!((seen(app).as_str(), known(app)), ("b* c", [true, true, true]));
        app.store.thread_mut(c).unwrap().messages.push(Message::Error { text: "It broke.".into() });
        split(app, SplitMsg::Focus);
        assert_eq!(known(app), [true, true, false], "it is still on screen");

        // The place of the thread in the sidebar's history is where it was: no step was made.
        let place = |app: &App| app.nav.current().and_then(|(_, id)| id.clone());
        assert_eq!(place(app).as_deref(), Some(c));

        // Closing one leaves the other, and so does deleting it.
        split(app, SplitMsg::Close);
        assert_eq!((seen(app).as_str(), known(app)), ("b*", [true, true, true]));
        split(app, SplitMsg::Open(a.to_owned()));
        assert_eq!(seen(app), "b a*");
        // Too little room for two: the one with the focus shows. With room again both do.
        app.window.width = 800.0;
        assert_eq!((seen(app).as_str(), app.split_shown()), ("a*", false));
        drag(app, c, LEFT);
        assert_eq!((seen(app).as_str(), app.notes.title_after(0)), ("a*", Some("No room for two threads")));
        app.window.width = 1366.0;
        assert_eq!(seen(app), "b a*");

        // They are there again at the next start, once the chat is opened.
        app.store.save().unwrap();
        let (mut again, _) = App::new();
        again.window = app.window;
        assert_eq!(again.sight(), Vec::<String>::new());
        select(&mut again, a);
        assert_eq!((seen(&again).as_str(), words(&again)), ("b a*", ("to a".into(), "to b".into())));

        tell(app, Msg::DeleteThread(a.to_owned()));
        assert_eq!(seen(app), "b*");
        split(app, SplitMsg::Open(c.to_owned()));
        tell(app, Msg::DeleteThread(b.to_owned()));
        assert_eq!((seen(app).as_str(), app.beside.is_none()), ("c*", true));
    }
}
