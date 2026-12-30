//! Taking back what was just done to threads. For some seconds a line at the foot of the sidebar
//! says what it was, and Ctrl+Z undoes it (`showThreadUndoNotice.ts` in the Electron app).

use crate::app::*;
use crate::drafts::Thrown;
use crate::theme::Tokens;
use crate::uifont::{self, text};
use crate::view::*;
use iced::widget::{button, container, row};
use iced::{Alignment, Color, Task};
use polaris_core::keywords::Combo;
use polaris_core::model::{State, Thread};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// How long it can be taken back.
const STAYS: Duration = Duration::from_secs(5);

/// Ctrl+Z is for this, also while a field has the focus: nothing was typed since.
static FIRST: AtomicBool = AtomicBool::new(false);

pub fn comes_first() -> bool {
    FIRST.load(Ordering::Relaxed)
}

/// Something was typed: Ctrl+Z is for that first.
pub fn stand_back() {
    FIRST.store(false, Ordering::Relaxed);
}

/// These keys take back the last thing.
pub fn is_key(combo: &Combo) -> bool {
    combo.command && !combo.shift && !combo.alt && combo.key.eq_ignore_ascii_case("z")
}

#[derive(Clone, Copy, Debug)]
pub enum UndoMsg {
    Back,
    /// The time for the last thing that was done is over.
    Over(u64),
}

/// What was done to a thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deed {
    Settled,
    Snoozed,
    Archived,
    Unpinned,
    /// What waited in a composer, and the thread if nothing was sent in it yet.
    Discarded,
}

impl Deed {
    fn word(self) -> &'static str {
        match self {
            Deed::Settled => "Settled",
            Deed::Snoozed => "Snoozed",
            Deed::Archived => "Archived",
            Deed::Unpinned => "Unpinned",
            Deed::Discarded => "Discarded",
        }
    }

    /// The thread is not where the user keeps an eye on it any more: its pin goes, too.
    fn unpins(self) -> bool {
        matches!(self, Deed::Settled | Deed::Archived | Deed::Unpinned)
    }

    /// One that is on screen makes room for the next.
    fn leaves(self) -> bool {
        self != Deed::Unpinned
    }
}

/// Where a thread is filed.
#[derive(Clone, Debug, PartialEq)]
struct Filed {
    settled: Option<bool>,
    snoozed_until: Option<u64>,
    snoozed_at: Option<u64>,
    archived: Option<u64>,
    /// Which of the pinned ones it is.
    pin: Option<usize>,
}

impl Filed {
    fn of(state: &State, th: &Thread) -> Self {
        let pin = state.pins.iter().position(|pin| *pin == th.id);
        Self { settled: th.settled, snoozed_until: th.snoozed_until, snoozed_at: th.snoozed_at, archived: th.archived, pin }
    }

    /// The other pins may have moved since.
    fn holds(&self, state: &State, th: &Thread) -> bool {
        let now = Self::of(state, th);
        now.pin.is_some() == self.pin.is_some() && Self { pin: self.pin, ..now } == *self
    }

    fn put(self, state: &mut State, id: &str) {
        if let Some(th) = state.threads.iter_mut().find(|th| th.id == id) {
            (th.settled, th.snoozed_until, th.snoozed_at, th.archived) = (self.settled, self.snoozed_until, self.snoozed_at, self.archived);
        }
        match self.pin {
            Some(at) => state.pin(id, at),
            None => drop(state.unpin(id)),
        }
    }
}

#[derive(Debug)]
enum Was {
    Filed { before: Filed, after: Filed },
    Thrown(Thrown),
}

#[derive(Debug)]
struct Step {
    thread: String,
    deed: Deed,
    was: Was,
    /// It was on screen, and made room for this one.
    went: Option<String>,
}

#[derive(Default)]
pub struct Undos {
    steps: Vec<Step>,
    /// How many there were in all.
    round: u64,
}

impl App {
    /// Files a thread in another place. `deed`: that can be taken back for a while, and a thread
    /// that is on screen makes room for the next one.
    pub(crate) fn file(&mut self, id: &str, deed: Option<Deed>, change: impl FnOnce(&mut Thread)) -> Task<Msg> {
        self.thread_menu = None;
        let shown = self.in_sight(id) && deed.is_none_or(Deed::leaves);
        let next = self.next_card(id);
        let now = polaris_core::model::now_secs();
        let Some((project, before)) = self.thread(id).map(|th| (th.project_id.clone(), Filed::of(&self.store.state, th))) else { return Task::none() };
        let stood = self.thread(id).map(|th| self.place(th, now));
        self.store.thread_mut(id).map(change);
        if deed.is_some_and(Deed::unpins) {
            self.store.state.unpin(id);
        }
        let Some(after) = self.thread(id).map(|th| Filed::of(&self.store.state, th)) else { return Task::none() };
        // Its row goes to another list, and the pointer stays behind.
        if self.thread(id).map(|th| self.place(th, now)) != stood {
            self.hover_thread = None;
        }
        self.persist();
        let Some(deed) = deed.filter(|_| after != before) else { return Task::none() };
        // What is archived is in no list any more, wherever it was.
        let left = if shown || deed == Deed::Archived { self.leave(id, next, Msg::NewThread(project)) } else { Task::none() };
        let went = self.on_screen().filter(|_| shown);
        Task::batch([left, self.did(Step { thread: id.to_owned(), deed, was: Was::Filed { before, after }, went })])
    }

    /// Throws away what waits in a thread's composer, and the thread, too, where nothing was sent.
    pub(crate) fn discard_draft(&mut self, id: &str) -> Task<Msg> {
        (self.thread_menu, self.hover_thread) = (None, None);
        let shown = self.in_sight(id);
        let Some(thrown) = self.throw_draft(id) else { return Task::none() };
        let left = if self.thread(id).is_none() { self.leave(id, None, Msg::GoHome) } else { Task::none() };
        let went = self.on_screen().filter(|_| shown);
        Task::batch([left, self.did(Step { thread: id.to_owned(), deed: Deed::Discarded, was: Was::Thrown(thrown), went })])
    }

    /// The thread that has the window now. An empty name: the dashboard has it.
    fn on_screen(&self) -> Option<String> {
        match self.page {
            Page::Dashboard => Some(String::new()),
            Page::Chat => self.active_lead().map(str::to_owned),
            _ => None,
        }
    }

    /// What was just done can be taken back for a while.
    fn did(&mut self, step: Step) -> Task<Msg> {
        self.undos.steps.push(step);
        self.undos.round += 1;
        FIRST.store(true, Ordering::Relaxed);
        let round = self.undos.round;
        Task::perform(async { tokio::time::sleep(STAYS).await }, move |()| Msg::Undo(UndoMsg::Over(round)))
    }

    /// What can be taken back at once: the last thing that was done, with those of its kind right
    /// before it. A thread that was filed anew since has no part in it.
    fn undone(&self) -> Option<(Deed, Vec<&Step>)> {
        let stands = |step: &&Step| match &step.was {
            Was::Filed { after, .. } => self.thread(&step.thread).is_some_and(|th| after.holds(&self.store.state, th)),
            Was::Thrown(thrown) => self.takes_draft(&step.thread, thrown),
        };
        let mut last = self.undos.steps.iter().rev().filter(stands).peekable();
        let deed = last.peek()?.deed;
        Some((deed, last.take_while(|step| step.deed == deed).collect()))
    }

    pub(crate) fn undo_update(&mut self, msg: UndoMsg) -> Task<Msg> {
        match msg {
            UndoMsg::Back => {
                let Some((deed, steps)) = self.undone() else { return Task::none() };
                // Back on screen, unless the user went on to another one since.
                let here = self.on_screen();
                let again = steps.iter().find(|step| step.went.is_some() && step.went == here).map(|step| step.thread.clone());
                let mut back: Vec<String> = steps.into_iter().map(|step| step.thread.clone()).collect();
                let (gone, stay) = std::mem::take(&mut self.undos.steps).into_iter().partition(|step| step.deed == deed && back.contains(&step.thread));
                self.undos.steps = stay;
                // The last one first, and each of them once.
                for step in Vec::into_iter(gone).rev() {
                    let Some(at) = back.iter().position(|id| *id == step.thread) else { continue };
                    back.remove(at);
                    match step.was {
                        Was::Filed { before, .. } => before.put(&mut self.store.state, &step.thread),
                        Was::Thrown(thrown) => self.bring_draft(&step.thread, thrown),
                    }
                }
                FIRST.store(self.undone().is_some(), Ordering::Relaxed);
                self.persist();
                return again.map_or(Task::none(), |id| self.update_inner(Msg::SelectThread(id)));
            }
            UndoMsg::Over(round) if round == self.undos.round => {
                self.undos.steps.clear();
                stand_back();
            }
            UndoMsg::Over(_) => {}
        }
        Task::none()
    }

    /// The line at the foot of the sidebar.
    pub(crate) fn undo_notice<'a>(&self, t: Tokens) -> Option<El<'a>> {
        let (deed, steps) = self.undone()?;
        let many = steps.len();
        let words = |words: String, ink: Color| text(words).size(t.s(11.0)).line_height(iced::widget::text::LineHeight::Absolute(t.s(16.0).into())).color(ink).wrapping(uifont::Wrapping::None);
        let what = if deed == Deed::Discarded { "draft" } else { "thread" };
        let said = format!("{} {many} {what}{},", deed.word(), if many == 1 { "" } else { "s" });
        let back = button(words(format!("{}+Z to undo", crate::keys::COMMAND), t.sidebar_foreground).font(uifont::medium())).padding([0, 3]).on_press(Msg::Undo(UndoMsg::Back)).style(|_, _| button::Style::default());
        let line = row![words(said, t.sidebar_muted), crate::anim::hover(back, t.row_hover, 4.0)].spacing(1).align_y(Alignment::Center);
        let edge = t.sidebar_line;
        let notice = container(line).padding([6, 8]).width(iced::Length::Fill).style(move |_| surface(Color::TRANSPARENT, edge, 8.0));
        Some(container(notice).padding([4, 8]).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thread_menu::MenuMsg;
    use polaris_core::model::{Message, ProviderKind, now_secs};

    #[test]
    fn what_was_done_to_threads_can_be_taken_back() {
        crate::alone::run("undo::tests::in_the_app");
    }

    #[ignore = "what_was_done_to_threads_can_be_taken_back runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        let project = app.store.add_project(&work).unwrap();
        let ids: Vec<String> = (0..3).map(|_| app.store.add_thread(&project, ProviderKind::Claude).unwrap()).collect();
        for id in &ids {
            app.store.thread_mut(id).unwrap().messages.push(Message::User { text: "hi".into(), attachments: vec![], at: None, steer: false });
        }
        let filed = |app: &App| ids.iter().map(|id| app.thread(id).map(|th| (th.settled, th.snoozed_until.is_some(), th.archived.is_some())).unwrap()).collect::<Vec<_>>();
        let told = |app: &App| app.undone().map(|(deed, steps)| (deed, steps.len()));
        let nothing = (None, false, false);

        let until = now_secs() + 3600;
        drop(app.update(Msg::Snooze(ids[0].clone(), until)));
        assert!(told(&app) == Some((Deed::Snoozed, 1)) && comes_first());
        // Settling two of them, one of which was snoozed: both go back at once, that one to its snooze.
        drop(app.update(Msg::Settle(ids[0].clone(), true)));
        drop(app.update(Msg::Settle(ids[1].clone(), true)));
        assert_eq!((told(&app), filed(&app)[0]), (Some((Deed::Settled, 2)), (Some(true), false, false)));
        let round = app.undos.round;
        drop(app.update(Msg::Undo(UndoMsg::Back)));
        assert_eq!(filed(&app), [(None, true, false), nothing, nothing]);
        assert_eq!(told(&app), Some((Deed::Snoozed, 1)), "then the one before that can go back");
        drop(app.update(Msg::Undo(UndoMsg::Back)));
        assert!(filed(&app)[0] == nothing && told(&app).is_none() && !comes_first());

        // What was filed anew by other means has no part in it any more.
        drop(app.update(Msg::Settle(ids[1].clone(), true)));
        drop(app.update(Msg::Settle(ids[2].clone(), true)));
        drop(app.update(Msg::Settle(ids[1].clone(), false)));
        assert_eq!(told(&app), Some((Deed::Settled, 1)));
        // The time of an earlier one ends nothing.
        drop(app.update(Msg::Undo(UndoMsg::Over(round))));
        assert_eq!(told(&app), Some((Deed::Settled, 1)));
        drop(app.update(Msg::Undo(UndoMsg::Over(app.undos.round))));
        assert!(told(&app).is_none() && !comes_first());
        drop(app.update(Msg::Undo(UndoMsg::Back)));
        assert_eq!(filed(&app)[2], (Some(true), false, false), "it is too late");

        // One that is on screen makes room for the next one in the sidebar, and comes back with it.
        for (i, id) in ids.iter().enumerate() {
            let th = app.store.thread_mut(id).unwrap();
            (th.settled, th.updated_at) = (None, now_secs() - i as u64);
        }
        let here = |app: &App| app.active_thread.as_ref().and_then(|on| ids.iter().position(|id| id == on));
        drop(app.update(Msg::SelectThread(ids[1].clone())));
        drop(app.update(Msg::Snooze(ids[1].clone(), until)));
        assert_eq!(here(&app), Some(2));
        drop(app.update(Msg::Undo(UndoMsg::Back)));
        assert_eq!((here(&app), filed(&app)[1]), (Some(1), nothing));
        drop(app.update(Msg::Settle(ids[2].clone(), true)));
        assert_eq!(here(&app), Some(1), "that one was not on screen");
        drop(app.update(Msg::ThreadMenu(MenuMsg::Archive(ids[1].clone(), true))));
        assert_eq!((here(&app), filed(&app)[1]), (Some(0), (None, false, true)));
        // The last one leaves a new thread of its project behind.
        drop(app.update(Msg::Settle(ids[0].clone(), true)));
        assert!(here(&app).is_none() && app.thread(app.active_thread.as_deref().unwrap()).is_some_and(|th| th.messages.is_empty() && th.project_id == project));
        // Somebody who went on to another thread stays there.
        drop(app.update(Msg::SelectThread(ids[2].clone())));
        drop(app.update(Msg::Undo(UndoMsg::Back)));
        assert_eq!((here(&app), filed(&app)[0]), (Some(2), nothing));
    }
}
