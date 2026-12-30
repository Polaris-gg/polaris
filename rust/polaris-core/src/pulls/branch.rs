//! What a branch holds that its base does not, for a new pull request.

use super::*;

/// What a new pull request from a folder would hold, read with git only
/// (nothing is fetched: the base is as of the last fetch).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline {
    /// The forge can be used: `gh` is installed (GitHub), or `fj` is signed in to the server (Forgejo).
    pub gh: bool,
    /// Where the branch's repository lives; `origin_repo` and `push_repo` are on it.
    pub forge: Forge,
    /// The branch checked out now.
    pub branch: String,
    /// The remote pushed to: the branch's upstream remote, else `origin`.
    pub remote: String,
    /// The repository's default branch, the suggested base.
    pub base: String,
    /// Branches on the remote, for picking another base.
    pub bases: Vec<String>,
    /// Commits on this branch that the base lacks, newest first.
    pub commits: Vec<crate::git::Commit>,
    /// What those commits change, against where the branch left the base.
    pub files: Vec<crate::model::FileChange>,
    /// Uncommitted changes in the folder, by their paths from it: what `Plan::commit` commits.
    pub uncommitted: Vec<crate::model::FileChange>,
    /// How many other changes the repository has, which no pull request from here takes along.
    pub left_out: usize,
    /// `owner/name` of the repository the folder was cloned from (its `origin`), the
    /// default target. `None` when that is not on the forge.
    pub origin_repo: Option<String>,
    /// `owner/name` of the repository the branch is pushed to (`remote`).
    pub push_repo: Option<String>,
    /// The commit where this branch left the base: the target repository must have it.
    pub fork_point: Option<String>,
    /// Git has no name or email to sign a commit with (`user.name`, `user.email`).
    pub needs_identity: bool,
    /// Real (not GitHub-private) addresses of yours that this branch's commits already carry.
    pub exposed: Vec<String>,
}

impl Outline {
    /// On the base branch itself: the pull request needs a branch of its own.
    pub fn needs_branch(&self, base: &str) -> bool {
        self.branch == base || self.branch == "HEAD"
    }

    /// A title to start from: the one commit's subject, else the branch name in words.
    pub fn suggested_title(&self) -> String {
        match self.commits.as_slice() {
            [one] => one.subject.clone(),
            _ if self.needs_branch(&self.base) => String::new(),
            _ => {
                let name = self.branch.rsplit('/').next().unwrap_or(&self.branch).replace(['-', '_'], " ");
                let mut c = name.trim().chars();
                c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
            }
        }
    }

    /// A description to start from: the commits, oldest first, as a list.
    pub fn suggested_body(&self) -> String {
        if self.commits.len() < 2 {
            return String::new();
        }
        self.commits.iter().rev().map(|c| format!("- {}", c.subject)).collect::<Vec<_>>().join("\n")
    }
}

/// A branch name from a title: `Fix the open folder button` → `fix-the-open-folder-button`.
pub fn branch_from_title(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= 48 {
            break;
        }
    }
    out.trim_end_matches('-').to_owned()
}

pub(crate) fn git_sync(dir: &Path, args: &[&str]) -> Option<String> {
    let out = crate::git::command(dir).ok()?.args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

pub(super) fn numstat(out: &str) -> Vec<crate::model::FileChange> {
    out.lines().filter_map(numstat_line).collect()
}

pub(super) fn numstat_line(line: &str) -> Option<crate::model::FileChange> {
    let mut it = line.splitn(3, '\t');
    let (a, r, path) = (it.next()?, it.next()?, it.next()?);
    Some(crate::model::FileChange { path: path.to_owned(), added: a.parse().unwrap_or(0), removed: r.parse().unwrap_or(0) })
}

/// What a git command run with `-z` lists. Without it git quotes unusual names.
pub(super) fn git_list(dir: &Path, args: &[&str]) -> Result<Vec<String>> {
    crate::git::list(dir, args)
}

/// Each uncommitted change in the folder, sorted by path (a renamed file is one gone and one new),
/// and how many more the repository has: outside the folder, or repositories of their own in it.
pub(crate) fn uncommitted(dir: &Path) -> Result<(Vec<crate::model::FileChange>, usize)> {
    // The list the project panel shows (`git::uncommitted`), so both name the same files.
    let (files, nested) = crate::git::uncommitted(dir)?;
    let elsewhere = git_list(dir, &["status", "--porcelain", "-z", "--untracked-files=normal", "--no-renames", "--ignore-submodules=dirty", "--", ":(top)", ":(exclude)."])?.len();
    Ok((files.into_iter().map(|(path, (added, removed))| crate::model::FileChange { path, added, removed }).collect(), elsewhere + nested))
}

/// `refs/remotes/origin/HEAD` → `main`, for `remote` `origin`.
pub(super) fn default_branch(dir: &Path, remote: &str, bases: &[String]) -> String {
    let head = git_sync(dir, &["symbolic-ref", "--quiet", "--short", &format!("refs/remotes/{remote}/HEAD")]);
    default_of(head.as_deref().and_then(|h| h.strip_prefix(&format!("{remote}/"))), bases)
}

/// The one that the remote's HEAD names, else the likeliest of its branches.
pub(crate) fn default_of(head: Option<&str>, bases: &[String]) -> String {
    if let Some(b) = head {
        return b.to_owned();
    }
    ["main", "master", "trunk", "develop"].into_iter().find(|b| bases.iter().any(|x| x == b)).map(str::to_owned).or_else(|| bases.first().cloned()).unwrap_or_else(|| "main".into())
}

/// How deep [`repos_in`] looks under a project folder for repositories.
pub(super) const REPO_DEPTH: usize = 3;

/// At most this many repositories are offered.
pub(super) const REPO_MAX: usize = 40;

/// The git repositories a pull request from `dir` can come from, and nothing else: `dir`
/// itself when it is in one, and every repository in the folders under it (a project folder
/// that holds one or more checkouts), nearest first, then by path. `dir` comes first unless
/// it has no remote to push to and others were found (a project folder made with `git init`
/// that the real checkouts were cloned into). Hidden folders and build or dependency folders
/// are skipped, and nothing inside a found repository is searched. Blocking.
pub fn repos_in(dir: &Path) -> Vec<PathBuf> {
    let mut found = repos_below(dir);
    if dir.ancestors().any(|d| d.join(".git").exists()) {
        let pushable = git_sync(dir, &["remote"]).is_some_and(|r| !r.is_empty());
        if pushable || found.is_empty() {
            found.insert(0, dir.to_owned());
        } else {
            found.push(dir.to_owned());
        }
    }
    found
}

pub(super) fn repos_below(dir: &Path) -> Vec<PathBuf> {
    let skip = |name: &str| name.starts_with('.') || matches!(name, "node_modules" | "target" | "vendor" | "build" | "dist" | "__pycache__");
    let mut found = vec![];
    let mut level = vec![dir.to_owned()];
    for _ in 0..REPO_DEPTH {
        let mut next = vec![];
        for d in level {
            let Ok(entries) = std::fs::read_dir(&d) else { continue };
            let mut subs: Vec<PathBuf> = entries
                .flatten()
                // `file_type` does not follow links: a linked folder is not searched.
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && !skip(&e.file_name().to_string_lossy()))
                .map(|e| e.path())
                .collect();
            subs.sort();
            for sub in subs {
                if sub.join(".git").exists() {
                    found.push(sub);
                } else {
                    next.push(sub);
                }
            }
        }
        if found.len() >= REPO_MAX {
            break;
        }
        level = next;
    }
    found.truncate(REPO_MAX);
    found
}

/// Reads what a pull request from `dir` against `base` (the default branch
/// when `None`) would hold. Blocking; run it off the UI thread.
pub fn outline(dir: &Path, base: Option<&str>) -> Result<Outline> {
    let branch = git_sync(dir, &["rev-parse", "--abbrev-ref", "HEAD"]).context("This folder is not a git repository.")?;
    let remotes = git_sync(dir, &["remote"]).unwrap_or_default();
    let upstream_remote = git_sync(dir, &["config", &format!("branch.{branch}.remote")]);
    let remote = upstream_remote
        .filter(|r| remotes.lines().any(|l| l == r))
        .or_else(|| remotes.lines().find(|l| *l == "origin").map(str::to_owned))
        .or_else(|| remotes.lines().next().map(str::to_owned))
        .context("This repository has no remote to push to. Add one first (git remote add origin …).")?;
    let prefix = format!("{remote}/");
    let bases: Vec<String> = git_sync(dir, &["for-each-ref", "--sort=-committerdate", "--format=%(refname:short)", &format!("refs/remotes/{remote}")])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix(&prefix))
        .filter(|b| *b != "HEAD")
        .map(str::to_owned)
        .collect();
    let base = base.map(str::to_owned).unwrap_or_else(|| default_branch(dir, &remote, &bases));
    // Compare with the remote's copy of the base when there is one, else the local branch.
    let against = [format!("{remote}/{base}"), base.clone()].into_iter().find(|r| git_sync(dir, &["rev-parse", "--verify", "--quiet", r]).is_some());
    let (commits, files) = match &against {
        Some(a) => {
            let format = "--format=%h\u{1f}%s\u{1f}%an\u{1f}%cr";
            let log = git_sync(dir, &["log", "-n", "50", format, &format!("{a}..HEAD")]).unwrap_or_default();
            let commits = log
                .lines()
                .filter_map(|l| {
                    let mut it = l.split('\u{1f}');
                    Some(crate::git::Commit { hash: it.next()?.to_owned(), subject: it.next()?.to_owned(), author: it.next()?.to_owned(), when: it.next()?.to_owned() })
                })
                .collect();
            (commits, numstat(&git_sync(dir, &["diff", "--numstat", &format!("{a}...HEAD")]).unwrap_or_default()))
        }
        None => (vec![], vec![]),
    };
    let fork_point = against.as_deref().and_then(|a| git_sync(dir, &["merge-base", a, "HEAD"])).filter(|h| !h.is_empty());
    let hosts = crate::forgejo::known_hosts();
    let repo_of = |name: &str| git_sync(dir, &["remote", "get-url", name]).as_deref().and_then(|u| forge_repo(u, &hosts));
    let (pushed, origin) = (repo_of(&remote), repo_of("origin"));
    // The forge of the remote pushed to decides; a repository elsewhere is not a target.
    let forge = pushed.as_ref().or(origin.as_ref()).map(|(f, _)| f.clone()).unwrap_or_default();
    let on_forge = |r: Option<(Forge, String)>| r.filter(|(f, _)| *f == forge).map(|(_, r)| r);
    let push_repo = on_forge(pushed.clone());
    let origin_repo = on_forge(origin).or_else(|| push_repo.clone());
    let needs_identity = git_sync(dir, &["var", "GIT_COMMITTER_IDENT"]).is_none();
    let exposed = match (&forge, &against) {
        (Forge::GitHub, Some(a)) => {
            let log = git_sync(dir, &["log", "--format=%ae%n%ce", &format!("{a}..HEAD")]).unwrap_or_default();
            exposed_emails(&log, &own_idents(dir).into_iter().map(|(_, e)| e).collect::<Vec<_>>())
        }
        _ => vec![],
    };
    let gh = match &forge {
        Forge::GitHub => gh_found(),
        Forge::Forgejo(_) => true,
    };
    let (uncommitted, left_out) = uncommitted(dir)?;
    Ok(Outline { gh, forge, branch, remote, base, bases, commits, files, uncommitted, left_out, origin_repo, push_repo, fork_point, needs_identity, exposed })
}
