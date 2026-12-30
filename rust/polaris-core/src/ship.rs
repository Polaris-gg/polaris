//! Commit, push and pull from the thread details card (`GitActionsControl.tsx`): how the branch of a
//! folder stands with its remote, what to offer for that, and doing it.

use crate::model::FileChange;
use crate::pulls::{self, Forge, HOOKS, git_run, git_sync, on_server};
use anyhow::{Context, Result, bail};
use std::path::Path;

/// How the branch checked out in a folder stands, read with git alone: what the remote has is as of
/// the last fetch or push.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Standing {
    /// `None` when a commit is checked out and no branch.
    pub branch: Option<String>,
    /// Where a push goes: a remote's name, or the address of somebody's fork, which `gh` notes when
    /// it checks out their pull request.
    pub remote: Option<String>,
    /// The repository there, on GitHub or a Forgejo server.
    pub repo: Option<(Forge, String)>,
    /// The branch's own copy on the remote, as `origin/feature`.
    pub copy: Option<String>,
    /// The name that it has there, or gets with a push.
    pub target: String,
    /// It is the branch that pull requests are merged into.
    pub default: bool,
    /// Commits that its copy lacks, else those that no branch of the remote has.
    pub ahead: usize,
    /// Commits of its copy that are missing here.
    pub behind: usize,
    /// Commits that the default branch lacks.
    pub unmerged: usize,
    /// There is no commit yet. Only looked at without a remote.
    pub empty: bool,
}

/// Does two things at once. Each question to git starts a program, which takes a while on Windows.
fn both<A: Send, B>(a: impl FnOnce() -> A + Send, b: impl FnOnce() -> B) -> (A, B) {
    std::thread::scope(|s| {
        let a = s.spawn(a);
        let b = b();
        (a.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)), b)
    })
}

/// Reads it. Nothing is fetched. Blocking.
pub fn standing(dir: &Path) -> Standing {
    let ask = |args: &[&str]| git_sync(dir, args).filter(|s| !s.is_empty());
    let count = |args: &[&str]| ask(&[&["rev-list", "--count"], args].concat()).and_then(|n| n.parse().ok()).unwrap_or(0);
    let settings = || ask(&["config", "--get-regexp", r"^(branch\..*\.((push)?remote|merge)|remote\.pushdefault)$"]).unwrap_or_default();
    let ((remotes, settings), branch) = both(|| both(|| ask(&["remote"]).unwrap_or_default(), settings), || ask(&["symbolic-ref", "--quiet", "--short", "HEAD"]));
    let remotes: Vec<&str> = remotes.lines().collect();
    let first = remotes.iter().find(|r| **r == "origin").or(remotes.first()).map(|r| (*r).to_owned());
    let Some(branch) = branch else { return Standing { remote: first, ..Default::default() } };

    // Where git itself would push it (`git help config`, remote.pushDefault), else to `origin`.
    let set = |key: &str| settings.lines().rev().find_map(|l| l.split_once(' ').filter(|(k, _)| *k == key).map(|(_, v)| v.to_owned()));
    let named = |r: &String| remotes.contains(&r.as_str());
    let usable = |r: &String| named(r) || (r.contains(':') && !r.starts_with('-'));
    let tracked = set(&format!("branch.{branch}.remote"));
    let pushed = [set(&format!("branch.{branch}.pushremote")), set("remote.pushdefault"), tracked.clone()].into_iter().flatten().find(usable);
    let remote = pushed.or_else(|| first.clone());
    // The branch, with where git pushes it, then every branch of the remotes, with where their HEADs
    // lead. (No branch has a colon in its name.)
    let mine = format!("refs/heads/{branch}");
    let refs = || ask(&["for-each-ref", "--format=%(refname):%(symref):%(push:short):%(push:track,nobracket)", &mine, "refs/remotes"]).unwrap_or_default();
    let (refs, url) = both(refs, || remote.as_ref().and_then(|r| address(dir, r)));
    let refs: Vec<(&str, &str, &str, &str)> = refs.lines().filter_map(|l| { let mut parts = l.splitn(4, ':'); Some((parts.next()?, parts.next()?, parts.next()?, parts.next()?)) }).collect();
    let known: Vec<(&str, &str)> = refs.iter().filter(|(r, ..)| *r != mine).map(|(r, to, ..)| (*r, *to)).collect();
    let there = |name: &str| known.iter().any(|(r, _)| *r == name);

    // Its copy there. Git's own answer first, which goes by `push.default`. It has none for a branch
    // that was cut from another one of the remote and so tracks that one: this is its base.
    let own = refs.iter().find(|(r, ..)| *r == mine).map(|(_, _, copy, sync)| (*copy, *sync)).filter(|(copy, sync)| !copy.is_empty() && *sync != "gone").map(|(copy, sync)| (copy.to_owned(), counts(sync)));
    let named_alike = || {
        let copy = format!("{}/{branch}", remote.as_ref().filter(|r| named(r))?);
        there(&format!("refs/remotes/{copy}")).then(|| {
            let (ahead, behind) = (count(&[&format!("refs/remotes/{copy}..HEAD")]), count(&[&format!("HEAD..refs/remotes/{copy}")]));
            (copy, (ahead, behind))
        })
    };
    let own = own.or_else(named_alike);
    let (copy, (ahead, behind)) = match own {
        Some((copy, sync)) => (Some(copy), sync),
        // Nothing is ahead of nowhere.
        None if remote.is_none() => (None, (0, 0)),
        None => {
            let elsewhere = remote.as_ref().filter(|r| named(r)).map_or("--remotes".to_owned(), |r| format!("--remotes={r}"));
            (None, (count(&["HEAD", "--not", &elsewhere]), 0))
        }
    };

    let target = match (&copy, &remote) {
        (Some(copy), Some(remote)) => copy.strip_prefix(remote.as_str()).and_then(|b| b.strip_prefix('/')).map(str::to_owned),
        // Somebody's fork: their branch, which can have another name here.
        (None, Some(remote)) if remote.contains(':') => set(&format!("branch.{branch}.merge")).and_then(|b| b.strip_prefix("refs/heads/").map(str::to_owned)),
        _ => None,
    };
    let target = target.unwrap_or_else(|| branch.clone());

    // The branch it is meant for is that of the remote it came from.
    let home = tracked.filter(named).or(first);
    let (default, unmerged) = match &home {
        None => (["main", "master"].contains(&branch.as_str()), 0),
        Some(home) => {
            let folder = format!("refs/remotes/{home}/");
            let (heads, bases): (Vec<_>, Vec<_>) = known.iter().filter_map(|(r, to)| Some((r.strip_prefix(&folder)?, *to))).partition(|(b, _)| *b == "HEAD");
            let bases: Vec<String> = bases.into_iter().map(|(b, _)| b.to_owned()).collect();
            let base = pulls::default_of(heads.first().and_then(|(_, to)| to.strip_prefix(&folder)), &bases);
            // On a remote with nothing on it yet, the first branch will be the default one.
            let first = bases.is_empty() && branch == "master";
            let unmerged = match &copy {
                _ if !bases.contains(&base) => 0,
                Some(copy) if *copy == format!("{home}/{base}") => ahead,
                _ => count(&[&format!("{folder}{base}..HEAD")]),
            };
            (branch == base || first, unmerged)
        }
    };
    let repo = url.and_then(|url| pulls::forge_repo(&url, &crate::forgejo::known_hosts()));
    let empty = remote.is_none() && head(dir).is_empty();
    Standing { branch: Some(branch), remote, repo, copy, target, default, ahead, behind, unmerged, empty }
}

/// The repository that a new branch of this folder goes to, if its server has pull requests. Blocking.
pub fn home(dir: &Path) -> Option<(Forge, String)> {
    let ask = |args: &[&str]| git_sync(dir, args).filter(|s| !s.is_empty());
    let remotes = ask(&["remote"])?;
    let known = |name: &str| remotes.lines().any(|r| r == name);
    let set = ask(&["config", "remote.pushdefault"]).filter(|r| known(r));
    let remote = set.or_else(|| known("origin").then(|| "origin".to_owned())).or_else(|| remotes.lines().next().map(str::to_owned))?;
    pulls::forge_repo(&address(dir, &remote)?, &crate::forgejo::known_hosts())
}

impl Standing {
    /// It is on a server that has pull requests, where one can come from it: the repository and the
    /// branch there.
    pub fn there(&self) -> Option<(&(Forge, String), &str)> {
        let sent = self.copy.is_some() || self.remote.as_ref().is_some_and(|r| r.contains(':'));
        self.repo.as_ref().filter(|_| sent && !self.default).map(|repo| (repo, self.target.as_str()))
    }
}

/// Where git pushes to for a remote, or the address that it already is.
fn address(dir: &Path, remote: &str) -> Option<String> {
    if remote.contains(':') { Some(remote.to_owned()) } else { git_sync(dir, &["remote", "get-url", "--push", remote]) }
}

/// `ahead 2, behind 1` as numbers.
fn counts(sync: &str) -> (usize, usize) {
    let of = |word: &str| sync.split(", ").find_map(|part| part.strip_prefix(word)?.trim().parse().ok()).unwrap_or(0);
    (of("ahead"), of("behind"))
}

/// A step that can be taken with a branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Commit,
    /// Commit, then push.
    Send,
    Push,
    Pull,
    /// Make a pull request. Its dialog commits and pushes what is not there yet.
    Propose,
    /// Make a repository on a server for one that has no remote.
    Publish,
}

/// A step by its name, and why it cannot be taken now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
    pub step: Step,
    pub label: &'static str,
    pub no: Option<&'static str>,
}

const CLEAN: &str = "Worktree is clean. Make changes before committing.";

/// The one step that comes next (`resolveQuickAction`), with uncommitted `changes` in the folder.
/// `proposed`: the branch has its pull request.
pub fn next(s: &Standing, changes: bool, proposed: bool) -> Offer {
    let go = |step, label| Offer { step, label, no: None };
    let not = |step, label, why| Offer { step, label, no: Some(why) };
    // Nothing is left to propose.
    let direct = proposed || s.default;
    if s.branch.is_none() {
        return not(Step::Commit, "Commit", "Create and check out a branch before pushing or opening a pull request.");
    }
    if s.remote.is_none() {
        return match (changes, s.empty) {
            (true, _) => go(Step::Commit, "Commit"),
            (false, true) => not(Step::Commit, "Commit", CLEAN),
            (false, false) => go(Step::Publish, "Publish repository"),
        };
    }
    if s.behind > 0 {
        // The remote would refuse a push.
        return match (s.ahead > 0, changes) {
            (false, _) => go(Step::Pull, "Pull"),
            (true, true) => go(Step::Commit, "Commit"),
            (true, false) => not(Step::Pull, "Sync branch", "Branch has diverged from upstream. Rebase/merge first."),
        };
    }
    if changes {
        return if direct { go(Step::Send, "Commit & push") } else { go(Step::Propose, "Commit, push & PR") };
    }
    if s.ahead > 0 {
        return if direct { go(Step::Push, "Push") } else { go(Step::Propose, "Push & create PR") };
    }
    if !direct && s.copy.is_none() {
        return not(Step::Push, "Push", "No local commits to push.");
    }
    if !direct && s.unmerged > 0 {
        return go(Step::Propose, "Create PR");
    }
    not(Step::Commit, "Commit", "Branch is up to date. No action needed.")
}

/// All of them, for the menu (`buildMenuItems`). Its _Pull_ is an extra: the Electron app fetches by
/// itself, and here a branch can be behind without knowing it. An `open` pull request has a row of
/// its own.
pub fn steps(s: &Standing, changes: bool, open: bool) -> Vec<Offer> {
    let when = |step, label, no: &[(bool, &'static str)]| Offer { step, label, no: no.iter().find(|(is, _)| *is).map(|(_, why)| *why) };
    let mut all = vec![when(Step::Commit, "Commit", &[(!changes, CLEAN)])];
    let loose = s.branch.is_none();
    if s.remote.is_none() {
        let no = [(loose, "Detached HEAD: check out a branch before publishing."), (s.empty, "Commit something before publishing.")];
        all.push(when(Step::Publish, "Publish repository", &no));
        return all;
    }
    let ahead = s.ahead > 0;
    all.push(when(
        Step::Push,
        "Push",
        &[
            (loose, "Detached HEAD: check out a branch before pushing."),
            (s.behind > 0, "Branch is behind upstream. Pull/rebase before pushing."),
            (!ahead && changes, "Commit or stash local changes before pushing."),
            (!ahead, "No local commits to push."),
        ],
    ));
    all.push(when(
        Step::Pull,
        "Pull",
        &[(loose, "Detached HEAD: check out a branch before pulling."), (s.copy.is_none(), "This branch is not on the remote yet."), (ahead && s.behind > 0, "Branch has diverged from upstream. Rebase/merge first.")],
    ));
    if !open {
        all.push(when(
            Step::Propose,
            "Create PR",
            &[
                (loose, "Detached HEAD: check out a branch before creating a pull request."),
                (s.behind > 0, "Branch is behind upstream. Pull/rebase before creating a pull request."),
                (!changes && s.unmerged == 0, "No local commits to include in a pull request."),
            ],
        ));
    }
    all
}

/// What the commit dialog shows, and what a commit needs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sheet {
    pub standing: Standing,
    /// Each uncommitted change in the folder, by its path from there.
    pub files: Vec<FileChange>,
    /// How many more the repository has, which a commit from here leaves alone.
    pub left_out: usize,
    /// The last commit. Empty before the first one.
    pub head: String,
    /// Git has no name or address to sign a commit with.
    pub needs_identity: bool,
    /// The address that git would sign it with, where everybody could read it: the branch goes to
    /// GitHub, and this is not the private address that GitHub gives.
    pub exposed: Option<String>,
}

fn head(dir: &Path) -> String {
    git_sync(dir, &["rev-parse", "--verify", "--quiet", "HEAD"]).unwrap_or_default()
}

/// Reads the folder for the dialog. Blocking.
pub fn sheet(dir: &Path) -> Result<Sheet> {
    let ((files, standing), (signers, head)) = both(|| both(|| pulls::uncommitted(dir), || standing(dir)), || both(|| pulls::own_idents(dir), || head(dir)));
    let (files, left_out) = files?;
    // Its author and its committer.
    let mut sheet = Sheet { standing, files, left_out, head, needs_identity: signers.len() < 2, exposed: None };
    sheet.exposed = signers.into_iter().map(|(_, address)| address).find(|a| sheet.github() && !pulls::is_private_email(a));
    Ok(sheet)
}

impl Sheet {
    /// The branch goes to GitHub, where a commit is public with its address.
    pub fn github(&self) -> bool {
        self.standing.repo.as_ref().is_some_and(|(forge, _)| forge.is_github())
    }
}

/// What to commit, and how.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub files: Vec<FileChange>,
    pub message: String,
    /// On a new branch, named after the message.
    pub on_new_branch: bool,
    /// Name and address when git has none, and whether git should keep them for every repository.
    pub identity: Option<(String, String)>,
    pub keep_identity: bool,
    /// It may carry `Sheet::exposed` if GitHub does not say what your private address is.
    pub may_expose: bool,
}

/// What is wrong with a plan, before anything is done.
pub fn check(sheet: &Sheet, plan: &Plan) -> Result<(), String> {
    if plan.files.is_empty() {
        return Err("Pick at least one file to commit.".into());
    }
    if subject(&plan.message).is_empty() {
        return Err("Write a message for the commit.".into());
    }
    if sheet.needs_identity {
        match &plan.identity {
            Some((name, email)) => pulls::check_identity(name, email)?,
            None => return Err("Git has no name and email to sign the commit with: fill them in.".into()),
        }
    }
    Ok(())
}

/// The first line of a commit message.
pub fn subject(message: &str) -> &str {
    message.trim().lines().next().unwrap_or_default().trim()
}

/// Commits the picked files as they are in the folder now, and nothing else. Says the commit's short
/// name.
pub async fn commit(dir: &Path, sheet: &Sheet, plan: &Plan) -> Result<String> {
    check(sheet, plan).map_err(anyhow::Error::msg)?;
    if head(dir) != sheet.head {
        bail!("The branch has changed since its files were listed. Look them over, then try once more.");
    }
    let ident = match pulls::signed(dir, sheet.github(), plan.identity.as_ref(), plan.keep_identity).await {
        Ok(ident) => ident,
        // As git is set up.
        Err(_) if plan.may_expose && plan.identity.is_none() => vec![],
        Err(e) => return Err(e),
    };
    let moved = if plan.on_new_branch { Some(branch_off(dir, subject(&plan.message)).await?) } else { None };
    pulls::commit_files(dir, &plan.files, plan.message.trim(), &pulls::by_name(&ident)).await.map_err(|e| match &moved {
        Some(name) => anyhow::anyhow!("{e:#} (You are now on branch {name}; your changes are kept.)"),
        None => e,
    })?;
    git_sync(dir, &["rev-parse", "--short", "HEAD"]).context("Git did not say which commit it made.")
}

/// Starts a branch where the checked-out one is and switches to it, with what is not committed. It is
/// named after `words`.
pub async fn branch_off(dir: &Path, words: &str) -> Result<String> {
    let name = free_branch(dir, words);
    pulls::check_branch_name(dir, &name).await?;
    git_run(dir, &["switch", "-c", &name], 30).await?;
    Ok(name)
}

/// A name for the branch of a commit that no branch has, here or on a remote (`resolveAutoFeatureBranchName`).
fn free_branch(dir: &Path, subject: &str) -> String {
    let taken = git_sync(dir, &["for-each-ref", "--format=%(refname)", "refs/heads", "refs/remotes"]).unwrap_or_default();
    let words = pulls::branch_from_title(subject);
    let name = format!("feature/{}", if words.is_empty() { "update" } else { &words });
    let is_free = |name: &String| !taken.lines().any(|r| r.strip_prefix("refs/heads/").or_else(|| r.strip_prefix("refs/remotes/")?.split_once('/').map(|(_, b)| b)).is_some_and(|b| b.eq_ignore_ascii_case(name)));
    std::iter::once(name.clone()).chain((2..).map(|n| format!("{name}-{n}"))).find(is_free).unwrap_or(name)
}

/// Pushes the branch to its copy on the remote, which is made when there is none. For an isolated
/// project `repo` is the repository that you agreed to: its agent can have changed the remote. Says
/// where it went (`origin/feature`).
pub async fn push(dir: &Path, repo: Option<&str>) -> Result<String> {
    let s = standing(dir);
    let branch = s.branch.clone().context("Cannot push from detached HEAD.")?;
    let remote = s.remote.clone().context("Cannot push because no git remote is configured for this repository.")?;
    let forge = s.repo.as_ref().map(|(forge, _)| forge.clone()).unwrap_or_default();
    let target = s.target.clone();
    let to = format!("{}/{target}", s.repo.as_ref().filter(|_| remote.contains(':')).map_or(remote.as_str(), |(_, repo)| repo));
    if crate::sandbox::is_isolated(dir) {
        let (address, repo) = (address(dir, &remote).unwrap_or_default(), repo.unwrap_or_default());
        if repo.is_empty() || !pulls::goes_to(&address, &forge, repo) {
            bail!("This project is isolated, and its remote {remote} pushes to “{address}”. If that is right, push in a terminal.");
        }
        pulls::relay_push(dir, &forge, &remote, &address, &target).await?;
        return Ok(to);
    }
    let what = format!("HEAD:refs/heads/{target}");
    // It gets its copy as what it tracks, unless it tracks one of the same name elsewhere.
    let tracks = git_sync(dir, &["config", &format!("branch.{branch}.merge")]).is_some_and(|b| b == format!("refs/heads/{branch}"));
    let track = target == branch && !tracks && !remote.contains(':');
    let args: Vec<&str> = [["push"].as_slice(), if track { &["-u"] } else { &[] }, &[&remote, &what]].concat();
    on_server(|| crate::git::command(dir), &forge, &args, HOOKS).await?;
    Ok(to)
}

/// Fetches the branch's copy and brings the branch up to it, if that takes no merge. Says which
/// copy, and how many commits came.
pub async fn pull(dir: &Path) -> Result<(String, usize)> {
    let s = standing(dir);
    let (copy, remote, branch) = (s.copy.clone().context("This branch is not on the remote yet.")?, s.remote.clone().unwrap_or_default(), s.target.clone());
    let forge = s.repo.as_ref().map(|(forge, _)| forge.clone()).unwrap_or_default();
    let there = format!("refs/remotes/{copy}");
    if crate::sandbox::is_isolated(dir) {
        // Fetching gives nothing away, so its address is only not one that runs something.
        let address = git_sync(dir, &["remote", "get-url", &remote]).unwrap_or_default();
        if !s.repo.as_ref().is_some_and(|(forge, repo)| pulls::goes_to(&address, forge, repo)) {
            bail!("This project is isolated, and its remote {remote} is “{address}”. If that is right, pull in a terminal.");
        }
        pulls::relay_fetch(dir, &forge, &address, &format!("refs/heads/{branch}")).await?;
        git_run(dir, &["update-ref", &there, "FETCH_HEAD"], 10).await?;
    } else {
        on_server(|| crate::git::command(dir), &forge, &["fetch", &remote], HOOKS).await?;
    }
    let count = |range: String| git_sync(dir, &["rev-list", "--count", &range]).and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
    let new = count(format!("HEAD..{there}"));
    if new > 0 {
        if count(format!("{there}..HEAD")) > 0 {
            bail!("The branch has diverged from {copy}: both have commits the other lacks. Rebase or merge first.");
        }
        crate::git::check_switch(dir, &there)?;
        git_run(dir, &["merge", "--ff-only", &there], 120).await?;
    }
    Ok((copy, new))
}

/// Asks what is new on the remote that the branch goes to, and on the one it came from, and says
/// whether there was something. Nothing in the folder changes. It runs without anybody having asked
/// for it, so it asks nobody for a sign-in.
pub async fn fetch(dir: &Path) -> Result<bool> {
    if crate::sandbox::is_isolated(dir) {
        return Ok(false);
    }
    let at = dir.to_owned();
    let remotes = tokio::task::spawn_blocking(move || {
        let (own, all) = both(|| standing(&at).remote, || git_sync(&at, &["remote"]).unwrap_or_default());
        let first = all.lines().find(|r| *r == "origin").or(all.lines().next()).map(str::to_owned);
        let mut remotes: Vec<String> = own.into_iter().filter(|own| all.lines().any(|r| r == own)).chain(first).collect();
        remotes.dedup();
        let forge = |r: &String| Some(pulls::forge_repo(&git_sync(&at, &["remote", "get-url", r])?, &crate::forgejo::known_hosts())?.0);
        remotes.into_iter().map(|r| (forge(&r).unwrap_or_default(), r)).collect::<Vec<_>>()
    });
    let git = || {
        let mut git = crate::git::command(dir)?;
        git.envs([("GCM_INTERACTIVE", "never"), ("GIT_ASKPASS", ""), ("SSH_ASKPASS_REQUIRE", "never")]);
        Ok(git)
    };
    let known = || {
        let at = dir.to_owned();
        tokio::task::spawn_blocking(move || git_sync(&at, &["for-each-ref", "--format=%(objectname) %(refname)", "refs/remotes"]))
    };
    let before = known().await?;
    for (forge, remote) in remotes.await? {
        on_server(git, &forge, &["fetch", "--quiet", &remote], 60).await?;
    }
    Ok(known().await? != before)
}

/// Where a new worktree of a folder begins at best: at what the remote has of its branch, for which
/// it is asked now. `None`: at what is here, because nothing newer is there, the remote does not
/// answer in time, or there are commits here that it lacks.
pub async fn newest(dir: &Path) -> Option<String> {
    let _ = tokio::time::timeout(std::time::Duration::from_secs(20), fetch(dir)).await;
    let at = dir.to_owned();
    let now = tokio::task::spawn_blocking(move || standing(&at)).await.ok()?;
    now.copy.filter(|_| now.ahead == 0 && now.behind > 0)
}

/// The checked-out commit: its short name, and the first line of its message.
pub fn last(dir: &Path) -> Option<(String, String)> {
    let line = git_sync(dir, &["log", "-1", "--format=%h %s"])?;
    Some(line.split_once(' ').map_or((line.clone(), String::new()), |(hash, words)| (hash.to_owned(), words.to_owned())))
}

/// Makes the folder a repository.
pub async fn init(dir: &Path) -> Result<()> {
    git_run(dir, &["init"], 30).await.map(|_| ())
}

/// The picked changes as one diff for an agent to read. Blocking.
pub fn changes_text(dir: &Path, files: &[FileChange]) -> String {
    pulls::cap(crate::git::diff_text(dir, files), pulls::DESCRIBE_DIFF_MAX)
}

/// What an agent is asked for the message (`buildCommitMessagePrompt`). `notes`: those of `writing`.
pub fn message_prompt(branch: Option<&str>, files: &[FileChange], diff: &str, notes: &str) -> String {
    let list: String = files.iter().map(|f| format!("{} +{} -{}\n", f.path, f.added, f.removed)).collect();
    format!(
        "Write a concise git commit message.\n\n\
         Reply with the message only: no preamble, no closing remarks, no quotes, not wrapped in a code block. Rules:\n\
         - the first line is imperative, at most 72 characters, and has no trailing period\n\
         - then, only if it helps, an empty line and a few short bullet points\n\
         - name the primary user-visible or developer-visible change\n\
         Do not edit files or run commands: everything needed is below.\n{notes}\n\
         Branch: {}\n\nFiles:\n{list}\nDiff:\n```diff\n{diff}\n```\n",
        branch.unwrap_or("(detached)")
    )
}

/// An agent's reply as a commit message: out of a code block or quotes, without a period at the end
/// of its first line, and with an empty line after that.
pub fn clean_message(reply: &str) -> String {
    let text = pulls::clean_description(reply);
    let (first, rest) = text.split_once('\n').unwrap_or((&text, ""));
    let first = first.trim().trim_start_matches('#').trim();
    let first = ['"', '`', '\''].iter().find_map(|q| first.strip_prefix(*q)?.strip_suffix(*q)).unwrap_or(first);
    let first = first.strip_suffix('.').filter(|f| !f.ends_with('.')).unwrap_or(first).trim();
    match rest.trim() {
        "" => first.to_owned(),
        rest => format!("{first}\n\n{rest}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn run(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    fn wait<T>(f: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(f)
    }

    /// A folder with a server, and repositories in it that go by none of your settings for pushes.
    struct Harbor(PathBuf);

    impl Harbor {
        fn new() -> Self {
            let root = std::env::temp_dir().join(crate::model::new_id("ship"));
            std::fs::create_dir_all(&root).unwrap();
            run(&root, &["init", "-q", "--bare", "-b", "main", "server.git"]);
            Harbor(root)
        }

        fn repo(&self, name: &str) -> PathBuf {
            let dir = self.0.join(name);
            run(&self.0, &["init", "-q", "-b", "main", name]);
            for (key, value) in [("user.email", "t@example.com"), ("user.name", "T"), ("core.autocrlf", "false"), ("push.default", "simple"), ("branch.autoSetupMerge", "true")] {
                run(&dir, &["config", key, value]);
            }
            dir
        }

        /// One with the server as its `origin`, and what is there.
        fn clone(&self, name: &str) -> PathBuf {
            let dir = self.repo(name);
            run(&dir, &["remote", "add", "origin", &self.server("server.git")]);
            run(&dir, &["fetch", "-q"]);
            if !run(&dir, &["branch", "-r"]).is_empty() {
                run(&dir, &["reset", "-q", "--hard", "origin/main"]);
                run(&dir, &["branch", "-q", "--set-upstream-to=origin/main"]);
            }
            dir
        }

        fn server(&self, name: &str) -> String {
            self.0.join(name).to_str().unwrap().replace('\\', "/")
        }

        /// The branch's last subject on the server.
        fn there(&self, server: &str, branch: &str) -> String {
            run(&self.0.join(server), &["log", "-1", "--format=%s", branch])
        }
    }

    impl Drop for Harbor {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn save(dir: &Path, name: &str, words: &str) {
        std::fs::write(dir.join(name), words).unwrap();
        run(dir, &["add", "-A"]);
        run(dir, &["commit", "-q", "-m", words]);
    }

    fn plan(files: &[&str], message: &str) -> Plan {
        Plan { files: files.iter().map(|f| FileChange { path: (*f).into(), added: 1, removed: 0 }).collect(), message: message.into(), ..Default::default() }
    }

    #[test]
    fn a_worktree_begins_at_what_the_remote_has() {
        let harbor = Harbor::new();
        let app = harbor.clone("app");
        save(&app, "a.txt", "first");
        assert_eq!(wait(newest(&app)), None, "the branch is not there");
        run(&app, &["push", "-q", "-u", "origin", "main"]);
        assert_eq!(wait(newest(&app)), None, "the same is there");
        let mate = harbor.clone("mate");
        save(&mate, "b.txt", "theirs");
        run(&mate, &["push", "-q", "origin", "main"]);
        assert_eq!(wait(newest(&app)).as_deref(), Some("origin/main"));
        let tree = crate::worktree::create(&app, &harbor.0.join("trees"), "polaris", "Piers", Some("origin/main")).unwrap();
        assert!(tree.path.join("b.txt").exists() && !app.join("b.txt").exists());
        assert_eq!(standing(&tree.path).copy, None, "what is committed there does not go to main");
        // One that does not answer has what it had.
        std::fs::rename(harbor.0.join("server.git"), harbor.0.join("away.git")).unwrap();
        assert_eq!(wait(newest(&app)).as_deref(), Some("origin/main"));
        save(&app, "c.txt", "ours");
        assert_eq!(wait(newest(&app)), None);
    }

    #[test]
    fn a_branch_knows_how_it_stands_with_its_remote() {
        let harbor = Harbor::new();
        let alone = harbor.repo("alone");
        let bare = Standing { branch: Some("main".into()), target: "main".into(), default: true, ..Default::default() };
        assert_eq!(standing(&alone), Standing { empty: true, ..bare.clone() }, "before the first commit, and without a remote");
        save(&alone, "a.txt", "first");
        assert_eq!(standing(&alone), bare);

        let app = harbor.clone("app");
        save(&app, "a.txt", "first");
        let new = standing(&app);
        assert_eq!((new.remote.as_deref(), new.copy.as_deref(), new.default, new.ahead, new.unmerged), (Some("origin"), None, true, 1, 0), "nothing is on the remote yet");
        assert_eq!(wait(push(&app, None)).unwrap(), "origin/main");
        let level = standing(&app);
        assert_eq!((level.copy.as_deref(), level.default, level.ahead, level.behind), (Some("origin/main"), true, 0, 0));

        // Somebody else pushes, and this one has a commit too.
        let mate = harbor.clone("mate");
        save(&mate, "b.txt", "theirs");
        run(&mate, &["push", "-q"]);
        save(&app, "a.txt", "mine");
        assert_eq!((standing(&app).ahead, standing(&app).behind), (1, 0), "nothing is fetched here");
        run(&app, &["fetch", "-q"]);
        assert_eq!((standing(&app).ahead, standing(&app).behind), (1, 1));

        // A branch that was cut from the remote's tracks that, which is not its own copy.
        run(&app, &["switch", "-q", "-c", "piers", "origin/main"]);
        assert_eq!(run(&app, &["rev-parse", "--abbrev-ref", "@{upstream}"]), "origin/main");
        let cut = standing(&app);
        assert_eq!((cut.copy.as_deref(), cut.default, cut.ahead, cut.behind, cut.unmerged), (None, false, 0, 0, 0));
        save(&app, "c.txt", "piers");
        assert_eq!((standing(&app).ahead, standing(&app).unmerged), (1, 1));
        assert_eq!(wait(push(&app, None)).unwrap(), "origin/piers");
        assert_eq!((harbor.there("server.git", "piers"), harbor.there("server.git", "main")), ("piers".into(), "theirs".into()));
        assert_eq!(run(&app, &["rev-parse", "--abbrev-ref", "@{upstream}"]), "origin/piers", "from now on it tracks its own");
        let sent = standing(&app);
        assert_eq!((sent.copy.as_deref(), sent.ahead, sent.behind, sent.unmerged), (Some("origin/piers"), 0, 0, 1));
        assert_eq!(sent.there(), None, "this server has no pull requests");
        run(&app, &["config", "remote.origin.pushurl", "https://github.com/harbor/app.git"]);
        assert_eq!(standing(&app).there(), Some((&(Forge::GitHub, "harbor/app".to_owned()), "piers")));
        run(&app, &["config", "--unset", "remote.origin.pushurl"]);

        // The branch is gone on the remote.
        run(&mate, &["push", "-q", "origin", "--delete", "piers"]);
        run(&app, &["fetch", "-q", "--prune"]);
        assert_eq!((standing(&app).copy, standing(&app).ahead), (None, 1));
        run(&app, &["switch", "-q", "--detach"]);
        assert_eq!((standing(&app).branch, standing(&app).remote.as_deref()), (None, Some("origin")));
    }

    #[test]
    fn new_branches_have_one_home() {
        let harbor = Harbor::new();
        let dir = harbor.repo("app");
        assert_eq!(home(&dir), None);
        run(&dir, &["remote", "add", "fork", "git@github.com:ann/app.git"]);
        assert_eq!(home(&dir), Some((Forge::GitHub, "ann/app".into())), "the only one");
        run(&dir, &["remote", "add", "origin", "https://github.com/harbor/app.git"]);
        assert_eq!(home(&dir), Some((Forge::GitHub, "harbor/app".into())));
        run(&dir, &["config", "remote.pushdefault", "fork"]);
        assert_eq!(home(&dir), Some((Forge::GitHub, "ann/app".into())), "where git pushes");
        run(&dir, &["config", "remote.pushdefault", "origin"]);
        run(&dir, &["remote", "set-url", "origin", &harbor.server("server.git")]);
        assert_eq!(home(&dir), None, "a folder has no pull requests");
    }

    #[test]
    fn a_push_goes_where_git_would_send_it() {
        let harbor = Harbor::new();
        let app = harbor.clone("app");
        save(&app, "a.txt", "first");
        wait(push(&app, None)).unwrap();
        // Work goes to a fork, updates come from the original.
        run(&harbor.0, &["init", "-q", "--bare", "-b", "main", "fork.git"]);
        run(&app, &["remote", "add", "fork", &harbor.server("fork.git")]);
        run(&app, &["config", "remote.pushDefault", "fork"]);
        save(&app, "a.txt", "for the fork");
        assert_eq!(standing(&app).remote.as_deref(), Some("fork"));
        assert_eq!(wait(push(&app, None)).unwrap(), "fork/main");
        assert_eq!((harbor.there("fork.git", "main"), harbor.there("server.git", "main")), ("for the fork".into(), "first".into()));
        assert_eq!(run(&app, &["rev-parse", "--abbrev-ref", "@{upstream}"]), "origin/main", "updates still come from there");
        assert_eq!((standing(&app).copy.as_deref(), standing(&app).ahead), (Some("fork/main"), 0));
        // Both are asked what is new, and nothing changes here.
        let mate = harbor.clone("mate");
        save(&mate, "b.txt", "theirs");
        for to in ["origin", &harbor.server("fork.git")] {
            run(&mate, &["push", "-q", "--force", to, "main"]);
        }
        let here = run(&app, &["rev-parse", "HEAD"]);
        assert!(wait(fetch(&app)).unwrap() && !wait(fetch(&app)).unwrap());
        let theirs = run(&mate, &["rev-parse", "HEAD"]);
        assert_eq!(run(&app, &["rev-parse", "origin/main", "fork/main", "HEAD"]).lines().collect::<Vec<_>>(), [&theirs, &theirs, &here]);
        assert_eq!(wait(newest(&app)), None, "a worktree must not lack the commit that is only here");

        // Somebody's pull request, as `gh pr checkout` leaves it: an address, and their branch's name.
        run(&harbor.0, &["init", "-q", "--bare", "-b", "main", "theirs.git"]);
        run(&app, &["switch", "-q", "-c", "ann/main"]);
        let url = format!("file:///{}", harbor.server("theirs.git").trim_start_matches('/'));
        for (key, value) in [("remote", url.as_str()), ("pushRemote", &url), ("merge", "refs/heads/main")] {
            run(&app, &["config", &format!("branch.ann/main.{key}"), value]);
        }
        save(&app, "a.txt", "for Ann");
        let theirs = standing(&app);
        assert_eq!((theirs.remote.as_deref(), theirs.target.as_str(), theirs.default), (Some(url.as_str()), "main", false));
        wait(push(&app, None)).unwrap();
        assert_eq!(harbor.there("theirs.git", "main"), "for Ann");
        assert_eq!(run(&app, &["config", "branch.ann/main.remote"]), url);
        // A setting cannot smuggle an option in.
        run(&app, &["config", "branch.ann/main.pushRemote", "--exec=evil:x"]);
        run(&app, &["config", "branch.ann/main.remote", "gone"]);
        assert_eq!(standing(&app).remote.as_deref(), Some("fork"));
    }

    #[test]
    fn a_pull_only_moves_forward() {
        let harbor = Harbor::new();
        let app = harbor.clone("app");
        save(&app, "a.txt", "first");
        assert!(wait(pull(&app)).unwrap_err().to_string().contains("not on the remote"));
        wait(push(&app, None)).unwrap();
        assert_eq!(wait(pull(&app)).unwrap(), ("origin/main".to_owned(), 0));
        let mate = harbor.clone("mate");
        save(&mate, "a.txt", "theirs");
        run(&mate, &["push", "-q"]);

        // Pushing over it is refused, in words that say what to do.
        save(&app, "b.txt", "mine");
        assert_eq!(wait(push(&app, None)).unwrap_err().to_string(), "git push: The remote has commits that are not here. Pull them first.");
        let diverged = wait(pull(&app)).unwrap_err().to_string();
        assert!(diverged.contains("diverged from origin/main"), "{diverged}");
        run(&app, &["reset", "-q", "--hard", "HEAD~1"]);

        // What is not committed stays, or git says which file is in the way.
        std::fs::write(app.join("a.txt"), "not committed").unwrap();
        let refused = wait(pull(&app)).unwrap_err().to_string();
        assert!(refused.contains("a.txt") && !refused.contains("Aborting"), "{refused}");
        assert_eq!(std::fs::read_to_string(app.join("a.txt")).unwrap(), "not committed");
        std::fs::write(app.join("a.txt"), "first").unwrap();
        std::fs::write(app.join("new.txt"), "stays").unwrap();
        assert_eq!(wait(pull(&app)).unwrap(), ("origin/main".to_owned(), 1));
        assert_eq!((std::fs::read_to_string(app.join("a.txt")).unwrap(), std::fs::read_to_string(app.join("new.txt")).unwrap()), ("theirs".into(), "stays".into()));
    }

    #[test]
    fn a_commit_has_the_picked_files_and_can_start_a_branch() {
        let harbor = Harbor::new();
        let app = harbor.clone("app");
        for name in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(app.join(name), "one\n").unwrap();
        }
        // The first one of a repository.
        let first = sheet(&app).unwrap();
        assert_eq!((first.files.len(), first.head.as_str(), first.github(), first.standing.default), (3, "", false, true));
        assert_eq!((first.needs_identity, first.exposed.as_deref()), (false, None), "this server is not GitHub");
        assert_eq!(last(&app), None);
        let made = wait(commit(&app, &first, &plan(&["a.txt", "b.txt"], "  First piers\n\n- two of them\n"))).unwrap();
        assert_eq!(last(&app), Some((made.clone(), "First piers".into())));
        assert_eq!(run(&app, &["log", "--format=%h|%s|%b"]), format!("{made}|First piers|- two of them"));
        assert_eq!(run(&app, &["status", "--porcelain"]), "?? c.txt");

        // On a branch of its own, by a name that is free here and on the remote.
        wait(push(&app, None)).unwrap();
        run(&app, &["push", "-q", "origin", "HEAD:refs/heads/feature/count-the-piers"]);
        let next = sheet(&app).unwrap();
        wait(commit(&app, &next, &Plan { on_new_branch: true, ..plan(&["c.txt"], "Count the piers!") })).unwrap();
        assert_eq!(standing(&app).branch.as_deref(), Some("feature/count-the-piers-2"));
        assert_eq!(wait(push(&app, None)).unwrap(), "origin/feature/count-the-piers-2");

        // Not when a commit came in between, and not without a file or a word.
        std::fs::write(app.join("d.txt"), "one\n").unwrap();
        assert!(wait(commit(&app, &next, &plan(&["d.txt"], "Late"))).unwrap_err().to_string().contains("has changed"));
        let now = sheet(&app).unwrap();
        assert!(check(&now, &plan(&[], "x")).is_err() && check(&now, &plan(&["d.txt"], " \n ")).is_err() && check(&now, &plan(&["d.txt"], "x")).is_ok());
        let nameless = Sheet { needs_identity: true, ..now };
        assert!(check(&nameless, &plan(&["d.txt"], "x")).unwrap_err().contains("name and email"));
        assert!(check(&nameless, &Plan { identity: Some(("Ann".into(), "ann@example.com".into())), ..plan(&["d.txt"], "x") }).is_ok());
    }

    #[test]
    #[cfg(unix)]
    fn a_hook_that_refuses_says_why() {
        use std::os::unix::fs::PermissionsExt;
        let harbor = Harbor::new();
        let app = harbor.repo("app");
        std::fs::write(app.join("a.txt"), "one\n").unwrap();
        let hook = app.join(".git/hooks/pre-commit");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, "#!/bin/sh\necho 'a.txt: no tides'\necho 'lint failed' >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        let refused = wait(commit(&app, &sheet(&app).unwrap(), &plan(&["a.txt"], "x"))).unwrap_err().to_string();
        assert!(refused.contains("no tides") && refused.contains("lint failed"), "{refused}");
    }

    #[test]
    fn the_next_step_follows_the_branch() {
        let on = |copy: bool, ahead: usize, behind: usize, unmerged: usize| Standing { branch: Some("piers".into()), remote: Some("origin".into()), copy: copy.then(|| "origin/piers".into()), ahead, behind, unmerged, ..Default::default() };
        let main = |ahead: usize| Standing { default: true, ..on(true, ahead, 0, ahead) };
        let said = |s: &Standing, changes: bool, open: bool| (next(s, changes, open).label, next(s, changes, open).no.is_none());
        // Uncommitted files.
        assert_eq!(said(&on(false, 0, 0, 0), true, false), ("Commit, push & PR", true));
        assert_eq!(said(&on(true, 0, 0, 2), true, true), ("Commit & push", true), "it has its pull request already");
        assert_eq!(said(&main(0), true, false), ("Commit & push", true));
        assert_eq!(said(&Standing { remote: None, ..main(0) }, true, false), ("Commit", true));
        assert_eq!(said(&Standing { remote: None, ..main(0) }, false, false), ("Publish repository", true));
        assert_eq!(said(&Standing { remote: None, empty: true, ..main(0) }, false, false), ("Commit", false), "there is nothing to publish");
        // Commits that are only here.
        assert_eq!(said(&on(false, 1, 0, 1), false, false), ("Push & create PR", true));
        assert_eq!(said(&on(true, 1, 0, 3), false, true), ("Push", true));
        assert_eq!(said(&main(2), false, false), ("Push", true));
        // Pushed, and without a pull request.
        assert_eq!(said(&on(true, 0, 0, 3), false, false), ("Create PR", true));
        assert_eq!(said(&on(true, 0, 0, 3), false, true), ("Commit", false), "nothing is left to do");
        assert_eq!(said(&main(0), false, false), ("Commit", false));
        assert_eq!(said(&on(false, 0, 0, 0), false, false), ("Push", false));
        // The remote went on.
        assert_eq!(said(&on(true, 0, 2, 0), false, false), ("Pull", true));
        assert_eq!(said(&on(true, 0, 2, 0), true, true), ("Pull", true), "a push would be refused");
        assert_eq!(said(&on(true, 1, 2, 1), true, true), ("Commit", true));
        assert_eq!(said(&on(true, 1, 2, 1), false, true), ("Sync branch", false));
        assert_eq!(said(&Standing { branch: None, ..on(false, 0, 0, 0) }, true, false), ("Commit", false));
    }

    #[test]
    fn the_menu_says_why_a_step_is_off() {
        let level = Standing { branch: Some("piers".into()), remote: Some("origin".into()), copy: Some("origin/piers".into()), ..Default::default() };
        let of = |s: &Standing, changes: bool, open: bool| steps(s, changes, open).into_iter().map(|o| (o.label, o.no)).collect::<Vec<_>>();
        assert_eq!(of(&level, true, false), [("Commit", None), ("Push", Some("Commit or stash local changes before pushing.")), ("Pull", None), ("Create PR", None)]);
        assert_eq!(of(&level, false, true), [("Commit", Some(CLEAN)), ("Push", Some("No local commits to push.")), ("Pull", None)], "an open pull request has a row of its own");
        let behind = Standing { behind: 1, ..level.clone() };
        assert!(of(&behind, false, false)[1].1.unwrap().contains("behind") && of(&behind, false, false)[3].1.unwrap().contains("behind"));
        let loose = Standing { branch: None, copy: None, ..level.clone() };
        assert!(of(&loose, true, false)[0].1.is_none() && of(&loose, true, false)[1..].iter().all(|(_, no)| no.unwrap().starts_with("Detached HEAD")));
        let own = Standing { remote: None, copy: None, ..level };
        assert_eq!(of(&own, true, false), [("Commit", None), ("Publish repository", None)], "nothing to push to");
        assert!(of(&Standing { empty: true, ..own }, true, false)[1].1.unwrap().contains("Commit something"));
    }

    #[test]
    fn a_message_comes_out_of_what_an_agent_wrote() {
        assert_eq!(clean_message("```\nCount the piers.\n- one\n- two\n```\n"), "Count the piers\n\n- one\n- two");
        assert_eq!(clean_message("\"Count the piers\""), "Count the piers");
        assert_eq!(clean_message("  # Wait for the tide...\n\n\nIt comes.\n"), "Wait for the tide...\n\nIt comes.");
        assert_eq!(clean_message(" \n"), "");
        let asked = message_prompt(None, &plan(&["a.txt"], "").files, "+one", "\nAdditional instructions:\nRhyme.\n");
        assert!(asked.contains("is below.\n\nAdditional instructions:\nRhyme.\n\nBranch: "));
        assert!(asked.contains("(detached)") && asked.contains("a.txt +1 -0\n") && asked.contains("+one"));
    }

    #[test]
    fn counts_are_read_from_gits_words() {
        assert_eq!([counts(""), counts("ahead 2"), counts("behind 1"), counts("ahead 12, behind 3")], [(0, 0), (2, 0), (0, 1), (12, 3)]);
    }
}
