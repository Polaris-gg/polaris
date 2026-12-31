//! A row's action pulled over others: who holds "Settle" down at a row and goes on over the next
//! ones settles them all with one move, and in the same way wakes and un-settles
//! (`startActionSweep` in `Sidebar.tsx`). It stays in the part of the list that it began in, so
//! that going too far changes nothing elsewhere.

use crate::app::{App, Msg};
use crate::landing::Verb;
use crate::view::key_of;
use iced::Task;
use polaris_core::model::Thread;
use std::cmp::Ordering;

#[derive(Clone, Debug)]
pub enum SweepMsg {
    /// The button at a thread's row was pulled away from.
    Begin(String, Verb),
    /// The pointer is as high as this row, by its key.
    Over(u64),
}

pub struct Sweep {
    verb: Verb,
    from: String,
    /// The row the pointer is at, and the last one of a thread.
    over: u64,
    to: u64,
    /// The threads from the first to that one.
    rows: Vec<String>,
}

/// What the list has to know to tell which row it is at ([`crate::landing::Zones`]).
#[derive(Clone, Copy)]
pub struct Reach {
    /// The rows that it began at and was at last, by their keys.
    pub from: u64,
    pub over: u64,
    /// How high the pointer is in the window.
    pub y: f32,
}

fn row(thread: &str) -> u64 {
    key_of(&("row", thread))
}

impl App {
    pub(crate) fn sweep_update(&mut self, msg: SweepMsg) {
        match msg {
            SweepMsg::Begin(from, verb) => {
                // The row that the button is on was pressed with it: it stays where it is.
                (self.dragged, self.landing) = (None, None);
                let at = row(&from);
                self.sweep = Some(Sweep { verb, rows: vec![from.clone()], from, over: at, to: at });
            }
            SweepMsg::Over(over) => {
                let Some(mut sweep) = self.sweep.take() else { return };
                sweep.over = over;
                if let Some(rows) = self.swept(&sweep.from, over, sweep.verb) {
                    (sweep.to, sweep.rows) = (over, rows);
                }
                self.sweep = Some(sweep);
            }
        }
    }

    /// The threads from this one to that row, as far as they are in the same part of the list.
    /// Nothing if that is no thread's row.
    fn swept(&self, from: &str, to: u64, verb: Verb) -> Option<Vec<String>> {
        let all = self.listing();
        let parts = [all.pinned, all.inbox, all.working, all.snoozed, all.settled];
        let find = |part: &Vec<&Thread>, key: u64| part.iter().position(|th| row(&th.id) == key);
        let here = parts.iter().position(|part| find(part, row(from)).is_some())?;
        let there = parts.iter().position(|part| find(part, to).is_some())?;
        let part = &parts[here];
        let to = match there.cmp(&here) {
            Ordering::Less => 0,
            Ordering::Equal => find(part, to)?,
            Ordering::Greater => part.len() - 1,
        };
        let from = find(part, row(from))?;
        // What works has no such button either.
        let takes = |th: &&&Thread| verb != Verb::Settle || !self.busy(th);
        Some(part[from.min(to)..=from.max(to)].iter().filter(takes).map(|th| th.id.clone()).collect())
    }

    /// The button is let go of.
    pub(crate) fn sweep_end(&mut self) -> Task<Msg> {
        let Some(Sweep { verb, from, to, .. }) = self.sweep.take() else { return Task::none() };
        // Some may have begun to work meanwhile, or be elsewhere.
        let ids = self.swept(&from, to, verb).unwrap_or_default();
        self.all_at_once(ids, |app, id| app.update_inner(if verb == Verb::Wake { Msg::Wake(id) } else { Msg::Settle(id, verb == Verb::Settle) }))
    }

    /// What is about to be done to this thread, if it is swept over.
    pub(crate) fn sweeps(&self, id: &str) -> Option<Verb> {
        self.sweep.as_ref().filter(|sweep| sweep.rows.iter().any(|row| row == id)).map(|sweep| sweep.verb)
    }

    pub(crate) fn sweep_reach(&self) -> Option<Reach> {
        self.sweep.as_ref().map(|sweep| Reach { from: row(&sweep.from), over: sweep.over, y: self.cursor.y })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::undo::UndoMsg;
    use iced::{Point, Size};
    use polaris_core::model::{Message, ProviderKind, now_secs};

    #[test]
    fn several_rows_are_settled_with_one_move() {
        crate::alone::run("sweep::tests::in_the_app");
    }

    #[ignore = "several_rows_are_settled_with_one_move runs it, as a process of its own"]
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
        let ids = [("a", 10), ("b", 20), ("c", 30), ("d", 40), ("old", 9 * 86_400)].map(|(title, ago)| {
            let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
            let th = app.store.thread_mut(&id).unwrap();
            (th.title, th.updated_at) = (title.into(), now - ago);
            th.messages.push(Message::User { text: "Hello.".into(), attachments: vec![], at: None, steer: false });
            id
        });
        let [a, b, c, _, old] = ids.each_ref().map(String::as_str);
        let seen = |app: &App| {
            let all = app.listing();
            [all.inbox, all.settled].map(|list| list.iter().map(|th| th.title.as_str()).collect::<Vec<_>>().join(" ")).join("|")
        };
        let mut hand = crate::alone::Hand::new().await;
        hand.look(app);
        let middle = |app: &App, hand: &mut crate::alone::Hand, id: &str| hand.find(app, &[crate::sidebar::row_name(id)]).unwrap();
        // The button of a row that the pointer is on: at its right end, in its first line.
        let pull = |app: &mut App, hand: &mut crate::alone::Hand, id: &str, over: &[&str]| {
            let at = middle(app, hand, id);
            let from = Point::new(at.x + at.width - 26.0, if at.height > 40.0 { at.y + 20.0 } else { at.center_y() });
            hand.moves(app, from);
            hand.press(app, from);
            hand.moves(app, Point::new(from.x, from.y + 8.0));
            assert!(app.sweep.is_some() && app.dragged.is_none(), "the row itself stays: {id}");
            for id in over {
                let y = middle(app, hand, id).center_y();
                hand.moves(app, Point::new(from.x, y));
            }
            app.thread_rows().iter().filter(|th| app.sweeps(&th.id).is_some()).map(|th| th.title.clone()).collect::<Vec<_>>().join(" ")
        };
        let end = |app: &mut App| drop(app.update(Msg::Panel(crate::panel::PanelMsg::Drag(false))));

        assert_eq!(seen(app), "a b c d|old");
        // Down to the third, and back up to the second.
        assert_eq!(pull(app, &mut hand, a, &[c, b]), "a b");
        end(app);
        assert_eq!((seen(app).as_str(), app.sweep.is_none()), ("c d|a b old", true));
        // One step back for both.
        drop(app.update(Msg::Undo(UndoMsg::Back)));
        assert_eq!(seen(app), "a b c d|old");
        // Beyond its part it takes the rest of that, and nothing there. Escape leaves everything.
        assert_eq!(pull(app, &mut hand, b, &[old]), "b c d");
        hand.keys(app, "escape");
        end(app);
        assert_eq!((seen(app).as_str(), app.sweep.is_none()), ("a b c d|old", true));
        // One that began to work before the button was let go of is left alone.
        assert_eq!(pull(app, &mut hand, a, &[c]), "a b c");
        app.running.insert(b.to_owned(), Task::<()>::none().abortable().1);
        end(app);
        app.running.clear();
        assert_eq!(seen(app), "b d|a c old");
        // The way back is swept, too.
        assert_eq!(pull(app, &mut hand, a, &[old]), "a c old");
        end(app);
        assert_eq!(seen(app), "a b c d old|");
    }
}
