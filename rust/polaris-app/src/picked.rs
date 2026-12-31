//! Several threads of the sidebar at once. A click with Ctrl picks one, or lets go of it, and one
//! with Shift picks all up to it (`threadSelectionStore.ts` in the Electron app). A right click on
//! one of them opens a menu that is for all.

use crate::app::*;
use crate::icons::icon;
use crate::naming::NameMsg;
use crate::theme::Tokens;
use crate::thread_menu::{MenuMsg, MenuPage, ThreadMenu};
use crate::ui;
use crate::view::*;
use iced::Task;
use polaris_core::model::Thread;
use std::collections::HashSet;

#[derive(Default)]
pub struct Picked {
    ids: HashSet<String>,
    /// Where the ones that Shift picks begin.
    from: Option<String>,
}

impl Picked {
    pub fn has(&self, id: &str) -> bool {
        self.ids.contains(id)
    }

    pub fn any(&self) -> bool {
        !self.ids.is_empty()
    }

    /// None is picked any more. The next ones begin at `from`.
    pub fn clear(&mut self, from: Option<&str>) {
        self.ids.clear();
        self.from = from.map(str::to_owned);
    }

    /// A click with Ctrl.
    fn one(&mut self, id: &str) {
        if !self.ids.remove(id) {
            self.ids.insert(id.to_owned());
            self.from = Some(id.to_owned());
        }
    }

    /// One with Shift. `rows`: all there are, in their order.
    fn up_to(&mut self, id: &str, rows: &[&str]) {
        let at = |id: &str| rows.iter().position(|row| *row == id);
        match self.from.as_deref().and_then(at).zip(at(id)) {
            Some((a, b)) => self.ids.extend(rows[a.min(b)..=a.max(b)].iter().map(|id| (*id).to_owned())),
            None => {
                self.ids.insert(id.to_owned());
                self.from = Some(id.to_owned());
            }
        }
    }
}

/// What the menu does to each of them.
#[derive(Clone, Copy, Debug)]
pub enum All {
    Unpin,
    Settle,
    Snooze(u64),
    Titles,
    Unread,
    Delete,
}

impl App {
    /// The threads whose rows are in the sidebar, in their order.
    pub(crate) fn thread_rows(&self) -> Vec<&Thread> {
        let all = self.listing();
        let open = |open: bool| open || !self.search.trim().is_empty();
        let shelves = [(!self.hide_working, all.working), (self.show_snoozed, all.snoozed), (self.show_settled, all.settled)];
        let shelves = shelves.into_iter().filter(|(shown, _)| open(*shown)).flat_map(|(_, list)| list);
        all.pinned.into_iter().chain(all.inbox).chain(shelves).collect()
    }

    /// The picked ones among them.
    fn picked_rows(&self) -> Vec<String> {
        self.thread_rows().iter().filter(|th| self.chosen.has(&th.id)).map(|th| th.id.clone()).collect()
    }

    /// A click on a thread's row. `false`: it was a plain one, for the thread itself.
    pub(crate) fn pick(&mut self, id: &str) -> bool {
        if crate::keys::command_held() {
            self.chosen.one(id);
        } else if crate::keys::shift_held() {
            let rows: Vec<String> = self.thread_rows().iter().map(|th| th.id.clone()).collect();
            self.chosen.up_to(id, &rows.iter().map(String::as_str).collect::<Vec<_>>());
        } else {
            self.chosen.clear(Some(id));
            return false;
        }
        true
    }

    /// The menu for a right click on this thread's row: for all that are picked, if it is one of
    /// them.
    pub(crate) fn row_menu(&mut self, id: String, page: MenuPage) -> ThreadMenu {
        let mut menu = ThreadMenu::new(id, self.cursor, page);
        if page == MenuPage::Main && self.chosen.has(&menu.thread_id) {
            menu.many = self.picked_rows();
        } else {
            self.chosen.clear(self.chosen.from.clone().as_deref());
        }
        menu
    }

    /// Does it to all that the open menu is for.
    pub(crate) fn do_to_all(&mut self, what: All) -> Task<Msg> {
        let Some(menu) = self.thread_menu.take() else { return Task::none() };
        self.chosen.clear(None);
        let ids = menu.many.into_iter().filter(|id| self.thread(id).is_some() && self.applies(id, what)).collect();
        self.all_at_once(ids, |app, id| match what {
            All::Unpin => app.unpin(&id),
            All::Settle => app.update_inner(Msg::Settle(id, true)),
            All::Snooze(until) => app.update_inner(Msg::Snooze(id, until)),
            All::Titles => app.name_update(NameMsg::Ask(id)),
            All::Unread => app.menu_update(MenuMsg::Unread(id)),
            All::Delete => app.delete_thread(&id),
        })
    }

    /// Does something to several threads, and saves it once.
    pub(crate) fn all_at_once(&mut self, mut ids: Vec<String>, does: impl Fn(&mut Self, String) -> Task<Msg>) -> Task<Msg> {
        // What is on screen comes last: the one that takes its place is none of these.
        ids.sort_by_key(|id| self.in_sight(id));
        self.store.hold();
        let all: Vec<Task<Msg>> = ids.into_iter().map(|id| does(self, id)).collect();
        let saved = self.store.release();
        self.report(saved);
        Task::batch(all)
    }

    /// Whether it changes anything for a thread.
    fn applies(&self, id: &str, what: All) -> bool {
        let crew = self.store.state.crew(id);
        match what {
            All::Unpin => self.store.state.is_pinned(id),
            All::Titles => !self.names.wanted(id) && self.thread(id).is_some_and(|th| !th.messages.is_empty()),
            // One on screen is read, whatever is said of it.
            All::Unread => !self.in_sight(id) && !crew.iter().any(|a| a.unread),
            // What waits for the user is not put off.
            All::Snooze(_) => !crew.iter().any(|a| self.waits_for(&a.id).is_some()),
            All::Settle | All::Delete => true,
        }
    }

    /// The rows of that menu (`handleMultiSelectContextMenu` in `Sidebar.tsx`), each with how many
    /// threads it is for.
    pub(crate) fn rows_for_all<'a>(&'a self, t: Tokens, menu: &ThreadMenu) -> Vec<El<'a>> {
        let many = |what: All| menu.many.iter().filter(|id| self.applies(id, what)).count();
        let row = |name: &'static str, words: &str, what: All| {
            let n = many(what);
            ui::item(format!("{words} ({n})")).icon(name).on((n > 0).then_some(on(MenuMsg::All(what))))
        };
        let mut rows: Vec<El<'a>> = vec![];
        if many(All::Unpin) > 0 {
            rows.push(row("pin-off", "Unpin", All::Unpin).el(t));
        }
        rows.push(row("check", "Settle", All::Settle).el(t));
        // Not for some of them only.
        if many(All::Snooze(0)) == menu.many.len() {
            let more = icon("chevron-right", t.s(12.0), t.muted_foreground);
            rows.push(ui::item(format!("Snooze ({})", menu.many.len())).icon("alarm-clock").on(on(MenuMsg::Page(MenuPage::Snooze))).trail(more).el(t));
        }
        rows.push(row("refresh-cw", "Regenerate titles", All::Titles).el(t));
        rows.push(row("mail-open", "Mark unread", All::Unread).el(t));
        rows.push(ui::menu_rule(t));
        let delete = row("trash", "Delete", All::Delete).danger();
        rows.push(if self.settings().confirm_delete_thread { delete.on(on(MenuMsg::Page(MenuPage::Delete))) } else { delete }.el(t));
        rows
    }
}

fn on(msg: MenuMsg) -> Msg {
    Msg::ThreadMenu(msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::undo::UndoMsg;
    use iced::keyboard::Modifiers;
    use polaris_core::model::{Message, ProviderKind, now_secs};

    #[test]
    fn ctrl_picks_one_and_shift_up_to_one() {
        let rows = ["a", "b", "c", "d", "e"];
        let is = |p: &Picked| rows.iter().copied().filter(|id| p.has(id)).collect::<String>();
        let mut p = Picked::default();
        ["b", "d"].iter().for_each(|id| p.one(id));
        assert_eq!(is(&p), "bd");
        p.one("b");
        assert_eq!(is(&p), "d", "let go of again");
        // From the one that was picked last, up or down.
        p.up_to("b", &rows);
        assert_eq!(is(&p), "bcd");
        p.up_to("e", &rows);
        assert_eq!(is(&p), "bcde");
        // From the one that was opened last.
        p.clear(Some("c"));
        assert!(!p.any());
        p.up_to("a", &rows);
        assert_eq!(is(&p), "abc");
        // From one whose row is gone there is no way.
        p.clear(Some("x"));
        p.up_to("c", &rows);
        p.up_to("d", &rows);
        assert_eq!(is(&p), "cd");
    }

    #[test]
    fn a_menu_is_for_several_threads() {
        crate::alone::run("picked::tests::in_the_app");
    }

    #[ignore = "a_menu_is_for_several_threads runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("harbor");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        let app = &mut app;
        app.store.state.settings.auto_settle_days = 0;
        let project = app.store.add_project(&work).unwrap();
        let now = now_secs();
        let ids = [("a", 10), ("b", 20), ("c", 30), ("d", 40)].map(|(title, ago)| {
            let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
            let th = app.store.thread_mut(&id).unwrap();
            (th.title, th.updated_at) = (title.into(), now - ago);
            th.messages.push(Message::User { text: "Hello.".into(), attachments: vec![], at: None, steer: false });
            id
        });
        let [a, b, c, d] = ids.each_ref().map(String::as_str);
        fn tell(app: &mut App, msg: Msg) {
            drop(app.update(msg));
        }
        let menu = |app: &mut App, msg: MenuMsg| tell(app, Msg::ThreadMenu(msg));
        let click = |app: &mut App, id: &str, held: Modifiers| {
            crate::keys::hold(held);
            // Not so soon after the last one that it is its second click.
            app.cursor.y += 50.0;
            tell(app, Msg::Name(NameMsg::Row(id.to_owned())));
            crate::keys::hold(Modifiers::empty());
        };
        let titles = |app: &App, list: &[String]| list.iter().map(|id| app.thread(id).unwrap().title.as_str()).collect::<String>();
        let picked = |app: &App| titles(app, &app.picked_rows());
        let here = |app: &App| app.active_lead().map(|id| app.thread(id).unwrap().title.clone()).unwrap_or_default();
        let seen = |app: &App| {
            let all = app.listing();
            [all.pinned, all.inbox, all.snoozed, all.settled].map(|list| list.iter().map(|th| th.title.as_str()).collect::<String>()).join("|")
        };
        let (none, shift, ctrl) = (Modifiers::empty(), Modifiers::SHIFT, Modifiers::COMMAND);

        // A plain click opens one, the others leave it on screen.
        click(app, a, none);
        click(app, c, shift);
        assert_eq!((here(app), picked(app)), ("a".into(), "abc".into()));
        click(app, b, ctrl);
        assert_eq!(picked(app), "ac");
        menu(app, MenuMsg::Open(c.to_owned(), MenuPage::Main));
        assert_eq!(titles(app, &app.thread_menu.as_ref().unwrap().many), "ac");
        // The one on screen makes room for the next that is none of them.
        menu(app, MenuMsg::All(All::Settle));
        assert_eq!((seen(app), here(app), app.chosen.any(), app.thread_menu.is_none()), ("|bd||ac".into(), "b".into(), false, true));
        // All of it was saved, and is taken back at once.
        let saved = |id: &str| polaris_core::store::Store::open_default().unwrap().state.threads.iter().find(|th| th.id == id).and_then(|th| th.settled);
        assert_eq!([a, b, c].map(saved), [Some(true), None, Some(true)]);
        tell(app, Msg::Undo(UndoMsg::Back));
        assert_eq!((seen(app), here(app)), ("|abcd||".into(), "a".into()));

        // Until a time that is typed.
        click(app, b, ctrl);
        click(app, c, ctrl);
        menu(app, MenuMsg::Open(b.to_owned(), MenuPage::Main));
        menu(app, MenuMsg::Page(MenuPage::Snooze));
        menu(app, MenuMsg::Until("2h".into()));
        menu(app, MenuMsg::Snooze);
        assert_eq!((seen(app), here(app)), ("|ad|bc|".into(), "a".into()));
        // Those on a folded shelf are in no menu.
        click(app, b, ctrl);
        click(app, d, ctrl);
        assert_eq!(picked(app), "d");
        tell(app, Msg::ToggleSnoozed);
        assert_eq!(picked(app), "db");

        // The menu of another one is for that one alone, and Escape lets go of all.
        menu(app, MenuMsg::Open(a.to_owned(), MenuPage::Main));
        assert!(app.thread_menu.as_ref().unwrap().many.is_empty() && !app.chosen.any());
        tell(app, Msg::Escape);
        click(app, d, ctrl);
        tell(app, Msg::Escape);
        assert!(!app.chosen.any());

        // Each row of the menu counts those it is for.
        menu(app, MenuMsg::Pin(d.to_owned(), true));
        [a, b, d].iter().for_each(|id| click(app, id, ctrl));
        menu(app, MenuMsg::Open(d.to_owned(), MenuPage::Main));
        let many = app.thread_menu.as_ref().unwrap().many.clone();
        let count = |app: &App, what: All| many.iter().filter(|id| app.applies(id, what)).count();
        assert_eq!([All::Unpin, All::Settle, All::Unread].map(|what| count(app, what)), [1, 3, 2], "one is on screen");
        menu(app, MenuMsg::All(All::Unread));
        assert_eq!(ids.each_ref().map(|id| app.thread(id).unwrap().unread), [false, true, false, true]);
        [a, d].iter().for_each(|id| click(app, id, ctrl));
        menu(app, MenuMsg::Open(d.to_owned(), MenuPage::Main));
        menu(app, MenuMsg::All(All::Unpin));
        assert_eq!(seen(app), "|ad|bc|");

        [a, b].iter().for_each(|id| click(app, id, ctrl));
        menu(app, MenuMsg::Open(a.to_owned(), MenuPage::Main));
        menu(app, MenuMsg::All(All::Delete));
        assert_eq!((seen(app), here(app)), ("|d|c|".into(), "d".into()));
        assert_eq!(polaris_core::store::Store::open_default().unwrap().state.threads.len(), 2);
    }
}
