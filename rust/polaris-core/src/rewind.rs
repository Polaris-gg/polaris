//! "Edit from here": a thread goes back to before one of its prompts (the Electron app's
//! `onRevertToTurnCount` and `CheckpointRollbackService`). The conversation is cut there and the
//! prompt returns to the composer; when asked, the files go back too, to a checkpoint taken as
//! that prompt's turn began (`checkpoint.rs`).
//!
//! The conversation part is `Store::rewind_thread`. Here: the checkpoint of a turn, how it is
//! taken, and when the files may go back.

use crate::checkpoint;
use crate::model::State;
use anyhow::{Result, bail};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

/// The Electron app's words when the folder is not the thread's alone
/// (`SHARED_WORKSPACE_RESTORE_MESSAGE`).
pub const SHARED: &str = "File restore requires an isolated worktree. This workspace may contain changes from another thread. Rewind the conversation without restoring files instead.";

/// No checkpoint was taken as the prompt's turn began: the folder is no git repository, the
/// prompt is older than this feature, or taking it took too long.
pub const NO_CHECKPOINT: &str = "No checkpoint of the files was taken before this message. Rewind the conversation without restoring files instead.";

/// How long a turn waits for its checkpoint.
pub const CAPTURE_LIMIT: Duration = Duration::from_secs(20);

/// Folders where a checkpoint was not done in time. Turns there begin without one for as long
/// as the app runs, so that the same long work is not started with every prompt.
static SLOW: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Default::default);

/// The checkpoint of a thread's folder as it was when the turn of the prompt sent at `sent`
/// (Unix seconds, the prompt's `at`) began. The time names it, so a prompt that leaves the
/// conversation can never lend its checkpoint to another one.
pub fn checkpoint_of(thread_id: &str, sent: u64) -> String {
    checkpoint::turn_ref(thread_id, sent as usize)
}

/// Takes the checkpoint `name` of `dir` before a turn begins, off the caller's thread, and says
/// whether it stands. One that is not done within `limit` is given up: the turn begins, and what
/// the capture writes when it does end is removed again, since the agent may have changed files
/// by then.
pub async fn capture_before(dir: PathBuf, name: String, limit: Duration) -> bool {
    if SLOW.lock().is_ok_and(|slow| slow.contains(&dir)) {
        return false;
    }
    let late = Arc::new(AtomicBool::new(false));
    let job = tokio::task::spawn_blocking({
        let (late, dir) = (late.clone(), dir.clone());
        move || match checkpoint::capture(&dir, &name) {
            Ok(()) if late.load(Ordering::SeqCst) => {
                checkpoint::delete(&dir, &[name]);
                false
            }
            done => done.is_ok(),
        }
    });
    match tokio::time::timeout(limit, job).await {
        Ok(done) => done.unwrap_or(false),
        Err(_) => {
            late.store(true, Ordering::SeqCst);
            if let Ok(mut slow) = SLOW.lock() {
                slow.insert(dir);
            }
            false
        }
    }
}

/// Whether a thread has its folder to itself: it works in a worktree of its own, and no other
/// thread works in that folder, in one inside it or in one around it. A checkpoint holds the
/// whole folder, so putting one back would take another thread's changes along
/// (`isCheckpointRestoreIsolated`).
pub fn alone(state: &State, thread_id: &str) -> bool {
    let Some(thread) = state.threads.iter().find(|t| t.id == thread_id) else { return false };
    let Some(mine) = thread.worktree.as_ref().map(|w| crate::store::real(&w.path)) else { return false };
    state.threads.iter().filter(|other| other.id != thread_id).all(|other| {
        let theirs = match &other.worktree {
            Some(w) => &w.path,
            None => match state.projects.iter().find(|p| p.id == other.project_id) {
                // A folder on another machine is not here. The home folder of the "Computer"
                // project is around every worktree, and is no checkout that reaches into one.
                Some(p) if p.remote.is_some() || p.computer => return true,
                Some(p) => &p.path,
                None => return false,
            },
        };
        let theirs = crate::store::real(theirs);
        !theirs.starts_with(&mine) && !mine.starts_with(&theirs)
    })
}

/// Puts the files of `dir` back as they were when the turn of the prompt sent at `sent` began.
/// The folder as it is now is recorded first, under the ref this returns.
pub fn restore(dir: &Path, thread_id: &str, sent: Option<u64>) -> Result<String> {
    let backup = checkpoint::ref_for(thread_id, "safety");
    match sent {
        Some(sent) if checkpoint::restore(dir, &checkpoint_of(thread_id, sent), &backup)? => Ok(backup),
        _ => bail!(NO_CHECKPOINT),
    }
}

/// Removes the checkpoints of prompts that left the conversation.
pub fn forget(dir: &Path, thread_id: &str, sent: &[u64]) {
    let gone: Vec<String> = sent.iter().map(|s| checkpoint_of(thread_id, *s)).collect();
    checkpoint::delete(dir, &gone);
}

/// Removes every turn's checkpoint of a thread that is deleted. A checkpoint saved by hand and
/// the backup of the last restore stay: they are the user's.
pub fn forget_thread(dir: &Path, thread_id: &str) {
    checkpoint::delete(dir, &checkpoint::list(dir, thread_id));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Project, ProviderKind, Thread, WorktreeRef};
    use std::fs;

    fn run(dir: &Path, args: &[&str]) {
        let out = crate::git::command(dir).unwrap().args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    fn repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("polaris-rewind-{name}-{}", crate::model::new_id("x")));
        fs::create_dir_all(&dir).unwrap();
        run(&dir, &["init", "-q"]);
        run(&dir, &["config", "user.email", "t@example.com"]);
        run(&dir, &["config", "user.name", "T"]);
        fs::write(dir.join("a.txt"), "one\n").unwrap();
        run(&dir, &["add", "."]);
        run(&dir, &["commit", "-q", "-m", "first"]);
        dir
    }

    fn wait<T>(work: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(work)
    }

    #[test]
    fn a_turns_checkpoint_brings_the_files_back_to_before_it() {
        let dir = repo("files");
        fs::write(dir.join("mine.txt"), "typed before the prompt\n").unwrap();
        let name = checkpoint_of("thread-1", 1_766_000_000);
        assert_eq!(name, "refs/polaris/checkpoints/thread-1/turn/1766000000");
        assert!(wait(capture_before(dir.clone(), name.clone(), CAPTURE_LIMIT)), "taken before the agent starts");
        // The turn: a file changed, one made, one removed.
        fs::write(dir.join("a.txt"), "two\n").unwrap();
        fs::write(dir.join("new.txt"), "by the agent\n").unwrap();
        fs::remove_file(dir.join("mine.txt")).unwrap();

        let backup = restore(&dir, "thread-1", Some(1_766_000_000)).unwrap();
        assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap().replace('\r', ""), "one\n");
        assert_eq!(fs::read_to_string(dir.join("mine.txt")).unwrap().replace('\r', ""), "typed before the prompt\n", "what was there unsaved is back too");
        assert!(!dir.join("new.txt").exists());
        assert!(checkpoint::exists(&dir, &backup) && backup.ends_with("/safety"), "the folder as it was is kept");

        // A prompt with no checkpoint: one from another second, one with no time, another thread's.
        for (thread, sent) in [("thread-1", Some(1_766_000_001)), ("thread-1", None), ("thread-2", Some(1_766_000_000))] {
            assert_eq!(restore(&dir, thread, sent).unwrap_err().to_string(), NO_CHECKPOINT);
        }
        // The checkpoints of prompts that are gone go; a thread's all go with it.
        let later = checkpoint_of("thread-1", 1_766_000_090);
        assert!(wait(capture_before(dir.clone(), later.clone(), CAPTURE_LIMIT)));
        forget(&dir, "thread-1", &[1_766_000_090]);
        assert!(!checkpoint::exists(&dir, &later) && checkpoint::exists(&dir, &name));
        forget_thread(&dir, "thread-1");
        assert!(!checkpoint::exists(&dir, &name) && checkpoint::exists(&dir, &backup), "the backup is the user's");
    }

    #[test]
    fn a_folder_that_is_no_repository_and_a_capture_that_is_late_leave_no_checkpoint() {
        let plain = std::env::temp_dir().join(format!("polaris-rewind-plain-{}", crate::model::new_id("x")));
        fs::create_dir_all(&plain).unwrap();
        assert!(!wait(capture_before(plain.clone(), checkpoint_of("t", 5), CAPTURE_LIMIT)));

        let dir = repo("late");
        let name = checkpoint_of("t", 7);
        // No time at all: the turn goes on, and what the capture wrote is taken away again.
        // (`wait` comes back once the capture's own thread is done.)
        assert!(!wait(capture_before(dir.clone(), name.clone(), Duration::ZERO)));
        assert!(!checkpoint::exists(&dir, &name), "a checkpoint that came late does not stay");
        // The folder is known to be slow: the next turn there does not try again.
        assert!(!wait(capture_before(dir.clone(), checkpoint_of("t", 8), CAPTURE_LIMIT)));
        assert!(!checkpoint::exists(&dir, &checkpoint_of("t", 8)));
    }

    #[test]
    fn files_go_back_only_in_a_worktree_of_the_threads_own() {
        let root = std::env::temp_dir().join(format!("polaris-rewind-alone-{}", crate::model::new_id("x")));
        let (project, tree, other_tree, home) = (root.join("project"), root.join("trees").join("a"), root.join("trees").join("b"), root.clone());
        for d in [&project, &tree, &other_tree] {
            fs::create_dir_all(d).unwrap();
        }
        let proj = |id: &str, path: &Path, computer: bool| Project { id: id.into(), name: id.into(), path: path.into(), hidden: false, isolated: false, created_at: 0, remote: None, computer, roblox: false, scripts: vec![], last_script: None };
        let thread = |id: &str, project: &str, tree: Option<&Path>| {
            let mut t = Thread::new(id.into(), project.into(), ProviderKind::Claude, id.into(), 0);
            t.worktree = tree.map(|p| WorktreeRef { path: p.into(), branch: "b".into(), base: None });
            t
        };
        let mut state = State::default();
        state.projects = vec![proj("p", &project, false), proj("computer", &home, true)];
        state.threads = vec![thread("mine", "p", Some(&tree)), thread("plain", "p", None), thread("elsewhere", "p", Some(&other_tree)), thread("at-home", "computer", None)];
        assert!(alone(&state, "mine"), "its own worktree; the others are in the project folder, another worktree, the home folder");
        assert!(!alone(&state, "plain"), "the project's folder is every thread's");
        assert!(!alone(&state, "gone"));

        // An agent added to the thread, or a fork of it, works in the same worktree.
        state.threads.push(thread("mate", "p", Some(&tree)));
        assert!(!alone(&state, "mine"));
        state.threads.pop();
        // A thread in a folder inside the worktree, or around it.
        state.threads.push(thread("inside", "p", Some(&tree.join("sub"))));
        assert!(!alone(&state, "mine"));
        state.threads.pop();
        state.projects.push(proj("around", &root.join("trees"), false));
        state.threads.push(thread("around", "around", None));
        assert!(!alone(&state, "mine"));
        state.threads.pop();
        // A thread whose project is gone could be anywhere.
        state.threads.push(thread("lost", "nowhere", None));
        assert!(!alone(&state, "mine"));
    }
}
