//! From one thread to another by a key: to the next one that waits for the user ("Review next",
//! also a button of the dashboard), and to the one above or below in the sidebar.

use crate::app::{App, Msg, Page};
use crate::dashboard::{needs_you, rank};
use crate::notes::Tone;
use crate::sidebar::Status;
use iced::Task;
use polaris_core::model::Thread;

/// What the toasts of it are about.
const TOPIC: &str = "next";

/// The one to open after `here`: the list's next, round its end, or its first where `here` is not
/// in it. `None`: `here` is the only one, or there is none.
fn after<'a>(waiting: &[&'a str], here: Option<&str>) -> Option<&'a str> {
    let at = here.and_then(|here| waiting.iter().position(|id| *id == here));
    let next = waiting.get(at.map_or(0, |at| (at + 1) % waiting.len())).copied();
    next.filter(|id| Some(*id) != here)
}

impl App {
    /// The thread whose row is above that of the one on screen (`by` is -1), or below it (1)
    /// (`resolveAdjacentThreadId` in the Electron app). From elsewhere: the last one, or the first.
    pub(crate) fn thread_beside(&self, by: isize) -> Option<String> {
        let rows: Vec<&Thread> = self.listing().drafts.into_iter().map(|(th, _)| th).chain(self.thread_rows()).collect();
        let here = self.active_lead().filter(|_| self.page == Page::Chat).and_then(|id| rows.iter().position(|th| th.id == id));
        let at = match here {
            Some(at) => at.checked_add_signed(by)?,
            None if by < 0 => rows.len().checked_sub(1)?,
            None => 0,
        };
        rows.get(at).map(|th| th.id.clone())
    }

    /// The threads the dashboard lists, the newest first. A new one in which nothing was sent is
    /// none yet.
    pub(crate) fn threads_in_sight(&self) -> Vec<&Thread> {
        let mut all: Vec<&Thread> = self.store.state.threads.iter().filter(|th| self.listed(th) && !self.unsent(th)).collect();
        all.sort_by_key(|th| std::cmp::Reverse(th.updated_at));
        all
    }

    /// What a thread has to tell: the state that comes first of those its agents are in.
    pub(crate) fn told(&self, thread: &Thread) -> Option<Status> {
        self.store.state.crew(&thread.id).into_iter().filter_map(|agent| self.status_told(agent)).min_by_key(|status| rank(*status))
    }

    /// The agents that wait for the user, in the order of the dashboard's list.
    fn waiting(&self) -> Vec<&Thread> {
        let agents = self.threads_in_sight().into_iter().flat_map(|th| self.store.state.crew(&th.id));
        let mut waiting: Vec<(u8, &Thread)> = agents.filter_map(|agent| Some((rank(self.status_told(agent).filter(|status| needs_you(*status))?), agent))).collect();
        waiting.sort_by_key(|(rank, _)| *rank);
        waiting.into_iter().map(|(_, agent)| agent).collect()
    }

    /// Whether any agent waits for the user.
    pub(crate) fn waits(&self) -> bool {
        !self.waiting().is_empty()
    }

    /// Opens the next thread that waits for the user, on the agent that does.
    pub(crate) fn review_next(&mut self) -> Task<Msg> {
        // A dialog stays, with what was typed into it. The palette is only there to pick from.
        if self.modal_open() && self.palette.is_none() {
            return Task::none();
        }
        let waiting: Vec<&str> = self.waiting().into_iter().map(|agent| agent.id.as_str()).collect();
        let here = self.active_thread.as_deref().filter(|_| self.page == Page::Chat);
        let (next, none) = (after(&waiting, here).map(str::to_owned), waiting.is_empty());
        (self.palette, self.popup) = (None, None);
        let Some(next) = next else {
            self.say_on(TOPIC, Tone::Info, if none { "No thread needs you" } else { "No other thread needs you" }, "");
            return Task::none();
        };
        self.hush(TOPIC);
        let lead = self.store.state.lead_of(&next).to_owned();
        self.crew_tab.insert(lead.clone(), next);
        self.update_inner(Msg::SelectThread(lead))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_one_is_the_one_after_this() {
        let waiting = ["a", "b", "c"];
        assert_eq!(after(&waiting, None), Some("a"), "from a page of its own, the first");
        assert_eq!(after(&waiting, Some("quiet")), Some("a"), "and from a thread that does not wait");
        assert_eq!(after(&waiting, Some("a")), Some("b"));
        assert_eq!(after(&waiting, Some("c")), Some("a"), "round the end");
        assert_eq!(after(&["a"], Some("a")), None, "it is on screen");
        assert_eq!(after(&["a"], Some("quiet")), Some("a"));
        assert_eq!(after(&[], Some("quiet")), None);
        assert_eq!(after(&[], None), None);
    }

    #[test]
    fn it_goes_from_one_to_the_next() {
        crate::alone::run("next_up::tests::in_the_app");
    }

    #[ignore = "it_goes_from_one_to_the_next runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        use crate::keys::Action;
        use polaris_core::model::ProviderKind;
        use polaris_core::provider::{Ask, AskKind};
        let Some(dir) = crate::alone::folder() else { return };
        let (mut app, _) = App::new();
        let project = |app: &mut App, name: &str| {
            std::fs::create_dir_all(dir.join(name)).unwrap();
            app.store.add_project(&dir.join(name)).unwrap()
        };
        let (harbor, away) = (project(&mut app, "harbor"), project(&mut app, "away"));
        // The later in this list, the newer.
        let mut threads = Vec::new();
        for (at, of) in [(1, &harbor), (2, &harbor), (3, &harbor), (4, &harbor), (5, &away)] {
            let id = app.store.add_thread(of, ProviderKind::Claude).unwrap();
            app.store.thread_mut(&id).unwrap().updated_at = at;
            threads.push(id);
        }
        let [question, helped, leave, quiet, hidden] = <[String; 5]>::try_from(threads).unwrap();
        let helper = app.store.add_thread(&harbor, ProviderKind::Codex).unwrap();
        app.store.thread_mut(&helper).unwrap().lead = Some(helped.clone());
        app.store.state.projects.iter_mut().find(|p| p.id == away).unwrap().hidden = true;
        app.page = Page::Dashboard;
        let press = |app: &mut App| {
            drop(app.update(Msg::Shortcut(Action::ReviewNext)));
            app.active_thread.clone().filter(|_| app.page == Page::Chat)
        };

        assert_eq!(press(&mut app), None);
        assert_eq!(app.notes.title_after(0), Some("No thread needs you"));
        assert!(!app.waits());

        let asks = |app: &mut App, id: &String, kind| drop(app.asks.insert(id.clone(), vec![Ask { kind, ..Default::default() }]));
        asks(&mut app, &question, AskKind::Questions);
        asks(&mut app, &helper, AskKind::Command);
        asks(&mut app, &leave, AskKind::Command);
        asks(&mut app, &hidden, AskKind::Command);
        // Leave comes before questions, the newer thread before the older, each on the agent that asks.
        let round = [&leave, &helper, &question, &leave].map(|id| Some(id.clone()));
        assert_eq!([(); 4].map(|_| press(&mut app)), round);
        assert_eq!(app.told(app.thread(&helped).unwrap()), Some(Status::Approval), "a thread is told by the agent that needs the user most");
        // From a thread that does not wait, and with the palette open, it begins with the first.
        drop(app.update(Msg::SelectThread(quiet)));
        drop(app.update(Msg::Palette(crate::palette::PaletteMsg::Toggle)));
        assert_eq!(press(&mut app), Some(leave.clone()));
        assert!(app.palette.is_none());
        // Not under a dialog.
        app.fresh_open = true;
        assert_eq!(press(&mut app), Some(leave.clone()));
        app.fresh_open = false;

        let last = app.notes.latest();
        app.asks.retain(|id, _| *id == leave);
        assert_eq!(press(&mut app), Some(leave));
        assert_eq!(app.notes.title_after(last), Some("No other thread needs you"));
    }
}
