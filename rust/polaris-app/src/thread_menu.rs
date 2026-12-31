//! The menu of a thread: a right click on its row in the sidebar, or a click on its title over the
//! chat (`threadActionMenu.logic.ts` in the Electron app). What it cannot show at once stands on
//! pages of its own.

use crate::app::*;
use crate::checkpoints::CheckpointMsg;
use crate::fields;
use crate::icons::icon;
use crate::naming::{NameMsg, twice};
use crate::picked::All;
use crate::split::SplitMsg;
use crate::theme::Tokens;
use crate::own_icons::{IconMsg, Of};
use crate::ui::{self, Item};
use crate::uifont::{self, text};
use crate::undo::Deed;
use crate::view::*;
use iced::widget::{column, container, operation, row, space};
use iced::{Alignment, Length, Point, Size, Task};
use polaris_core::model::{Thread, now_secs};
use polaris_core::settle::{self, Place};
use std::time::Instant;

const WIDTH: f32 = 248.0;
/// The field for a time that is typed.
const UNTIL: &str = "snooze-until";

#[derive(Clone, Debug)]
pub struct ThreadMenu {
    pub thread_id: String,
    pub at: Point,
    pub page: MenuPage,
    /// It is for all of these, which were picked (`picked.rs`).
    pub many: Vec<String>,
    /// What is typed for the end of a snooze.
    until: String,
    /// A click on the title over the chat opened it, then and there.
    title: Option<(Instant, Point)>,
}

impl ThreadMenu {
    fn snooze(&self, until: u64) -> Msg {
        if self.many.is_empty() { Msg::Snooze(self.thread_id.clone(), until) } else { on(MenuMsg::All(All::Snooze(until))) }
    }

    pub fn new(thread_id: String, at: Point, page: MenuPage) -> Self {
        Self { thread_id, at, page, many: vec![], until: String::new(), title: None }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuPage {
    #[default]
    Main,
    /// Until when the thread is out of the way.
    Snooze,
    /// What of it goes to the clipboard.
    Copy,
    /// The files as they are, or as they were.
    Checkpoint,
    /// "Replace files and index?"
    Restore,
    /// "Delete it?"
    Delete,
    /// "Unpin it?" and "Archive it?", for those who want to be asked.
    Unpin,
    Archive,
}

#[derive(Clone, Debug)]
pub enum MenuMsg {
    /// The menu of a thread's row, at the pointer.
    Open(String, MenuPage),
    /// That of the title over the chat.
    OverChat(String),
    Close,
    Page(MenuPage),
    Until(String),
    /// Enter in that field.
    Snooze,
    Unread(String),
    /// The thread settles by itself, or it does not.
    Settles(String, bool),
    Archive(String, bool),
    /// Keeps the thread on top of the sidebar, or no longer.
    Pin(String, bool),
    /// No thread has a place of its own any more.
    ByTime,
    /// Throws away what waits in its composer.
    Discard(String),
    /// Another thread where this one works: in its worktree, or on the project's branch.
    NewLike(String),
    /// For each thread the menu is for.
    All(All),
    /// None is picked any more.
    Unpick,
}

impl App {
    pub(crate) fn menu_update(&mut self, msg: MenuMsg) -> Task<Msg> {
        match msg {
            MenuMsg::Open(id, page) => {
                let menu = self.row_menu(id, page);
                return self.open_thread_menu(menu);
            }
            MenuMsg::All(what) => return self.do_to_all(what),
            MenuMsg::Unpick => self.chosen.clear(None),
            // Under the title, so that a second click there falls beside it. That one closes the
            // menu, or comes before the menu is drawn.
            MenuMsg::OverChat(_) | MenuMsg::Close if self.thread_menu.as_ref().and_then(|menu| menu.title).is_some_and(|(at, from)| twice(at, from, self.cursor)) => {
                let Some(menu) = self.thread_menu.take() else { return Task::none() };
                return self.name_update(NameMsg::Begin { thread: menu.thread_id, over_chat: true });
            }
            MenuMsg::OverChat(id) => {
                let under = self.pill_at.get(&PopupKind::Thread).map_or(self.cursor, |title| Point::new(title.x, title.y + title.height + 4.0));
                return self.open_thread_menu(ThreadMenu { title: Some((Instant::now(), self.cursor)), ..ThreadMenu::new(id, under, MenuPage::Main) });
            }
            MenuMsg::Close => self.thread_menu = None,
            MenuMsg::Page(page) => {
                if let Some(menu) = &mut self.thread_menu {
                    menu.page = page;
                }
                return to_field(page);
            }
            MenuMsg::Until(words) => {
                if let Some(menu) = &mut self.thread_menu {
                    menu.until = words;
                }
            }
            MenuMsg::Snooze => {
                let Some(menu) = &self.thread_menu else { return Task::none() };
                if let Some(until) = settle::until(&menu.until, now_secs(), self.utc_offset) {
                    return self.update_inner(menu.snooze(until));
                }
            }
            MenuMsg::Unread(id) => {
                self.thread_menu = None;
                if let Some(th) = self.store.thread_mut(&id) {
                    th.unread = true;
                    self.persist();
                }
            }
            MenuMsg::Settles(id, on) => {
                self.thread_menu = None;
                if let Some(th) = self.store.thread_mut(&id) {
                    th.stays = !on;
                    self.persist();
                }
            }
            MenuMsg::Archive(id, true) if self.settings().confirm_archive && self.asks_first(&id, MenuPage::Archive) => {}
            MenuMsg::Pin(id, false) if self.settings().confirm_unpin && self.asks_first(&id, MenuPage::Unpin) => {}
            MenuMsg::Archive(id, on) => return self.archive(&id, on),
            MenuMsg::Pin(id, true) => {
                let first = self.store.state.pins.first().cloned();
                return self.pin(&id, first.as_deref());
            }
            MenuMsg::Pin(id, false) => return self.unpin(&id),
            MenuMsg::ByTime => {
                self.thread_menu = None;
                self.store.state.placed.clear();
                self.persist();
            }
            MenuMsg::Discard(id) => return self.discard_draft(&id),
            MenuMsg::NewLike(id) => {
                self.thread_menu = None;
                let Some((project, tree)) = self.thread(&id).map(|like| (like.project_id.clone(), like.worktree.clone())) else { return Task::none() };
                match self.fresh_thread(&project, tree.as_ref()) {
                    Ok(new) => return self.update_inner(Msg::SelectThread(new)),
                    Err(e) => self.failed("Could not create thread", e),
                }
            }
        }
        Task::none()
    }

    fn open_thread_menu(&mut self, menu: ThreadMenu) -> Task<Msg> {
        self.menu = None;
        self.utc_offset = settle::local_offset();
        let page = menu.page;
        self.thread_menu = Some(menu);
        to_field(page)
    }

    pub(crate) fn unpin(&mut self, id: &str) -> Task<Msg> {
        self.file(id, Some(Deed::Unpinned), |_| {})
    }

    /// Turns the thread's menu to the page that asks whether to do it. Not when the answer comes
    /// from that page.
    fn asks_first(&mut self, id: &str, page: MenuPage) -> bool {
        if self.thread_menu.as_ref().is_some_and(|menu| menu.thread_id == id && menu.page == page) {
            return false;
        }
        let at = self.thread_menu.as_ref().map_or(self.cursor, |menu| menu.at);
        drop(self.open_thread_menu(ThreadMenu::new(id.to_owned(), at, page)));
        true
    }

    /// Puts a thread into the archive, or takes it out.
    fn archive(&mut self, id: &str, on: bool) -> Task<Msg> {
        let lead = self.store.state.lead_of(id).to_owned();
        let crew: Vec<String> = self.store.state.crew(&lead).iter().map(|th| th.id.clone()).collect();
        if !on {
            // Who takes it out goes on with it, however old it is.
            return self.file(&lead, None, |th| {
                th.revive();
                th.settled = Some(false);
            });
        }
        if crew.iter().any(|one| self.running.contains_key(one)) {
            return Task::none();
        }
        for one in &crew {
            self.close_questions(one, None);
            self.end_rest(one);
        }
        self.file(&lead, Some(Deed::Archived), |th| th.archived = Some(now_secs()))
    }

    /// Deletes a thread for good, with the agents added to it; an added agent goes alone.
    pub(crate) fn delete_thread(&mut self, id: &str) -> Task<Msg> {
        self.thread_menu = None;
        let Some(alone) = self.thread(id).map(|th| th.lead.is_some()) else { return Task::none() };
        let lead = self.store.state.lead_of(id).to_owned();
        let gone: Vec<String> = if alone { vec![id.to_owned()] } else { self.store.state.crew(id).iter().map(|th| th.id.clone()).collect() };
        self.forget_checkpoints(&gone);
        for g in &gone {
            if let Some(h) = self.running.remove(g) {
                h.abort();
            }
            self.end_rest(g);
            self.md.remove(g);
            self.diffs.forget(g);
            self.combined.stale_all();
            self.remarks.retain(|f| !f.is_of(g));
            self.streams.forget(g);
            self.plan_md.remove(g);
            self.todos.remove(g);
            self.tests.remove(g);
            self.crew_tab.retain(|_, tab| tab != g);
            self.asks.remove(g);
            self.questions.remove(g);
            self.questions_aside.retain(|(thread, _), _| thread != g);
            self.answered.retain(|(thread, _)| thread != g);
            self.answer_tx.remove(g);
            self.steer_tx.remove(g);
        }
        // Closing one agent's tab shows the thread's lead.
        if alone && self.active_thread.as_deref() == Some(id) {
            self.active_thread = Some(lead.clone());
        }
        let left = if alone { Task::none() } else { self.leave(&lead, self.next_card(&lead), Msg::GoHome) };
        let r = self.store.delete_thread(id);
        self.report(r);
        self.storage_soon();
        left
    }

    /// A thread that is filed away or deleted leaves the screen. The one beside it has the chat
    /// then, else the `next` one in the sidebar, and where there is none, `else_go`.
    pub(crate) fn leave(&mut self, lead: &str, next: Option<String>, else_go: Msg) -> Task<Msg> {
        if self.beside.take_if(|b| b.lead == lead).is_some() || self.active_lead() != Some(lead) {
            return Task::none();
        }
        if self.beside.is_some() {
            return self.split_update(SplitMsg::Close);
        }
        self.active_thread = next.clone();
        if self.page != Page::Chat { Task::none() } else { self.update_inner(next.map_or(else_go, Msg::SelectThread)) }
    }

    /// A thread that is in a list: it is no agent added to another one, it is not archived, and its
    /// project is not hidden.
    pub(crate) fn listed(&self, th: &Thread) -> bool {
        th.lead.is_none() && th.archived.is_none() && self.project(&th.project_id).is_some_and(|p| !p.hidden)
    }

    /// The same of any agent: the thread it belongs to is in a list.
    pub(crate) fn in_a_list(&self, agent: &Thread) -> bool {
        self.thread(self.store.state.lead_of(&agent.id)).is_some_and(|lead| self.listed(lead))
    }

    pub fn thread_menu_overlay<'a>(&'a self, t: Tokens, menu: &'a ThreadMenu) -> El<'a> {
        let Some(th) = self.thread(&menu.thread_id) else { return space().into() };
        let many = menu.many.len();
        let mut rows = match menu.page {
            MenuPage::Main if many > 0 => self.rows_for_all(t, menu),
            MenuPage::Main if self.unsent(th) => self.draft_rows(t, th),
            MenuPage::Main => self.main_rows(t, menu, th),
            MenuPage::Snooze => self.snooze_rows(t, menu),
            MenuPage::Copy => self.copy_rows(t, th),
            MenuPage::Checkpoint => vec![
                item("check-check", "Save checkpoint", Msg::Checkpoint(CheckpointMsg::Save(th.id.clone()))).el(t),
                item("history", "Restore checkpoint…", on(MenuMsg::Page(MenuPage::Restore))).el(t),
            ],
            MenuPage::Restore => vec![
                item("undo-2", "Replace files and index?", Msg::Checkpoint(CheckpointMsg::Restore(th.id.clone()))).danger().el(t),
                item("x", "Cancel", on(MenuMsg::Close)).el(t),
            ],
            MenuPage::Delete => {
                let (what, whose, label, does) = match many {
                    0 => (format!("Delete “{}”?", th.title), "Its conversation is", "Delete thread", Msg::DeleteThread(th.id.clone())),
                    1 => ("Delete 1 thread?".to_owned(), "Its conversation is", "Delete thread", on(MenuMsg::All(All::Delete))),
                    many => (format!("Delete {many} threads?"), "Their conversations are", "Delete threads", on(MenuMsg::All(All::Delete))),
                };
                doubt(t, what, format!("{whose} gone for good. Files on disk are not touched."), item("trash", label, does).danger())
            }
            MenuPage::Unpin => doubt(t, format!("Unpin “{}”?", th.title), "It goes back among the other threads.".into(), item("pin-off", "Unpin thread", on(MenuMsg::Pin(th.id.clone(), false)))),
            MenuPage::Archive => {
                doubt(t, format!("Archive “{}”?", th.title), "Settings → Archive keeps it.".into(), item("archive", "Archive thread", on(MenuMsg::Archive(th.id.clone(), true))))
            }
        };
        let title = match menu.page {
            MenuPage::Main | MenuPage::Delete | MenuPage::Unpin | MenuPage::Archive => None,
            MenuPage::Snooze if many > 1 => Some("Snooze threads"),
            MenuPage::Snooze => Some("Snooze thread"),
            MenuPage::Copy => Some("Copy"),
            MenuPage::Checkpoint | MenuPage::Restore => Some("Checkpoint"),
        };
        if let Some(title) = title {
            rows.splice(0..0, [item("chevron-left", title, on(MenuMsg::Page(MenuPage::Main))).el(t), ui::menu_rule(t)]);
        }
        // A rule is lower than a row, and the field for a time is higher: near enough to keep the
        // menu in the window.
        let more = if matches!(menu.page, MenuPage::Snooze | MenuPage::Delete | MenuPage::Unpin | MenuPage::Archive) { 44.0 } else { 0.0 };
        let height = rows.len() as f32 * 28.0 + more;
        ui::floating(t, self.window, ui::menu(t, WIDTH, rows), menu.at, Size::new(t.s(WIDTH), t.s(height)), on(MenuMsg::Close))
    }

    fn main_rows<'a>(&'a self, t: Tokens, menu: &'a ThreadMenu, th: &'a Thread) -> Vec<El<'a>> {
        let id = || th.id.clone();
        let lead = self.store.state.lead_of(&th.id);
        let crew = self.store.state.crew(lead);
        let place = self.place(th, now_secs());
        let project = self.project(&th.project_id);
        let runs = crew.iter().any(|a| self.running.contains_key(&a.id));
        let on_screen = self.page == Page::Chat && self.active_lead() == Some(lead);
        let more = |item: Item<'a>| item.trail(icon("chevron-right", t.s(12.0), t.muted_foreground)).el(t);
        let mut rows: Vec<El<'a>> = vec![];

        rows.push(match self.branch_of(th) {
            Some(branch) => ui::item(format!("New thread on {branch}")).icon("message-square-plus").on(on(MenuMsg::NewLike(id()))).el(t),
            None => item("message-square-plus", "New thread here", Msg::NewThread(th.project_id.clone())).el(t),
        });
        let pinned = self.store.state.is_pinned(lead);
        rows.push(if pinned {
            item("pin-off", "Unpin thread", on(MenuMsg::Pin(lead.to_owned(), false))).el(t)
        } else {
            item("pin", "Pin thread", on(MenuMsg::Pin(lead.to_owned(), true))).el(t)
        });
        if !pinned && self.store.state.place_of(lead) > 0 {
            rows.push(item("arrow-down-wide-narrow", "Sort by time again", on(MenuMsg::ByTime)).el(t));
        }
        rows.push(match place {
            Place::Settled => item("undo-2", "Un-settle", Msg::Settle(id(), false)).el(t),
            _ => item("check", "Settle", Msg::Settle(id(), true)).el(t),
        });
        rows.push(if place == Place::Snoozed {
            item("alarm-clock-off", "Wake now", Msg::Wake(id())).el(t)
        } else {
            // What waits for the user is not put off (`canSnooze`).
            let waits = crew.iter().any(|a| self.waits_for(&a.id).is_some());
            more(ui::item("Snooze").icon("alarm-clock").on((!waits).then_some(on(MenuMsg::Page(MenuPage::Snooze)))))
        });
        rows.push(ui::menu_rule(t));

        rows.push(item("pencil", "Rename thread", Msg::Name(NameMsg::Begin { thread: id(), over_chat: menu.title.is_some() })).el(t));
        rows.push(item("shapes", "Choose icon…", Msg::Icon(IconMsg::Open(Of::Thread(lead.to_owned())))).el(t));
        if self.thread(lead).is_some_and(|th| th.icon.is_some()) {
            rows.push(item("circle-off", "Remove icon", Msg::Icon(IconMsg::Remove(Of::Thread(lead.to_owned())))).el(t));
        }
        let writing = self.names.wanted(lead);
        rows.push(ui::item(if writing { "Regenerating…" } else { "Regenerate title" }).icon("refresh-cw").on((!writing && !th.messages.is_empty()).then(|| Msg::Name(NameMsg::Ask(id())))).el(t));
        // One on screen is read, whatever is said of it.
        let unread = crew.iter().any(|a| a.unread);
        rows.push(ui::item("Mark unread").icon("mail-open").on((!unread && !self.in_sight(lead)).then(|| on(MenuMsg::Unread(id())))).el(t));
        if let Some(p) = project {
            let only = self.project_filter.as_deref() == Some(p.id.as_str());
            let label = if only { "Show all projects".to_owned() } else { format!("Filter by {}", p.name) };
            rows.push(ui::item(label).icon("folder-tree").on(Msg::FilterProject((!only).then(|| p.id.clone()))).el(t));
        }
        // A pinned one does not anyway.
        if self.settings().auto_settle_days > 0 && !pinned {
            let settles = !th.stays;
            let hint = if settles { "On" } else { "Off" };
            rows.push(ui::item("Settle by itself").icon("timer").hint(t, hint).on(on(MenuMsg::Settles(id(), !settles))).el(t));
        }
        rows.push(ui::menu_rule(t));

        if self.takes_beside() && !self.in_sight(lead) {
            rows.push(item("columns-2", "Open beside", Msg::Split(SplitMsg::Open(id()))).el(t));
        }
        if project.is_some_and(|p| p.remote.is_none()) {
            rows.push(item("terminal", "Open terminal", Msg::Terminal(id())).el(t));
            if self.movable(&th.id) {
                rows.push(item("git-fork", "Create worktree", Msg::CreateWorktree(id())).el(t));
            }
            rows.push(more(ui::item("Checkpoint").icon("history").on(on(MenuMsg::Page(MenuPage::Checkpoint)))));
        }
        rows.push(more(ui::item("Copy").icon("copy").on(on(MenuMsg::Page(MenuPage::Copy)))));
        if on_screen {
            rows.push(item("bot", "Add agent", Msg::ToggleAddAgent).el(t));
            if !self.running.contains_key(&th.id) {
                rows.push(item("refresh-cw", "New chat in this project…", Msg::FreshOpen).el(t));
            }
        }
        rows.push(item("folder", "Project…", Msg::ProjectMenuFromThread(th.project_id.clone())).el(t));
        rows.push(ui::menu_rule(t));

        rows.push(if th.archived.is_some() {
            item("archive-restore", "Unarchive thread", on(MenuMsg::Archive(id(), false))).el(t)
        } else {
            ui::item("Archive thread").icon("archive").on((!runs && !th.messages.is_empty()).then(|| on(MenuMsg::Archive(id(), true)))).el(t)
        });
        rows.push(if self.settings().confirm_delete_thread {
            item("trash", "Delete thread…", on(MenuMsg::Page(MenuPage::Delete))).danger().el(t)
        } else {
            item("trash", "Delete thread", Msg::DeleteThread(id())).danger().el(t)
        });
        rows
    }

    /// The menu of a new thread in which nothing was sent yet (`buildDraftActionMenuItems`).
    fn draft_rows<'a>(&'a self, t: Tokens, th: &'a Thread) -> Vec<El<'a>> {
        vec![
            ui::item("Copy").icon("copy").on(on(MenuMsg::Page(MenuPage::Copy))).trail(icon("chevron-right", t.s(12.0), t.muted_foreground)).el(t),
            item("folder", "Project…", Msg::ProjectMenuFromThread(th.project_id.clone())).el(t),
            ui::menu_rule(t),
            item("trash", "Discard draft", on(MenuMsg::Discard(th.id.clone()))).danger().el(t),
        ]
    }

    /// The choices, and a field for any other time.
    fn snooze_rows<'a>(&'a self, t: Tokens, menu: &'a ThreadMenu) -> Vec<El<'a>> {
        let now = now_secs();
        let label = |until| settle::when_label(until, now, self.utc_offset);
        let mut rows: Vec<El<'a>> = settle::presets(now, self.utc_offset)
            .into_iter()
            .map(|p| ui::item(p.label).icon("clock").hint(t, label(p.until)).on(menu.snooze(p.until)).el(t))
            .collect();
        rows.push(ui::menu_rule(t));
        let field = fields::input("2h, 14:30, fri 9:00", &menu.until, |words| on(MenuMsg::Until(words)), |i| {
            i.id(UNTIL).font(uifont::current()).size(t.s(13.0)).padding([5, 8]).on_submit(on(MenuMsg::Snooze)).style(move |_, status| ui::field_style(t, status))
        });
        let says = match settle::until(&menu.until, now, self.utc_offset) {
            Some(until) => format!("Until {}", label(until)),
            None if menu.until.trim().is_empty() => "Or type how long, or until when".to_owned(),
            None => "No time that is still to come".to_owned(),
        };
        let note = text(says).size(t.s(12.0)).color(t.muted_foreground).wrapping(uifont::Wrapping::None);
        rows.push(container(column![field, row![note].padding([0, 2])].spacing(4)).padding([4, 6]).width(Length::Fill).align_y(Alignment::Center).into());
        rows
    }

    fn copy_rows<'a>(&'a self, t: Tokens, th: &'a Thread) -> Vec<El<'a>> {
        let copy = |name: &'static str, label: String, words: Option<String>| ui::item(label).icon(name).on(words.map(Msg::CopyText)).el(t);
        let path = self.project(&th.project_id).map(|p| th.worktree.as_ref().map_or(&p.path, |w| &w.path).display().to_string());
        vec![
            copy("folder", "Path".into(), path),
            copy("git-branch", "Branch".into(), self.branch_of(th)),
            copy("hash", format!("Session ID of {}", th.provider.label()), th.session_id.clone()),
        ]
    }
}

fn on(msg: MenuMsg) -> Msg {
    Msg::ThreadMenu(msg)
}

fn item<'a>(name: &'static str, label: &'static str, msg: Msg) -> Item<'a> {
    ui::item(label).icon(name).on(msg)
}

/// A question before something is done, with the way out of it.
fn doubt<'a>(t: Tokens, what: String, note: String, does: Item<'a>) -> Vec<El<'a>> {
    let ask = column![text(what).size(t.s(14.0)).font(uifont::medium()), text(note).size(t.s(12.0)).color(t.muted_foreground)];
    vec![container(ask.spacing(2)).padding([6, 8]).into(), does.el(t), item("x", "Cancel", on(MenuMsg::Close)).el(t)]
}

fn to_field(page: MenuPage) -> Task<Msg> {
    if page == MenuPage::Snooze { operation::focus(UNTIL) } else { Task::none() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polaris_core::model::{Message, ProviderKind};

    #[test]
    fn unpinning_and_archiving_can_ask_first() {
        crate::alone::run("thread_menu::tests::in_the_app");
    }

    #[ignore = "`unpinning_and_archiving_can_ask_first` runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("harbor");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        app.window = Size::new(1200.0, 800.0);
        let project = app.store.add_project(&work).unwrap();
        let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        let t = app.store.thread_mut(&id).unwrap();
        t.title = "Count the piers".into();
        t.messages.push(Message::User { text: "how many?".into(), attachments: vec![], at: None, steer: false });
        let tell = |app: &mut App, msg: MenuMsg| {
            drop(app.update(Msg::ThreadMenu(msg)));
            drop(app.view());
        };
        let asks = |app: &App| app.thread_menu.as_ref().map(|menu| menu.page);
        let pinned = |app: &App| app.store.state.is_pinned(&id);
        let pin = |on| MenuMsg::Pin(id.clone(), on);
        let archive = || MenuMsg::Archive(id.clone(), true);

        // Unless it was asked for, there is no question.
        tell(&mut app, pin(true));
        assert!(pinned(&app));
        tell(&mut app, pin(false));
        assert_eq!((pinned(&app), asks(&app)), (false, None));

        // With it the menu opens and asks. The same again from there is the answer.
        for flag in [Flag::ConfirmUnpin, Flag::ConfirmArchive] {
            drop(app.update(Msg::Toggle(flag)));
        }
        tell(&mut app, pin(true));
        assert_eq!((pinned(&app), asks(&app)), (true, None), "a pin is set without a question");
        tell(&mut app, pin(false));
        assert_eq!((pinned(&app), asks(&app)), (true, Some(MenuPage::Unpin)));
        tell(&mut app, MenuMsg::Close);
        assert_eq!((pinned(&app), asks(&app)), (true, None));
        tell(&mut app, pin(false));
        tell(&mut app, pin(false));
        assert_eq!((pinned(&app), asks(&app)), (false, None));

        // An open question about one thing does not answer that about another.
        tell(&mut app, pin(true));
        tell(&mut app, pin(false));
        tell(&mut app, archive());
        assert_eq!((app.thread(&id).unwrap().archived.is_some(), asks(&app)), (false, Some(MenuPage::Archive)));
        tell(&mut app, archive());
        assert_eq!((app.thread(&id).unwrap().archived.is_some(), asks(&app)), (true, None));
    }
}
