//! What waits in a composer to be sent. A new thread in which nothing was sent yet is no thread to
//! the lists: with something in its composer it is a draft, a row of its own on top of the sidebar
//! once it was left (`SidebarDraftBlock` in the Electron app's `Sidebar.tsx`), and "New thread"
//! takes up an empty one again. A thread with a draft for its next message has a pen in its row.

use crate::app::*;
use crate::fit::fit;
use crate::icons::icon;
use crate::theme::Tokens;
use crate::thread_menu::{MenuMsg, MenuPage};
use crate::ui::{self, Position};
use crate::uifont;
use crate::view::*;
use iced::widget::{button, column, container, mouse_area, row, space, text_editor};
use iced::{Alignment, Color, Length, Shadow, Task};
use polaris_core::attachment::Attachment;
use polaris_core::context::{self, Quote};
use polaris_core::model::{Held, NEW_THREAD, Thread, WorktreeRef, now_secs};

/// What waited in a composer and was thrown away.
#[derive(Clone, Debug)]
pub struct Thrown {
    /// Nothing was sent in it: it went, too.
    thread: Option<Box<Thread>>,
    words: String,
    files: Vec<Attachment>,
    quotes: Vec<Quote>,
}

/// What a row says of a draft: the first line that was typed, else how much there is to send.
fn preview(words: &str, things: usize) -> Option<String> {
    let typed = context::headline(words).lines().map(str::trim).find(|line| !line.is_empty()).map(str::to_owned);
    typed.or_else(|| (things > 0).then(|| format!("{things} attachment{}", if things == 1 { "" } else { "s" })))
}

/// The pen that marks what was not sent.
fn pen<'a>(t: Tokens) -> El<'a> {
    icon("square-pen", t.s(12.0), t.warning_text).into()
}

/// The paper of a row with a draft (`bg-warning/4`), and what the pointer adds to it.
pub(crate) fn paper(t: Tokens) -> (Color, Color) {
    (ui::fade(t.warning, 0.04), ui::fade(t.warning, 0.05))
}

impl App {
    /// Nothing was sent in this thread, and nothing else makes it more than a page to write on.
    pub(crate) fn unsent(&self, th: &Thread) -> bool {
        // A worktree made for it alone would be out of sight with it.
        let own_tree = |w: &WorktreeRef| !self.store.state.threads.iter().any(|other| other.id != th.id && other.worktree.as_ref().is_some_and(|o| o.path == w.path));
        th.messages.is_empty()
            && th.title == NEW_THREAD
            && th.lead.is_none()
            && th.session_id.is_none()
            && th.seed.is_none()
            && th.queued.is_empty()
            && !self.store.state.is_pinned(&th.id)
            && !self.running.contains_key(&th.id)
            && !self.scripts.holds(&th.id)
            && self.waits_for(&th.id).is_none()
            && !th.worktree.as_ref().is_some_and(own_tree)
            && self.store.state.crew(&th.id).len() == 1
    }

    /// The agent of a thread whose composer holds something that was not sent.
    pub(crate) fn begun(&self, lead: &str) -> Option<&Thread> {
        self.store.state.crew(lead).into_iter().find(|agent| self.draft_says(agent).is_some())
    }

    /// What waits in the composer of a thread, in a few words.
    pub(crate) fn draft_says(&self, th: &Thread) -> Option<String> {
        let here = self.active_thread.as_deref() == Some(th.id.as_str());
        let many = |here_are: usize, kept: Option<usize>| if here { here_are } else { kept.unwrap_or(0) };
        let files = many(self.attachments.len(), self.attachments_of.get(&th.id).map(Vec::len));
        let quotes = many(self.quotes.len(), self.quotes_of.get(&th.id).map(Vec::len));
        preview(&th.draft, files + quotes)
    }

    /// The new threads that hold something, the newest first, and what their rows say. One that is
    /// open says what it did when it was opened: its row does not change with every letter, and
    /// there is none before it was left once.
    pub(crate) fn drafts(&self) -> Vec<(&Thread, String)> {
        let open = |th: &Thread| self.sight().contains(&th.id);
        let opened = |th: &Thread| self.opened_drafts.iter().find(|(id, _)| *id == th.id).and_then(|(_, says)| says.clone());
        let says = |th: &Thread| if open(th) { opened(th) } else { self.draft_says(th) };
        let unsent = self.store.state.threads.iter().filter(|th| self.listed(th) && self.unsent(th));
        let mut all: Vec<(&Thread, String)> = unsent.filter_map(|th| Some((th, says(th)?))).collect();
        all.sort_by_key(|(th, _)| std::cmp::Reverse(th.updated_at));
        all
    }

    /// Notes what the threads that came on screen hold. Runs after every message.
    pub(crate) fn drafts_opened(&mut self, before: &[String]) {
        let sight = self.sight();
        self.opened_drafts.retain(|(id, _)| sight.contains(id));
        for id in sight.into_iter().filter(|id| !before.contains(id)) {
            let says = self.thread(&id).and_then(|th| self.draft_says(th));
            self.opened_drafts.push((id, says));
        }
    }

    /// A new thread for a project (`tree`: in this worktree), or the one that is still empty.
    pub(crate) fn fresh_thread(&mut self, project_id: &str, tree: Option<&WorktreeRef>) -> anyhow::Result<String> {
        let provider = self.provider;
        let place = |th: &Thread| th.worktree.as_ref().map(|w| w.path.clone());
        let same = |th: &&Thread| th.project_id == project_id && place(th) == tree.map(|w| w.path.clone());
        let beside = |th: &Thread| self.beside_lead() == Some(th.id.as_str());
        let empty = self.store.state.threads.iter().filter(same).find(|th| self.unsent(th) && !beside(th) && self.draft_says(th).is_none()).map(|th| th.id.clone());
        let (id, new) = match empty {
            Some(id) => (id, false),
            None => (self.store.add_thread(project_id, provider)?, true),
        };
        if let Some(th) = self.store.thread_mut(&id) {
            // What was picked in it stays picked. One in which nothing was goes on like a new one.
            if new || th.model.is_none() && th.effort.is_none() {
                th.provider = provider;
            }
            (th.worktree, th.updated_at) = (tree.cloned(), now_secs());
        }
        self.persist();
        Ok(id)
    }

    /// Sends what is typed and opens a new thread of the project, for the next thing
    /// (`composer.sendBackground` and `composer.sendAndNewThread` in the Electron app). It goes on
    /// with what is picked in this one.
    pub(crate) fn send_away(&mut self) -> Task<Msg> {
        let Some(id) = self.active_thread.clone() else { return Task::none() };
        let first = self.thread(&id).is_some_and(|th| self.unsent(th));
        let (task, sent) = self.send_typed(polaris_core::queue::mode(self.settings().follow_up, false));
        let Some(from) = self.thread(&id).filter(|_| sent != Sent::Not) else { return task };
        let (project, picked) = (from.project_id.clone(), (from.provider, from.model.clone(), from.effort.clone(), from.fast, from.access, from.plan_mode));
        let fresh = match self.fresh_thread(&project, None) {
            Ok(fresh) => fresh,
            Err(e) => {
                self.failed("Could not create thread", e);
                return task;
            }
        };
        if let Some(th) = self.store.thread_mut(&fresh) {
            (th.provider, th.model, th.effort, th.fast, th.access, th.plan_mode) = picked;
        }
        self.active_thread = Some(fresh);
        // One that was there before is where it was in the sidebar.
        if first {
            self.notes.begun(id);
        }
        Task::batch([task, iced::widget::operation::focus(COMPOSER_ID)])
    }

    /// Notes with the threads which files and quotes wait in their composers, so that these outlast
    /// a restart as the words do. Whether there is something new to save.
    pub(crate) fn note_held(&mut self) -> bool {
        // Mostly there is nothing at all.
        let none = self.attachments.is_empty() && self.quotes.is_empty() && self.attachments_of.is_empty() && self.quotes_of.is_empty();
        let mut new = false;
        for th in self.store.state.threads.iter_mut().filter(|th| !none || !th.held.is_empty()) {
            let open = self.active_thread.as_ref() == Some(&th.id);
            let files = if open { &self.attachments[..] } else { self.attachments_of.get(&th.id).map_or(&[][..], Vec::as_slice) };
            let quotes = if open { &self.quotes[..] } else { self.quotes_of.get(&th.id).map_or(&[][..], Vec::as_slice) };
            if th.held.files != files || th.held.quotes != quotes {
                th.held = Held { files: files.to_vec(), quotes: quotes.to_vec() };
                new = true;
            }
        }
        new
    }

    /// Lays them out for the composers when Polaris starts, but for files that are gone.
    pub(crate) fn bring_held(&mut self) {
        for th in self.store.state.threads.iter().filter(|th| !th.held.is_empty()) {
            let files: Vec<_> = th.held.files.iter().filter(|file| file.path.is_file()).cloned().collect();
            if !files.is_empty() {
                self.attachments_of.insert(th.id.clone(), files);
            }
            if !th.held.quotes.is_empty() {
                self.quotes_of.insert(th.id.clone(), th.held.quotes.clone());
            }
        }
    }

    /// The empty ones that were left behind go when Polaris starts.
    pub(crate) fn drop_empty_threads(&mut self) {
        let open = [self.active_thread.as_deref(), self.beside_lead()];
        let gone: Vec<String> = self.store.state.threads.iter().filter(|th| !open.contains(&Some(th.id.as_str())) && self.unsent(th) && self.draft_says(th).is_none()).map(|th| th.id.clone()).collect();
        if !gone.is_empty() {
            self.store.state.threads.retain(|th| !gone.contains(&th.id));
            self.save_soon = true;
        }
    }

    /// Throws away what waits in a thread's composer, and the thread with it if nothing was ever
    /// sent in it.
    pub(crate) fn throw_draft(&mut self, id: &str) -> Option<Thrown> {
        let whole = self.thread(id).map(|th| self.unsent(th))?;
        let open = self.active_thread.as_deref() == Some(id);
        let files = if open { std::mem::take(&mut self.attachments) } else { self.attachments_of.remove(id).unwrap_or_default() };
        let quotes = if open { std::mem::take(&mut self.quotes) } else { self.quotes_of.remove(id).unwrap_or_default() };
        let thread = whole.then(|| self.thread(id).cloned().map(Box::new)).flatten();
        let words = std::mem::take(&mut self.store.thread_mut(id)?.draft);
        if open {
            self.editor = text_editor::Content::new();
        }
        if whole {
            let r = self.store.delete_thread(id);
            self.report(r);
        } else {
            self.persist();
        }
        Some(Thrown { thread, words, files, quotes })
    }

    /// Whether what was thrown away can still come back: nothing else is in its composer now.
    pub(crate) fn takes_draft(&self, id: &str, thrown: &Thrown) -> bool {
        match self.thread(id) {
            Some(th) => thrown.thread.is_none() && self.draft_says(th).is_none(),
            None => thrown.thread.as_ref().is_some_and(|th| self.project(&th.project_id).is_some()),
        }
    }

    pub(crate) fn bring_draft(&mut self, id: &str, thrown: Thrown) {
        let Thrown { thread, words, files, quotes } = thrown;
        self.store.state.threads.extend(thread.map(|th| *th));
        // The one the composer stands for, also while another page is on screen.
        if self.active_thread.as_deref() == Some(id) {
            self.editor = crate::app::to_go_on(&words);
            (self.attachments, self.quotes) = (files, quotes);
        } else {
            if !files.is_empty() {
                self.attachments_of.insert(id.to_owned(), files);
            }
            if !quotes.is_empty() {
                self.quotes_of.insert(id.to_owned(), quotes);
            }
        }
        if let Some(th) = self.store.thread_mut(id) {
            th.draft = words;
        }
    }

    /// The pen in the row of a thread whose next message was begun, and what throws that away. The
    /// thread that is open shows it itself.
    pub(crate) fn draft_mark<'a>(&self, t: Tokens, lead: &Thread) -> Option<(El<'a>, El<'a>)> {
        let agent = self.begun(&lead.id).filter(|_| !self.in_sight(&lead.id))?;
        Some((ui::tip(t, pen(t), "Unsent draft", None, Position::Top), discard(t, &agent.id, 14.0)))
    }

    /// The row of a new thread that was not sent, as high as that of a thread.
    pub(crate) fn draft_row<'a>(&'a self, t: Tokens, th: &'a Thread, says: String) -> El<'a> {
        let project = self.project(&th.project_id);
        let pname = project.map_or("?", |p| p.name.as_str());
        let active = self.page == Page::Chat && self.active_thread.as_deref() == Some(th.id.as_str());
        let discard = (self.hover_thread.as_deref() == Some(th.id.as_str())).then(|| discard(t, &th.id, 12.0));
        let head = row![
            pen(t),
            project_bot(t, project, t.s(16.0), crate::bot::Mood::Idle, false),
            fit(pname, t.s(12.0)).font(uifont::medium()).color(t.meta).width(Length::Fill),
        ];
        let head = head.push(discard).spacing(6).height(t.s(20.0)).align_y(Alignment::Center);
        let title = fit(says, t.s(14.0)).line(t.s(20.0)).font(uifont::medium()).color(ui::fade(t.foreground, 0.9));
        let body = container(column![head, space().height(t.s(4.0)), title]).height(t.s(60.0));
        let face = button(body).on_press(Msg::SelectThread(th.id.clone())).width(Length::Fill).padding([8, 10]).style(|_, _| button::Style::default());
        let (rest, over) = paper(t);
        let card = crate::anim::hover(face, over, 8.0).base(if active { Color::TRANSPARENT } else { rest }, None, Shadow::default()).selected(active, t.row_active, None);
        let card = mouse_area(card)
            .on_enter(Msg::Hover(th.id.clone()))
            .on_exit(Msg::Unhover(th.id.clone()))
            .on_right_press(Msg::ThreadMenu(MenuMsg::Open(th.id.clone(), MenuPage::Main)));
        container(card).padding([2, 0]).into()
    }
}

/// The ✕ that throws a draft away.
fn discard<'a>(t: Tokens, id: &str, size: f32) -> El<'a> {
    crate::sidebar::act(t, "", "x", size, "Discard draft", Msg::ThreadMenu(MenuMsg::Discard(id.to_owned())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::undo::UndoMsg;
    use polaris_core::model::{Message, ProviderKind};
    use std::sync::Arc;

    #[test]
    fn a_draft_says_its_first_line_or_how_much_there_is() {
        assert_eq!(preview("\n  Count the piers \nof the harbor", 2).as_deref(), Some("Count the piers"));
        assert_eq!(preview(" \n", 1).as_deref(), Some("1 attachment"));
        assert_eq!(preview("", 2).as_deref(), Some("2 attachments"));
        assert_eq!(preview("", 0), None);
    }

    #[test]
    fn what_was_not_sent_waits_in_the_sidebar() {
        crate::alone::run("drafts::tests::in_the_app");
    }

    #[test]
    fn a_message_can_be_sent_off_beside_the_next() {
        crate::alone::run("drafts::tests::sent_off");
    }

    #[ignore = "a_message_can_be_sent_off_beside_the_next runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn sent_off() {
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        let project = app.store.add_project(&work).unwrap();
        fn tell(app: &mut App, msg: Msg) {
            drop(app.update(msg));
        }
        let write = |app: &mut App, words: &str| tell(app, Msg::Editor(text_editor::Action::Edit(text_editor::Edit::Paste(Arc::new(words.to_owned())))));
        let here = |app: &App| app.active_thread.clone().unwrap();
        tell(&mut app, Msg::NewThread(project));
        let one = here(&app);
        let picked = app.store.thread_mut(&one).unwrap();
        (picked.provider, picked.model, picked.effort) = (ProviderKind::Claude, Some("claude-opus-5-6".into()), Some("high".into()));

        // With nothing typed nothing goes, and the thread stays.
        tell(&mut app, Msg::SendAway);
        assert_eq!((here(&app), app.notes.list.len()), (one.clone(), 0));
        write(&mut app, "Count the piers");
        crate::alone::keys(&mut app, &format!("{}+Alt+Enter", crate::keys::COMMAND), false);
        let two = here(&app);
        assert!(two != one && app.running.contains_key(&one) && !app.running.contains_key(&two));
        assert_eq!(app.editor.text().trim_end(), "");
        let th = app.thread(&two).unwrap();
        assert_eq!((app.unsent(th), th.model.as_deref(), th.effort.as_deref()), (true, Some("claude-opus-5-6"), Some("high")));
        // What went is no draft any more.
        assert!(app.thread(&one).unwrap().draft.is_empty() && app.begun(&one).is_none());
        // A toast leads back to it.
        let note = app.notes.list.last().unwrap();
        assert_eq!(note.what, crate::notes::What::Begun { thread: one.clone() });
        let open = Msg::Note(crate::notes::NoteMsg::Open(note.id));
        let task = app.update(open);
        crate::alone::see_through(&mut app, task).await;
        assert_eq!((here(&app), app.notes.list.len(), app.editor.text().trim_end()), (one.clone(), 0, ""));

        // One that was there before needs none: here the message waits for the turn that runs.
        write(&mut app, "And the bridges");
        tell(&mut app, Msg::SendAway);
        assert_eq!((here(&app), app.notes.list.len(), app.thread(&one).unwrap().queued.len()), (two.clone(), 0, 1), "the empty one is taken up again");

        // Files stay with the thread they wait in, also when keys go from one to the next.
        let file = |name: &str| vec![Attachment { path: dir.join(name), name: name.into(), mime: "text/plain".into(), bytes: 1 }];
        let has = |app: &App| app.attachments.iter().map(|a| a.name.clone()).collect::<Vec<_>>();
        app.attachments = file("two");
        tell(&mut app, Msg::SelectThread(one.clone()));
        app.attachments = file("one");
        tell(&mut app, Msg::SelectThread(two.clone()));
        crate::alone::keys(&mut app, &format!("{}+1", crate::keys::COMMAND), false);
        assert_eq!((here(&app), has(&app)), (one, vec!["one".to_owned()]));
        tell(&mut app, Msg::SelectThread(two));
        assert_eq!(has(&app), ["two"]);
    }

    #[test]
    fn what_waits_in_a_composer_outlasts_a_restart() {
        crate::alone::run("drafts::tests::held");
    }

    #[ignore = "what_waits_in_a_composer_outlasts_a_restart runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn held() {
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        let project = app.store.add_project(&work).unwrap();
        let [one, two] = [(); 2].map(|()| app.store.add_thread(&project, polaris_core::model::ProviderKind::Claude).unwrap());
        let file = |name: &str| Attachment { path: dir.join(name), name: name.into(), mime: "text/plain".into(), bytes: 1 };
        let names = |app: &App| app.attachments.iter().map(|a| a.name.clone()).collect::<Vec<_>>();
        let quote = Quote { text: "high at noon".into(), comment: "which day?".into(), lines: None };
        std::fs::write(dir.join("map"), "m").unwrap();
        drop(app.update(Msg::SelectThread(one.clone())));
        (app.attachments, app.quotes) = (vec![file("map"), file("gone")], vec![quote.clone()]);
        drop(app.update(Msg::SelectThread(two.clone())));
        app.attachments = vec![file("map")];
        app.save_soon = false;
        assert!(app.note_held() && !app.note_held(), "only what is new is worth saving");
        app.persist();
        polaris_core::saving::all_written();

        let (mut next, _) = App::new();
        drop(next.update(Msg::SelectThread(one.clone())));
        assert_eq!((names(&next), &next.quotes), (vec!["map".to_owned()], &vec![quote]), "a file that is gone is left out");
        drop(next.update(Msg::SelectThread(two.clone())));
        assert_eq!((names(&next), next.quotes.len()), (vec!["map".to_owned()], 0));
        // Taken out again, or sent, it waits nowhere.
        next.attachments.clear();
        assert!(next.note_held() && next.thread(&two).unwrap().held.is_empty() && !next.thread(&one).unwrap().held.is_empty());
    }

    #[test]
    fn what_could_not_be_saved_is_tried_again() {
        crate::alone::run("drafts::tests::no_room");
    }

    #[ignore = "what_could_not_be_saved_is_tried_again runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn no_room() {
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        app.store.add_project(&work).unwrap();
        polaris_core::saving::all_written();
        // Something is in the way of the file it is written to first.
        let way = polaris_core::store::home_dir().join("rust-state.json.tmp");
        std::fs::create_dir_all(&way).unwrap();
        app.store.state.settings.calm = true;
        app.persist();
        let beat = |app: &mut App, times: usize| (0..times).for_each(|_| {
            drop(app.update(Msg::Tick));
            polaris_core::saving::all_written();
        });
        polaris_core::saving::all_written();
        beat(&mut app, 7);
        assert!(app.unsaved && app.store.behind());
        std::fs::remove_dir(&way).unwrap();
        beat(&mut app, 7);
        assert!(!app.unsaved && !app.store.behind(), "nothing else had to change for it");
        let (next, _) = App::new();
        assert!(next.settings().calm);
    }

    #[ignore = "what_was_not_sent_waits_in_the_sidebar runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        let app = &mut app;
        let project = app.store.add_project(&work).unwrap();
        fn tell(app: &mut App, msg: Msg) {
            drop(app.update(msg));
        }
        let write = |app: &mut App, words: &str| tell(app, Msg::Editor(text_editor::Action::Edit(text_editor::Edit::Paste(Arc::new(words.to_owned())))));
        let select = |app: &mut App, id: &str| tell(app, Msg::SelectThread(id.to_owned()));
        let discard = |app: &mut App, id: &str| tell(app, Msg::ThreadMenu(MenuMsg::Discard(id.to_owned())));
        let new = |app: &mut App| {
            tell(app, Msg::NewThread(project.clone()));
            app.active_thread.clone().unwrap()
        };
        let rows = |app: &App| app.listing().drafts.into_iter().map(|(_, says)| says).collect::<Vec<_>>();
        let words = |app: &App| app.editor.text().trim_end().to_owned();
        let pens = |app: &App| app.store.state.threads.iter().filter(|th| !th.messages.is_empty() && app.draft_mark(app.tokens(), th).is_some()).count();

        // An empty one is taken up again, and is in no list.
        let one = new(app);
        assert_eq!(new(app), one);
        write(app, "Count the");
        assert_eq!((rows(app), app.threads_in_sight().len()), (vec![], 0), "it was never left");
        let two = new(app);
        assert_ne!(one, two);
        assert_eq!((rows(app), words(app).as_str()), (vec!["Count the".to_owned()], ""));
        // The row of the open one stays as it was found until it is left again.
        select(app, &one);
        write(app, " piers\nof the harbor");
        assert_eq!((rows(app), words(app).as_str()), (vec!["Count the".to_owned()], "Count the piers\nof the harbor"), "it goes on at the end");
        assert_eq!(new(app), two);
        assert_eq!(rows(app), ["Count the piers"]);
        app.attachments.push(Attachment { path: dir.join("pier.png"), name: "pier.png".into(), mime: "image/png".into(), bytes: 3 });
        tell(app, Msg::GoHome);
        app.store.thread_mut(&two).unwrap().updated_at += 5;
        assert_eq!(rows(app), ["1 attachment", "Count the piers"], "the newest first");
        app.search = "count".into();
        assert_eq!(rows(app), ["Count the piers"], "a search looks through them");
        app.search.clear();

        // Thrown away and taken back, first one that is not on screen, then the open one.
        app.window = iced::Size::new(1366.0, 768.0);
        let mut hand = crate::alone::Hand::new().await;
        hand.look(app);
        discard(app, &one);
        hand.look(app);
        assert_eq!((rows(app), app.thread(&one).is_none()), (vec!["1 attachment".to_owned()], true));
        tell(app, Msg::Undo(UndoMsg::Back));
        hand.look(app);
        assert_eq!((rows(app).len(), app.page == Page::Dashboard), (2, true));
        select(app, &two);
        assert_eq!(app.attachments.len(), 1);
        discard(app, &two);
        assert!(app.page == Page::Dashboard && app.attachments.is_empty() && app.thread(&two).is_none());
        tell(app, Msg::Undo(UndoMsg::Back));
        assert_eq!((app.page == Page::Chat, app.active_thread.as_deref(), app.attachments.len()), (true, Some(two.as_str()), 1));

        // The next message of a thread in which something was said.
        let old = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        app.store.thread_mut(&old).unwrap().messages.push(Message::User { text: "hi".into(), attachments: vec![], at: None, steer: false });
        select(app, &old);
        write(app, "and then?");
        assert_eq!(pens(app), 0, "its composer is in sight");
        tell(app, Msg::GoHome);
        assert_eq!((pens(app), rows(app).len(), app.threads_in_sight().len()), (1, 2, 1));
        discard(app, &old);
        assert_eq!((pens(app), words(app).as_str(), app.thread(&old).is_some()), (0, "", true));
        tell(app, Msg::Undo(UndoMsg::Back));
        assert_eq!((pens(app), words(app).as_str()), (1, "and then?"));
        // Something else is in its composer: what was thrown away is gone.
        select(app, &one);
        discard(app, &old);
        select(app, &old);
        write(app, "or not");
        tell(app, Msg::Undo(UndoMsg::Back));
        assert_eq!(words(app), "or not");

        // Empty ones are gone at the next start; files are not kept from one to the next.
        let three = new(app);
        app.store.save().unwrap();
        let (again, _) = App::new();
        assert_eq!([&one, &two, &old, &three].map(|id| again.thread(id).is_some()), [true, false, true, false]);
        assert_eq!((rows(&again), again.active_thread.as_deref()), (vec!["Count the piers".to_owned()], Some(old.as_str())));
    }
}
