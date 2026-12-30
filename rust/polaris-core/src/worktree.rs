//! Git worktrees: a second checkout of a project on its own branch, so an agent can work without
//! touching the folder you are in. After the Electron app's `GitWorkflowService`.
//!
//! They live under `<home>/worktrees/<project folder>-<hash>/<name>`, never inside the project.
//! Removing one leaves its branch alone: it may hold the only copy of the work.

use crate::model::Submodules;
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Worktree {
    pub path: PathBuf,
    pub branch: String,
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    git_with(dir, &[], args)
}

/// The same for a command that writes in the folders `also` too.
fn git_with(dir: &Path, also: &[&Path], args: &[&str]) -> Result<String> {
    let out = crate::git::command_with(dir, also)?.args(args).output().context("could not run git")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("{}", err.lines().find(|l| !l.trim().is_empty()).unwrap_or("git failed").trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// A name usable in a branch and a folder: lowercase words joined by dashes.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let s = out.trim_end_matches('-');
    s.chars().take(40).collect::<String>().trim_end_matches('-').to_owned()
}

fn branch_exists(repo: &Path, branch: &str) -> bool {
    git(repo, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok()
}

/// The branch checked out in `repo`, if it is on one.
pub fn current_branch(repo: &Path) -> Option<String> {
    git(repo, &["rev-parse", "--abbrev-ref", "HEAD"]).ok().filter(|b| b != "HEAD")
}

/// The branch that a folder is on, read from git's own files, for asking git about many of them starts
/// as many programs. `None` for a commit without a branch, or outside of any repository.
pub fn on_branch(path: &Path) -> Option<String> {
    let mut git = path.ancestors().map(|dir| dir.join(".git")).find(|git| git.exists())?;
    if git.is_file() {
        // A worktree's, which leads to its part of the repository.
        let link = std::fs::read_to_string(&git).ok()?;
        git = git.parent()?.join(link.strip_prefix("gitdir:")?.trim());
    }
    let head = std::fs::read_to_string(git.join("HEAD")).ok()?;
    match head.trim().strip_prefix("ref: refs/heads/")? {
        // Git's newer way to keep its branches has them elsewhere.
        ".invalid" => current_branch(path),
        branch => Some(branch.to_owned()),
    }
}

/// A folder name for a project: its own name and a short hash of its path, so two projects with the
/// same name do not share a folder.
fn project_folder(repo: &Path) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    repo.hash(&mut h);
    let name = repo.file_name().map(|n| slug(&n.to_string_lossy())).filter(|n| !n.is_empty()).unwrap_or_else(|| "project".into());
    format!("{name}-{:06x}", h.finish() & 0xff_ffff)
}

/// Makes a worktree of `repo` on a new branch `<prefix>/<name>`, starting from `base` (the current
/// HEAD when none), under `root`.
pub fn create(repo: &Path, root: &Path, prefix: &str, name: &str, base: Option<&str>) -> Result<Worktree> {
    let slug = Some(slug(name)).filter(|s| !s.is_empty()).unwrap_or_else(|| "work".into());
    let ahead = if prefix.is_empty() { String::new() } else { format!("{prefix}/") };
    let mut branch = format!("{ahead}{slug}");
    let mut n = 1;
    let parent = root.join(project_folder(repo));
    let mut path = parent.join(&slug);
    while branch_exists(repo, &branch) || path.exists() {
        n += 1;
        branch = format!("{ahead}{slug}-{n}");
        path = parent.join(format!("{slug}-{n}"));
    }
    std::fs::create_dir_all(&parent).context("could not make the worktrees folder")?;
    // A branch of a remote is where this one begins. It is not where its commits are to go.
    let mut args = vec!["worktree", "add", "--no-track", "-b", &branch];
    let path_str = path.to_string_lossy().into_owned();
    args.push(&path_str);
    if let Some(base) = base.filter(|b| !b.trim().is_empty()) {
        args.push(base);
    }
    git_with(repo, &[&parent], &args)?;
    Ok(Worktree { path, branch })
}

/// Takes a worktree away. Refuses when it has uncommitted work unless `force`. The branch stays.
pub fn remove(repo: &Path, path: &Path, force: bool) -> Result<()> {
    if !force && dirty(path) {
        bail!("This worktree has uncommitted changes. Commit or discard them first.");
    }
    let p = path.to_string_lossy().into_owned();
    let around: Vec<&Path> = path.parent().into_iter().collect();
    if force {
        git_with(repo, &around, &["worktree", "remove", "--force", &p])?;
    } else {
        git_with(repo, &around, &["worktree", "remove", &p])?;
    }
    Ok(())
}

/// Gets what the submodules of a new worktree hold, whose folders git leaves empty. Not in an
/// isolated project, where git does not reach the network.
pub fn fill(repo: &Path, path: &Path, mode: Submodules) -> Result<()> {
    if crate::sandbox::is_isolated(repo) { Ok(()) } else { fill_by(path, mode, &[]) }
}

pub(crate) fn fill_by(path: &Path, mode: Submodules, settings: &[&str]) -> Result<()> {
    if mode == Submodules::None || !path.join(".gitmodules").is_file() {
        return Ok(());
    }
    let deep: &[&str] = if mode == Submodules::Recursive { &["--recursive"] } else { &[] };
    git(path, &[settings, &["submodule", "--quiet", "update", "--init"], deep].concat()).map(drop)
}

/// Takes a worktree back that nobody has used yet, with its branch.
pub fn undo(repo: &Path, made: &Worktree) -> Result<()> {
    // Git has to be forced to when there are submodules in it.
    remove(repo, &made.path, !dirty(&made.path))?;
    git(repo, &["branch", "-d", &made.branch]).map(drop)
}

/// Ends the name of a worktree's folder that is being deleted. `create` makes no names with a dot.
const GONE: &str = ".gone";

/// Takes a worktree away that has nothing to lose, which is for the caller to know. It is moved
/// aside before anything in it is deleted: on Windows that fails while a program has a file open in
/// there, and then all of it stays.
pub fn put_away(repo: &Path, path: &Path) -> Result<()> {
    let name = path.file_name().context("not a worktree's folder")?.to_string_lossy();
    let aside = path.with_file_name(format!("{name}{GONE}"));
    std::fs::rename(path, &aside).context("It is in use.")?;
    let around: Vec<&Path> = path.parent().into_iter().collect();
    if let Err(e) = git_with(repo, &around, &["worktree", "remove", &path.to_string_lossy()]) {
        std::fs::rename(&aside, path)?;
        return Err(e);
    }
    // What stays of it is tried again by the next clean-up.
    let _ = crate::store::remove_dir(&aside);
    Ok(())
}

/// A folder that `put_away` could not delete all of.
pub fn is_gone(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name.to_string_lossy().ends_with(GONE))
}

/// Makes a worktree that is gone again, in its place and on its branch.
pub fn bring_back(repo: &Path, path: &Path, branch: &str) -> Result<()> {
    if std::fs::read_dir(path).is_ok_and(|mut inside| inside.next().is_some()) {
        bail!("Its folder {} is no worktree any more.", path.display());
    }
    if let Some(other) = list(repo).into_iter().find(|w| w.branch == branch && real(&w.path) != real(path)) {
        bail!("Its branch {branch} is checked out in {}.", other.path.display());
    }
    let parent = path.parent().context("not a worktree's folder")?;
    std::fs::create_dir_all(parent).context("could not make the worktrees folder")?;
    // Git may still know the folder that is gone, which is no hindrance. A branch that only a
    // remote has is made again from there.
    let made = git_with(repo, &[parent], &["worktree", "add", "--force", &path.to_string_lossy(), branch]);
    if made.is_err() && !branch_exists(repo, branch) {
        bail!("There is no branch {branch} any more.");
    }
    made.map(|_| ())
}

/// A path as the system names it, so that two can be compared. A folder that is not there goes by
/// the one it was in.
pub fn real(path: &Path) -> PathBuf {
    let whole = path.canonicalize().ok();
    whole.or_else(|| Some(path.parent()?.canonicalize().ok()?.join(path.file_name()?))).unwrap_or_else(|| path.to_owned())
}

/// Whether a worktree has uncommitted changes (including new files).
pub fn dirty(path: &Path) -> bool {
    git(path, &["status", "--porcelain", "--untracked-files=normal", "--ignore-submodules=none"]).map(|s| !s.is_empty()).unwrap_or(false)
}

/// Commits made on the worktree's branch since it left `base`.
pub fn ahead(path: &Path, base: &str) -> usize {
    git(path, &["rev-list", "--count", &format!("{base}..HEAD")]).ok().and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// The worktrees of a repo, the main checkout first.
pub fn list(repo: &Path) -> Vec<Worktree> {
    let Ok(text) = git(repo, &["worktree", "list", "--porcelain"]) else { return vec![] };
    parse_list(&text)
}

fn parse_list(text: &str) -> Vec<Worktree> {
    let mut out = vec![];
    let (mut path, mut branch): (Option<PathBuf>, Option<String>) = (None, None);
    for line in text.lines().chain(std::iter::once("")) {
        if line.is_empty() {
            if let Some(path) = path.take() {
                out.push(Worktree { path, branch: branch.take().unwrap_or_else(|| "(detached)".into()) });
            }
            branch = None;
        } else if let Some(p) = line.strip_prefix("worktree ") {
            path = Some(PathBuf::from(p));
        } else if let Some(b) = line.strip_prefix("branch ") {
            branch = Some(b.strip_prefix("refs/heads/").unwrap_or(b).to_owned());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn repo() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("polaris-wt-{}", crate::model::new_id("r")));
        fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| assert!(crate::platform::cmd("git").arg("-C").arg(&dir).args(args).output().unwrap().status.success(), "{args:?}");
        run(&["init", "-q", "-b", "main"]);
        run(&["config", "user.email", "t@example.com"]);
        run(&["config", "user.name", "T"]);
        fs::write(dir.join("a.txt"), "one\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "first"]);
        dir
    }

    #[test]
    fn names_become_slugs() {
        assert_eq!(slug("Fix the Login Bug!"), "fix-the-login-bug");
        assert_eq!(slug("  --a__b--  "), "a-b");
        assert_eq!(slug("日本語"), "");
        assert!(slug(&"x".repeat(100)).len() <= 40);
    }

    #[test]
    fn a_worktree_is_its_own_checkout_on_its_own_branch() {
        let repo = repo();
        let root = std::env::temp_dir().join(format!("polaris-wt-root-{}", crate::model::new_id("w")));
        let wt = create(&repo, &root, "polaris", "Add search", None).unwrap();
        assert_eq!(wt.branch, "polaris/add-search");
        assert!(wt.path.starts_with(&root) && wt.path.join("a.txt").exists());
        assert_eq!(current_branch(&wt.path).as_deref(), Some("polaris/add-search"));
        assert_eq!(current_branch(&repo).as_deref(), Some("main"), "the main checkout stays put");
        assert_eq!((on_branch(&wt.path).as_deref(), on_branch(&repo.join("src")).as_deref(), on_branch(&root)), (Some("polaris/add-search"), Some("main"), None), "without asking git");

        // Work in the worktree does not show in the main folder.
        fs::write(wt.path.join("b.txt"), "new\n").unwrap();
        assert!(dirty(&wt.path) && !dirty(&repo));
        assert!(!repo.join("b.txt").exists());
        assert!(remove(&repo, &wt.path, false).is_err(), "uncommitted work is protected");

        // An agent can go on to another branch there, or to none.
        git(&wt.path, &["switch", "-q", "-c", "tidy/up"]).unwrap();
        assert_eq!(on_branch(&wt.path).as_deref(), Some("tidy/up"));
        git(&wt.path, &["switch", "-q", "--detach"]).unwrap();
        assert_eq!(on_branch(&wt.path), None);
        git(&wt.path, &["switch", "-q", "polaris/add-search"]).unwrap();

        // A second one with the same name gets its own branch and folder.
        let again = create(&repo, &root, "polaris", "Add search", None).unwrap();
        assert_eq!(again.branch, "polaris/add-search-2");
        assert_ne!(again.path, wt.path);
        let listed = list(&repo);
        assert_eq!(listed.len(), 3);
        assert_eq!(["", "ann/fix"].map(|prefix| create(&repo, &root, prefix, "Dock", None).unwrap().branch), ["dock", "ann/fix/dock-2"]);
        assert_eq!(listed[0].branch, "main");
        assert!(listed.iter().any(|w| w.branch == "polaris/add-search"));

        remove(&repo, &wt.path, true).unwrap();
        remove(&repo, &again.path, false).unwrap();
        assert!(!wt.path.exists());
        assert!(branch_exists(&repo, "polaris/add-search"), "the branch outlives its folder");
        assert_eq!(list(&repo).len(), 3);
        fs::remove_dir_all(&repo).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_worktree_has_its_submodules() {
        // Git takes none from a folder unless it is told to.
        let local = ["-c", "protocol.file.allow=always"];
        let [inner, middle, outer] = [repo(), repo(), repo()];
        for (to, name, from) in [(&middle, "inner", &inner), (&outer, "middle", &middle)] {
            git(to, &[&local[..], &["submodule", "--quiet", "add", &from.to_string_lossy().replace('\\', "/"), name]].concat()).unwrap();
            git(to, &["commit", "-q", "-m", name]).unwrap();
        }
        let root = std::env::temp_dir().join(format!("polaris-wt-root-{}", crate::model::new_id("s")));
        for (mode, has) in [(Submodules::None, [false, false]), (Submodules::TopLevel, [true, false]), (Submodules::Recursive, [true, true])] {
            let tree = create(&outer, &root, "polaris", "Piers", None).unwrap();
            fill_by(&tree.path, mode, &local).unwrap();
            assert_eq!(["middle/a.txt", "middle/inner/a.txt"].map(|file| tree.path.join(file).exists()), has, "{mode:?}");
            fs::write(tree.path.join("b.txt"), "").unwrap();
            assert!(undo(&outer, &tree).is_err(), "somebody worked in it");
            fs::remove_file(tree.path.join("b.txt")).unwrap();
            undo(&outer, &tree).unwrap();
            assert!(!tree.path.exists() && !branch_exists(&outer, &tree.branch));
        }
        for dir in [&inner, &middle, &outer, &root] {
            let _ = crate::store::remove_dir(dir);
        }
    }

    #[test]
    fn one_that_was_put_away_comes_back() {
        let repo = repo();
        let root = std::env::temp_dir().join(format!("polaris-wt-root-{}", crate::model::new_id("b")));
        let [a, b] = ["a", "b"].map(|name| create(&repo, &root, "polaris", name, None).unwrap());
        fs::write(a.path.join("c.txt"), "c").unwrap();
        git(&a.path, &["add", "."]).unwrap();
        git(&a.path, &["-c", "user.email=t@e.com", "-c", "user.name=T", "commit", "-q", "-m", "c"]).unwrap();
        put_away(&repo, &a.path).unwrap();
        assert!(!a.path.exists() && list(&repo).len() == 2, "neither the folder nor git's note of it is left");
        assert_eq!(fs::read_dir(a.path.parent().unwrap()).unwrap().count(), 1, "nor anything beside it");
        bring_back(&repo, &a.path, &a.branch).unwrap();
        assert!(a.path.join("c.txt").exists() && current_branch(&a.path).as_ref() == Some(&a.branch));
        // The same for one that somebody deleted by hand, which git still lists.
        fs::remove_dir_all(&b.path).unwrap();
        bring_back(&repo, &b.path, &b.branch).unwrap();
        assert!(b.path.join("a.txt").exists());

        // What stands in its place stays, and a branch is not checked out twice.
        let no = |path: &Path, branch: &str| bring_back(&repo, path, branch).unwrap_err().to_string();
        assert!(no(&b.path, &b.branch).contains("no worktree any more"));
        assert!(no(&root.join("c"), &b.branch).contains("is checked out in"));
        assert_eq!(no(&root.join("c"), "polaris/c"), "There is no branch polaris/c any more.");
        // One that git will not let go of is as it was.
        git(&repo, &["worktree", "lock", &a.path.to_string_lossy()]).unwrap();
        assert!(put_away(&repo, &a.path).is_err() && a.path.join("c.txt").exists());
        fs::remove_dir_all(&repo).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn it_counts_commits_and_starts_from_a_base() {
        let repo = repo();
        let root = std::env::temp_dir().join(format!("polaris-wt-root-{}", crate::model::new_id("c")));
        let wt = create(&repo, &root, "polaris", "x", Some("main")).unwrap();
        assert_eq!(ahead(&wt.path, "main"), 0);
        fs::write(wt.path.join("c.txt"), "c").unwrap();
        git(&wt.path, &["add", "."]).unwrap();
        git(&wt.path, &["-c", "user.email=t@e.com", "-c", "user.name=T", "commit", "-q", "-m", "c"]).unwrap();
        assert_eq!(ahead(&wt.path, "main"), 1);
        assert!(create(&repo, &root, "polaris", "y", Some("no-such-branch")).is_err());
        fs::remove_dir_all(&repo).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn it_reads_porcelain_listings() {
        let text = "worktree /a\nHEAD abc\nbranch refs/heads/main\n\nworktree /b\nHEAD def\ndetached\n";
        assert_eq!(parse_list(text), [Worktree { path: "/a".into(), branch: "main".into() }, Worktree { path: "/b".into(), branch: "(detached)".into() }]);
    }
}
