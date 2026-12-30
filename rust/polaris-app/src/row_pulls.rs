//! The pull requests of the threads in the sidebar: a mark on each row, and a thread is settled once
//! its pull request is merged or closed (`ThreadStatusIndicators.tsx`, `ThreadSettlementService.ts`).
//!
//! Only a thread with a worktree has one of its own. The others share the branch of the project's
//! folder, and the card beside the open thread tells about that one.

use crate::app::{App, Msg};
use crate::icons::icon;
use crate::pulls_view::{PrMsg, state_face};
use crate::theme::Tokens;
use crate::ui::{self, Position};
use crate::uifont::{Wrapping, text};
use crate::view::El;
use iced::widget::{button, container, row};
use iced::{Alignment, Task};
use polaris_core::model::{Message, Thread, now_secs};
use polaris_core::own_pull::{self, Mark};
use polaris_core::settle::Place;
use polaris_core::{ship, worktree};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How long an answer holds.
const RESTS: Duration = Duration::from_secs(180);
/// And when something happened in the project meanwhile.
const AGAIN: Duration = Duration::from_secs(20);
/// Before a server is asked again that gave no answer: nobody is signed in, or it is away.
const REFUSED: Duration = Duration::from_secs(900);
/// How many threads of a project are asked about, the latest first.
const MOST: usize = 60;

/// The pull requests by the worktrees they come from.
pub type Marks = HashMap<PathBuf, Mark>;

#[derive(Default)]
pub struct RowPulls {
    /// By project: when it was asked about, and how long that holds.
    asked: HashMap<String, (Instant, Duration)>,
    /// One project is asked about at a time.
    asking: bool,
    marks: Marks,
}

impl RowPulls {
    /// Something happened in a project that can have changed its pull requests.
    pub(crate) fn stale(&mut self, project_id: &str) {
        if let Some((_, rest)) = self.asked.get_mut(project_id).filter(|(_, rest)| *rest == RESTS) {
            *rest = AGAIN;
        }
    }
}

/// Finds out about the worktrees of the project in `dir`, each with the branch it was made for.
async fn read(dir: PathBuf, project_id: String, trees: Vec<(PathBuf, String)>) -> Result<Marks, String> {
    let at = dir.clone();
    let look = move || {
        let repo = ship::home(&at)?;
        // An agent can have gone on to another branch. One that was put away is on its own.
        let on = |(tree, branch): (PathBuf, String)| {
            let branch = if tree.join(".git").exists() { worktree::on_branch(&tree)? } else { branch };
            Some((tree, branch))
        };
        Some((repo, trees.into_iter().filter_map(on).collect::<Vec<_>>()))
    };
    let (repo, on) = tokio::task::spawn_blocking(look).await.map_err(|e| e.to_string())?.ok_or("its server has no pull requests")?;
    let mut branches: Vec<String> = on.iter().map(|(_, branch)| branch.clone()).collect();
    branches.sort();
    branches.dedup();
    let marks = own_pull::of_branches(&dir, &project_id, &branches, &repo).await.map_err(|e| format!("{e:#}"))?;
    Ok(on.into_iter().filter_map(|(tree, branch)| Some((tree, marks.get(&branch)?.clone()))).collect())
}

/// When the user last wrote something to an agent.
fn said(agent: &Thread) -> Option<u64> {
    agent.messages.iter().rev().find_map(|m| match m {
        Message::User { at, .. } => Some(at.unwrap_or(agent.updated_at)),
        _ => None,
    })
}

impl App {
    /// Every few seconds while the window is in use: asks about the next project whose answer is old.
    pub(crate) fn row_pulls_beat(&mut self) -> Task<Msg> {
        if !self.focused || self.row_pulls.asking {
            return Task::none();
        }
        let mut trees: HashMap<&str, Vec<(u64, &Thread)>> = HashMap::new();
        for th in self.store.state.threads.iter().filter(|th| th.lead.is_none() && th.archived.is_none() && th.worktree.is_some()) {
            trees.entry(&th.project_id).or_default().push((th.updated_at, th));
        }
        let due = |id: &str| self.row_pulls.asked.get(id).is_none_or(|(at, rest)| at.elapsed() >= *rest);
        let next = self.store.state.projects.iter().filter(|p| !p.hidden && p.remote.is_none() && due(&p.id)).find_map(|p| Some((p, trees.remove(p.id.as_str())?)));
        let Some((project, mut threads)) = next else { return Task::none() };
        threads.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        let trees: Vec<(PathBuf, String)> = threads.into_iter().take(MOST).filter_map(|(_, th)| th.worktree.as_ref()).map(|w| (w.path.clone(), w.branch.clone())).collect();
        let (id, dir) = (project.id.clone(), project.path.clone());
        self.row_pulls.asking = true;
        self.row_pulls.asked.insert(id.clone(), (Instant::now(), RESTS));
        let of: Vec<PathBuf> = trees.iter().map(|(tree, _)| tree.clone()).collect();
        Task::perform(read(dir, id.clone(), trees), move |marks| Msg::RowPulls(id.clone(), of.clone(), marks))
    }

    /// The answer about these worktrees of a project.
    pub(crate) fn row_pulls_read(&mut self, project_id: &str, trees: &[PathBuf], marks: Result<Marks, String>) {
        self.row_pulls.asking = false;
        match marks {
            Ok(marks) => {
                self.row_pulls.marks.retain(|tree, _| !trees.contains(tree));
                self.row_pulls.marks.extend(marks);
                self.settle_done();
            }
            // They stay as they were.
            Err(_) => drop(self.row_pulls.asked.insert(project_id.to_owned(), (Instant::now(), REFUSED))),
        }
    }

    /// The pull request of a thread's own branch.
    pub(crate) fn mark_of(&self, th: &Thread) -> Option<&Mark> {
        self.row_pulls.marks.get(&th.worktree.as_ref()?.path)
    }

    /// Settles the threads that are done with their pull request.
    fn settle_done(&mut self) {
        let now = now_secs();
        let done: Vec<String> = self.store.state.threads.iter().filter(|th| self.is_done(th, now)).map(|th| th.id.clone()).collect();
        for id in &done {
            if let Some(th) = self.store.thread_mut(id) {
                th.revive();
                th.settled = Some(true);
            }
        }
        if !done.is_empty() {
            self.persist();
        }
    }

    /// Whether a thread's pull request is over and nothing goes on there any more, or waits. One that
    /// the user pinned, took out of the settled ones, or that is not to settle by itself, stays.
    fn is_done(&self, th: &Thread, now: u64) -> bool {
        let Some(mark) = self.mark_of(th).filter(|_| th.lead.is_none() && th.settled.is_none() && !th.stays) else { return false };
        let crew = self.store.state.crew(&th.id);
        let rests = |a: &&Thread| {
            let busy = self.running.contains_key(&a.id) || !self.works(&a.id).is_empty();
            let waits = self.waits_for(&a.id).is_some() || self.plan_waiting(a).is_some() || !a.queued.is_empty() || a.resume_at.is_some();
            // What ended while its agent was at work is news first, until somebody looks.
            let news = a.unread && mark.ended.is_some_and(|at| at <= a.updated_at);
            !busy && !waits && !news
        };
        mark.settles(crew.iter().filter_map(|a| said(a)).max().unwrap_or(th.updated_at), self.settings().settle_merged)
            && crew.iter().all(rests)
            && self.begun(&th.id).is_none()
            && !self.store.state.is_pinned(&th.id)
            && self.place(th, now) == Place::Active
    }

    /// The mark of a thread's pull request on its row: how it stands, and its number. A press opens it.
    pub(crate) fn pull_mark<'a>(&self, t: Tokens, th: &Thread) -> Option<El<'a>> {
        let pull = &self.mark_of(th)?.pull;
        let (name, ink, state) = state_face(t, pull);
        let number = text(pull.number.to_string()).size(t.s(12.0)).color(ink).wrapping(Wrapping::None);
        let face = container(row![icon(name, t.s(12.0), ink), number].spacing(4).align_y(Alignment::Center)).center_y(t.s(14.0));
        let face = button(face).padding(0).on_press(Msg::Pr(PrMsg::Show(Box::new(pull.clone())))).style(|_, _| button::Style::default());
        Some(ui::tip(t, face, format!("{state} pull request: {}", pull.title), None, Position::Top))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::Size;
    use polaris_core::background::{Kind, Work};
    use polaris_core::model::{ProviderKind, Queued, WorktreeRef};
    use polaris_core::pulls::Pull;

    #[test]
    fn threads_are_marked_and_settle_with_their_pull_requests() {
        crate::alone::run("row_pulls::tests::in_the_app");
    }

    /// The pull request of a branch, which was over at `ended`.
    fn mark(number: u64, state: &str, ended: Option<u64>) -> Mark {
        let url = format!("https://github.com/harbor/app/pull/{number}");
        Mark { pull: Pull { number, url, title: "Count the piers".into(), state: state.into(), ..Pull::default() }, ended }
    }

    #[ignore = "threads_are_marked_and_settle_with_their_pull_requests runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        let app = &mut app;
        (app.window, app.focused) = (Size::new(1366.0, 768.0), true);
        let project = app.store.add_project(&work).unwrap();
        drop(app.update(Msg::Tick));
        assert!(!app.row_pulls.asking, "no thread has a worktree");

        // Each thread was written to at `then`, on a branch of its own.
        let then = now_secs() - 1000;
        let tree = |name: &str| dir.join("trees").join(name);
        let mut thread = |name: &str| {
            std::fs::create_dir_all(tree(name)).unwrap();
            std::fs::write(tree(name).join(".git"), "gitdir: elsewhere").unwrap();
            let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
            let th = app.store.thread_mut(&id).unwrap();
            (th.title, th.updated_at) = (name.to_owned(), then + 10);
            th.messages.push(Message::User { text: "Count them".into(), attachments: vec![], at: Some(then), steer: false });
            th.messages.push(Message::Assistant { text: "Five.".into(), at: Some(then + 10) });
            th.worktree = Some(WorktreeRef { path: tree(name), branch: format!("feature/{name}"), base: None });
            id
        };
        let names = ["open", "merged", "closed", "later", "pinned", "mine", "stays", "runs", "serves", "queued", "drafted", "news", "seen"];
        let ids: HashMap<&str, String> = names.into_iter().map(|name| (name, thread(name))).collect();
        app.store.thread_mut(&ids["mine"]).unwrap().settled = Some(false);
        app.store.thread_mut(&ids["stays"]).unwrap().stays = true;
        app.store.state.pin(&ids["pinned"], 0);
        app.store.thread_mut(&ids["queued"]).unwrap().queued.push(Queued { text: "And the docks".into(), ..Default::default() });
        app.store.thread_mut(&ids["drafted"]).unwrap().draft = "And then".into();
        // Its agent merged it in a turn whose end nobody has seen, and here the user did it after that.
        for (name, at) in [("news", then + 900), ("seen", then + 400)] {
            let th = app.store.thread_mut(&ids[name]).unwrap();
            (th.unread, th.updated_at) = (true, at);
        }
        app.work.insert(ids["serves"].clone(), vec![Work { id: "1".into(), kind: Kind::Command, about: "Dev server".into(), call: None }]);
        drop(app.start_turn(ids["runs"].clone(), "And the tides".into(), vec![]));
        assert!(app.running.contains_key(&ids["runs"]));

        // One without a worktree is on the branch of the project's folder, whatever the open one is on.
        let plain = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        let open = polaris_core::git::GitInfo { branch: Some("feature/open".into()), ..Default::default() };
        drop(app.update(Msg::GitLoaded(project.clone(), Some((open, Some("main".into()))))));
        assert_eq!([&plain, &ids["open"]].map(|id| app.branch_of(app.thread(id).unwrap()).unwrap()), ["main", "feature/open"]);
        assert!(app.mark_of(app.thread(&plain).unwrap()).is_none());

        // The project is asked about once, then not again before something happens in it.
        drop(app.update(Msg::Tick));
        assert!(app.row_pulls.asking);
        let asked = |app: &App| app.row_pulls.asked[&project].1;
        assert_eq!(asked(app), RESTS);
        let answer = |of: &[(&str, Mark)]| Ok(of.iter().map(|(name, mark)| (tree(name), mark.clone())).collect::<Marks>());
        let trees: Vec<PathBuf> = names.iter().map(|name| tree(name)).collect();
        let settled = |app: &App| names.into_iter().filter(|name| app.thread(&ids[name]).unwrap().settled == Some(true)).collect::<Vec<_>>();
        let over = |state: &str| mark(7, state, Some(then + 500));
        let all: Vec<(&str, Mark)> = names.into_iter().map(|name| (name, match name {
            "open" => mark(8, "open", None),
            "closed" => over("closed"),
            "later" => mark(7, "merged", Some(then - 500)),
            _ => over("merged"),
        })).collect();

        // Only closed ones settle while the setting is off.
        drop(app.update(Msg::Toggle(crate::app::Flag::SettleMerged)));
        drop(app.update(Msg::RowPulls(project.clone(), trees.clone(), answer(&all))));
        assert!(!app.row_pulls.asking);
        assert_eq!(settled(app), ["closed"]);
        drop(app.update(Msg::Toggle(crate::app::Flag::SettleMerged)));
        drop(app.update(Msg::RowPulls(project.clone(), trees.clone(), answer(&all))));
        assert_eq!(settled(app), ["merged", "closed", "seen"], "the others were written to since, or something is left to do there");
        assert_eq!(app.place(app.thread(&ids["merged"]).unwrap(), now_secs()), Place::Settled);

        // Once the rest is done, and the news was read, they follow.
        drop(app.update(Msg::Stop));
        app.finish_turn(&ids["runs"], false);
        assert_eq!(asked(app), AGAIN, "its agent can have made one");
        app.work.clear();
        app.store.thread_mut(&ids["queued"]).unwrap().queued.clear();
        app.store.thread_mut(&ids["drafted"]).unwrap().draft.clear();
        app.store.thread_mut(&ids["news"]).unwrap().unread = false;
        drop(app.update(Msg::RowPulls(project.clone(), trees.clone(), answer(&all))));
        assert_eq!(settled(app), ["merged", "closed", "serves", "queued", "drafted", "news", "seen"], "the turn was asked for after the merge");

        // Each has its mark, on its row, in its card, and a press opens the pull request.
        let t = app.tokens();
        assert!(names.iter().all(|name| app.pull_mark(t, app.thread(&ids[name]).unwrap()).is_some()));
        app.show_settled = true;
        let mut hand = crate::alone::Hand::new().await;
        hand.look(app);
        drop(app.update(Msg::Pr(PrMsg::Show(Box::new(over("merged").pull)))));
        assert_eq!((app.page.clone(), app.picked_pull().map(|p| p.number)), (crate::app::Page::PullRequests, Some(7)), "no list has it");
        hand.look(app);

        // One that has none any more loses its mark, and without an answer they stay.
        drop(app.update(Msg::RowPulls(project.clone(), vec![tree("open")], answer(&[]))));
        assert!(app.mark_of(app.thread(&ids["open"]).unwrap()).is_none());
        drop(app.update(Msg::RowPulls(project.clone(), trees, Err("offline".into()))));
        assert!(app.mark_of(app.thread(&ids["merged"]).unwrap()).is_some());
        assert_eq!(asked(app), REFUSED);
        app.row_pulls.stale(&project);
        assert_eq!(asked(app), REFUSED, "a server that refuses is left alone");
    }
}
