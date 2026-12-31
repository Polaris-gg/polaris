//! Dropping a thread on a part of the sidebar: on the pinned ones or on the active ones, at a place
//! among them, or on the settled ones (`resolveSidebarDropVerb` in `Sidebar.logic.ts` of the
//! Electron app). Dropping it on the chat is `split.rs`'s matter.

use crate::app::*;
use crate::icons::icon;
use crate::keyed::{Keyed, keyed};
use crate::sweep::Reach;
use crate::theme::Tokens;
use crate::ui::fade;
use crate::uifont::{self, text};
use crate::undo::Deed;
use crate::view::*;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay};
use iced::widget::{container, row, space};
use iced::{Alignment, Border, Color, Event, Length, Padding, Rectangle, Size, Task, Vector, mouse, window};
use polaris_core::model::{Thread, now_secs};
use polaris_core::settle::{self, Place};

/// So close to where it was picked up nothing happens to a thread. The names of the parts come in
/// between the rows then, and what was under the pointer is not any more.
const NEAR: f32 = 24.0;

/// Where the pointer is with a thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landing {
    /// In front of the pinned one with this number, of those that are listed, or after the last.
    Pinned(usize),
    /// The same among the active ones.
    Active(usize),
    Settled,
}

/// What letting go of it there does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Pin,
    /// To another place among the pinned ones, or among the active ones.
    Move,
    Unpin,
    Settle,
    Unsettle,
    Wake,
}

/// `pinned` and `listed`: its number among the pinned and among the active ones that are listed, if
/// it stands there.
fn verb(place: Place, pinned: Option<usize>, listed: Option<usize>, runs: bool, to: Landing) -> Option<Verb> {
    // Right in front of itself or after itself it is where it was.
    let moved = |now: usize, at: usize| (at != now && at != now + 1).then_some(Verb::Move);
    match (place, to) {
        (Place::Active, Landing::Pinned(at)) => pinned.map_or(Some(Verb::Pin), |now| moved(now, at)),
        (_, Landing::Pinned(_)) => Some(Verb::Pin),
        (Place::Active, Landing::Active(at)) => if pinned.is_some() { Some(Verb::Unpin) } else { listed.and_then(|now| moved(now, at)) },
        (Place::Snoozed, Landing::Active(_)) => Some(Verb::Wake),
        (Place::Settled, Landing::Active(_)) => Some(Verb::Unsettle),
        (Place::Settled, Landing::Settled) => None,
        (_, Landing::Settled) => (!runs).then_some(Verb::Settle),
    }
}

impl App {
    /// The pointer is over the sidebar with the thread that is dragged.
    fn over_sidebar(&self) -> bool {
        !self.sidebar_hidden() && self.cursor.x < SIDEBAR_WIDTH + 2.0
    }

    /// What letting go of the thread that is dragged does in the sidebar, and where.
    pub(crate) fn lands(&self) -> Option<(Landing, Verb)> {
        let (id, to) = (self.dragged.as_deref()?, self.landing?);
        let th = self.thread(id).filter(|_| self.over_sidebar() && self.picked_up.distance(self.cursor) > NEAR)?;
        let all = self.listing();
        let number = |rows: &[&Thread]| rows.iter().position(|row| row.id == id);
        let (pinned, listed) = (number(&all.pinned), number(&all.inbox));
        let runs = self.store.state.crew(id).iter().any(|a| self.running.contains_key(&a.id));
        Some((to, verb(self.place(th, now_secs()), pinned, listed, runs, to)?))
    }

    /// Does it.
    pub(crate) fn land(&mut self, id: &str, (to, verb): (Landing, Verb)) -> Task<Msg> {
        let next = self.follower(to);
        let task = self.lands_there(id.to_owned(), to, verb);
        if let Some(next) = next {
            self.arrange(id, next.as_deref());
        }
        task
    }

    /// The active one a thread comes in front of that lands there: `Some(None)`: it is the last.
    /// `None`: it lands elsewhere, or where there are none.
    fn follower(&self, to: Landing) -> Option<Option<String>> {
        let Landing::Active(at) = to else { return None };
        let listed = self.listing().inbox;
        if let Some(next) = listed.get(at) {
            return Some(Some(next.id.clone()));
        }
        // More may be there than the list shows, which can be narrowed to a project.
        let last = &listed.last()?.id;
        Some(self.active_order().into_iter().skip_while(|row| row != last).nth(1))
    }

    /// All active threads but the pinned ones, as they are listed, with those that work.
    fn active_order(&self) -> Vec<String> {
        let (now, state) = (now_secs(), &self.store.state);
        let mut rows: Vec<&Thread> = self.threads_in_sight().into_iter().filter(|th| !state.is_pinned(&th.id) && self.place(th, now) == Place::Active).collect();
        rows.sort_by_key(|th| state.place_of(&th.id));
        rows.into_iter().map(|th| th.id.clone()).collect()
    }

    /// Gives an active thread a place, unless it stands there by itself.
    fn arrange(&mut self, id: &str, next: Option<&str>) {
        let rows = self.active_order();
        let stands = rows.iter().position(|row| row == id).is_some_and(|at| rows.get(at + 1).map(String::as_str) == next);
        if !stands && next != Some(id) {
            self.store.state.arrange(&rows, id, next);
            self.persist();
        }
    }

    /// What was put away or pinned loses its place: when it is back it leads, as a new one does.
    pub(crate) fn forget_places(&mut self) {
        if self.store.state.placed.is_empty() {
            return;
        }
        let rows = self.active_order();
        let placed = &mut self.store.state.placed;
        let many = placed.len();
        placed.retain(|id| rows.contains(id));
        if placed.len() < many {
            self.persist();
        }
    }

    fn lands_there(&mut self, id: String, to: Landing, verb: Verb) -> Task<Msg> {
        match (verb, to) {
            (Verb::Settle, _) => self.update_inner(Msg::Settle(id, true)),
            (Verb::Unsettle, _) => self.update_inner(Msg::Settle(id, false)),
            // All there is to it is its place.
            (Verb::Move, Landing::Active(_)) => Task::none(),
            (Verb::Pin | Verb::Move, to) => {
                let at = if let Landing::Pinned(at) = to { at } else { 0 };
                let next = self.listing().pinned.get(at).map(|th| th.id.clone());
                self.pin(&id, next.as_deref())
            }
            // It is wanted among the active ones, however old it is, and whether it was pinned
            // before its snooze or not.
            (Verb::Unpin | Verb::Wake, _) => {
                let (now, days) = (now_secs(), self.settings().auto_settle_days);
                if verb == Verb::Wake {
                    self.store.state.unpin(&id);
                }
                self.file(&id, (verb == Verb::Unpin).then_some(Deed::Unpinned), |th| settle::wake(th, now, days))
            }
        }
    }

    /// Pins a thread in front of another pinned one, or after the last. It is in sight from now
    /// on, wherever it was put away before.
    pub(crate) fn pin(&mut self, id: &str, next: Option<&str>) -> Task<Msg> {
        let away = self.thread(id).is_some_and(|th| self.place(th, now_secs()) != Place::Active);
        self.store.state.pin_before(id, next);
        self.file(id, None, |th| if away { th.revive() })
    }

    /// How the sidebar's lists show the thread that is dragged over them. A search has no parts
    /// that take one.
    pub(crate) fn flight(&self, t: Tokens) -> Option<Flight> {
        let thread = self.dragged.as_ref().filter(|_| self.search.trim().is_empty())?;
        let lands = self.lands().map(|(to, _)| to);
        Some(Flight { row: key_of(&("row", thread)), told: self.landing, lands, ink: t.primary, veil: Color { a: 0.62, ..t.sidebar } })
    }
}

/// What a drop does, on the thread that is dragged (`dropVerbBadge` in `Sidebar.tsx`).
pub fn badge<'a>(t: Tokens, verb: Verb) -> Option<El<'a>> {
    let (name, word) = match verb {
        Verb::Pin => ("pin", "Pin"),
        // The line shows where it goes.
        Verb::Move => return None,
        Verb::Unpin => ("pin-off", "Unpin"),
        Verb::Settle => ("circle-check", "Settle"),
        Verb::Unsettle => ("undo-2", "Un-settle"),
        Verb::Wake => ("alarm-clock-off", "Wake"),
    };
    let ink = t.primary_text;
    let line = row![icon(name, t.s(12.0), ink), text(word).size(t.s(11.0)).font(uifont::medium()).color(ink).wrapping(uifont::Wrapping::None)].spacing(4).align_y(Alignment::Center);
    Some(container(line).center_y(t.s(20.0)).padding([0, 6]).style(move |_| surface(fade(t.primary, 0.1), fade(t.primary, 0.4), 4.0)).into())
}

/// The name of a part, which stands over it while a thread is dragged.
pub fn label<'a>(t: Tokens, words: &'static str, hot: bool) -> El<'a> {
    let (ink, rule) = if hot { (t.primary_text, fade(t.primary, 0.5)) } else { (fade(t.sidebar_foreground, 0.8), fade(t.sidebar_foreground, 0.25)) };
    let line = row![
        text(words).size(t.s(12.0)).font(uifont::medium()).color(ink).wrapping(uifont::Wrapping::None),
        container(space().height(1)).width(Length::Fill).style(move |_| surface(rule, Color::TRANSPARENT, 0.0)),
    ];
    container(line.spacing(8).align_y(Alignment::Center)).center_y(t.s(24.0)).padding([0, 10]).into()
}

// --------------------------------------------------------------- The lists that take a thread

/// A thread that is dragged over a list.
#[derive(Clone, Copy)]
pub struct Flight {
    /// The key of its row.
    row: u64,
    /// Where the pointer is, as the app knows it, and where the thread would go: nowhere, if that
    /// changes nothing.
    told: Option<Landing>,
    pub lands: Option<Landing>,
    ink: Color,
    /// Lies over its row.
    veil: Color,
}

/// Where a thread goes that is let go of over the upper and over the lower half of a row.
/// `None`: that row takes none.
type Halves = Option<(Landing, Landing)>;

/// Rows that go by their keys, some of which take a thread that is dragged over them.
pub struct Zones<'a> {
    rows: Keyed<'a, Msg>,
    keys: Vec<u64>,
    over: Vec<Halves>,
    flight: Option<Flight>,
    /// A row's button is pulled over others.
    sweep: Option<Reach>,
}

pub fn zones<'a>(flight: Option<Flight>, sweep: Option<Reach>) -> Zones<'a> {
    let rows = keyed([]).spacing(1.0).padding(Padding { top: 0.0, right: 8.0, bottom: 8.0, left: 8.0 });
    Zones { rows, keys: vec![], over: vec![], flight, sweep }
}

/// The landing under a pointer at `y`, by where the rows begin and end: that of the nearest one.
fn under(rows: &[(f32, f32)], over: &[Halves], y: f32) -> Option<Landing> {
    let away = |(from, to): (f32, f32)| if y < from { from - y } else { (y - to).max(0.0) };
    let ((from, to), halves) = rows.iter().zip(over).min_by(|a, b| away(*a.0).total_cmp(&away(*b.0)))?;
    halves.map(|(upper, lower)| if y < (from + to) / 2.0 { upper } else { lower })
}

/// Where the line goes that shows the place among the pinned or the active ones: over the row with
/// this number, or under it (`true`).
fn gap(over: &[Halves], at: Landing) -> Option<(usize, bool)> {
    let before = over.iter().position(|halves| halves.is_some_and(|(upper, lower)| upper == at && lower != at));
    let after = || over.iter().rposition(|halves| halves.is_some_and(|(_, lower)| lower == at));
    before.map(|i| (i, false)).or_else(|| after().map(|i| (i, true)))
}

impl<'a> Zones<'a> {
    pub fn push(self, key: u64, row: impl Into<El<'a>>) -> Self {
        self.taking(key, None, row)
    }

    /// A row that takes a thread.
    pub fn taking(mut self, key: u64, halves: Halves, row: impl Into<El<'a>>) -> Self {
        let many = self.rows.len();
        self.rows = self.rows.push(key, row);
        // A row that takes no room is left out.
        if self.rows.len() > many {
            self.keys.push(key);
            self.over.push(halves);
        }
        self
    }

    fn spans(layout: Layout<'_>) -> Vec<(f32, f32)> {
        layout.children().map(|row| row.bounds()).map(|b| (b.y, b.y + b.height)).collect()
    }
}

impl Widget<Msg, iced::Theme, iced::Renderer> for Zones<'_> {
    fn tag(&self) -> tree::Tag {
        self.rows.tag()
    }
    fn state(&self) -> tree::State {
        self.rows.state()
    }
    fn children(&self) -> Vec<Tree> {
        self.rows.children()
    }
    fn diff(&self, tree: &mut Tree) {
        self.rows.diff(tree);
    }
    fn size(&self) -> Size<Length> {
        self.rows.size()
    }
    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        self.rows.layout(tree, renderer, limits)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, op: &mut dyn Operation) {
        self.rows.operate(tree, layout, renderer, op);
    }
    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, Msg>, viewport: &Rectangle) {
        // The layer over the window has the pointer, and the list can move under it.
        if let (Some(flight), Some(at)) = (self.flight, cursor.land().position())
            && matches!(event, Event::Mouse(mouse::Event::CursorMoved { .. }) | Event::Window(window::Event::RedrawRequested(_)))
        {
            let now = under(&Self::spans(layout), &self.over, at.y);
            if now != flight.told {
                shell.publish(Msg::Split(crate::split::SplitMsg::Over(now)));
            }
        }
        if let Some(sweep) = self.sweep
            && matches!(event, Event::Mouse(mouse::Event::CursorMoved { .. }) | Event::Window(window::Event::RedrawRequested(_)))
            && self.keys.contains(&sweep.from)
        {
            // Over or under what is in sight of the list it stays at the end of that. What is
            // between two rows belongs to the upper one.
            let y = (sweep.y + viewport.y - layout.bounds().y).min(viewport.y + viewport.height - 1.0).max(viewport.y);
            let now = layout.children().zip(&self.keys).take_while(|(row, _)| row.bounds().y <= y).last().map(|(_, key)| *key);
            if let Some(now) = now.filter(|now| *now != sweep.over) {
                shell.publish(Msg::Sweep(crate::sweep::SweepMsg::Over(now)));
            }
        }
        self.rows.update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &iced::Renderer) -> mouse::Interaction {
        self.rows.mouse_interaction(tree, layout, cursor, viewport, renderer)
    }
    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        self.rows.draw(tree, renderer, theme, style, layout, cursor, viewport);
        let Some(flight) = self.flight else { return };
        let row = |i: usize| layout.children().nth(i).map(|row| row.bounds());
        renderer.with_layer(*viewport, |renderer| {
            if let Some(b) = self.keys.iter().position(|key| *key == flight.row).and_then(row) {
                let bounds = Rectangle { y: b.y + 2.0, height: b.height - 4.0, ..b };
                renderer.fill_quad(Quad { bounds, border: Border { radius: 8.0.into(), ..Default::default() }, ..Default::default() }, flight.veil);
            }
            if let Some(at @ (Landing::Pinned(_) | Landing::Active(_))) = flight.lands
                && let Some((i, under)) = gap(&self.over, at)
                && let Some(b) = row(i)
            {
                let y = if under { b.y + b.height } else { b.y - 1.0 };
                let bounds = Rectangle { x: b.x + 2.0, y: y - 0.5, width: b.width - 4.0, height: 2.0 };
                renderer.fill_quad(Quad { bounds, border: Border { radius: 1.0.into(), ..Default::default() }, ..Default::default() }, flight.ink);
            }
        });
    }
    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, renderer: &iced::Renderer, viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, Msg, iced::Theme, iced::Renderer>> {
        self.rows.overlay(tree, layout, renderer, viewport, translation)
    }
}

impl<'a> From<Zones<'a>> for El<'a> {
    fn from(rows: Zones<'a>) -> Self {
        El::new(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::split::SplitMsg;
    use crate::undo::UndoMsg;
    use iced::Point;
    use polaris_core::model::{Message, ProviderKind};

    #[test]
    fn each_part_does_its_own_to_a_thread() {
        use Landing::*;
        let all = |place, pinned| [Pinned(0), Pinned(1), Pinned(2), Active(0), Settled].map(|to| verb(place, pinned, None, false, to));
        assert_eq!(all(Place::Active, None), [Some(Verb::Pin), Some(Verb::Pin), Some(Verb::Pin), None, Some(Verb::Settle)]);
        assert_eq!(all(Place::Active, Some(0)), [None, None, Some(Verb::Move), Some(Verb::Unpin), Some(Verb::Settle)]);
        assert_eq!(all(Place::Active, Some(1)), [Some(Verb::Move), None, None, Some(Verb::Unpin), Some(Verb::Settle)]);
        assert_eq!(all(Place::Snoozed, None), [Some(Verb::Pin), Some(Verb::Pin), Some(Verb::Pin), Some(Verb::Wake), Some(Verb::Settle)]);
        assert_eq!(all(Place::Settled, None), [Some(Verb::Pin), Some(Verb::Pin), Some(Verb::Pin), Some(Verb::Unsettle), None]);
        assert_eq!(verb(Place::Active, None, Some(0), true, Settled), None, "its agent works");
        // The second of the active ones, which can also be moved while it is pinned or works.
        let moves = |pinned, listed| [0, 1, 2, 3].map(|at| verb(Place::Active, pinned, listed, true, Active(at)));
        assert_eq!(moves(None, Some(1)), [Some(Verb::Move), None, None, Some(Verb::Move)]);
        assert_eq!((moves(Some(0), None), moves(None, None)), ([Some(Verb::Unpin); 4], [None; 4]));
    }

    #[test]
    fn the_nearest_row_takes_it() {
        use Landing::*;
        // The name of the pinned ones, two of them, that of the active ones, one of those, and one
        // that takes none.
        let over = [Some((Pinned(0), Pinned(0))), Some((Pinned(0), Pinned(1))), Some((Pinned(1), Pinned(2))), Some((Active(0), Active(0))), Some((Active(0), Active(1))), None];
        let rows = [(0.0, 24.0), (25.0, 107.0), (108.0, 190.0), (191.0, 215.0), (216.0, 298.0), (299.0, 331.0)];
        let at = |y| under(&rows, &over, y);
        assert_eq!([-50.0, 10.0, 30.0, 100.0].map(at), [Some(Pinned(0)), Some(Pinned(0)), Some(Pinned(0)), Some(Pinned(1))]);
        assert_eq!([107.4, 107.6, 189.0, 200.0, 250.0, 280.0, 310.0, 900.0].map(at), [Some(Pinned(1)), Some(Pinned(1)), Some(Pinned(2)), Some(Active(0)), Some(Active(0)), Some(Active(1)), None, None]);
        assert_eq!(under(&[], &[], 10.0), None);
        // The line: over the one it comes in front of, under the last one, and under the name where
        // nothing is pinned.
        assert_eq!([0, 1, 2, 3].map(|at| gap(&over, Pinned(at))), [Some((1, false)), Some((2, false)), Some((2, true)), None]);
        assert_eq!([0, 1, 2].map(|at| gap(&over, Active(at))), [Some((4, false)), Some((4, true)), None]);
        assert_eq!((gap(&[over[0], over[3]], Pinned(0)), gap(&[over[0], over[3]], Active(0))), (Some((0, true)), Some((1, true))));
    }

    #[test]
    fn threads_are_dropped_on_parts_of_the_sidebar() {
        crate::alone::run("landing::tests::in_the_app");
    }

    #[ignore = "threads_are_dropped_on_parts_of_the_sidebar runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("harbor");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        let app = &mut app;
        (app.window, app.store.state.settings.auto_settle_days, app.show_settled) = (Size::new(1366.0, 768.0), 3, true);
        let project = app.store.add_project(&work).unwrap();
        let now = now_secs();
        // The last one is old enough to be settled.
        let ids = [("a", 10), ("b", 20), ("c", 30), ("old", 9 * 86_400)].map(|(title, ago)| {
            let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
            let th = app.store.thread_mut(&id).unwrap();
            (th.title, th.updated_at) = (title.into(), now - ago);
            th.messages.push(Message::User { text: "Hello.".into(), attachments: vec![], at: None, steer: false });
            id
        });
        let [a, b, c, old] = ids.each_ref().map(String::as_str);
        fn tell(app: &mut App, msg: Msg) {
            drop(app.update(msg));
        }
        let seen = |app: &App| {
            let all = app.listing();
            [all.pinned, all.inbox, all.snoozed, all.settled].map(|list| list.iter().map(|th| th.title.as_str()).collect::<Vec<_>>().join(" ")).join("|")
        };
        // The thread's row is dragged by its middle, with a mouse, to the height `to` tells once the
        // names of the parts are there. What it says there, and how it is listed after that.
        let mut hand = crate::alone::Hand::new().await;
        hand.look(app);
        let mut drag = |app: &mut App, id: &str, to: &dyn Fn(&App, &mut crate::alone::Hand) -> f32| {
            let from = middle(app, &mut hand, id);
            tell(app, Msg::CursorMoved(from));
            hand.press(app, from);
            hand.moves(app, Point::new(from.x, from.y + 6.0));
            assert_eq!(app.dragged.as_deref(), Some(id));
            assert_eq!(app.lands(), None, "where it was picked up nothing happens");
            let there = Point::new(from.x, to(app, &mut hand));
            hand.moves(app, there);
            let says = app.lands().map(|(_, verb)| verb);
            hand.release(app, there);
            tell(app, Msg::Panel(crate::panel::PanelMsg::Drag(false)));
            (says, seen(app))
        };
        let on = |id: &str, part: f32| {
            let id = id.to_owned();
            move |app: &App, hand: &mut crate::alone::Hand| {
                let row = row_of(app, hand, &id);
                row.y + row.height * part
            }
        };
        let is = |verb: Verb, listed: &str| (Some(verb), listed.to_owned());

        assert_eq!(seen(app), "|a b c||old");
        let name = |app: &App, hand: &mut crate::alone::Hand| row_of(app, hand, a).y - 37.0;
        assert_eq!(drag(app, c, &name), is(Verb::Pin, "c|a b||old"), "on the name of the pinned ones");
        assert_eq!(drag(app, a, &on(c, 0.2)), is(Verb::Pin, "a c|b||old"));
        assert_eq!(drag(app, a, &on(c, 0.8)), is(Verb::Move, "c a|b||old"));
        assert_eq!(drag(app, a, &on(c, 0.9)), (None, "c a|b||old".into()), "after the first is where it is");
        assert_eq!(drag(app, old, &on(a, 0.1)), is(Verb::Pin, "c old a|b||"));
        // Among the active ones it stays, however old it is.
        assert_eq!(drag(app, old, &on(b, 0.5)), is(Verb::Unpin, "c a|b old||"));
        tell(app, Msg::Undo(UndoMsg::Back));
        assert_eq!(seen(app), "c old a|b||");
        assert_eq!(drag(app, c, &|_, _| 700.0), is(Verb::Settle, "old a|b||c"), "the last part is at the foot");
        assert_eq!(drag(app, c, &on(b, 0.5)), is(Verb::Unsettle, "old a|b c||"));
        // One that sleeps wakes, and has no pin then.
        tell(app, Msg::Snooze(old.to_owned(), now + 3600));
        tell(app, Msg::ToggleSnoozed);
        assert_eq!(drag(app, old, &on(b, 0.5)), is(Verb::Wake, "a|b old c||"));
        // Whatever happens in them, those that were arranged stay so. What has no place comes first.
        app.store.thread_mut(c).unwrap().updated_at = now + 5;
        assert_eq!(seen(app), "a|b old c||");
        assert_eq!(drag(app, c, &on(old, 0.2)), is(Verb::Move, "a|b c old||"));
        assert_eq!(drag(app, b, &on(old, 0.9)), is(Verb::Move, "a|c old b||"));
        assert_eq!(drag(app, a, &on(old, 0.9)), is(Verb::Unpin, "|c old a b||"));
        // One that was away is back at the top.
        tell(app, Msg::Settle(old.to_owned(), true));
        tell(app, Msg::Tick);
        tell(app, Msg::Settle(old.to_owned(), false));
        assert_eq!(seen(app), "|old c a b||");
        assert_eq!(drag(app, a, &on(old, 0.2)), is(Verb::Move, "|a old c b||"));
        tell(app, Msg::ThreadMenu(crate::thread_menu::MenuMsg::ByTime));
        assert!(app.store.state.placed.is_empty() && seen(app).starts_with("|c "), "{}", seen(app));
        tell(app, Msg::ThreadMenu(crate::thread_menu::MenuMsg::Pin(a.to_owned(), true)));
        let last = seen(app);

        // Beside the sidebar it is not for a part of it, and Escape lets go of it.
        app.active_thread = None;
        tell(app, Msg::Split(SplitMsg::Drag(b.to_owned())));
        tell(app, Msg::Split(SplitMsg::Over(Some(Landing::Pinned(0)))));
        tell(app, Msg::CursorMoved(Point::new(800.0, 300.0)));
        assert_eq!(app.lands(), None);
        tell(app, Msg::CursorMoved(Point::new(120.0, 300.0)));
        assert_eq!(app.lands(), Some((Landing::Pinned(0), Verb::Pin)));
        tell(app, Msg::Escape);
        tell(app, Msg::Panel(crate::panel::PanelMsg::Drag(false)));
        assert_eq!((seen(app), app.dragged.is_none()), (last, true));
    }

    /// Where a thread's row is.
    fn row_of(app: &App, hand: &mut crate::alone::Hand, id: &str) -> Rectangle {
        hand.find(app, &[crate::sidebar::row_name(id)]).unwrap()
    }

    fn middle(app: &App, hand: &mut crate::alone::Hand, id: &str) -> Point {
        row_of(app, hand, id).center()
    }
}
