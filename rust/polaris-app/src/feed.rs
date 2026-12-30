//! A chat's messages over its composer, and what comes of scrolling them: the composer folds up into
//! a single line while something further up is read, and a button leads back to the end
//! (`composerScrollGesture.ts`, `shouldUseRestingComposerLayout` and the "Scroll to end" pill of
//! `ChatView.tsx` in the Electron app).

use crate::anim::{self, Tween};
use crate::app::*;
use crate::icons::icon;
use crate::theme::Tokens;
use crate::uifont;
use crate::view::*;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay};
use iced::widget::{button, container, row, text};
use iced::{Alignment, Color, Element, Event, Length, Point, Rectangle, Shadow, Size, Task, Vector, mouse, window};
use polaris_core::model::Thread;
use std::time::{Duration, Instant};

/// So far the list goes with the wheel before the composer folds up
/// (`COMPOSER_SCROLL_COLLAPSE_THRESHOLD_PX`).
const ENOUGH: f32 = 24.0;
/// A pause this long ends one turning of the wheel (`COMPOSER_SCROLL_GESTURE_RESET_MS`).
const PAUSE: Duration = Duration::from_millis(120);
/// So near to its end the list is at its end (`TIMELINE_FOLLOW_REARM_THRESHOLD_PX`).
const NEAR: f32 = 40.0;
/// So much of a page stays in sight when a key goes to the next one.
const STAYS: f32 = 36.0;
/// The button comes once the list was away from the end for so long (`showScrollDebouncer`).
const AWAY: Duration = Duration::from_millis(150);
/// How long the composer takes to fold and to unfold.
const FOLDS: f32 = 0.2;
/// The button's lower edge is so far over the composer's part.
const OVER: f32 = 2.0;

/// What is told of a chat's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scrolled {
    /// By hand, to read something: the composer makes room.
    ToRead,
    /// Back to its end.
    ToEnd,
    /// It is away from its end, or no longer.
    Away(bool),
    /// The button was pressed.
    Back,
    /// The folded composer was pressed.
    Unfold,
    /// A page down, or up, by a key in the composer.
    Page(bool),
}

/// How far the list went in one turning of the wheel.
#[derive(Debug, Default)]
struct Turning {
    gone: f32,
    last: Option<Instant>,
}

impl Turning {
    /// It went `px` further. Whether that was enough.
    fn goes(&mut self, px: f32, now: Instant) -> bool {
        if self.last.is_none_or(|last| now.duration_since(last) > PAUSE) {
            self.gone = 0.0;
        }
        self.last = Some(now);
        self.gone += px.abs();
        let enough = self.gone >= ENOUGH;
        if enough {
            self.gone = 0.0;
        }
        enough
    }
}

struct State {
    key: u64,
    folded: bool,
    /// The height of the composer's part, on its way while the composer folds or unfolds.
    height: Tween,
    /// What it takes unfolded.
    tall: f32,
    /// The wheel was turned over the list, this way: down, or up.
    turned: Option<bool>,
    turning: Turning,
    /// Where the list was heading when it was looked at last.
    to: f32,
    away: Option<Instant>,
    /// What was told last about being away.
    told: Option<bool>,
}

/// The messages, the composer under them, and the button over both.
struct Feed<'a, M, T, R> {
    key: u64,
    /// The list, the composer, and the button while there is one.
    parts: Vec<Element<'a, M, T, R>>,
    folded: bool,
    tells: Box<dyn Fn(Scrolled) -> M + 'a>,
}

/// `key`: the list's. `folded`: the composer is.
fn feed<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(key: u64, list: Element<'a, M, T, R>, composer: Element<'a, M, T, R>, back: Option<Element<'a, M, T, R>>, folded: bool, tells: impl Fn(Scrolled) -> M + 'a) -> Element<'a, M, T, R> {
    Element::new(Feed { key, parts: [Some(list), Some(composer), back].into_iter().flatten().collect(), folded, tells: Box::new(tells) })
}

impl<M, T, R: iced::advanced::Renderer> Widget<M, T, R> for Feed<'_, M, T, R> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State { key: 0, folded: false, height: Tween::at_rest(0.0), tall: 0.0, turned: None, turning: Turning::default(), to: 0.0, away: None, told: None })
    }

    fn children(&self) -> Vec<Tree> {
        self.parts.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.parts);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &R, limits: &layout::Limits) -> layout::Node {
        let room = limits.max();
        let lay = |part: &mut Element<'_, M, T, R>, tree: &mut Tree, height: f32| part.as_widget_mut().layout(tree, renderer, &layout::Limits::new(Size::ZERO, Size::new(room.width, height)));
        let composer = lay(&mut self.parts[1], &mut tree.children[1], room.height);
        let natural = composer.size().height;
        let st = tree.state.downcast_mut::<State>();
        let was = st.height.to();
        if st.key != self.key {
            (st.key, st.folded, st.tall, st.height) = (self.key, self.folded, natural, Tween::at_rest(natural));
            (st.turned, st.turning, st.away, st.told) = (None, Turning::default(), None, None);
        } else if st.folded != self.folded {
            // The messages stay where they are: with the composer folded there is only more of them
            // to see, and room for as much under the last one.
            st.tall = if self.folded { was } else { natural };
            st.height.set(natural, FOLDS);
            st.folded = self.folded;
        } else if (natural - was).abs() > 0.1 {
            // Another line is typed, or a notice comes: that is there at once.
            st.tall += natural - was;
            st.height = Tween::at_rest(natural);
        }
        let height = st.height.value();
        anim::spare(self.key, if st.folded || st.height.running() { (st.tall - height).max(0.0) } else { 0.0 });
        let top = (room.height - height).max(0.0);
        let list = lay(&mut self.parts[0], &mut tree.children[0], top);
        let mut parts = vec![list, composer.move_to(Point::new(0.0, top))];
        if let Some(back) = self.parts.get_mut(2) {
            let back = lay(back, &mut tree.children[2], room.height);
            let y = (top - OVER - back.size().height).max(0.0);
            parts.push(back.move_to(Point::new(0.0, y)));
        }
        layout::Node::with_children(room, parts)
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &R, op: &mut dyn Operation) {
        for ((part, tree), layout) in self.parts.iter_mut().zip(&mut tree.children).zip(layout.children()) {
            part.as_widget_mut().operate(tree, layout, renderer, op);
        }
    }

    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &R, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, M>, viewport: &Rectangle) {
        let over_list = layout.children().next().is_some_and(|list| cursor.is_over(list.bounds()));
        // The button is on top of the list, and hears of everything first.
        for ((part, tree), layout) in self.parts.iter_mut().zip(&mut tree.children).zip(layout.children()).rev() {
            part.as_widget_mut().update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
        }
        let st = tree.state.downcast_mut::<State>();
        match event {
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if over_list && shell.is_event_captured() => {
                let (mouse::ScrollDelta::Lines { y, .. } | mouse::ScrollDelta::Pixels { y, .. }) = *delta;
                if y != 0.0 {
                    st.turned = Some(y < 0.0);
                }
            }
            // By now the list has told where it is heading.
            Event::Window(window::Event::RedrawRequested(now)) => {
                let track = anim::track(self.key);
                if track.key != self.key {
                    return;
                }
                let gone = track.to - std::mem::replace(&mut st.to, track.to);
                let end = track.max - track.to <= NEAR;
                match st.turned.take() {
                    // (A list within this one that took the wheel for itself leaves it where it is.)
                    Some(down) if end && down => {
                        if self.folded {
                            shell.publish((self.tells)(Scrolled::ToEnd));
                        }
                    }
                    Some(down) if gone != 0.0 && down == (gone > 0.0) => {
                        if st.turning.goes(gone, *now) && !self.folded {
                            shell.publish((self.tells)(Scrolled::ToRead));
                        }
                    }
                    _ => {}
                }
                let since = if end { None } else { Some(st.away.unwrap_or(*now)) };
                st.away = since;
                let shown = self.parts.len() > 2;
                let away = since.is_some_and(|since| now.duration_since(since) >= AWAY);
                if let Some(since) = since.filter(|_| !away) {
                    shell.request_redraw_at(since + AWAY);
                }
                if away == shown {
                    st.told = None;
                } else if (away || end) && st.told != Some(away) {
                    st.told = Some(away);
                    shell.publish((self.tells)(Scrolled::Away(away)));
                }
                if st.height.running() {
                    shell.invalidate_layout();
                    shell.request_redraw();
                } else if anim::track(self.key).spare > 0.0 && !st.folded {
                    // The last look at it was before the composer was all there.
                    shell.invalidate_layout();
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &R) -> mouse::Interaction {
        let parts = self.parts.iter().zip(&tree.children).zip(layout.children()).rev();
        parts.map(|((part, tree), layout)| part.as_widget().mouse_interaction(tree, layout, cursor, viewport, renderer)).find(|i| *i != mouse::Interaction::None).unwrap_or_default()
    }

    fn draw(&self, tree: &Tree, renderer: &mut R, theme: &T, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        for (i, ((part, tree), layout)) in self.parts.iter().zip(&tree.children).zip(layout.children()).enumerate() {
            if i < 2 {
                part.as_widget().draw(tree, renderer, theme, style, layout, cursor, viewport);
            } else {
                // Over the words of the messages, too.
                renderer.with_layer(layout.bounds(), |renderer| part.as_widget().draw(tree, renderer, theme, style, layout, cursor, viewport));
            }
        }
    }

    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, renderer: &R, viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, M, T, R>> {
        overlay::from_children(&mut self.parts, tree, layout, renderer, viewport, translation)
    }
}

/// How wide a line of the composer is.
fn wide(words: &str, scale: f32) -> f32 {
    use iced::advanced::text::{self, Paragraph as _};
    let (font, size) = uifont::prompt();
    let words = text::Text {
        content: words,
        bounds: Size::INFINITE,
        size: (size * scale).into(),
        line_height: Default::default(),
        font,
        align_x: Default::default(),
        align_y: iced::alignment::Vertical::Top,
        shaping: text::Shaping::Advanced,
        wrapping: text::Wrapping::None,
    };
    <iced::Renderer as text::Renderer>::Paragraph::with_text(words).min_width()
}

/// The button that leads back to the end.
fn back<'a>(t: Tokens, msg: Msg) -> El<'a> {
    let words = row![icon("chevron-down", t.s(14.0), t.muted_foreground), text("Scroll to end").size(t.s(12.0)).font(uifont::medium()).color(t.foreground)].spacing(4).align_y(Alignment::Center);
    let bg = if t.dark { crate::theme::mix_pub(t.background, t.card, 0.9) } else { t.popover };
    let shadow = Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, if t.dark { 0.4 } else { 0.1 }), offset: Vector::new(0.0, 1.0), blur_radius: 4.0 };
    let press = button(container(words).center_y(t.s(24.0)).padding([0, 8])).padding(0).style(|_, _| button::Style::default()).on_press(msg);
    let edge = crate::theme::edge(bg, if t.dark { Color { a: 0.1, ..Color::WHITE } } else { t.border });
    anim::hover(press, crate::ui::fade(t.foreground, 0.06), 99.0).base(bg, Some(edge), shadow).into()
}

impl App {
    /// The messages of a thread over its composer. `place` puts something into the chat's column.
    pub(crate) fn feed<'a>(&'a self, t: Tokens, thread: &'a Thread, list: El<'a>, composer: El<'a>, place: &dyn Fn(El<'a>) -> El<'a>) -> El<'a> {
        let id = &thread.id;
        let pill = self.away.contains(id).then(|| place(container(back(t, Msg::Feed(id.clone(), Scrolled::Back))).center_x(Length::Fill).padding(4).into()));
        feed(key_of(id), list, composer, pill, self.is_folded(thread), |scrolled| Msg::Feed(id.clone(), scrolled))
    }

    /// The composer of this thread is folded.
    pub(crate) fn is_folded(&self, thread: &Thread) -> bool {
        self.composer_folded.as_deref() == Some(thread.id.as_str())
    }

    /// It can: the thread has begun, there is no more than a line in it, and nothing in it or over
    /// it waits for an answer.
    fn can_fold(&self, id: &str) -> bool {
        let Some(thread) = self.thread(id).filter(|th| self.page == Page::Chat && self.has_focus(th)) else { return false };
        let one_line = || {
            let words = self.editor.text();
            let words = words.trim_end();
            // The buttons at its right end have their room.
            !words.contains('\n') && words.len() < 400 && wide(words, self.tokens().scale) < self.lane(self.project(&thread.project_id).is_some()).1 - 220.0
        };
        self.settings().fold_composer
            && !thread.messages.is_empty()
            && self.attachments.is_empty()
            && self.quotes.is_empty()
            && self.queue_edit.is_none()
            && self.mention.is_none()
            && self.stash_menu.is_none()
            && self.question_of(id).is_none()
            && self.plan_answer(thread).is_none()
            && one_line()
    }

    /// Runs after every message. `wrote`: it was for the composer.
    pub(crate) fn fold_sync(&mut self, wrote: bool) {
        if self.composer_folded.as_deref().is_some_and(|id| wrote || self.active_thread.as_deref() != Some(id) || !self.can_fold(id)) {
            self.composer_folded = None;
        }
    }

    pub(crate) fn feed_update(&mut self, id: String, scrolled: Scrolled) -> Task<Msg> {
        match scrolled {
            Scrolled::ToRead => {
                if self.can_fold(&id) {
                    self.composer_folded = Some(id);
                }
            }
            Scrolled::ToEnd => self.composer_folded = None,
            Scrolled::Away(true) => {
                if !self.away.contains(&id) {
                    self.away.push(id);
                }
            }
            Scrolled::Away(false) => self.away.retain(|other| *other != id),
            Scrolled::Back => {
                anim::go(key_of(&id), f32::MAX);
                self.composer_folded = None;
                self.away.retain(|other| *other != id);
            }
            Scrolled::Unfold => {
                self.composer_folded = None;
                return iced::widget::operation::focus(COMPOSER_ID);
            }
            Scrolled::Page(down) => {
                let key = key_of(&id);
                let at = anim::track(key);
                let page = (at.view - STAYS).max(0.0);
                let to = (at.to + if down { page } else { -page }).clamp(0.0, at.max);
                anim::go(key, to);
                if down && to >= at.max - NEAR {
                    self.composer_folded = None;
                } else if !down && to < at.max && self.can_fold(&id) {
                    self.composer_folded = Some(id);
                }
            }
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::{Column, space, text_editor};
    use polaris_core::model::{Message, ProviderKind};
    use std::sync::Arc;

    #[test]
    fn a_small_turn_of_the_wheel_is_none() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut turning = Turning::default();
        assert_eq!([(10.0, 0), (-10.0, 50), (5.0, 100)].map(|(px, ms)| turning.goes(px, at(ms))), [false, false, true]);
        // What came before a pause does not count.
        assert_eq!([(20.0, 200), (20.0, 400), (4.0, 450)].map(|(px, ms)| turning.goes(px, at(ms))), [false, false, true]);
    }

    /// The same but for rounding.
    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    /// A chat of 100 x 400 px with `rows` of 10 px each over a composer.
    struct Chat {
        tree: Tree,
        rows: usize,
        composer: f32,
        folded: bool,
        button: bool,
    }

    const KEY: u64 = 77;

    impl Chat {
        /// It is laid out and hears of these. Says where its parts are and what it told.
        fn hears(&mut self, events: &[Event]) -> (Vec<Rectangle>, Vec<Scrolled>) {
            let rows: Column<'_, Scrolled, iced::Theme, ()> = Column::with_children((0..self.rows).map(|_| space().height(10).into()));
            let list = anim::smooth_scroll(rows, KEY, true, Color::BLACK);
            let button = self.button.then(|| space().width(50).height(24).into());
            let mut feed = feed(KEY, list, space().height(self.composer).into(), button, self.folded, |scrolled| scrolled);
            self.tree.diff(feed.as_widget());
            let node = feed.as_widget_mut().layout(&mut self.tree, &(), &layout::Limits::new(Size::ZERO, Size::new(100.0, 400.0)));
            let mut told = vec![];
            let cursor = mouse::Cursor::Available(Point::new(50.0, 50.0));
            for event in events {
                feed.as_widget_mut().update(&mut self.tree, event, Layout::new(&node), cursor, &(), &mut iced::advanced::clipboard::Null, &mut Shell::new(&mut told), &node.bounds());
            }
            (node.children().iter().map(layout::Node::bounds).collect(), told)
        }

        fn drawn() -> Event {
            Event::Window(window::Event::RedrawRequested(Instant::now()))
        }

        /// The wheel is turned, up with a positive number of `lines`, and what comes of it is drawn.
        fn turns(&mut self, lines: f32) -> Vec<Scrolled> {
            let turn = Event::Mouse(mouse::Event::WheelScrolled { delta: mouse::ScrollDelta::Lines { x: 0.0, y: lines } });
            self.hears(&[turn, Self::drawn()]).1
        }
    }

    #[test]
    fn the_messages_stay_where_they_are_while_the_composer_folds() {
        let mut chat = Chat { tree: Tree::empty(), rows: 100, composer: 120.0, folded: false, button: false };
        let tops = |parts: &[Rectangle]| parts.iter().map(|part| (part.y, part.height)).collect::<Vec<_>>();
        let (parts, told) = chat.hears(&[Chat::drawn()]);
        assert_eq!((tops(&parts), told), (vec![(0.0, 280.0), (280.0, 120.0)], vec![]));
        let end = anim::track(KEY);
        assert_eq!((end.to, end.max), (720.0, 720.0));
        // Down at the end there is nothing to read.
        assert_eq!(chat.turns(-1.0), []);
        assert_eq!(chat.turns(1.0), [Scrolled::ToRead]);
        let up = anim::track(KEY).to;
        assert!(up < end.to);

        // The app folds it, which takes a moment.
        (chat.folded, chat.composer) = (true, 70.0);
        let (parts, _) = chat.hears(&[]);
        assert!(parts[1].y >= 280.0 && parts[1].y < 300.0, "{parts:?}");
        std::thread::sleep(Duration::from_secs_f32(FOLDS) + Duration::from_millis(20));
        let (parts, told) = chat.hears(&[Chat::drawn()]);
        // By now it was away long enough for the button.
        assert_eq!((tops(&parts), told), (vec![(0.0, 330.0), (330.0, 70.0)], vec![Scrolled::Away(true)]));
        let folded = anim::track(KEY);
        assert_eq!((folded.to, folded.max, folded.spare), (up, 720.0, 50.0), "nothing moved");
        chat.button = true;
        let (parts, told) = chat.hears(&[Chat::drawn()]);
        assert_eq!((tops(&parts)[2], told), ((330.0 - OVER - 24.0, 24.0), vec![]));

        // Back at the end it unfolds, and the button goes.
        assert_eq!(chat.turns(-3.0), [Scrolled::ToEnd, Scrolled::Away(false)]);
        (chat.folded, chat.composer, chat.button) = (false, 120.0, false);
        chat.hears(&[]);
        std::thread::sleep(Duration::from_secs_f32(FOLDS) + Duration::from_millis(20));
        // The last look at it on its way, and one after that.
        chat.hears(&[Chat::drawn()]);
        let (parts, told) = chat.hears(&[Chat::drawn()]);
        assert_eq!((tops(&parts), told), (vec![(0.0, 280.0), (280.0, 120.0)], vec![]));
        let last = anim::track(KEY);
        assert!(near(last.to, 720.0) && near(last.max, 720.0) && last.spare == 0.0, "{last:?}");
    }

    #[test]
    fn a_composer_of_another_height_is_there_at_once() {
        let mut chat = Chat { tree: Tree::empty(), rows: 100, composer: 120.0, folded: false, button: false };
        chat.hears(&[Chat::drawn()]);
        chat.composer = 150.0;
        assert_eq!(chat.hears(&[]).0[1].y, 250.0);
        // A notice over a folded one: there is as much more to see as before.
        (chat.folded, chat.composer) = (true, 90.0);
        chat.hears(&[]);
        std::thread::sleep(Duration::from_secs_f32(FOLDS) + Duration::from_millis(20));
        chat.hears(&[Chat::drawn()]);
        assert_eq!(anim::track(KEY).spare, 60.0);
        chat.composer = 130.0;
        assert_eq!(chat.hears(&[]).0[1].y, 270.0);
        assert_eq!(anim::track(KEY).spare, 60.0);
    }

    #[test]
    fn the_composer_folds_while_the_messages_are_scrolled() {
        crate::alone::run("feed::tests::in_the_app");
    }

    #[ignore = "the_composer_folds_while_the_messages_are_scrolled runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        app.window = Size::new(1366.0, 768.0);
        let project = app.store.add_project(&work).unwrap();
        let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        let said = |i: usize| [Message::User { text: format!("Pier {i}?"), attachments: vec![], at: Some(1), steer: false }, Message::Assistant { text: "It is there.\n\n".repeat(6), at: None }];
        *app.store.thread_mut(&id).unwrap().messages = (0..12).flat_map(said).collect();
        drop(app.update(Msg::SelectThread(id.clone())));
        let mut hand = crate::alone::Hand::new().await;
        let over = Point::new(600.0, 300.0);
        let turn = |hand: &mut crate::alone::Hand, app: &mut App, lines: f32| {
            hand.wheel(app, over, lines);
            hand.look(app);
        };
        hand.look(&mut app);
        turn(&mut hand, &mut app, 2.0);
        assert_eq!(app.composer_folded.as_deref(), Some(id.as_str()));
        tokio::time::sleep(AWAY + Duration::from_millis(20)).await;
        hand.look(&mut app);
        assert_eq!(app.away, std::slice::from_ref(&id));

        // Its controls stand in the strip under it and take presses there. One on the line of the
        // text unfolds it.
        let settled = Duration::from_secs_f32(FOLDS) + Duration::from_millis(20);
        tokio::time::sleep(settled).await;
        hand.look(&mut app);
        hand.look(&mut app);
        let pill = app.pill_at[&PopupKind::Model];
        assert!(pill.height < 28.0 && pill.y > 700.0, "{pill:?}");
        let click = |hand: &mut crate::alone::Hand, app: &mut App, at: Point| {
            hand.press(app, at);
            hand.release(app, at);
        };
        click(&mut hand, &mut app, pill.center());
        assert!(app.popup.as_ref().is_some_and(|popup| popup.kind == PopupKind::Model) && app.composer_folded.is_some());
        drop(app.update(Msg::ClosePopup));
        click(&mut hand, &mut app, Point::new(600.0, pill.center_y() - 48.0));
        assert_eq!(app.composer_folded, None);
        turn(&mut hand, &mut app, 1.0);
        assert!(app.composer_folded.is_some());

        // A letter unfolds it, and it folds again at the next turn of the wheel.
        let types = |app: &mut App, words: &str| drop(app.update(Msg::Editor(text_editor::Action::Edit(text_editor::Edit::Paste(Arc::new(words.to_owned()))))));
        types(&mut app, "And ");
        assert_eq!(app.composer_folded, None);
        turn(&mut hand, &mut app, 1.0);
        assert!(app.composer_folded.is_some());
        // The button leads back to the end.
        drop(app.update(Msg::Feed(id.clone(), Scrolled::Back)));
        assert!(app.composer_folded.is_none() && app.away.is_empty());
        hand.look(&mut app);
        hand.look(&mut app);
        let track = anim::track(key_of(&id));
        assert!(near(track.to, track.max), "{track:?}");

        // Its keys go through the messages, a page at a time, and back.
        let of = |app: &mut App, hand: &mut crate::alone::Hand, down: bool| {
            drop(app.update(Msg::Feed(id.clone(), Scrolled::Page(down))));
            hand.look(app);
            anim::track(key_of(&id))
        };
        let up = of(&mut app, &mut hand, false);
        assert!(near(track.max - up.to, track.view - STAYS) && app.composer_folded.is_some(), "{track:?} {up:?}");
        let down = of(&mut app, &mut hand, true);
        assert!(down.to > up.to, "{down:?}");
        let end = of(&mut app, &mut hand, true);
        assert!(near(end.to, end.max) && app.composer_folded.is_none(), "{end:?}");

        // More than a line in it stays in sight, and so does what waits for an answer.
        turn(&mut hand, &mut app, 1.0);
        assert!(app.composer_folded.is_some());
        types(&mut app, "the other piers, one after the other, ".repeat(4).as_str());
        turn(&mut hand, &mut app, 1.0);
        assert_eq!(app.composer_folded, None);
        app.editor = text_editor::Content::new();
        drop(app.update(Msg::Toggle(Flag::FoldComposer)));
        turn(&mut hand, &mut app, 1.0);
        assert_eq!(app.composer_folded, None, "it is turned off");
        drop(app.update(Msg::Toggle(Flag::FoldComposer)));
        turn(&mut hand, &mut app, 1.0);
        assert!(app.composer_folded.is_some());
        // Another thread has its own.
        let other = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        drop(app.update(Msg::SelectThread(other)));
        assert!(app.composer_folded.is_none() && app.away.is_empty());
    }
}
