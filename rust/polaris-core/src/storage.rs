//! What Polaris puts away by itself (`storageCleanup.ts`): worktrees that no thread needs any more,
//! and old pictures and recordings of web pages. Every rule is off until somebody switches it on, and none takes
//! work away: a worktree only goes while everything in it is committed on a branch, and the branch
//! stays. When its thread goes on, the folder is made again from there (`worktree::bring_back`).

use crate::pulls::git_sync;
use crate::{own_pull, review, ship, worktree};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use tokio::task::spawn_blocking;

const DAY: u64 = 86_400;
/// A thread that was at work this short a while ago keeps its worktree, whatever else is true.
const QUIET: u64 = 3600;

/// What goes, and when.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    /// Worktrees of deleted threads.
    pub deleted: bool,
    /// Worktrees whose thread did nothing for this many days.
    pub idle: Option<u32>,
    /// Worktrees whose pull request is merged, with all their commits in the default branch.
    pub merged: bool,
    /// Worktrees without a commit that the default branch lacks.
    pub unchanged: bool,
    /// Pictures and recordings of web pages that are older than this many days.
    pub pictures: Option<u32>,
}

impl Rules {
    pub fn is_default(&self) -> bool {
        *self == Rules::default()
    }

    fn for_threads(&self) -> bool {
        self.idle.is_some() || self.merged || self.unchanged
    }

    /// Some rule is about worktrees.
    fn for_worktrees(&self) -> bool {
        self.deleted || self.for_threads()
    }
}

/// A thread that has a worktree.
#[derive(Clone, Debug)]
pub struct Tenant {
    pub path: PathBuf,
    pub branch: String,
    /// When it was at work last.
    pub last: u64,
}

/// What the app knows of who is where.
#[derive(Clone, Debug, Default)]
pub struct Known {
    pub tenants: Vec<Tenant>,
    /// The folders of projects, of terminals, and of agents at work. A worktree with one of them in
    /// it stays.
    pub busy: Vec<PathBuf>,
}

/// A worktree that can go.
#[derive(Clone, Debug, PartialEq)]
pub struct Spare {
    pub path: PathBuf,
    /// The main checkout of its repository.
    repo: PathBuf,
    branch: String,
    head: String,
    /// When its thread was at work last, if it has one.
    last: Option<u64>,
}

impl Known {
    /// Whose worktree it is. The outer `None`: it stays, whatever the rules say.
    fn owner(&self, path: &Path) -> Option<Option<&Tenant>> {
        let path = worktree::real(path);
        if self.busy.iter().any(|dir| worktree::real(dir).starts_with(&path)) {
            return None;
        }
        let mut theirs = self.tenants.iter().filter(|t| worktree::real(&t.path) == path);
        match (theirs.next(), theirs.next()) {
            // Two threads work in it.
            (_, Some(_)) => None,
            (one, None) => Some(one),
        }
    }

    /// Nothing happened in the app that keeps a worktree which was found spare a while ago.
    pub fn still(&self, spare: &Spare) -> bool {
        self.owner(&spare.path).is_some_and(|owner| owner.map(|t| t.last) == spare.last)
    }
}

/// The folders where `worktree::create` puts them, two levels under `root`. Links are left alone.
fn folders(root: &Path) -> Vec<PathBuf> {
    let inside = |dir: &Path| -> Vec<PathBuf> {
        let all = std::fs::read_dir(dir).into_iter().flatten().flatten();
        all.filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect()
    };
    inside(root).iter().flat_map(|project| inside(project)).collect()
}

/// The branch and the commit checked out in a worktree with nothing else in it. Blocking.
fn at_rest(dir: &Path) -> Option<(String, String)> {
    // The main checkout of a repository has a folder there.
    dir.join(".git").symlink_metadata().ok().filter(|m| m.is_file())?;
    let about = git_sync(dir, &["rev-parse", "--absolute-git-dir", "HEAD", "--symbolic-full-name", "HEAD"])?;
    let mut about = about.lines();
    let (own, head, branch) = (about.next()?, about.next()?, about.next()?.strip_prefix("refs/heads/")?);
    (nothing_new(dir) && modules_saved(Path::new(own))).then(|| (branch.to_owned(), head.to_owned()))
}

/// Every file in a checkout, and in those of its submodules, is committed or comes back.
fn nothing_new(dir: &Path) -> bool {
    // Said in so many words: the user's settings can keep git from telling of new files, and those
    // of a submodule from telling of what changed in it.
    let changes = git_sync(dir, &["status", "--porcelain", "--untracked-files=normal", "--ignore-submodules=none"]);
    let ignored = git_sync(dir, &["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"]);
    let known = git_sync(dir, &["ls-files", "-v", "--stage", "-z"]);
    let (Some(changes), Some(ignored), Some(known)) = (changes, ignored, known) else { return false };
    let each = |list: &str, is: &dyn Fn(&str) -> bool| list.split('\0').filter(|entry| !entry.is_empty()).all(is);
    changes.is_empty() && each(&ignored, &|path| comes_back(dir, path)) && each(&known, &|entry| as_committed(dir, entry))
}

/// Whether git would have told of a change in what an entry of its index is about, such as
/// `H 100644 <hash> 0<tab><path>`.
fn as_committed(dir: &Path, entry: &str) -> bool {
    let Some((about, path)) = entry.split_once('\t') else { return false };
    let at = dir.join(path);
    if about.contains(" 160000 ") {
        // Another repository's commit. Without its repository git does not look into the folder at
        // all, and one that is in the folder itself, not linked to, would go with it.
        return match at.join(".git").symlink_metadata() {
            Ok(link) => link.is_file() && nothing_new(&at),
            Err(_) => std::fs::read_dir(&at).is_ok_and(|mut inside| inside.next().is_none()),
        };
    }
    // Another letter: git was told not to look whether the file changes.
    about.starts_with('H') || at.symlink_metadata().is_err()
}

/// The repositories of a worktree's submodules go with it: a remote has every commit in them.
/// `own` is the worktree's folder in the repository.
fn modules_saved(own: &Path) -> bool {
    let mut folders = vec![own.join("modules")];
    while let Some(folder) = folders.pop() {
        // One's name can have slashes, and it has the repositories of its own submodules in it.
        if folder.join("HEAD").is_file() {
            if git_sync(&folder, &["rev-list", "-n", "1", "HEAD", "--all", "--not", "--remotes"]).is_none_or(|only_here| !only_here.is_empty()) {
                return false;
            }
            folders.push(folder.join("modules"));
        } else {
            folders.extend(std::fs::read_dir(&folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()));
        }
    }
    true
}

/// What git ignores can be a secret, or data that is nowhere else. Only installed packages and
/// folders marked as a cache (`target` of Cargo's, https://bford.info/cachedir) are made again by
/// the next run.
fn comes_back(dir: &Path, ignored: &str) -> bool {
    let Some(folder) = ignored.strip_suffix('/') else { return false };
    let tagged = || std::fs::read(dir.join(folder).join("CACHEDIR.TAG")).is_ok_and(|tag| tag.starts_with(b"Signature: 8a477f597d28d172789f06886806bc55"));
    folder.rsplit('/').next() == Some("node_modules") || tagged()
}

/// The default branch has the commit. Blocking.
fn in_base(dir: &Path, head: &str) -> bool {
    review::branches(dir).base.is_some_and(|base| git_sync(dir, &["merge-base", "--is-ancestor", head, &base]).is_some())
}

/// The pull request of the branch checked out there is merged.
async fn merged(dir: &Path) -> bool {
    let at = dir.to_owned();
    let Ok(standing) = spawn_blocking(move || ship::standing(&at)).await else { return false };
    let Some(repo) = standing.repo.as_ref().filter(|_| !standing.default) else { return false };
    let own = own_pull::of_branch(dir, "", &standing.target, repo, None).await;
    own.is_ok_and(|own| own.is_some_and(|own| own.pull.state == "merged"))
}

/// The worktrees under `root` that can go. It asks git a lot, and what the remotes have, so the app
/// may have moved on when it is done: [`Known::still`] says whether they can go even then.
pub async fn spare(root: PathBuf, rules: Rules, known: Known, now: u64) -> Vec<Spare> {
    let mut all = vec![];
    if !rules.for_worktrees() {
        return all;
    }
    let mut fetched = HashSet::new();
    for path in folders(&root) {
        if worktree::is_gone(&path) {
            let _ = spawn_blocking(move || std::fs::remove_dir_all(path)).await;
            continue;
        }
        let Some(owner) = known.owner(&path) else { continue };
        let applies = owner.map_or(rules.deleted, |t| rules.for_threads() && t.last + QUIET < now);
        if !applies {
            continue;
        }
        let at = path.clone();
        let look = spawn_blocking(move || Some((at_rest(&at)?, worktree::list(&at).into_iter().next()?.path)));
        let Ok(Some(((branch, head), repo))) = look.await else { continue };
        let goes = match owner {
            None => true,
            Some(t) if t.branch != branch => false,
            Some(t) if rules.idle.is_some_and(|days| t.last + u64::from(days) * DAY < now) => true,
            Some(_) if rules.merged || rules.unchanged => {
                if fetched.insert(repo.clone()) {
                    let _ = ship::fetch(&repo).await;
                }
                let (at, commit) = (path.clone(), head.clone());
                spawn_blocking(move || in_base(&at, &commit)).await.unwrap_or(false) && (rules.unchanged || merged(&path).await)
            }
            Some(_) => false,
        };
        if goes {
            all.push(Spare { path, repo, branch, head, last: owner.map(|t| t.last) });
        }
    }
    all
}

/// Removes a worktree that was found spare, if it is still as it was then. Blocking.
pub fn put_away(spare: &Spare) -> Result<()> {
    ensure!(at_rest(&spare.path).is_some_and(|(branch, head)| branch == spare.branch && head == spare.head), "It has changed.");
    worktree::put_away(&spare.repo, &spare.path)
}

/// Removes the files in `dir` that are older than `days`, and says how many. Folders and links in
/// it stay. Blocking.
pub fn clear_old(dir: &Path, days: u32, now: u64) -> usize {
    let old = |e: &std::fs::DirEntry| {
        let changed = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
        e.file_type().is_ok_and(|t| t.is_file()) && changed.is_some_and(|t| t.as_secs() + u64::from(days) * DAY < now)
    };
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(old);
    files.filter(|e| std::fs::remove_file(e.path()).is_ok()).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A repository with one commit, a folder for its worktrees, and `.env`, `node_modules` and
    /// `target` ignored.
    struct Harbor {
        repo: PathBuf,
        root: PathBuf,
    }

    impl Drop for Harbor {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.repo);
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn run(dir: &Path, args: &[&str]) {
        let done = crate::platform::cmd("git").arg("-C").arg(dir).args(["-c", "user.email=t@example.com", "-c", "user.name=T"]).args(args).output().unwrap();
        assert!(done.status.success(), "{args:?}: {}", String::from_utf8_lossy(&done.stderr));
    }

    impl Harbor {
        fn new() -> Harbor {
            let [repo, root] = ["repo", "trees"].map(|what| std::env::temp_dir().join(crate::model::new_id(&format!("polaris-storage-{what}"))));
            fs::create_dir_all(&repo).unwrap();
            run(&repo, &["init", "-q", "-b", "main"]);
            fs::write(repo.join(".gitignore"), ".env\nnode_modules/\ntarget/\n").unwrap();
            run(&repo, &["add", "."]);
            run(&repo, &["commit", "-q", "-m", "first"]);
            Harbor { repo, root }
        }

        fn tree(&self, name: &str) -> PathBuf {
            worktree::create(&self.repo, &self.root, "polaris", name, None).unwrap().path
        }

        async fn spare(&self, rules: &Rules, known: &Known) -> Vec<String> {
            let mut names: Vec<String> = spare(self.root.clone(), rules.clone(), known.clone(), 100 * DAY).await.iter().map(|s| s.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
            names.sort();
            names
        }
    }

    fn commit(dir: &Path, file: &str) {
        fs::write(dir.join(file), "new\n").unwrap();
        run(dir, &["add", "."]);
        run(dir, &["commit", "-q", "-m", file]);
    }

    fn tenant(path: &Path, days_ago: u64) -> Tenant {
        Tenant { path: path.to_owned(), branch: format!("polaris/{}", path.file_name().unwrap().to_string_lossy()), last: (100 - days_ago) * DAY }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn one_with_submodules_goes_while_a_remote_has_their_commits() {
        let local = ["-c", "protocol.file.allow=always"];
        let (harbor, lib) = (Harbor::new(), Harbor::new());
        run(&harbor.repo, &[&local[..], &["submodule", "--quiet", "add", &lib.repo.to_string_lossy().replace('\\', "/"), "parts/lib"]].concat());
        run(&harbor.repo, &["commit", "-q", "-m", "lib"]);
        let [clean, empty, secret, ahead] = ["clean", "empty", "secret", "ahead"].map(|name| harbor.tree(name));
        for tree in [&clean, &secret, &ahead] {
            worktree::fill_by(tree, crate::model::Submodules::Recursive, &local).unwrap();
        }
        fs::write(secret.join("parts/lib/.env"), "TOKEN=1\n").unwrap();
        commit(&ahead.join("parts/lib"), "work.txt");
        run(&ahead, &["commit", "-q", "-a", "-m", "the newer lib"]);
        assert_eq!(harbor.spare(&Rules { deleted: true, ..Rules::default() }, &Known::default()).await, ["clean", "empty"]);
        worktree::put_away(&harbor.repo, &clean).unwrap();
        assert!(!clean.exists() && empty.exists() && worktree::list(&harbor.repo).len() == 4);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn what_git_does_not_tell_of_stays_too() {
        let harbor = Harbor::new();
        commit(&harbor.repo, "notes.txt");
        run(&harbor.repo, &["config", "status.showUntrackedFiles", "no"]);
        let [_, new, unwatched, inner, folder] = ["clean", "new", "unwatched", "inner", "folder"].map(|name| harbor.tree(name));
        fs::write(new.join("work.txt"), "").unwrap();
        run(&unwatched, &["update-index", "--skip-worktree", "notes.txt"]);
        fs::write(unwatched.join("notes.txt"), "mine\n").unwrap();
        // A repository in it that is no submodule, with a commit that is nowhere else.
        let boat = inner.join("boat");
        fs::create_dir_all(&boat).unwrap();
        run(&boat, &["init", "-q", "-b", "main"]);
        commit(&boat, "hull.txt");
        run(&inner, &["add", "boat"]);
        run(&inner, &["commit", "-q", "-m", "boat"]);
        // A file where a submodule would be that nobody fetched.
        run(&folder, &["update-index", "--add", "--cacheinfo", &format!("160000,{},lib", "1".repeat(40))]);
        run(&folder, &["commit", "-q", "-m", "lib"]);
        fs::create_dir_all(folder.join("lib")).unwrap();
        let deleted = Rules { deleted: true, ..Rules::default() };
        assert_eq!(harbor.spare(&deleted, &Known::default()).await, ["clean", "folder"]);
        fs::write(folder.join("lib/mine.txt"), "").unwrap();
        assert_eq!(harbor.spare(&deleted, &Known::default()).await, ["clean"]);
        assert!(worktree::dirty(&new) && worktree::remove(&harbor.repo, &new, false).is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_worktree_goes_only_while_nothing_in_it_would_be_lost() {
        let harbor = Harbor::new();
        let deleted = Rules { deleted: true, ..Rules::default() };
        assert!(harbor.spare(&deleted, &Known::default()).await.is_empty(), "there is no folder yet");
        let [clean, committed, packages, cache] = ["clean", "committed", "packages", "cache"].map(|name| harbor.tree(name));
        fs::create_dir_all(packages.join("app")).unwrap();
        commit(&packages, "app/package.json");
        let [changed, secret, detached, build] = ["changed", "secret", "detached", "build"].map(|name| harbor.tree(name));
        commit(&committed, "work.txt");
        fs::create_dir_all(packages.join("app/node_modules/pkg")).unwrap();
        fs::write(packages.join("app/node_modules/pkg/index.js"), "").unwrap();
        fs::create_dir_all(cache.join("target")).unwrap();
        fs::write(cache.join("target/CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55\n# made by cargo\n").unwrap();
        // These stay: a new file, a secret that git ignores, a commit that no branch has, and a
        // folder that may hold anything.
        fs::write(changed.join("notes.txt"), "not committed\n").unwrap();
        fs::write(secret.join(".env"), "TOKEN=1\n").unwrap();
        run(&detached, &["checkout", "-q", "--detach"]);
        fs::create_dir_all(build.join("target")).unwrap();
        fs::write(build.join("target/data.bin"), "1").unwrap();

        assert_eq!(harbor.spare(&deleted, &Known::default()).await, ["cache", "clean", "committed", "packages"]);
        assert!(harbor.spare(&Rules { idle: Some(1), unchanged: true, ..Rules::default() }, &Known::default()).await.is_empty(), "those rules are for threads");
        // One that a thread has is not a deleted thread's, and one that somebody is in stays.
        let known = Known { tenants: vec![tenant(&committed, 50)], busy: vec![packages.join("app")] };
        assert_eq!(harbor.spare(&deleted, &known).await, ["cache", "clean"]);

        // What changed meanwhile stays, and the rest goes without its branch. What an earlier time
        // could not delete all of goes too.
        let rest = harbor.root.join("harbor/old.gone");
        fs::create_dir_all(&rest).unwrap();
        let found = spare(harbor.root.clone(), deleted, Known::default(), 0).await;
        assert!(!rest.exists());
        fs::write(clean.join("late.txt"), "").unwrap();
        let left: Vec<bool> = found.iter().map(|s| put_away(s).is_err()).collect();
        assert_eq!(left.iter().filter(|kept| **kept).count(), 1);
        assert_eq!([&clean, &committed, &packages, &cache].map(|dir| dir.exists()), [true, false, false, false]);
        // Its thread goes on: the folder is there again, with what was committed in it.
        worktree::bring_back(&harbor.repo, &committed, "polaris/committed").unwrap();
        assert!(committed.join("work.txt").exists());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_worktree_of_a_thread_goes_by_its_rules() {
        let harbor = Harbor::new();
        let [old, recent, shared, moved, own] = ["old", "recent", "shared", "moved", "own"].map(|name| harbor.tree(name));
        run(&moved, &["checkout", "-q", "-b", "elsewhere"]);
        commit(&own, "work.txt");
        let tenants = vec![tenant(&old, 9), tenant(&recent, 7), tenant(&shared, 9), tenant(&shared, 9), tenant(&moved, 9), tenant(&own, 9)];
        let known = Known { tenants, busy: vec![] };
        let none = Rules::default();
        assert!(harbor.spare(&none, &known).await.is_empty());
        assert_eq!(harbor.spare(&Rules { idle: Some(8), ..none.clone() }, &known).await, ["old", "own"], "eight days ago or longer");
        assert_eq!(harbor.spare(&Rules { unchanged: true, ..none.clone() }, &known).await, ["old", "recent"]);
        run(&harbor.repo, &["merge", "-q", "--no-ff", "-m", "bring it in", "polaris/own"]);
        assert_eq!(harbor.spare(&Rules { unchanged: true, ..none.clone() }, &known).await, ["old", "own", "recent"]);
        let mut talking = known.clone();
        talking.tenants[0].last = 100 * DAY - 60;
        assert_eq!(harbor.spare(&Rules { unchanged: true, ..none.clone() }, &talking).await, ["own", "recent"], "a minute ago is not quiet");
        assert!(harbor.spare(&Rules { merged: true, ..none.clone() }, &known).await.is_empty(), "no server knows of a pull request");

        // The app looks again before anything goes.
        let found = spare(harbor.root.clone(), Rules { idle: Some(8), ..none }, known.clone(), 100 * DAY).await;
        assert!(found.iter().all(|s| known.still(s)));
        let mut later = known.clone();
        later.tenants[0].last = 100 * DAY;
        later.busy.push(own.clone());
        assert!(!found.iter().any(|s| later.still(s)), "one went on, and a terminal is in the other");
        later = known;
        later.tenants.clear();
        assert!(!found.iter().any(|s| later.still(s)), "their threads are gone, which is another rule's");
    }

    #[test]
    fn old_files_go_and_folders_stay() {
        let dir = std::env::temp_dir().join(crate::model::new_id("polaris-storage-pictures"));
        fs::create_dir_all(dir.join("folder")).unwrap();
        for (name, days) in [("old.png", 9), ("new.png", 7), ("folder/old.png", 9)] {
            let file = fs::File::create(dir.join(name)).unwrap();
            file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs((100 - days) * DAY)).unwrap();
        }
        assert_eq!(clear_old(&dir, 8, 100 * DAY), 1);
        assert_eq!(["old.png", "new.png", "folder/old.png"].map(|name| dir.join(name).exists()), [false, true, true]);
        assert_eq!(clear_old(&dir.join("nowhere"), 8, 100 * DAY), 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn everything_is_off_at_first() {
        let rules: Rules = serde_json::from_str("{}").unwrap();
        assert!(rules.is_default() && !rules.for_worktrees() && rules.pictures.is_none());
    }
}
