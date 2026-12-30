//! The checkpoint that a thread's menu saves by hand, and the way back to it
//! (`polaris_core::checkpoint`). On a big project git takes its time for both, out of sight.

use crate::app::*;
use crate::notes::Tone;
use crate::thread_menu::MenuPage;
use iced::Task;
use polaris_core::checkpoint as cp;

#[derive(Clone, Debug)]
pub enum CheckpointMsg {
    Save(String),
    Saved(Result<(), String>),
    Restore(String),
    /// The files are as they were, there was no checkpoint, or it could not be done.
    Restored(String, Result<bool, String>),
}

/// The files as they were before the last restore.
fn backup_of(thread: &str) -> String {
    cp::ref_for(thread, "safety")
}

async fn aside<T: Send + 'static>(work: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(work).await.map_err(|e| e.to_string())?.map_err(|e| format!("{e:#}"))
}

impl App {
    pub(crate) fn checkpoint_update(&mut self, msg: CheckpointMsg) -> Task<Msg> {
        match msg {
            CheckpointMsg::Save(id) => {
                self.thread_menu = None;
                let Some(dir) = self.quiet_dir(&id) else { return Task::none() };
                return Task::perform(aside(move || cp::capture(&dir, &cp::ref_for(&id, "manual"))), |end| Msg::Checkpoint(CheckpointMsg::Saved(end)));
            }
            CheckpointMsg::Saved(end) => match end {
                Ok(()) => self.say(Tone::Good, "Checkpoint saved", ""),
                Err(why) => self.failed("Could not save a checkpoint", why),
            },
            CheckpointMsg::Restore(id) => {
                // The menu asked once more.
                if !self.thread_menu.take().is_some_and(|menu| menu.page == MenuPage::Restore && menu.thread_id == id) {
                    return Task::none();
                }
                let Some(dir) = self.quiet_dir(&id) else { return Task::none() };
                let of = id.clone();
                let back = aside(move || cp::restore(&dir, &cp::ref_for(&of, "manual"), &backup_of(&of)));
                let of = id.clone();
                let (task, work) = Task::perform(back, move |end| Msg::Checkpoint(CheckpointMsg::Restored(of.clone(), end))).abortable();
                // No agent is to begin in files that are on their way.
                self.scripts.wait_for_files(&id, work);
                return task;
            }
            CheckpointMsg::Restored(id, end) => {
                self.scripts.files_are_back(&id);
                match end {
                    Ok(true) => self.say(Tone::Good, "Checkpoint restored", format!("The files as they were are saved at {}.", backup_of(&id))),
                    Ok(false) => self.say(Tone::Info, "There is no checkpoint yet", "Save one first."),
                    Err(why) => self.failed("Could not restore the checkpoint", why),
                }
                return Task::batch([self.refresh_git(), self.queue_next(&id)]);
            }
        }
        Task::none()
    }

    /// The thread's folder, if no agent is at work in it.
    fn quiet_dir(&mut self, id: &str) -> Option<std::path::PathBuf> {
        let dir = self.thread_dir(id)?;
        let busy = self.at_work().any(|k| self.thread_dir(k).as_ref() == Some(&dir)) || self.scripts.holds(id);
        if busy {
            self.say(Tone::Warn, "An agent is at work in this checkout", "Wait for it to finish.");
        }
        (!busy).then_some(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Page;
    use crate::thread_menu::MenuMsg;
    use polaris_core::model::{Message, ProviderKind, Queued, Submodules};
    use polaris_core::queue::Mode;
    use std::path::Path;

    #[test]
    fn git_works_out_of_sight_and_messages_wait_for_it() {
        crate::alone::run_with_git("checkpoints::tests::in_the_app");
    }

    #[ignore = "`git_works_out_of_sight_and_messages_wait_for_it` runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let git = |at: &Path, args: &[&str]| {
            let out = polaris_core::platform::cmd("git").arg("-C").arg(at).args(["-c", "user.name=T", "-c", "user.email=t@example.com"]).args(args).output().unwrap();
            assert!(out.status.success(), "{args:?}");
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        let repo = dir.join("harbor");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(repo.join("piers.txt"), "three\n").unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "first"]);

        let (mut app, _) = App::new();
        app.window = iced::Size::new(1200.0, 800.0);
        let project = app.store.add_project(&repo).unwrap();
        let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        app.store.thread_mut(&id).unwrap().title = "Count the piers".into();
        app.page = Page::Chat;
        drop(app.update(Msg::SelectThread(id.clone())));
        let say = |words: &str| Queued { text: words.to_owned(), ..Queued::default() };
        let said = |app: &App| app.thread(&id).unwrap().messages.iter().filter_map(|m| if let Message::User { text, .. } = m { Some(text.clone()) } else { None }).collect::<Vec<_>>();

        // Restoring takes a second click, and says so where there is nothing to go back to.
        let restore = async |app: &mut App| {
            let before = app.notes.latest();
            drop(app.update(Msg::ThreadMenu(MenuMsg::Open(id.clone(), MenuPage::Checkpoint))));
            drop(app.update(Msg::Checkpoint(CheckpointMsg::Restore(id.clone()))));
            assert!(!app.scripts.holds(&id), "it was not asked for twice");
            drop(app.update(Msg::ThreadMenu(MenuMsg::Open(id.clone(), MenuPage::Checkpoint))));
            drop(app.update(Msg::ThreadMenu(MenuMsg::Page(MenuPage::Restore))));
            let task = app.update(Msg::Checkpoint(CheckpointMsg::Restore(id.clone())));
            assert!(app.scripts.holds(&id));
            crate::alone::see_through(app, task).await;
            assert!(!app.scripts.holds(&id));
            app.notes.title_after(before).map(str::to_owned)
        };
        assert_eq!(restore(&mut app).await.as_deref(), Some("There is no checkpoint yet"));
        let (before, task) = (app.notes.latest(), app.update(Msg::Checkpoint(CheckpointMsg::Save(id.clone()))));
        crate::alone::see_through(&mut app, task).await;
        assert_eq!(app.notes.title_after(before), Some("Checkpoint saved"));
        std::fs::write(repo.join("piers.txt"), "four\n").unwrap();
        assert_eq!(restore(&mut app).await.as_deref(), Some("Checkpoint restored"));
        assert_eq!(std::fs::read_to_string(repo.join("piers.txt")).unwrap().trim(), "three");

        // The window goes on while a worktree is made. The first message goes when it is there.
        let task = app.update(Msg::CreateWorktree(id.clone()));
        assert!(app.scripts.holds(&id) && app.thread(&id).unwrap().worktree.is_none() && !app.movable(&id));
        let (sent, _) = app.send_in(&id, &say("go on"), Mode::Queue);
        assert!(said(&app).is_empty());
        crate::alone::see_through(&mut app, Task::batch([task, sent])).await;
        let made = app.thread(&id).unwrap().worktree.clone().unwrap();
        assert_eq!((made.branch.as_str(), made.base.as_deref(), said(&app).first().map(String::as_str)), ("polaris/count-the-piers", Some("main"), Some("go on")));
        assert!(made.path.join("piers.txt").is_file() && !app.scripts.holds(&id));

        // One that nobody waits for any more leaves nothing behind.
        let other = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        app.store.thread_mut(&other).unwrap().title = "Never mind".into();
        let task = app.update(Msg::CreateWorktree(other.clone()));
        drop(app.update(Msg::Script(crate::scripts::ScriptMsg::Cancel(other.clone()))));
        crate::alone::see_through(&mut app, task).await;
        for _ in 0..200 {
            if git(&repo, &["branch", "--list", "polaris/never-mind"]).is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!((git(&repo, &["branch", "--list", "polaris/never-mind"]).as_str(), app.thread(&other).unwrap().worktree.is_none()), ("", true));
        assert_eq!(git(&repo, &["worktree", "list"]).lines().count(), 2);

        // A new one begins at what the remote has meanwhile. A submodule that cannot be had is told,
        // and the thread has its worktree all the same.
        git(&dir, &["clone", "-q", "--bare", "harbor", "server"]);
        git(&repo, &["remote", "add", "origin", "../server"]);
        git(&repo, &["fetch", "-q"]);
        git(&repo, &["branch", "-q", "--set-upstream-to=origin/main"]);
        git(&dir, &["clone", "-q", "server", "other"]);
        let theirs = dir.join("other");
        std::fs::write(theirs.join("boats.txt"), "two\n").unwrap();
        std::fs::write(theirs.join(".gitmodules"), "[submodule \"cranes\"]\n\tpath = cranes\n\turl = ../nowhere\n").unwrap();
        let head = git(&theirs, &["rev-parse", "HEAD"]);
        git(&theirs, &["update-index", "--add", "--cacheinfo", &format!("160000,{head},cranes")]);
        git(&theirs, &["add", "boats.txt", ".gitmodules"]);
        git(&theirs, &["commit", "-q", "-m", "boats"]);
        git(&theirs, &["push", "-q"]);
        for (title, which, told) in [("With cranes", Submodules::Recursive, "The worktree lacks its submodules"), ("Without them", Submodules::None, "Worktree created")] {
            drop(app.update(Msg::Set(crate::app::Set::Submodules(which))));
            let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
            app.store.thread_mut(&id).unwrap().title = title.into();
            let (before, task) = (app.notes.latest(), app.update(Msg::CreateWorktree(id.clone())));
            crate::alone::see_through(&mut app, task).await;
            assert_eq!(app.notes.title_after(before), Some(told), "{title}");
            let made = app.thread(&id).unwrap().worktree.clone().unwrap();
            assert!(made.path.join("boats.txt").is_file(), "{title}");
        }
    }
}
