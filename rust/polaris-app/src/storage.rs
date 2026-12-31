//! Cleaning up after threads (Settings → Storage; `StorageSettings.tsx`): when it happens, and the
//! way back for a thread that goes on after its worktree went. What may go is decided in
//! `polaris_core::storage`.

use crate::app::{App, Msg};
use crate::settings_view::{Days, card, setting_row, sw};
use crate::sidebar::Status;
use crate::theme::Tokens;
use crate::ui;
use crate::uifont::text;
use crate::view::{El, ago, ghost_pick};
use iced::Task;
use polaris_core::model::{Thread, WorktreeRef, now_secs};
use polaris_core::storage::{self as rules, Known, Rules, Spare, Tenant};
use polaris_core::worktree;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

/// Seconds from the start of the app to the first clean-up, from one to the next, and from a change
/// that calls for one: long enough to take back a switch.
const FIRST: u64 = 60;
const EVERY: u64 = 3600;
const SOON: u64 = 10;

#[derive(Clone, Debug)]
pub enum StorageMsg {
    Rules(Rules),
    /// What can go by these rules, as things were when it was looked for.
    Found(Rules, Vec<Spare>),
    /// How many worktrees, and pictures and recordings of pages, went.
    Done(usize, usize),
}

/// The worktrees that threads want to keep while a clean-up is at work. Whoever moves one holds it.
type Kept = Arc<Mutex<Vec<PathBuf>>>;

#[derive(Default)]
pub struct Storage {
    /// When it is time for the next clean-up. 0: not told yet.
    due: u64,
    busy: bool,
    /// The worktrees that it is removing.
    going: Vec<PathBuf>,
    kept: Kept,
    /// When something went last, and how much of what.
    last: Option<(u64, usize, usize)>,
}

/// `2 worktrees and 1 picture`.
fn told(trees: usize, files: usize) -> String {
    let count = |n: usize, one: &str| (n > 0).then(|| format!("{n} {one}{}", if n == 1 { "" } else { "s" }));
    [count(trees, "worktree"), count(files, "file")].into_iter().flatten().collect::<Vec<_>>().join(" and ")
}

impl App {
    pub(crate) fn storage_update(&mut self, msg: StorageMsg) -> Task<Msg> {
        match msg {
            StorageMsg::Rules(rules) => {
                self.store.state.settings.cleanup = rules;
                self.persist();
                self.storage_soon();
            }
            StorageMsg::Found(by, found) => {
                self.storage.busy = false;
                if by != self.settings().cleanup {
                    return Task::none();
                }
                let known = self.places_known();
                let go: Vec<Spare> = found.into_iter().filter(|spare| known.still(spare)).collect();
                if go.is_empty() && by.pictures.is_none() {
                    return Task::none();
                }
                self.storage.busy = true;
                self.storage.going = go.iter().map(|spare| spare.path.clone()).collect();
                self.storage.kept = Kept::default();
                let (kept, pages) = (self.storage.kept.clone(), polaris_core::store::home_dir().join("browser"));
                let work = move || {
                    let goes = |spare: &&Spare| {
                        let kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
                        !kept.contains(&spare.path) && rules::put_away(spare).is_ok()
                    };
                    let old = |days| ["pictures", "recordings"].map(|dir| rules::clear_old(&pages.join(dir), days, now_secs())).iter().sum();
                    (go.iter().filter(goes).count(), by.pictures.map_or(0, old))
                };
                return Task::perform(tokio::task::spawn_blocking(work), |went| {
                    let (trees, pictures) = went.unwrap_or_default();
                    Msg::Storage(StorageMsg::Done(trees, pictures))
                });
            }
            StorageMsg::Done(trees, pictures) => {
                self.storage.busy = false;
                self.storage.going.clear();
                if trees + pictures > 0 {
                    self.storage.last = Some((now_secs(), trees, pictures));
                }
            }
        }
        Task::none()
    }

    /// Something happened that a rule is about.
    pub(crate) fn storage_soon(&mut self) {
        self.storage.due = now_secs() + SOON;
    }

    /// Looks for what can go, when it is time. It is called every few seconds.
    pub(crate) fn storage_tick(&mut self) -> Task<Msg> {
        let (now, rules) = (now_secs(), self.settings().cleanup.clone());
        if self.storage.due == 0 {
            self.storage.due = now + FIRST;
        }
        // A thread that this version cannot read may have a worktree, too.
        if rules.is_default() || self.storage.busy || now < self.storage.due || self.store.left_out().is_some() {
            return Task::none();
        }
        (self.storage.due, self.storage.busy) = (now + EVERY, true);
        let look = rules::spare(polaris_core::store::home_dir().join("worktrees"), rules.clone(), self.places_known(), now);
        Task::perform(look, move |found| Msg::Storage(StorageMsg::Found(rules.clone(), found)))
    }

    /// The threads that have a worktree, and the folders that somebody is in. A thread that goes on
    /// by itself, or with one click of the user's, is in its worktree, and so is one on screen.
    fn places_known(&self) -> Known {
        let state = &self.store.state;
        let mut busy: Vec<PathBuf> = state.projects.iter().filter(|p| p.remote.is_none()).map(|p| p.path.clone()).collect();
        busy.extend(self.term_dirs());
        let by_itself = |t: &Thread| state.tasks.iter().any(|task| task.same_thread && task.thread_id.as_ref() == Some(&t.id));
        let idle = |t: &Thread| t.queued.is_empty() && !self.scripts.sets_up(&t.id) && !by_itself(t) && matches!(self.status_told(t), None | Some(Status::Done | Status::Failed));
        let mut tenants: Vec<Tenant> = vec![];
        for lead in state.threads.iter().filter(|t| t.lead.is_none()) {
            let crew = state.crew(&lead.id);
            let (last, stays) = (crew.iter().map(|t| t.updated_at).max().unwrap_or_default(), self.in_sight(&lead.id) || !crew.iter().all(|t| idle(t)));
            // The agents of a thread share its worktree.
            let mut theirs: Vec<&WorktreeRef> = vec![];
            for w in crew.iter().filter_map(|t| t.worktree.as_ref()) {
                if !theirs.iter().any(|other| other.path == w.path) {
                    theirs.push(w);
                }
            }
            for w in theirs {
                if stays {
                    busy.push(w.path.clone());
                }
                tenants.push(Tenant { path: w.path.clone(), branch: w.branch.clone(), last });
            }
        }
        Known { tenants, busy }
    }

    /// The thread's worktree is not there, or will not be in a moment.
    pub(crate) fn worktree_away(&self, thread: &Thread) -> bool {
        let here = self.project(&thread.project_id).is_some_and(|p| p.remote.is_none());
        here && thread.worktree.as_ref().is_some_and(|w| self.storage.going.contains(&w.path) || !w.path.exists())
    }

    /// Makes it again, and says what is wrong with its submodules.
    pub(crate) fn worktree_again(&self, repo: PathBuf, w: WorktreeRef) -> impl Future<Output = Result<Option<String>, String>> + Send + 'static {
        let (kept, modules) = (self.storage.kept.clone(), self.settings().worktree_submodules);
        async move {
            let work = move || {
                {
                    let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
                    kept.push(w.path.clone());
                    // The clean-up may not have come to it yet.
                    if w.path.join(".git").is_file() {
                        return Ok(None);
                    }
                    worktree::bring_back(&repo, &w.path, &w.branch).map_err(|e| format!("{e:#}"))?;
                }
                Ok(worktree::fill(&repo, &w.path, modules).err().map(|e| format!("{e:#}")))
            };
            tokio::task::spawn_blocking(work).await.unwrap_or_else(|e| Err(e.to_string()))
        }
    }

    /// The rules on the Storage page.
    pub(crate) fn storage_cards<'a>(&'a self, t: Tokens) -> [El<'a>; 2] {
        let now = &self.settings().cleanup;
        let set = |change: fn(&mut Rules, bool)| {
            let now = now.clone();
            move |on| {
                let mut rules = now.clone();
                change(&mut rules, on);
                Msg::Storage(StorageMsg::Rules(rules))
            }
        };
        let after = |days: Option<u32>, change: fn(&mut Rules, Option<u32>)| -> El<'a> {
            let (now, days) = (now.clone(), days.unwrap_or(0));
            // Another number can be in the file.
            let mut all = vec![0, 1, 3, 8, 14, 30, 90, 365];
            if !all.contains(&days) {
                all.push(days);
                all.sort_unstable();
            }
            ghost_pick(t, all.into_iter().map(Days).collect::<Vec<_>>(), Some(Days(days)), move |d: Days| {
                let mut rules = now.clone();
                change(&mut rules, (d.0 > 0).then_some(d.0));
                Msg::Storage(StorageMsg::Rules(rules))
            })
            .into()
        };
        let last = self.storage.last.map(|(at, trees, pictures)| -> El<'a> {
            let when = ago(at);
            let when = if when == "now" { "just now".to_owned() } else { format!("{when} ago") };
            text(format!("Removed {} {when}", told(trees, pictures))).size(t.s(12.0)).color(t.muted_foreground).into()
        });
        [
            ui::group(
                t,
                "Worktrees",
                last,
                ui::rows(t, vec![
                    setting_row(t, "Delete worktrees with deleted threads", "Remove worktrees whose thread was deleted. One with changes or files that are not committed is kept.", sw(t, now.deleted, set(|r, on| r.deleted = on))),
                    setting_row(t, "Delete inactive worktrees", "Remove worktrees whose thread was not active for this long. Branches and threads are kept, and the next message makes the worktree again.", after(now.idle, |r, days| r.idle = days)),
                    setting_row(t, "Delete merged worktrees", "Remove worktrees whose pull request is merged and whose commits are in the default branch.", sw(t, now.merged, set(|r, on| r.merged = on))),
                    setting_row(t, "Delete unchanged worktrees", "Remove worktrees with no commits beyond the default branch.", sw(t, now.unchanged, set(|r, on| r.unchanged = on))),
                ]),
            ),
            card(
                t,
                Some("Browser"),
                vec![setting_row(t, "Delete old screenshots and recordings", "Remove those that were made in the browser after this long. Links to them stop working.", after(now.pictures, |r, days| r.pictures = days))],
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Page, Sent};
    use polaris_core::model::{Message, ProviderKind, Queued};
    use polaris_core::queue::Mode;
    use std::path::Path;

    #[test]
    fn it_says_what_went() {
        assert_eq!([(1, 0), (0, 2), (3, 1)].map(|(trees, pictures)| told(trees, pictures)), ["1 worktree", "2 files", "3 worktrees and 1 file"]);
    }

    #[test]
    fn a_worktree_goes_and_comes_back_with_its_thread() {
        crate::alone::run_with_git("storage::tests::in_the_app");
    }

    #[ignore = "a_worktree_goes_and_comes_back_with_its_thread runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let git = |at: &Path, args: &[&str]| assert!(polaris_core::platform::cmd("git").arg("-C").arg(at).args(["-c", "user.name=T", "-c", "user.email=t@example.com"]).args(args).status().unwrap().success(), "{args:?}");
        let repo = dir.join("harbor");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "first"]);

        let (mut app, _) = App::new();
        app.window = iced::Size::new(1200.0, 800.0);
        let project = app.store.add_project(&repo).unwrap();
        // Two threads with worktrees that were quiet for nine days. The second one is on screen.
        let long_ago = now_secs() - 9 * 86_400;
        let [quiet, seen] = ["quiet", "seen"].map(|name| {
            let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
            let made = worktree::create(&app.project(&project).unwrap().path, &polaris_core::store::home_dir().join("worktrees"), "polaris", name, None).unwrap();
            let t = app.store.thread_mut(&id).unwrap();
            (t.updated_at, t.worktree) = (long_ago, Some(WorktreeRef { path: made.path.clone(), branch: made.branch, base: None }));
            (id, made.path)
        });
        app.page = Page::Chat;
        drop(app.update(Msg::SelectThread(seen.0.clone())));
        app.store.thread_mut(&seen.0).unwrap().updated_at = long_ago;

        // Nothing goes while no rule is on, and a rule has a moment to be taken back.
        let sweep = async |app: &mut App| {
            app.storage.due = 1;
            let task = app.storage_tick();
            crate::alone::see_through(app, task).await;
        };
        sweep(&mut app).await;
        assert!(quiet.1.exists());
        drop(app.update(Msg::Storage(StorageMsg::Rules(Rules { idle: Some(8), ..Rules::default() }))));
        assert!(app.storage.due > now_secs() + SOON / 2);
        sweep(&mut app).await;
        assert_eq!((quiet.1.exists(), seen.1.exists()), (false, true));
        assert_eq!(app.storage.last.map(|(_, trees, _)| trees), Some(1));
        assert!(app.worktree_away(app.thread(&quiet.0).unwrap()) && !app.worktree_away(app.thread(&seen.0).unwrap()));

        // Its thread goes on: the message waits until the folder is there again.
        let say = |words: &str| Queued { text: words.to_owned(), ..Queued::default() };
        let said = |app: &App| app.thread(&quiet.0).unwrap().messages.iter().filter_map(|m| if let Message::User { text, .. } = m { Some(text.clone()) } else { None }).collect::<Vec<_>>();
        let (task, sent) = app.send_in(&quiet.0, &say("go on"), Mode::Queue);
        assert!(matches!(sent, Sent::Waits) && said(&app).is_empty());
        let (second, sent) = app.send_in(&quiet.0, &say("and then"), Mode::Queue);
        assert!(matches!(sent, Sent::Waits));
        crate::alone::see_through(&mut app, Task::batch([task, second])).await;
        assert!(quiet.1.join(".git").is_file());
        assert_eq!(said(&app)[0], "go on", "they go in their order");

        // Without its branch there is no way back. What was to be sent is not lost.
        app.store.thread_mut(&quiet.0).unwrap().messages.clear();
        app.store.thread_mut(&quiet.0).unwrap().queued.clear();
        app.running.clear();
        worktree::remove(&repo, &quiet.1, true).unwrap();
        git(&repo, &["branch", "-q", "-D", "polaris/quiet"]);
        let (task, _) = app.send_in(&quiet.0, &say("once more"), Mode::Queue);
        crate::alone::see_through(&mut app, task).await;
        let t = app.thread(&quiet.0).unwrap();
        assert!(t.queue_held && t.queued[0].text == "once more" && !app.scripts.holds(&quiet.0) && said(&app).is_empty());

        // A deleted thread's worktree goes by a rule of its own.
        drop(app.update(Msg::DeleteThread(seen.0.clone())));
        sweep(&mut app).await;
        assert!(seen.1.exists());
        drop(app.update(Msg::Storage(StorageMsg::Rules(Rules { deleted: true, ..Rules::default() }))));
        sweep(&mut app).await;
        assert!(!seen.1.exists());
    }
}
