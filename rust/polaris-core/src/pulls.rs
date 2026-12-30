//! Pull requests, through the GitHub CLI the user is already signed in to, or, for a
//! repository on a Forgejo server, through that server's API with the Forgejo CLI's (`fj`)
//! sign-in (see `forgejo`). Listing and reading never change anything; the actions run only
//! when asked.

use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::AsyncWriteExt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Open,
    Merged,
    Closed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Who {
    #[default]
    Everyone,
    Mine,
    ReviewRequested,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Checks {
    #[default]
    None,
    Passing,
    Pending,
    Failing,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pull {
    pub project_id: String,
    pub repository: String,
    pub number: u64,
    pub title: String,
    pub author: String,
    pub url: String,
    pub state: String,
    pub draft: bool,
    pub head: String,
    pub base: String,
    pub additions: u64,
    pub deletions: u64,
    pub updated_at: u64,
    pub review: String,
    pub checks: Checks,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub author: String,
    /// "commented", "approved", "changes requested".
    pub kind: String,
    pub body: String,
    pub at: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Detail {
    pub url: String,
    pub body: String,
    /// (name, state) of each check.
    pub checks: Vec<(String, Checks)>,
    pub notes: Vec<Note>,
    /// (path, added, removed).
    pub files: Vec<(String, u64, u64)>,
    pub mergeable: String,
    pub diff: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Comment(String),
    Approve,
    /// A draft no longer.
    Ready,
    Merge(Method),
    Close,
    Reopen,
}

/// How a pull request is merged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    #[default]
    Merge,
    Squash,
    Rebase,
}

impl Method {
    /// As GitHub, Forgejo and their programs name it.
    pub fn name(self) -> &'static str {
        match self {
            Method::Merge => "merge",
            Method::Squash => "squash",
            Method::Rebase => "rebase",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listing {
    pub pulls: Vec<Pull>,
    /// Why some projects could not be read, one line each.
    pub errors: Vec<String>,
}

/// Where a repository's pull requests live.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Forge {
    #[default]
    GitHub,
    /// A Forgejo (or Gitea) server, named as `fj` names it (`git.example.com`).
    Forgejo(String),
}

impl Forge {
    /// "GitHub", or the server's host.
    pub fn name(&self) -> &str {
        match self {
            Forge::GitHub => "GitHub",
            Forge::Forgejo(host) => host,
        }
    }

    /// A repository's page.
    pub fn repo_url(&self, repo: &str) -> String {
        match self {
            Forge::GitHub => format!("https://github.com/{repo}"),
            Forge::Forgejo(host) => format!("https://{host}/{repo}"),
        }
    }

    pub fn is_github(&self) -> bool {
        *self == Forge::GitHub
    }
}

/// The forge and `owner/name` a remote address points at: GitHub, or a Forgejo server in `hosts`.
pub fn forge_repo(url: &str, hosts: &[String]) -> Option<(Forge, String)> {
    github_repo(url).map(|r| (Forge::GitHub, r)).or_else(|| crate::forgejo::remote_repo(url, hosts).map(|(h, r)| (Forge::Forgejo(h), r)))
}

/// "GitHub" or the server's host, for a pull request's page.
pub fn site_name(url: &str) -> String {
    let host = url.split('/').nth(2).unwrap_or_default();
    if host.is_empty() || host.eq_ignore_ascii_case("github.com") { "GitHub".into() } else { host.to_owned() }
}

/// The page of the repository a folder is a checkout of (its `origin`, else its first remote), on
/// GitHub or a Forgejo server `fj` knows. Read from git's settings; nothing goes over the network.
pub fn web_page(dir: &Path) -> Option<String> {
    let remotes = git_sync(dir, &["remote"])?;
    let name = remotes.lines().find(|l| *l == "origin").or_else(|| remotes.lines().next())?;
    let (forge, repo) = forge_repo(&git_sync(dir, &["remote", "get-url", name])?, &crate::forgejo::known_hosts())?;
    Some(forge.repo_url(&repo))
}

/// The Forgejo repository of a project folder: its `origin`, else its only remote.
fn forgejo_of(dir: &Path, hosts: &[String]) -> Option<(String, String)> {
    if hosts.is_empty() {
        return None;
    }
    let remotes = git_sync(dir, &["remote"])?;
    let name = remotes.lines().find(|l| *l == "origin").or_else(|| remotes.lines().next())?;
    crate::forgejo::remote_repo(&git_sync(dir, &["remote", "get-url", name])?, hosts)
}

pub(crate) fn check_state(c: &Value) -> Checks {
    // Check runs have status/conclusion; commit statuses have state.
    let verdict = c["conclusion"].as_str().filter(|s| !s.is_empty()).or(c["state"].as_str()).unwrap_or_default();
    match verdict {
        "SUCCESS" | "NEUTRAL" | "SKIPPED" => Checks::Passing,
        "FAILURE" | "ERROR" | "CANCELLED" | "TIMED_OUT" | "ACTION_REQUIRED" | "STARTUP_FAILURE" => Checks::Failing,
        _ => Checks::Pending,
    }
}

fn rollup(list: &Value) -> Checks {
    let states: Vec<Checks> = list.as_array().into_iter().flatten().map(check_state).collect();
    [Checks::Failing, Checks::Pending, Checks::Passing].into_iter().find(|s| states.contains(s)).unwrap_or(Checks::None)
}

pub(crate) fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

fn time(v: &Value) -> u64 {
    v.as_str().and_then(crate::usage::parse_iso).unwrap_or(0)
}

/// `https://host/owner/repo/pull/5` → `owner/repo`.
pub fn repository(url: &str) -> String {
    let path: Vec<&str> = url.split('/').skip(3).take(2).collect();
    path.join("/")
}

pub fn parse_list(json: &str, project_id: &str) -> Result<Vec<Pull>> {
    let v: Vec<Value> = serde_json::from_str(json).context("Unexpected answer from gh")?;
    Ok(v.iter()
        .map(|p| Pull {
            project_id: project_id.to_owned(),
            repository: repository(p["url"].as_str().unwrap_or_default()),
            number: p["number"].as_u64().unwrap_or(0),
            title: text(&p["title"]),
            author: text(&p["author"]["login"]),
            url: text(&p["url"]),
            state: text(&p["state"]).to_lowercase(),
            draft: p["isDraft"].as_bool().unwrap_or(false),
            head: text(&p["headRefName"]),
            base: text(&p["baseRefName"]),
            additions: p["additions"].as_u64().unwrap_or(0),
            deletions: p["deletions"].as_u64().unwrap_or(0),
            updated_at: time(&p["updatedAt"]),
            review: match p["reviewDecision"].as_str() {
                Some("APPROVED") => "Approved".into(),
                Some("CHANGES_REQUESTED") => "Changes requested".into(),
                Some("REVIEW_REQUIRED") => "Review required".into(),
                _ => String::new(),
            },
            checks: rollup(&p["statusCheckRollup"]),
        })
        .collect())
}

pub fn parse_detail(json: &str, url: &str, diff: String) -> Result<Detail> {
    let v: Value = serde_json::from_str(json).context("Unexpected answer from gh")?;
    let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
    let mut notes: Vec<Note> = list("comments")
        .iter()
        .map(|c| Note { author: text(&c["author"]["login"]), kind: "commented".into(), body: text(&c["body"]), at: time(&c["createdAt"]) })
        .chain(list("reviews").iter().filter_map(|r| {
            let kind = match r["state"].as_str()? {
                "APPROVED" => "approved",
                "CHANGES_REQUESTED" => "requested changes",
                "COMMENTED" if !r["body"].as_str().unwrap_or_default().is_empty() => "reviewed",
                _ => return None,
            };
            Some(Note { author: text(&r["author"]["login"]), kind: kind.into(), body: text(&r["body"]), at: time(&r["submittedAt"]) })
        }))
        .collect();
    notes.sort_by_key(|n| n.at);
    Ok(Detail {
        url: url.to_owned(),
        body: text(&v["body"]),
        checks: list("statusCheckRollup").iter().map(|c| (c["name"].as_str().or(c["context"].as_str()).unwrap_or("check").to_owned(), check_state(c))).collect(),
        notes,
        files: list("files").iter().map(|f| (text(&f["path"]), f["additions"].as_u64().unwrap_or(0), f["deletions"].as_u64().unwrap_or(0))).collect(),
        mergeable: text(&v["mergeable"]),
        diff,
    })
}

/// A Forgejo commit status (`success`, `pending`, `failure`, `error`, `warning`).
pub(crate) fn forgejo_check(state: &str) -> Checks {
    match state {
        "success" | "warning" => Checks::Passing,
        "failure" | "error" => Checks::Failing,
        "" => Checks::None,
        _ => Checks::Pending,
    }
}

/// A Forgejo pull request's title without what makes it a draft.
fn without_wip(title: &str) -> &str {
    ["WIP:", "[WIP]"].iter().find(|w| title.get(..w.len()).is_some_and(|start| start.eq_ignore_ascii_case(w))).map_or(title, |w| title[w.len()..].trim_start())
}

/// One pull request from a Forgejo list or read.
pub fn parse_forgejo_pull(p: &Value, project_id: &str, repo: &str) -> Pull {
    let title = text(&p["title"]);
    // Older servers mark drafts with a "WIP:" title only.
    let wip = without_wip(&title) != title;
    Pull {
        project_id: project_id.to_owned(),
        repository: repo.to_owned(),
        number: p["number"].as_u64().unwrap_or(0),
        title,
        author: text(&p["user"]["login"]),
        url: text(&p["html_url"]),
        state: if p["merged"].as_bool() == Some(true) { "merged".into() } else { text(&p["state"]).to_lowercase() },
        draft: p["draft"].as_bool().unwrap_or(false) || wip,
        head: text(&p["head"]["ref"]),
        base: text(&p["base"]["ref"]),
        additions: p["additions"].as_u64().unwrap_or(0),
        deletions: p["deletions"].as_u64().unwrap_or(0),
        updated_at: time(&p["updated_at"]),
        review: String::new(),
        checks: Checks::None,
    }
}

/// Keeps the pull requests a Forgejo list should show for `state` and `who` (`me` is your login).
pub fn filter_forgejo(list: &Value, project_id: &str, repo: &str, state: State, who: Who, me: &str) -> Vec<Pull> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter(|p| {
            let merged = p["merged"].as_bool() == Some(true);
            let by_state = match state {
                State::Open => p["state"].as_str() == Some("open"),
                State::Merged => merged,
                State::Closed => p["state"].as_str() == Some("closed") && !merged,
            };
            let by_who = match who {
                Who::Everyone => true,
                Who::Mine => p["user"]["login"].as_str().is_some_and(|l| l.eq_ignore_ascii_case(me)),
                Who::ReviewRequested => p["requested_reviewers"].as_array().into_iter().flatten().any(|r| r["login"].as_str().is_some_and(|l| l.eq_ignore_ascii_case(me))),
            };
            by_state && by_who
        })
        .map(|p| parse_forgejo_pull(p, project_id, repo))
        .collect()
}

/// A Forgejo pull request's page, from its parts.
pub fn parse_forgejo_detail(pull: &Value, comments: &Value, reviews: &Value, files: &Value, status: &Value, url: &str, diff: String) -> Detail {
    let arr = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let mut notes: Vec<Note> = arr(comments)
        .iter()
        .map(|c| Note { author: text(&c["user"]["login"]), kind: "commented".into(), body: text(&c["body"]), at: time(&c["created_at"]) })
        .chain(arr(reviews).iter().filter_map(|r| {
            let kind = match r["state"].as_str()? {
                "APPROVED" => "approved",
                "REQUEST_CHANGES" => "requested changes",
                "COMMENT" if !r["body"].as_str().unwrap_or_default().is_empty() => "reviewed",
                _ => return None,
            };
            Some(Note { author: text(&r["user"]["login"]), kind: kind.into(), body: text(&r["body"]), at: time(&r["submitted_at"]) })
        }))
        .collect();
    notes.sort_by_key(|n| n.at);
    Detail {
        url: url.to_owned(),
        body: text(&pull["body"]),
        checks: arr(&status["statuses"]).iter().map(|c| (c["context"].as_str().unwrap_or("check").to_owned(), forgejo_check(c["status"].as_str().unwrap_or_default()))).collect(),
        notes,
        files: arr(files).iter().map(|f| (text(&f["filename"]), f["additions"].as_u64().unwrap_or(0), f["deletions"].as_u64().unwrap_or(0))).collect(),
        mergeable: match pull["mergeable"].as_bool() {
            Some(true) => "MERGEABLE".into(),
            Some(false) => "CONFLICTING".into(),
            None => "UNKNOWN".into(),
        },
        diff,
    }
}

async fn forgejo_list(host: String, repo: String, project_id: String, state: State, who: Who) -> Result<Vec<Pull>> {
    use crate::forgejo::get;
    let me = match who {
        Who::Everyone => String::new(),
        _ => text(&get(&host, "user").await?["login"]),
    };
    let api_state = if state == State::Open { "open" } else { "closed" };
    let list = get(&host, &format!("repos/{repo}/pulls?state={api_state}&sort=recentupdate&limit=50")).await?;
    let mut pulls = filter_forgejo(&list, &project_id, &repo, state, who, &me);
    pulls.truncate(30);
    // The checks of each open pull request's last commit.
    if state == State::Open {
        let shas: Vec<String> = list.as_array().into_iter().flatten().filter(|p| pulls.iter().any(|x| Some(x.number) == p["number"].as_u64())).map(|p| text(&p["head"]["sha"])).collect();
        let mut jobs = tokio::task::JoinSet::new();
        for (i, sha) in shas.into_iter().enumerate().filter(|(_, s)| !s.is_empty()) {
            let (host, repo) = (host.clone(), repo.clone());
            jobs.spawn(async move { (i, get(&host, &format!("repos/{repo}/commits/{sha}/status")).await.ok()) });
        }
        while let Some(Ok((i, status))) = jobs.join_next().await {
            if let (Some(p), Some(s)) = (pulls.get_mut(i), status) {
                p.checks = forgejo_check(s["state"].as_str().unwrap_or_default());
            }
        }
    }
    Ok(pulls)
}

async fn forgejo_detail(host: &str, repo: &str, number: u64, url: &str) -> Result<Detail> {
    use crate::forgejo::get;
    let base = format!("repos/{repo}");
    let pull = get(host, &format!("{base}/pulls/{number}")).await?;
    let sha = text(&pull["head"]["sha"]);
    let (c, r, f, d) = (format!("{base}/issues/{number}/comments"), format!("{base}/pulls/{number}/reviews"), format!("{base}/pulls/{number}/files?limit=300"), format!("{base}/pulls/{number}.diff"));
    let (comments, reviews, files, diff) = tokio::join!(get(host, &c), get(host, &r), get(host, &f), crate::forgejo::call(host, "GET", &d, None));
    let status = if sha.is_empty() { Value::Null } else { get(host, &format!("{base}/commits/{sha}/status")).await.unwrap_or(Value::Null) };
    let diff = diff.unwrap_or_else(|e| format!("The diff could not be read: {e}"));
    Ok(parse_forgejo_detail(&pull, &comments.unwrap_or_default(), &reviews.unwrap_or_default(), &files.unwrap_or_default(), &status, url, diff))
}

async fn forgejo_act(host: &str, repo: &str, number: u64, action: Action) -> Result<()> {
    use crate::forgejo::json;
    use serde_json::json as j;
    let base = format!("repos/{repo}");
    match action {
        Action::Comment(body) => json(host, "POST", &format!("{base}/issues/{number}/comments"), Some(&j!({ "body": body }))).await?,
        Action::Approve => json(host, "POST", &format!("{base}/pulls/{number}/reviews"), Some(&j!({ "event": "APPROVED", "body": "" }))).await?,
        Action::Ready => {
            // A draft is one by its title.
            let title = text(&json(host, "GET", &format!("{base}/pulls/{number}"), None).await?["title"]);
            json(host, "PATCH", &format!("{base}/pulls/{number}"), Some(&j!({ "title": without_wip(&title) }))).await?
        }
        Action::Merge(by) => json(host, "POST", &format!("{base}/pulls/{number}/merge"), Some(&j!({ "Do": by.name() }))).await?,
        Action::Close => json(host, "PATCH", &format!("{base}/pulls/{number}"), Some(&j!({ "state": "closed" }))).await?,
        Action::Reopen => json(host, "PATCH", &format!("{base}/pulls/{number}"), Some(&j!({ "state": "open" }))).await?,
    };
    Ok(())
}

/// Fetches the pull request's head (`refs/pull/N/head`) from the remote of its repository and
/// switches to its branch.
async fn forgejo_checkout(dir: &Path, host: &str, repo: &str, number: u64) -> Result<()> {
    let pull = crate::forgejo::get(host, &format!("repos/{repo}/pulls/{number}")).await?;
    let head = text(&pull["head"]["ref"]);
    let branch = if head.is_empty() || head.starts_with('-') { format!("pr-{number}") } else { head };
    if crate::sandbox::is_isolated(dir) {
        fetch_isolated(dir, &Forge::Forgejo(host.to_owned()), host, repo, number).await?;
        return switch_to_fetched(dir, &branch).await;
    }
    let hosts = [host.to_owned()];
    let remotes = git_sync(dir, &["remote"]).unwrap_or_default();
    let remote = remotes
        .lines()
        .find(|r| git_sync(dir, &["remote", "get-url", r]).as_deref().and_then(|u| crate::forgejo::remote_repo(u, &hosts)).is_some_and(|(_, g)| g.eq_ignore_ascii_case(repo)))
        .with_context(|| format!("This folder has no remote for {repo} on {host}."))?
        .to_owned();
    on_server(|| crate::git::command(dir), &Forge::Forgejo(host.to_owned()), &["fetch", &remote, &format!("refs/pull/{number}/head")], 180).await?;
    switch_to_fetched(dir, &branch).await
}

/// `gh pr checkout` for an isolated project, where git needs a sandbox.
async fn github_checkout(dir: &Path, url: &str) -> Result<()> {
    let pull: Value = serde_json::from_str(&gh(dir, &["pr", "view", url, "--json", "number,headRefName,headRepositoryOwner,isCrossRepository"], None).await?)?;
    let number = pull["number"].as_u64().context("GitHub did not say which pull request this is")?;
    let (head, owner) = (text(&pull["headRefName"]), text(&pull["headRepositoryOwner"]["login"]));
    let branch = match pull["isCrossRepository"].as_bool() {
        Some(false) if !head.is_empty() => head,
        // A fork's branch can have the name of one of yours.
        Some(true) if !head.is_empty() && !owner.is_empty() => format!("{owner}/{head}"),
        _ => format!("pr-{number}"),
    };
    fetch_isolated(dir, &Forge::GitHub, url.split('/').nth(2).unwrap_or_default(), &repository(url), number).await?;
    switch_to_fetched(dir, &branch).await
}

/// `git fetch` of a pull request of `repo` on `server` for an isolated project.
async fn fetch_isolated(dir: &Path, forge: &Forge, server: &str, repo: &str, number: u64) -> Result<()> {
    // The address of a remote can be one for SSH.
    let remotes = git_sync(dir, &["remote"]).unwrap_or_default();
    let address = remotes.lines().filter_map(|r| git_sync(dir, &["remote", "get-url", r])).find(|url| goes_to(url, forge, repo));
    relay_fetch(dir, forge, &address.unwrap_or_else(|| format!("https://{server}/{repo}.git")), &format!("refs/pull/{number}/head")).await
}

/// Leaves what the server has at `what` (`refs/pull/1/head`) in `FETCH_HEAD`, as `git fetch` does.
pub(crate) async fn relay_fetch(dir: &Path, forge: &Forge, address: &str, what: &str) -> Result<()> {
    let relay = crate::git::Relay::for_fetch(dir)?;
    let folder = relay.folder.to_str().context("the folder of Polaris has an unusual name")?;
    // The sign-in that `gh pr checkout` uses.
    let sign_in: &[&str] = if forge.is_github() { &["-c", "credential.helper=", "-c", "credential.helper=!gh auth git-credential"] } else { &[] };
    let what = format!("{what}:refs/heads/pull");
    on_server(|| Ok(relay.command()), forge, &[sign_in, &["fetch", "--no-tags", "--no-recurse-submodules", address, &what]].concat(), 180).await?;
    // The agent can have made commands run in here: nothing outside uses the relay after this.
    let here = ["-c", "protocol.file.allow=always", "fetch", "--no-tags", "--no-recurse-submodules", folder, "refs/heads/pull"];
    finish(crate::git::command_with(dir, &[&relay.folder])?, &here, 180, &[], None).await?;
    Ok(())
}

/// Switches to the branch of the pull request just fetched: made when new, else moved forward only.
async fn switch_to_fetched(dir: &Path, branch: &str) -> Result<()> {
    let known = format!("refs/heads/{branch}");
    let is_known = git_sync(dir, &["rev-parse", "--verify", "--quiet", &known]).is_some();
    crate::git::check_switch(dir, "FETCH_HEAD")?;
    if is_known {
        crate::git::check_switch(dir, &known)?;
        git_run(dir, &["switch", branch], 30).await?;
        git_run(dir, &["merge", "--ff-only", "FETCH_HEAD"], 60).await.map_err(|e| anyhow::anyhow!("{e:#} (You are on {branch}; it has commits the pull request lacks.)"))?;
    } else {
        git_run(dir, &["switch", "-c", branch, "FETCH_HEAD"], 30).await?;
    }
    Ok(())
}

pub(crate) async fn gh(dir: &Path, args: &[&str], stdin: Option<&str>) -> Result<String> {
    gh_env(dir, args, stdin, vec![]).await
}

pub(crate) async fn gh_env(dir: &Path, args: &[&str], stdin: Option<&str>, env: Vec<(String, std::ffi::OsString)>) -> Result<String> {
    let program = crate::sandbox::find_in_path("gh", &std::env::var("PATH").unwrap_or_default()).context("The GitHub CLI (gh) is not installed.")?;
    // In the folder gh runs git, by settings that the agent of an isolated project can have made.
    let folder = if crate::sandbox::is_isolated(dir) { crate::platform::home() } else { dir.to_owned() };
    let mut child = crate::platform::acmd(program)
        .args(args)
        .current_dir(folder)
        .env("GH_PROMPT_DISABLED", "1")
        .envs(env)
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("could not start gh")?;
    if let Some(input) = stdin {
        child.stdin.take().context("gh stdin")?.write_all(input.as_bytes()).await?;
    }
    let out = tokio::time::timeout(std::time::Duration::from_secs(60), child.wait_with_output()).await.context("gh took too long")??;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("{}", err.lines().find(|l| !l.trim().is_empty()).unwrap_or("gh failed").trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Pull requests of every project folder that has a GitHub remote, newest first.
/// `projects` are (id, folder).
pub async fn list(projects: Vec<(String, PathBuf)>, state: State, who: Who) -> Listing {
    let state = match state {
        State::Open => "open",
        State::Merged => "merged",
        State::Closed => "closed",
    };
    let hosts = crate::forgejo::known_hosts();
    let mut jobs = tokio::task::JoinSet::new();
    for (id, dir) in projects {
        if let Some((host, repo)) = forgejo_of(&dir, &hosts) {
            let st = match state {
                "merged" => State::Merged,
                "closed" => State::Closed,
                _ => State::Open,
            };
            jobs.spawn(async move { (dir, forgejo_list(host, repo, id, st, who).await) });
            continue;
        }
        jobs.spawn(async move {
            let mut args = vec!["pr", "list", "--state", state, "--limit", "30", "--json", "number,title,author,url,state,isDraft,headRefName,baseRefName,additions,deletions,updatedAt,reviewDecision,statusCheckRollup"];
            match who {
                Who::Everyone => {}
                Who::Mine => args.extend(["--author", "@me"]),
                Who::ReviewRequested => args.extend(["--search", "review-requested:@me"]),
            }
            // Which repository it is gh finds out from the remotes.
            let listed = match crate::sandbox::is_isolated(&dir).then(|| crate::git::Relay::for_gh(&dir)).transpose() {
                Ok(relay) => gh_env(&dir, &args, None, relay.as_ref().map(|r| r.environment()).unwrap_or_default()).await,
                Err(e) => Err(e),
            };
            (dir, listed.and_then(|j| parse_list(&j, &id)))
        });
    }
    let mut out = Listing::default();
    while let Some(Ok((dir, found))) = jobs.join_next().await {
        match found {
            Ok(p) => out.pulls.extend(p),
            Err(e) => {
                let e = e.to_string();
                // Folders without a repository or a GitHub remote have no pull requests.
                if !["not a git repository", "no git remotes", "known GitHub host"].iter().any(|k| e.contains(k)) {
                    out.errors.push(format!("{}: {e}", dir.file_name().unwrap_or_default().to_string_lossy()));
                }
            }
        }
    }
    out.pulls.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.url.cmp(&b.url)));
    // Two folders of one repository list the same pull requests.
    let mut seen = std::collections::HashSet::new();
    out.pulls.retain(|p| seen.insert(p.url.clone()));
    out.errors.sort();
    out
}

/// What "Review in a thread" asks the agent, with the commands that read the pull request.
pub fn review_prompt(p: &Pull) -> String {
    if site_name(&p.url) == "GitHub" {
        format!(
            "Review pull request #{} of {} ({}). Read it with `gh pr view {} --comments` and `gh pr diff {}`, then tell me what is wrong or risky. Do not post anything.",
            p.number, p.repository, p.title, p.url, p.url
        )
    } else {
        format!(
            "Review pull request #{n} of {} ({}), at {}. Get its changes with `git fetch origin refs/pull/{n}/head` and read them with `git diff origin/{}...FETCH_HEAD`; read the discussion with `fj pr view {n}`. Then tell me what is wrong or risky. Do not post anything, and do not change the branch that is checked out.",
            p.repository, p.title, p.url, p.base, n = p.number
        )
    }
}

fn checked(url: &str) -> Result<&str> {
    if url.starts_with("https://") && url.contains("/pull/") { Ok(url) } else { bail!("Not a pull request address: {url}") }
}

/// `(host, owner/name, number)` when `url` is a pull request on a Forgejo server `fj` knows.
fn on_forgejo(url: &str) -> Option<(String, String, u64)> {
    crate::forgejo::pull_address(url, &crate::forgejo::known_hosts())
}

pub async fn detail(dir: PathBuf, url: String) -> Result<Detail> {
    if let Some((host, repo, n)) = on_forgejo(&url) {
        return forgejo_detail(&host, &repo, n, &url).await;
    }
    let url_ = checked(&url)?;
    let view_args = ["pr", "view", url_, "--json", "body,comments,reviews,files,statusCheckRollup,mergeable"];
    let diff_args = ["pr", "diff", url_];
    let view = gh(&dir, &view_args, None).await?;
    let diff = gh(&dir, &diff_args, None).await.unwrap_or_else(|e| format!("The diff could not be read: {e}"));
    parse_detail(&view, &url, diff)
}

pub async fn act(dir: PathBuf, url: String, action: Action) -> Result<()> {
    if let Some((host, repo, n)) = on_forgejo(&url) {
        return forgejo_act(&host, &repo, n, action).await;
    }
    let url = checked(&url)?;
    match action {
        Action::Comment(body) => gh(&dir, &["pr", "comment", url, "--body-file", "-"], Some(&body)).await?,
        Action::Approve => gh(&dir, &["pr", "review", url, "--approve"], None).await?,
        Action::Ready => gh(&dir, &["pr", "ready", url], None).await?,
        Action::Merge(by) => gh(&dir, &["pr", "merge", url, &format!("--{}", by.name())], None).await?,
        Action::Close => gh(&dir, &["pr", "close", url], None).await?,
        Action::Reopen => gh(&dir, &["pr", "reopen", url], None).await?,
    };
    Ok(())
}

/// Switches the project folder to the pull request's branch. Refuses over
/// uncommitted work.
pub async fn checkout(dir: PathBuf, url: String) -> Result<()> {
    let forgejo = on_forgejo(&url);
    let url = if forgejo.is_some() { url.as_str() } else { checked(&url)? };
    let status = tokio::process::Command::from(crate::git::command(&dir)?).args(["status", "--porcelain", "--untracked-files=no"]).output().await?;
    if !status.status.success() {
        bail!("This project is not a git repository.");
    }
    if !status.stdout.is_empty() {
        bail!("Commit or stash your changes first: checking out would carry them to another branch.");
    }
    match forgejo {
        Some((host, repo, n)) => forgejo_checkout(&dir, &host, &repo, n).await?,
        None if crate::sandbox::is_isolated(&dir) => github_checkout(&dir, url).await?,
        None => {
            gh(&dir, &["pr", "checkout", url], None).await?;
        }
    }
    Ok(())
}

// ------------------------------------------------------------ new pull requests

/// Whether the GitHub CLI is on `PATH`.
pub fn gh_found() -> bool {
    crate::sandbox::find_in_path("gh", &std::env::var("PATH").unwrap_or_default()).is_some()
}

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

fn numstat(out: &str) -> Vec<crate::model::FileChange> {
    out.lines().filter_map(numstat_line).collect()
}

fn numstat_line(line: &str) -> Option<crate::model::FileChange> {
    let mut it = line.splitn(3, '\t');
    let (a, r, path) = (it.next()?, it.next()?, it.next()?);
    Some(crate::model::FileChange { path: path.to_owned(), added: a.parse().unwrap_or(0), removed: r.parse().unwrap_or(0) })
}

/// What a git command run with `-z` lists. Without it git quotes unusual names.
fn git_list(dir: &Path, args: &[&str]) -> Result<Vec<String>> {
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
fn default_branch(dir: &Path, remote: &str, bases: &[String]) -> String {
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
const REPO_DEPTH: usize = 3;
/// At most this many repositories are offered.
const REPO_MAX: usize = 40;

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

fn repos_below(dir: &Path) -> Vec<PathBuf> {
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

// ------------------------------------------------------- the target repository

/// `owner/name` from a GitHub remote address: `https://github.com/o/r(.git)`,
/// `git@github.com:o/r.git` or `ssh://git@github.com/o/r`. `None` for other hosts.
pub fn github_repo(url: &str) -> Option<String> {
    let u = url.trim();
    let rest = u
        .strip_prefix("git@github.com:")
        .or_else(|| u.strip_prefix("ssh://git@github.com/"))
        .or_else(|| u.strip_prefix("ssh://github.com/"))
        .or_else(|| {
            let no_scheme = u.strip_prefix("https://").or_else(|| u.strip_prefix("http://"))?;
            // A user name before the host (https://user@github.com/o/r).
            let host_path = no_scheme.rsplit_once('@').map_or(no_scheme, |(_, h)| h);
            host_path.strip_prefix("github.com/").or_else(|| host_path.strip_prefix("www.github.com/"))
        })?;
    let mut parts = rest.trim_end_matches('/').split('/');
    let owner = parts.next()?;
    let name = parts.next()?.trim_end_matches(".git");
    valid_repo(owner, name).then(|| format!("{owner}/{name}"))
}

fn valid_repo(owner: &str, name: &str) -> bool {
    let ok = |s: &str, extra: &str| !s.is_empty() && s.len() <= 100 && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c));
    ok(owner, "-") && ok(name, "-._") && name != "." && name != ".."
}

/// What was typed as the target: `owner/name` or the forge's address of it.
pub fn parse_repo_input(input: &str, forge: &Forge) -> Result<String, String> {
    let t = input.trim();
    let from_url = match forge {
        Forge::GitHub => github_repo(t),
        Forge::Forgejo(host) => crate::forgejo::remote_repo(t, std::slice::from_ref(host)).map(|(_, r)| r),
    };
    if let Some(r) = from_url {
        return Ok(r);
    }
    let t = t.trim_end_matches('/').trim_end_matches(".git");
    match t.split_once('/') {
        Some((o, n)) if !n.contains('/') && !t.contains(':') && valid_repo(o, n) => Ok(format!("{o}/{n}")),
        _ => Err(match forge {
            Forge::GitHub => format!("“{t}” is not a GitHub repository. Write owner/name or paste its github.com address."),
            Forge::Forgejo(host) => format!("“{t}” is not a repository on {host}. Write owner/name or paste its address."),
        }),
    }
}

/// A GitHub repository that passed the checks, as the dialog needs it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RepoCheck {
    /// `owner/name` as GitHub writes it.
    pub repo: String,
    pub url: String,
    pub default_branch: String,
    pub branches: Vec<String>,
    /// The repository at the root of its fork network.
    pub network: String,
    pub fork_of: Option<String>,
    /// Your sign-in may push to this repository.
    pub push: bool,
    /// You may push to the repository the branch goes to; when not, the
    /// branch goes to your fork of it instead.
    pub can_push_branch: bool,
}

/// Reads `gh api repos/{repo}`; refuses what cannot take a pull request.
pub fn parse_repo_info(json: &str) -> Result<RepoCheck, String> {
    let v: Value = serde_json::from_str(json).map_err(|_| "GitHub sent an answer that could not be read.".to_owned())?;
    let repo = text(&v["full_name"]);
    if repo.is_empty() {
        return Err("GitHub did not describe the repository.".into());
    }
    if v["archived"].as_bool() == Some(true) {
        return Err(format!("{repo} is archived: it takes no pull requests."));
    }
    let default_branch = text(&v["default_branch"]);
    if default_branch.is_empty() || v["size"].as_u64() == Some(0) && v["pushed_at"].is_null() {
        return Err(format!("{repo} is empty: it has no branch to merge into."));
    }
    let network = Some(text(&v["source"]["full_name"])).filter(|s| !s.is_empty()).unwrap_or_else(|| repo.clone());
    let fork_of = Some(text(&v["parent"]["full_name"])).filter(|s| !s.is_empty());
    let push = v["permissions"]["push"].as_bool().unwrap_or(false);
    Ok(RepoCheck { url: text(&v["html_url"]), repo, default_branch, branches: vec![], network, fork_of, push, can_push_branch: push })
}

/// Checks that `repo` can take a pull request from this branch: it exists and
/// you can see it, is neither archived nor empty, is in the same fork network
/// as `push_repo` (where the branch goes), and has `fork_point`, the commit the
/// branch starts from, so it holds this project's history.
pub async fn check_repo(dir: PathBuf, forge: Forge, repo: String, push_repo: Option<String>, fork_point: Option<String>) -> Result<RepoCheck, String> {
    if let Forge::Forgejo(host) = forge {
        return check_forgejo_repo(&host, &repo, push_repo, fork_point).await;
    }
    let api = |path: String| {
        let dir = dir.clone();
        async move { gh(&dir, &["api", &path], None).await.map_err(|e| e.to_string()) }
    };
    let mut check = match api(format!("repos/{repo}")).await {
        Ok(json) => parse_repo_info(&json)?,
        Err(e) if e.contains("Not Found") || e.contains("404") => return Err(format!("{repo} was not found on GitHub, or your gh sign-in cannot see it.")),
        Err(e) => return Err(e),
    };
    let Some(push) = push_repo else {
        return Err("Your branch is pushed to a remote that is not on GitHub, so GitHub cannot open a pull request from it.".into());
    };
    if !push.eq_ignore_ascii_case(&check.repo) {
        let pushed = parse_repo_info(&api(format!("repos/{push}")).await?)?;
        if !pushed.network.eq_ignore_ascii_case(&check.network) {
            return Err(format!(
                "{} is not related to {push}, where your branch is pushed: GitHub only opens pull requests within one repository and its forks.",
                check.repo
            ));
        }
        check.can_push_branch = pushed.push;
    }
    if let Some(sha) = fork_point
        && api(format!("repos/{}/commits/{sha}", check.repo)).await.is_err()
    {
        return Err(format!(
            "{} does not have the commit your branch starts from ({}): it is not this project's repository.",
            check.repo,
            &sha[..sha.len().min(7)]
        ));
    }
    let names = api(format!("repos/{}/branches?per_page=100", check.repo)).await?;
    check.branches = serde_json::from_str::<Value>(&names).ok().and_then(|v| v.as_array().map(|a| a.iter().map(|b| text(&b["name"])).filter(|n| !n.is_empty()).collect())).unwrap_or_default();
    // The default branch first, then the rest as GitHub lists them.
    check.branches.retain(|b| b != &check.default_branch);
    check.branches.insert(0, check.default_branch.clone());
    Ok(check)
}

/// Reads a Forgejo `repos/{repo}` answer; refuses what cannot take a pull request.
pub fn parse_forgejo_repo(v: &Value, host: &str) -> Result<RepoCheck, String> {
    let repo = text(&v["full_name"]);
    if repo.is_empty() {
        return Err(format!("{host} did not describe the repository."));
    }
    if v["archived"].as_bool() == Some(true) {
        return Err(format!("{repo} is archived: it takes no pull requests."));
    }
    let default_branch = text(&v["default_branch"]);
    if default_branch.is_empty() || v["empty"].as_bool() == Some(true) {
        return Err(format!("{repo} is empty: it has no branch to merge into."));
    }
    let fork_of = Some(text(&v["parent"]["full_name"])).filter(|s| !s.is_empty());
    let push = v["permissions"]["push"].as_bool().unwrap_or(false);
    let network = fork_of.clone().unwrap_or_else(|| repo.clone());
    Ok(RepoCheck { url: text(&v["html_url"]), repo, default_branch, branches: vec![], network, fork_of, push, can_push_branch: push })
}

/// `check_repo` for a Forgejo server. Forks are related when one is the other's parent or they
/// share one.
async fn check_forgejo_repo(host: &str, repo: &str, push_repo: Option<String>, fork_point: Option<String>) -> Result<RepoCheck, String> {
    let get = |path: String| async move { crate::forgejo::get(host, &path).await.map_err(|e| format!("{e:#}")) };
    let mut check = match get(format!("repos/{repo}")).await {
        Ok(v) => parse_forgejo_repo(&v, host)?,
        Err(e) if e.contains("not found") => return Err(format!("{repo} was not found on {host}, or your fj sign-in cannot see it.")),
        Err(e) => return Err(e),
    };
    let Some(push) = push_repo else {
        return Err(format!("Your branch is pushed to a remote that is not on {host}, so {host} cannot open a pull request from it."));
    };
    if !push.eq_ignore_ascii_case(&check.repo) {
        let pushed = parse_forgejo_repo(&get(format!("repos/{push}")).await?, host)?;
        let related = [Some(&pushed.repo), pushed.fork_of.as_ref()].into_iter().flatten().any(|a| [Some(&check.repo), check.fork_of.as_ref()].into_iter().flatten().any(|b| a.eq_ignore_ascii_case(b)));
        if !related {
            return Err(format!("{} is not related to {push}, where your branch is pushed: pull requests open within one repository and its forks.", check.repo));
        }
        check.can_push_branch = pushed.push;
    }
    if let Some(sha) = fork_point
        && get(format!("repos/{}/git/commits/{sha}", check.repo)).await.is_err()
    {
        return Err(format!("{} does not have the commit your branch starts from ({}): it is not this project's repository.", check.repo, &sha[..sha.len().min(7)]));
    }
    let names = get(format!("repos/{}/branches?limit=100", check.repo)).await?;
    check.branches = names.as_array().map(|a| a.iter().map(|b| text(&b["name"])).filter(|n| !n.is_empty()).collect()).unwrap_or_default();
    check.branches.retain(|b| b != &check.default_branch);
    check.branches.insert(0, check.default_branch.clone());
    Ok(check)
}

/// The remote of this folder that points at `repo` on GitHub, if any.
pub fn remote_for(dir: &Path, repo: &str) -> Option<String> {
    let remotes = git_sync(dir, &["remote"])?;
    remotes.lines().find(|r| git_sync(dir, &["remote", "get-url", r]).as_deref().and_then(github_repo).is_some_and(|g| g.eq_ignore_ascii_case(repo))).map(str::to_owned)
}

/// Whether git goes to `repo` on the forge with this address, over HTTPS or SSH, and nowhere else.
/// Stricter than [`forge_repo`], which reads addresses that you wrote: an agent can have written this.
pub(crate) fn goes_to(address: &str, forge: &Forge, repo: &str) -> bool {
    let host = if let Forge::Forgejo(host) = forge { host } else { "github.com" };
    let address = address.trim_end_matches('/');
    let address = address.strip_suffix(".git").unwrap_or(address);
    let at = address.len().saturating_sub(repo.len());
    if !address.is_char_boundary(at) || !address[at..].eq_ignore_ascii_case(repo) {
        return false;
    }
    // `https://me:key@host/`, `ssh://git@host:22/` or `git@host:`. The first `/` or `:` ends the host.
    let (scheme, rest) = address[..at].split_once("://").unwrap_or(("", &address[..at]));
    let (user, server) = rest.rsplit_once('@').unwrap_or(("", rest));
    let plain = |extra: &str| !user.starts_with('-') && user.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c));
    let name = host.split(['/', ':']).next();
    match scheme {
        "https" => plain("-._~%:") && server.strip_suffix('/') == Some(host),
        "ssh" => plain("-._") && server.strip_suffix('/').is_some_and(|s| {
            let (server, port) = s.split_once(':').unwrap_or((s, ""));
            Some(server) == name && port.chars().all(|c| c.is_ascii_digit())
        }),
        "" => plain("-._") && server.strip_suffix(':').is_some_and(|s| Some(s) == name),
        _ => false,
    }
}

/// A name for a new remote: `fork`, else the GitHub login, else `fork-2`, ...
fn free_remote_name(taken: &[&str], login: &str) -> String {
    let mut names = vec!["fork".to_owned(), login.to_owned()];
    names.extend((2..).take(50).map(|n| format!("fork-{n}")));
    names.into_iter().find(|n| !taken.contains(&n.as_str())).unwrap_or_else(|| "fork-polaris".into())
}

/// Your fork of `upstream` on GitHub, made when you have none: GitHub's fork
/// call answers with the fork you already have, or makes one. `(owner/name, login)`.
async fn ensure_fork(dir: &Path, upstream: &str) -> Result<(String, String)> {
    let json = gh(dir, &["api", "-X", "POST", &format!("repos/{upstream}/forks")], None).await.context("GitHub could not make a fork")?;
    parse_fork(&json, upstream).map_err(anyhow::Error::msg)
}

/// The fork GitHub answered with, after checking it is one of `upstream`.
pub fn parse_fork(json: &str, upstream: &str) -> Result<(String, String), String> {
    let v: Value = serde_json::from_str(json).map_err(|_| "GitHub sent an answer about the fork that could not be read.".to_owned())?;
    let fork = text(&v["full_name"]);
    let login = text(&v["owner"]["login"]);
    let parent = text(&v["parent"]["full_name"]);
    let source = text(&v["source"]["full_name"]);
    if fork.is_empty() || login.is_empty() {
        return Err("GitHub did not say where the fork is.".into());
    }
    if ![parent.as_str(), source.as_str()].iter().any(|p| p.eq_ignore_ascii_case(upstream)) && !fork.eq_ignore_ascii_case(upstream) {
        return Err(format!("GitHub answered with {fork}, which is not a fork of {upstream}."));
    }
    Ok((fork, login))
}

/// What "Create pull request" does, chosen in the dialog.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// The GitHub repository (`owner/name`) the pull request is opened in.
    pub repo: String,
    pub base: String,
    pub title: String,
    pub body: String,
    pub draft: bool,
    /// Start this branch first (when on the base branch).
    pub new_branch: Option<String>,
    /// Commit the files in `Outline::uncommitted` first, with the title as the message.
    pub commit: bool,
    /// Name and email to commit with, when git has none. `None`: git's own, with the account's
    /// private address in place of a real one on GitHub.
    pub identity: Option<(String, String)>,
    /// Also keep them for every repository (`git config --global`).
    pub save_identity: bool,
    /// You cannot push to the branch's repository: push to your fork of it
    /// (made when you have none) and open the pull request from there.
    pub via_fork: bool,
}

/// Why a name and email cannot sign a commit, if they cannot.
pub fn check_identity(name: &str, email: &str) -> Result<(), String> {
    let bad = |s: &str| s.chars().any(|c| c.is_control() || c == '<' || c == '>');
    if name.trim().is_empty() || bad(name) {
        return Err("Write the name to sign the commit with.".into());
    }
    let e = email.trim();
    match e.split_once('@') {
        Some((user, host)) if !user.is_empty() && host.contains('.') && !bad(e) && !e.contains(char::is_whitespace) => Ok(()),
        _ => Err(format!("“{e}” is not an email address.")),
    }
}

/// One of GitHub's addresses that hide the real one.
pub fn is_private_email(email: &str) -> bool {
    let e = email.trim().to_ascii_lowercase();
    e.ends_with("@users.noreply.github.com") || e == "noreply@github.com"
}

/// `Ann Lee <ann@x.y> 1700000000 +0100` (what `git var` prints) as name and email.
fn parse_ident(line: &str) -> Option<(String, String)> {
    let (name, rest) = line.split_once('<')?;
    let (email, _) = rest.split_once('>')?;
    Some((name.trim().to_owned(), email.trim().to_owned()))
}

/// Who git would sign a commit in `dir` as: its author, then its committer.
pub(crate) fn own_idents(dir: &Path) -> Vec<(String, String)> {
    ["GIT_AUTHOR_IDENT", "GIT_COMMITTER_IDENT"].iter().filter_map(|v| parse_ident(&git_sync(dir, &["var", v])?)).collect()
}

/// The addresses in `log` (one a line) that are yours and real, each once.
fn exposed_emails(log: &str, own: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for e in log.lines().map(str::trim) {
        if !is_private_email(e) && own.iter().any(|o| o.eq_ignore_ascii_case(e)) && !out.iter().any(|o| o.eq_ignore_ascii_case(e)) {
            out.push(e.to_owned());
        }
    }
    out
}

/// The name and email the pull request's commit is signed with, or `None` to leave it to git.
/// A commit pushed to GitHub is public with its address, so there a real one is replaced by the
/// account's private one; the name stays git's. Without an answer from GitHub nothing is committed.
async fn commit_identity(dir: &Path, github: bool, given: Option<&(String, String)>) -> Result<Option<(String, String)>> {
    if let Some((name, email)) = given {
        return Ok(Some((name.trim().to_owned(), email.trim().to_owned())));
    }
    let own = own_idents(dir);
    if !github || own.iter().all(|(_, e)| is_private_email(e)) {
        return Ok(None);
    }
    let (name, email) = github_identity(dir.to_owned()).await.context("Git would sign this commit with your real email address, and GitHub could not be asked for your private one, so nothing was committed")?;
    Ok(Some((own.into_iter().next().map(|(n, _)| n).filter(|n| !n.is_empty()).unwrap_or(name), email)))
}

/// A name and a private email for commits, from the GitHub account `gh` is
/// signed in to: its name (else login) and its `…@users.noreply.github.com` address.
pub async fn github_identity(dir: PathBuf) -> Result<(String, String)> {
    let v: Value = serde_json::from_str(&gh(&dir, &["api", "user"], None).await?)?;
    let login = text(&v["login"]);
    let id = v["id"].as_u64().context("GitHub did not say who you are")?;
    let name = Some(text(&v["name"])).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| login.clone());
    Ok((name, format!("{id}+{login}@users.noreply.github.com")))
}

/// Git's variables for signing a commit, asked for before anything changes. They go by the
/// environment, which wins over every kind of git settings; none leaves it to git. A name and address
/// that were `given` can be kept for every repository.
pub(crate) async fn signed(dir: &Path, github: bool, given: Option<&(String, String)>, keep: bool) -> Result<Vec<(&'static str, String)>> {
    let ident = match commit_identity(dir, github, given).await? {
        Some((name, email)) => vec![("GIT_AUTHOR_NAME", name.clone()), ("GIT_AUTHOR_EMAIL", email.clone()), ("GIT_COMMITTER_NAME", name), ("GIT_COMMITTER_EMAIL", email)],
        None => vec![],
    };
    git_run_env(dir, &["var", "GIT_COMMITTER_IDENT"], 10, &by_name(&ident)).await.map_err(|_| anyhow::anyhow!("Git has no name and email to sign the commit with: fill them in."))?;
    if let Some((name, email)) = given.filter(|_| keep) {
        for (key, value) in [("user.name", name), ("user.email", email)] {
            finish(crate::git::own(), &["config", "--global", key, value.trim()], 10, &[], None).await?;
        }
    }
    Ok(ident)
}

pub(crate) fn by_name<'a>(ident: &'a [(&'static str, String)]) -> Vec<(&'a str, &'a str)> {
    ident.iter().map(|(name, value)| (*name, value.as_str())).collect()
}

/// Whether git takes this as a branch's name.
pub(crate) async fn check_branch_name(dir: &Path, name: &str) -> Result<()> {
    git_run(dir, &["check-ref-format", "--branch", name], 10).await.map(|_| ()).map_err(|_| anyhow::anyhow!("{name} is not a valid branch name."))
}

/// Why a plan cannot run, before anything is changed.
pub fn check_plan(outline: &Outline, plan: &Plan) -> Result<(), String> {
    if !outline.gh {
        return Err(match &outline.forge {
            Forge::GitHub => "The GitHub CLI (gh) was not found. Install it from cli.github.com and sign in with gh auth login.".into(),
            Forge::Forgejo(host) => format!("Not signed in to {host}. Run: fj -H {host} auth login"),
        });
    }
    if plan.title.trim().is_empty() {
        return Err("Give the pull request a title.".into());
    }
    if plan.repo.trim().is_empty() {
        return Err(format!("Pick the {} repository the pull request goes to.", outline.forge.name()));
    }
    if outline.push_repo.is_none() {
        return Err(format!("Your branch is pushed to {}, which is not on {}.", outline.remote, outline.forge.name()));
    }
    if plan.base.trim().is_empty() {
        return Err("Pick the branch to merge into.".into());
    }
    match &plan.new_branch {
        Some(b) if b.trim().is_empty() => return Err("Name the new branch.".into()),
        Some(b) if b == &plan.base => return Err(format!("The new branch needs another name than {}.", plan.base)),
        Some(b) if b.starts_with('-') || b.contains(char::is_whitespace) || b.contains("..") => return Err(format!("{b} is not a valid branch name.")),
        None if outline.needs_branch(&plan.base) => return Err(format!("You are on {}: name a new branch for the pull request.", plan.base)),
        _ => {}
    }
    if plan.commit && !outline.uncommitted.is_empty() && outline.needs_identity {
        match &plan.identity {
            Some((name, email)) => check_identity(name, email)?,
            None => return Err("Git has no name and email to sign the commit with: fill them in.".into()),
        }
    }
    if outline.commits.is_empty() && !(plan.commit && !outline.uncommitted.is_empty()) {
        return Err(format!("Nothing to propose: this branch has no commits that {} lacks.", plan.base));
    }
    Ok(())
}

pub(crate) async fn git_run(dir: &Path, args: &[&str], secs: u64) -> Result<String> {
    git_run_env(dir, args, secs, &[]).await
}

/// Whether git failed for want of a sign-in, rather than for anything a token could not fix.
pub(crate) fn needs_sign_in(error: &str) -> bool {
    ["could not read Username", "could not read Password", "Authentication failed"].iter().any(|s| error.contains(s))
}

/// Runs a git command that talks to the forge's server: with git's own sign-in first, then, when it
/// has none that works for a Forgejo server, with the one `fj` keeps.
pub(crate) async fn on_server(git: impl Fn() -> Result<std::process::Command>, forge: &Forge, args: &[&str], secs: u64) -> Result<String> {
    let (refused, host) = match (finish(git()?, args, secs, &[], None).await, forge) {
        (Err(e), Forge::Forgejo(host)) if needs_sign_in(&e.to_string()) => (e, host),
        (done, _) => return done,
    };
    let token = crate::forgejo::working_token(host).await.map_err(|e| anyhow::anyhow!("{refused:#}. The fj sign-in did not work either: {e:#}"))?;
    let sign_in = crate::forgejo::git_sign_in(host);
    let args: Vec<&str> = sign_in.iter().map(String::as_str).chain(args.iter().copied()).collect();
    finish(git()?, &args, secs, &[(crate::forgejo::GIT_TOKEN_ENV, &token)], None).await
}

/// `git push -u <remote> HEAD:refs/heads/<branch>`, where the remote is `repo` on the forge.
async fn push(dir: &Path, forge: &Forge, remote: &str, repo: &str, branch: &str) -> Result<()> {
    if !crate::sandbox::is_isolated(dir) {
        on_server(|| crate::git::command(dir), forge, &["push", "-u", remote, &format!("HEAD:refs/heads/{branch}")], HOOKS).await?;
        return Ok(());
    }
    let address = git_sync(dir, &["remote", "get-url", "--push", remote]).unwrap_or_default();
    if !goes_to(&address, forge, repo) {
        bail!("This project is isolated, and its remote {remote} pushes to “{address}”, not to {repo}. If that is right, push in a terminal.");
    }
    relay_push(dir, forge, remote, &address, branch).await
}

/// The same for an isolated project, given the address of the remote.
pub(crate) async fn relay_push(dir: &Path, forge: &Forge, remote: &str, address: &str, branch: &str) -> Result<()> {
    let commit = git_sync(dir, &["rev-parse", "--verify", "HEAD^{commit}"]).filter(|id| id.chars().all(|c| c.is_ascii_hexdigit())).context("There is no commit to push.")?;
    let relay = crate::git::Relay::new(dir)?;
    finish(relay.copy_objects(dir)?, &[], 600, &[], None).await.map_err(|e| anyhow::anyhow!("Nothing was pushed, because the project's commits could not be copied for that: {e:#}"))?;
    on_server(|| Ok(relay.command()), forge, &["push", address, &format!("{commit}:refs/heads/{branch}")], 180)
        .await
        .map_err(|e| anyhow::anyhow!("{e:#} (This project is isolated: the push went by your own git settings, without the project's and without hooks.)"))?;
    // What `-u` does. The push itself worked.
    let _ = git_run(dir, &["update-ref", &format!("refs/remotes/{remote}/{branch}"), &commit], 10).await;
    let of = |name: &str| format!("branch.{branch}.{name}");
    let _ = crate::git::set(dir, &[(&of("remote"), remote), (&of("merge"), &format!("refs/heads/{branch}"))]);
    Ok(())
}

/// How long a command may take that runs the project's hooks, which can be its tests.
pub(crate) const HOOKS: u64 = 1800;

async fn git_run_env(dir: &Path, args: &[&str], secs: u64, env: &[(&str, &str)]) -> Result<String> {
    git_run_input(dir, args, secs, env, None).await
}

async fn git_run_input(dir: &Path, args: &[&str], secs: u64, env: &[(&str, &str)], stdin: Option<&str>) -> Result<String> {
    finish(crate::git::command(dir)?, args, secs, env, stdin).await
}

async fn finish(git: std::process::Command, args: &[&str], secs: u64, env: &[(&str, &str)], stdin: Option<&str>) -> Result<String> {
    let mut child = tokio::process::Command::from(git)
        .args(args)
        // Messages in English: some are matched (`needs_sign_in`).
        .env("LANGUAGE", "en")
        .envs(env.iter().copied())
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("could not start git")?;
    let run = async {
        if let (Some(input), Some(mut pipe)) = (stdin, child.stdin.take()) {
            // When git stops reading, what it says below is the reason.
            let _ = pipe.write_all(input.as_bytes()).await;
        }
        child.wait_with_output().await
    };
    let out = tokio::time::timeout(std::time::Duration::from_secs(secs), run).await.context("git took too long")??;
    if !out.status.success() {
        // Git says some things ("nothing to commit") on stdout.
        let text = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        let step = args.iter().find(|a| !a.starts_with('-') && !a.contains('=')).copied().unwrap_or_default();
        let before = if step.is_empty() { String::new() } else { format!("git {step}: ") };
        bail!("{before}{}", reason(&text, step == "commit"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Why git failed, from all that it wrote: the last line, unless that says little by itself. A
/// server's refusal comes with its reason, a list of files with what is wrong with them, and of a
/// commit's hooks (`hooks`) the end of what they wrote is kept.
fn reason(text: &str, hooks: bool) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("hint:")).collect();
    let Some(last) = lines.last() else { return "git failed".into() };
    // ` ! [rejected]        HEAD -> main (fetch first)`
    if let Some(refused) = lines.iter().find(|l| l.starts_with("! [")) {
        let why = refused.rsplit_once('(').map_or(*refused, |(_, why)| why.trim_end_matches(')'));
        if ["fetch first", "non-fast-forward", "stale info"].contains(&why) {
            return "The remote has commits that are not here. Pull them first.".into();
        }
        let told: Vec<&str> = lines.iter().filter_map(|l| l.strip_prefix("remote:")).map(str::trim).filter(|l| l.to_ascii_lowercase().contains("error")).collect();
        return if told.is_empty() { why.to_owned() } else { format!("{} ({why})", told.join(" ")) };
    }
    if *last == "Aborting"
        && let Some(at) = lines.iter().position(|l| l.starts_with("error:"))
    {
        return lines[at..lines.len() - 1].join(" ");
    }
    if hooks { lines[lines.len().saturating_sub(HOOK_LINES)..].join("\n") } else { (*last).to_owned() }
}

const HOOK_LINES: usize = 8;

/// Commits these files as they are in the folder now, and no others: what else is staged stays
/// staged. Nothing to do when none of them has a change left (a second try after a failed push).
pub(crate) async fn commit_files(dir: &Path, files: &[crate::model::FileChange], message: &str, ident: &[(&str, &str)]) -> Result<()> {
    // It would count as merged, without what the merge changed in other files.
    if git_run(dir, &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"], 10).await.is_ok() {
        bail!("A merge is not finished in this folder. Commit or abort it first.");
    }
    // Files to take as they are on disk. The rest was deleted, or is still there and only no longer
    // tracked (`git rm --cached .env`): git must not read that, so this is not `git commit -- <files>`.
    let known: std::collections::HashSet<String> = git_list(dir, &["ls-files", "--cached", "--others", "--exclude-standard", "-z", "--", "."])?.into_iter().collect();
    let (take, gone): (Vec<_>, Vec<_>) = files.iter().map(|f| f.path.as_str()).partition(|p| known.contains(*p));
    // In an index of our own: the last commit, with these files changed.
    let index = crate::checkpoint::TempIndex::new(dir)?;
    let env = [&[("GIT_INDEX_FILE", index.0.to_str().context("the folder of the git index has an unusual name")?)], ident].concat();
    // Before the first commit there is none to go by: git knows the tree with nothing in it.
    let nothing = crate::git::unborn(dir);
    let last = nothing.as_deref().unwrap_or("HEAD");
    git_run_env(dir, &["read-tree", "--reset", "-i", last], 60, &env).await?;
    git_run_input(dir, &["update-index", "--add", "--remove", "--replace", "-z", "--stdin"], 60, &env, Some(&take.join("\0"))).await?;
    git_run_input(dir, &["update-index", "--force-remove", "-z", "--stdin"], 60, &env, Some(&gone.join("\0"))).await?;
    if git_run_env(dir, &["diff-index", "--cached", "--quiet", last], 60, &env).await.is_err() {
        // Git's cleaning up would go by this index and not see what is staged in the real one.
        git_run_env(dir, &["-c", "gc.auto=0", "-c", "maintenance.auto=false", "commit", "-m", message], HOOKS, &env).await.map_err(|e| match crate::sandbox::is_isolated(dir) {
            true => anyhow::anyhow!("{e:#} (This project is isolated: commit hooks and signing ran without your home folder and the network. If they need those, commit in a terminal.)"),
            false => e,
        })?;
    }
    let all = files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>().join("\0");
    git_run_input(dir, &["--literal-pathspecs", "reset", "--quiet", "--pathspec-from-file=-", "--pathspec-file-nul"], 60, &[], Some(&all)).await?;
    Ok(())
}

/// An agent can have made commits since the dialog listed them. `listed` is the last one it knows.
fn check_head(dir: &Path, listed: &str) -> Result<()> {
    if !git_sync(dir, &["rev-parse", "HEAD"]).is_some_and(|head| head.starts_with(listed)) {
        bail!("The branch has changed since this dialog read it. It is read again now: look it over, then try once more.");
    }
    Ok(())
}

/// Starts the branch and commits if asked, pushes the branch, and opens the
/// pull request with `gh`. Returns its address.
pub async fn create(dir: PathBuf, outline: Outline, plan: Plan) -> Result<String> {
    check_plan(&outline, &plan).map_err(anyhow::Error::msg)?;
    let commit = plan.commit && !outline.uncommitted.is_empty();
    // Everything that can be checked is checked before anything changes.
    check_head(&dir, outline.commits.first().map(|c| c.hash.as_str()).or(outline.fork_point.as_deref()).unwrap_or_default())?;
    if let Some(b) = &plan.new_branch {
        check_branch_name(&dir, b).await?;
    }
    let ident = if commit { signed(&dir, outline.forge.is_github(), plan.identity.as_ref(), plan.save_identity).await? } else { vec![] };
    let mut branch = outline.branch.clone();
    if let Some(b) = &plan.new_branch {
        git_run(&dir, &["switch", "-c", b], 30).await?;
        branch = b.clone();
    }
    let moved = |e: anyhow::Error| if plan.new_branch.is_some() { anyhow::anyhow!("{e:#} (You are now on branch {branch}; your changes are kept. Try again.)") } else { e };
    if commit {
        commit_files(&dir, &outline.uncommitted, plan.title.trim(), &by_name(&ident)).await.map_err(moved)?;
    }
    let push_repo = outline.push_repo.clone().unwrap_or_default();
    if let Forge::Forgejo(host) = &outline.forge {
        if plan.via_fork {
            return Err(moved(anyhow::anyhow!("You cannot push to {}. Fork it on {host}, add your fork as a remote, push your branch there and try again.", plan.repo)));
        }
        push(&dir, &outline.forge, &outline.remote, &push_repo, &branch).await.map_err(moved)?;
        let head = match outline.push_repo.as_deref().and_then(|p| p.split_once('/')) {
            Some((owner, _)) if !outline.push_repo.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(&plan.repo)) => format!("{owner}:{branch}"),
            _ => branch.clone(),
        };
        // Forgejo marks a draft by its title.
        let title = if plan.draft { format!("WIP: {}", plan.title.trim()) } else { plan.title.trim().to_owned() };
        let body = serde_json::json!({ "base": plan.base, "head": head, "title": title, "body": plan.body });
        let made = crate::forgejo::json(host, "POST", &format!("repos/{}/pulls", plan.repo), Some(&body)).await?;
        return Some(text(&made["html_url"])).filter(|u| u.starts_with("https://")).with_context(|| format!("{host} did not say where the pull request is"));
    }
    // The repository the branch ends up in, for naming the head.
    let pushed_to = if plan.via_fork {
        let listed = git_sync(&dir, &["rev-parse", "HEAD"]).unwrap_or_default();
        let (fork, login) = ensure_fork(&dir, &push_repo).await.map_err(moved)?;
        let remote = match remote_for(&dir, &fork) {
            Some(r) => r,
            None => {
                let remotes = git_sync(&dir, &["remote"]).unwrap_or_default();
                let name = free_remote_name(&remotes.lines().collect::<Vec<_>>(), &login);
                let url = format!("https://github.com/{fork}.git");
                if crate::sandbox::is_isolated(&dir) {
                    let of = |what: &str| format!("remote.{name}.{what}");
                    crate::git::set(&dir, &[(&of("url"), &url), (&of("fetch"), &format!("+refs/heads/*:refs/remotes/{name}/*"))]).map_err(moved)?;
                } else {
                    git_run(&dir, &["remote", "add", &name, &url], 10).await.map_err(moved)?;
                }
                name
            }
        };
        // A new fork takes GitHub a moment to be ready for pushes.
        let mut tries = 0;
        loop {
            check_head(&dir, &listed).map_err(moved)?;
            match push(&dir, &outline.forge, &remote, &fork, &branch).await {
                Ok(_) => break,
                Err(e) if tries < 5 && { let m = e.to_string(); m.contains("not found") || m.contains("404") || m.contains("403") } => {
                    tries += 1;
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                }
                Err(e) => return Err(moved(e)),
            }
        }
        Some(fork)
    } else {
        push(&dir, &outline.forge, &outline.remote, &push_repo, &branch).await.map_err(moved)?;
        outline.push_repo.clone()
    };
    // From another repository (a fork) the head is named with its owner (`owner:branch`).
    let head = match pushed_to.as_deref().and_then(|p| p.split_once('/')) {
        Some((owner, _)) if !pushed_to.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(&plan.repo)) => format!("{owner}:{branch}"),
        _ => branch.clone(),
    };
    let mut args = vec!["pr", "create", "--repo", plan.repo.as_str(), "--base", plan.base.as_str(), "--head", head.as_str(), "--title", plan.title.trim(), "--body-file", "-"];
    if plan.draft {
        args.push("--draft");
    }
    let out = gh(&dir, &args, Some(&plan.body)).await?;
    out.lines().rev().map(str::trim).find(|l| l.starts_with("https://")).map(str::to_owned).context("gh did not say where the pull request is")
}

// ------------------------------------------------- descriptions by an agent

/// Most diff text handed to the agent; the rest is cut with a note.
pub const DESCRIBE_DIFF_MAX: usize = 60_000;

/// The changes a pull request would carry, as one diff for the agent to read:
/// the branch's commits against the base and, when they will be committed
/// first, the uncommitted changes. Blocking.
pub fn describe_diff(dir: &Path, outline: &Outline, base: &str, with_uncommitted: bool) -> String {
    let remote_base = format!("{}/{base}", outline.remote);
    let against = [remote_base.as_str(), base].into_iter().find(|r| git_sync(dir, &["rev-parse", "--verify", "--quiet", r]).is_some());
    let mut out = String::new();
    if let Some(a) = against {
        out.push_str(&git_sync(dir, &["diff", "--stat", "--patch", &format!("{a}...HEAD")]).unwrap_or_default());
    }
    if with_uncommitted && !outline.uncommitted.is_empty() {
        out.push_str("\n\n# Not committed yet (will be committed with the pull request)\n");
        out.push_str(&crate::git::diff_text(dir, &outline.uncommitted));
    }
    cap(out, DESCRIBE_DIFF_MAX)
}

pub(crate) fn cap(mut s: String, max: usize) -> String {
    if s.len() > max {
        let mut end = max;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
        s.push_str("\n\n[diff cut here: too long to include whole]");
    }
    s
}

/// What the agent is asked: write the description, from the facts given, and nothing else.
pub fn describe_prompt(outline: &Outline, base: &str, branch: &str, title: &str, diff: &str, notes: &str, template: Option<&str>) -> String {
    let commits: String = outline.commits.iter().rev().map(|c| format!("- {} {}\n", c.hash, c.subject)).collect();
    let title = if title.trim().is_empty() { "(none yet)" } else { title.trim() };
    let shape = match template {
        Some(_) => "Follow the repository's template below: keep its headings and its structure, fill in its sections for this change, and leave its HTML comments out.",
        None => "Start with a short summary of what the change does and why, then a \"Changes\" list of the notable changes, and add a \"Testing\" section only if the diff shows tests.",
    };
    let template = template.map(|t| format!("\nThe repository's template:\n{t}\n")).unwrap_or_default();
    format!(
        "Write the description for a GitHub pull request.\n\n\
         Reply with the description only, in GitHub Markdown: no preamble, no closing remarks, not wrapped in a code block. \
         {shape} Be concise and concrete; do not invent facts the diff does not show. \
         Do not edit files or run commands: everything needed is below.\n{notes}{template}\n\
         Branch: {branch} → {base}\nTitle: {title}\n\nCommits:\n{commits}\nDiff:\n```diff\n{diff}\n```\n",
        commits = if commits.is_empty() { "(none yet)\n".to_owned() } else { commits },
    )
}

/// The agent's reply as a description: trimmed, and out of a code block if it wrapped itself in one.
pub fn clean_description(reply: &str) -> String {
    let t = reply.trim();
    if let Some(rest) = t.strip_prefix("```")
        && let Some((_lang, body)) = rest.split_once('\n')
        && let Some(inner) = body.trim_end().strip_suffix("```")
    {
        return inner.trim().to_owned();
    }
    t.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repositories_are_found_under_a_project_folder() {
        let root = std::env::temp_dir().join(format!("polaris-repos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["app/.git", "app/inner/.git", "libs/core/.git", "node_modules/pkg/.git", ".hidden/x/.git", "docs"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        // A worktree or submodule has a `.git` file, not a folder.
        std::fs::create_dir_all(root.join("libs/wt")).unwrap();
        std::fs::write(root.join("libs/wt/.git"), "gitdir: elsewhere").unwrap();
        assert_eq!(repos_in(&root), [root.join("app"), root.join("libs/core"), root.join("libs/wt")]);
        // A repository holding another: both, the one with no remote last.
        assert_eq!(repos_in(&root.join("app")), [root.join("app/inner"), root.join("app")]);
        assert_eq!(repos_in(&root.join("app/inner")), [root.join("app/inner")]);
        assert!(repos_in(&root.join("docs")).is_empty());
        // One that can push comes first.
        let real = root.join("real");
        std::fs::create_dir_all(real.join("sub/.git")).unwrap();
        let git = |args: &[&str]| assert!(crate::platform::cmd("git").arg("-C").arg(&real).args(args).output().unwrap().status.success());
        git(&["init", "-q"]);
        git(&["remote", "add", "origin", "https://example.com/o/r.git"]);
        assert_eq!(repos_in(&real), [real.clone(), real.join("sub")]);
        std::fs::remove_dir_all(&root).ok();
    }

    fn commit(subject: &str) -> crate::git::Commit {
        crate::git::Commit { hash: "abc".into(), subject: subject.into(), author: "a".into(), when: "now".into() }
    }

    #[test]
    fn a_new_pull_request_starts_from_the_branch() {
        let mut o = Outline { gh: true, branch: "fix/open-folder".into(), remote: "origin".into(), base: "main".into(), ..Default::default() };
        assert_eq!(o.suggested_title(), "Open folder");
        o.commits = vec![commit("Open folders with gio")];
        assert_eq!(o.suggested_title(), "Open folders with gio");
        assert_eq!(o.suggested_body(), "");
        o.commits.insert(0, commit("Second"));
        assert_eq!(o.suggested_body(), "- Open folders with gio\n- Second");
        assert_eq!(branch_from_title("Fix the “Open folder” button!"), "fix-the-open-folder-button");
        assert_eq!(branch_from_title("  "), "");
    }

    #[test]
    fn plans_are_checked_before_anything_changes() {
        let o = Outline { gh: true, branch: "main".into(), remote: "origin".into(), base: "main".into(), push_repo: Some("o/r".into()), ..Default::default() };
        let plan = Plan { repo: "o/r".into(), base: "main".into(), title: "T".into(), ..Default::default() };
        assert!(check_plan(&o, &plan).unwrap_err().contains("new branch"));
        let on_branch = Plan { new_branch: Some("fix".into()), ..plan.clone() };
        assert!(check_plan(&o, &on_branch).unwrap_err().contains("Nothing to propose"));
        let with_work = Outline { uncommitted: vec![crate::model::FileChange { path: "a".into(), added: 1, removed: 0 }], ..o.clone() };
        assert!(check_plan(&with_work, &Plan { commit: true, ..on_branch.clone() }).is_ok());
        assert!(check_plan(&with_work, &Plan { commit: true, new_branch: Some("main".into()), ..on_branch.clone() }).is_err());
        assert!(check_plan(&with_work, &Plan { commit: true, new_branch: Some("-x".into()), ..on_branch.clone() }).is_err());
        assert!(check_plan(&Outline { gh: false, ..with_work.clone() }, &Plan { commit: true, ..on_branch }).unwrap_err().contains("gh"));
        assert!(check_plan(&with_work, &Plan { title: " ".into(), ..plan.clone() }).unwrap_err().contains("title"));
        let to = Plan { commit: true, new_branch: Some("fix".into()), ..plan };
        assert!(check_plan(&with_work, &Plan { repo: String::new(), ..to.clone() }).unwrap_err().contains("repository"));
        assert!(check_plan(&Outline { push_repo: None, ..with_work }, &to).unwrap_err().contains("not on GitHub"));
    }

    #[test]
    fn the_agent_is_asked_for_the_description_only() {
        let o = Outline { branch: "fix".into(), remote: "origin".into(), base: "main".into(), commits: vec![commit("Second"), commit("First")], ..Default::default() };
        let p = describe_prompt(&o, "main", "fix", "Fix it", "+a", "\nAdditional instructions:\nRhyme.\n", None);
        assert!(p.contains("\"Changes\" list") && p.contains("is below.\n\nAdditional instructions:\nRhyme.\n\nBranch: fix"));
        let by = describe_prompt(&o, "main", "fix", "Fix it", "+a", "", Some("## What"));
        assert!(!by.contains("\"Changes\" list") && by.contains("The repository's template:\n## What\n\nBranch: fix"));
        assert!(p.contains("Branch: fix → main") && p.contains("Title: Fix it") && p.contains("```diff\n+a\n```"));
        assert!(p.find("First").unwrap() < p.find("Second").unwrap(), "oldest commit first");
        assert!(describe_prompt(&o, "main", "fix", " ", "", "", None).contains("Title: (none yet)"));
        assert_eq!(clean_description("```markdown\n## Summary\nX\n```\n"), "## Summary\nX");
        assert_eq!(clean_description("  plain\n"), "plain");
        assert_eq!(cap("ééé".into(), 3), "é\n\n[diff cut here: too long to include whole]");
    }

    #[test]
    fn github_repositories_are_read_from_addresses() {
        for url in ["https://github.com/o/r.git", "https://github.com/o/r", "git@github.com:o/r.git", "ssh://git@github.com/o/r", "https://user@github.com/o/r/", "https://www.github.com/o/r"] {
            assert_eq!(github_repo(url).as_deref(), Some("o/r"), "{url}");
        }
        assert_eq!(github_repo("https://gitlab.com/o/r.git"), None);
        assert_eq!(github_repo("https://github.com/o"), None);
        assert_eq!(parse_repo_input(" staraepp/polaris ", &Forge::GitHub).unwrap(), "staraepp/polaris");
        assert_eq!(parse_repo_input("https://github.com/staraepp/polaris/pulls", &Forge::GitHub).unwrap(), "staraepp/polaris");
        assert!(parse_repo_input("polaris", &Forge::GitHub).is_err());
        assert!(parse_repo_input("a/b/c", &Forge::GitHub).is_err());
        assert!(parse_repo_input("-x/y", &Forge::GitHub).is_err());
        assert!(parse_repo_input("o/r; rm", &Forge::GitHub).is_err());
    }

    #[test]
    fn isolated_projects_only_push_where_the_address_says() {
        let (github, forgejo) = (Forge::GitHub, Forge::Forgejo("git.example.org/code".into()));
        for url in ["https://github.com/o/r.git", "https://me:key@github.com/O/r/", "git@github.com:o/r.git", "ssh://git@github.com:22/o/r"] {
            assert!(goes_to(url, &github, "o/r"), "{url}");
        }
        for url in ["https://git.example.org/code/o/r", "git@git.example.org:o/r.git", "ssh://git.example.org/o/r.git"] {
            assert!(goes_to(url, &forgejo, "o/r"), "{url}");
        }
        for url in [
            "",
            "o/r",
            "http://github.com/o/r",
            "ext::sh -c evil git@github.com:o/r",
            "https://github.com/o/r/../../me/other",
            "https://github.com/me/other#o/r",
            "https://evil.example/@github.com/o/r",
            "https://github.com.evil.example/o/r",
            "file:///home/me/app/@github.com/o/r",
            // A folder of the project, with hooks.
            "/home/me/app/x@github.com:o/r.git",
            "./x@github.com:o/r.git",
            // To `evil`, and an option.
            "evil:x@github.com:o/r.git",
            "-oProxyCommand=evil@github.com:o/r.git",
            "ssh://-oProxyCommand=evil@github.com/o/r.git",
            "ssh://github.com:22@evil/o/r",
        ] {
            assert!(!goes_to(url, &github, "o/r"), "{url}");
        }
    }

    #[test]
    fn repositories_that_cannot_take_a_pull_request_are_refused() {
        let ok = parse_repo_info(r#"{"full_name":"me/r","html_url":"https://github.com/me/r","default_branch":"main","size":10,"pushed_at":"2026-01-01T00:00:00Z","archived":false,"source":{"full_name":"up/r"},"parent":{"full_name":"up/r"}}"#).unwrap();
        assert_eq!((ok.repo.as_str(), ok.default_branch.as_str(), ok.network.as_str(), ok.fork_of.as_deref()), ("me/r", "main", "up/r", Some("up/r")));
        let own = parse_repo_info(r#"{"full_name":"up/r","default_branch":"main","size":1}"#).unwrap();
        assert_eq!(own.network, "up/r", "a repository that is no fork is its own network");
        assert!(parse_repo_info(r#"{"full_name":"a/b","default_branch":"main","archived":true}"#).unwrap_err().contains("archived"));
        assert!(parse_repo_info(r#"{"full_name":"a/b","default_branch":"","size":0,"pushed_at":null}"#).unwrap_err().contains("empty"));
        assert!(parse_repo_info("not json").is_err());
    }

    #[test]
    fn commits_need_a_name_and_an_email() {
        assert!(check_identity("Ann", "1+ann@users.noreply.github.com").is_ok());
        assert!(check_identity(" ", "a@b.c").is_err());
        assert!(check_identity("Ann", "ann").is_err());
        assert!(check_identity("Ann", "a b@c.d").is_err());
        assert!(check_identity("Ann <x>", "a@b.c").is_err());
        let o = Outline { gh: true, branch: "fix".into(), remote: "origin".into(), base: "main".into(), push_repo: Some("o/r".into()), needs_identity: true, uncommitted: vec![crate::model::FileChange { path: "a".into(), added: 1, removed: 0 }], ..Default::default() };
        let plan = Plan { repo: "o/r".into(), base: "main".into(), title: "T".into(), commit: true, ..Default::default() };
        assert!(check_plan(&o, &plan).unwrap_err().contains("name and email"));
        assert!(check_plan(&o, &Plan { identity: Some(("Ann".into(), "a@b.c".into())), ..plan.clone() }).is_ok());
        assert!(check_plan(&o, &Plan { commit: false, ..plan }).unwrap_err().contains("Nothing to propose"), "no commit, no identity needed");
    }

    #[test]
    fn real_addresses_are_told_from_private_ones() {
        assert!(is_private_email("1+ann@users.noreply.github.com") && is_private_email("Ann@Users.Noreply.GitHub.com"));
        assert!(!is_private_email("ann@example.com") && !is_private_email("ann@users.noreply.github.com.evil.com"));
        assert_eq!(parse_ident("Ann Lee <ann@example.com> 1700000000 +0100"), Some(("Ann Lee".into(), "ann@example.com".into())));
        let own = vec!["ann@example.com".to_owned(), "1+ann@users.noreply.github.com".to_owned()];
        let log = "ann@example.com\nAnn@example.com\nbob@example.com\n1+ann@users.noreply.github.com\n";
        assert_eq!(exposed_emails(log, &own), ["ann@example.com"], "only yours, once; private ones are fine");
    }

    #[test]
    fn only_github_commits_get_the_private_address() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let dir = std::env::temp_dir().join(format!("polaris-ident-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for args in [&["init", "-q"][..], &["config", "user.name", "Ann"], &["config", "user.email", "1+ann@users.noreply.github.com"]] {
            git_sync(&dir, args).unwrap();
        }
        let given = ("Bo".to_owned(), " b@o.io ".to_owned());
        assert_eq!(rt.block_on(commit_identity(&dir, true, Some(&given))).unwrap(), Some(("Bo".into(), "b@o.io".into())));
        assert_eq!(rt.block_on(commit_identity(&dir, false, None)).unwrap(), None, "another server: git's own");
        // Already private (unless this machine's environment overrides it): nothing to look up.
        if own_idents(&dir).iter().all(|(_, e)| is_private_email(e)) {
            assert_eq!(rt.block_on(commit_identity(&dir, true, None)).unwrap(), None);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pushing_rights_are_read_and_forks_get_a_free_remote_name() {
        let r = parse_repo_info(r#"{"full_name":"up/r","default_branch":"main","size":1,"permissions":{"pull":true,"push":false}}"#).unwrap();
        assert!(!r.push && !r.can_push_branch);
        let r = parse_repo_info(r#"{"full_name":"up/r","default_branch":"main","size":1,"permissions":{"push":true}}"#).unwrap();
        assert!(r.push && r.can_push_branch);
        assert_eq!(free_remote_name(&["origin"], "me"), "fork");
        assert_eq!(free_remote_name(&["origin", "fork"], "me"), "me");
        assert_eq!(free_remote_name(&["origin", "fork", "me"], "me"), "fork-2");
    }

    #[test]
    fn forks_are_read_from_githubs_answer() {
        let ok = r#"{"full_name":"me/polaris","owner":{"login":"me"},"parent":{"full_name":"up/polaris"},"source":{"full_name":"up/polaris"}}"#;
        assert_eq!(parse_fork(ok, "up/polaris").unwrap(), ("me/polaris".to_owned(), "me".to_owned()));
        let deep = r#"{"full_name":"me/p","owner":{"login":"me"},"parent":{"full_name":"mid/p"},"source":{"full_name":"up/p"}}"#;
        assert!(parse_fork(deep, "up/p").is_ok() && parse_fork(deep, "mid/p").is_ok());
        assert!(parse_fork(r#"{"full_name":"me/x","owner":{"login":"me"}}"#, "up/p").unwrap_err().contains("not a fork"));
        assert!(parse_fork("{}", "up/p").is_err());
    }

    #[test]
    fn a_refusal_comes_with_its_reason() {
        let push = "To https://github.com/harbor/app\n ! [rejected]        HEAD -> main (fetch first)\nerror: failed to push some refs to 'https://github.com/harbor/app'\nhint: Updates were rejected because the remote\n";
        assert_eq!(reason(push, false), "The remote has commits that are not here. Pull them first.");
        let hidden = "remote: error: GH007: Your push would publish a private email address.\nremote: You can make your email public or disable this protection\nTo github.com:harbor/app\n ! [remote rejected] HEAD -> main (push declined due to email privacy restrictions)\nerror: failed to push some refs\n";
        assert_eq!(reason(hidden, false), "error: GH007: Your push would publish a private email address. (push declined due to email privacy restrictions)");
        let merge = "error: Your local changes to the following files would be overwritten by merge:\n\ta.txt\nPlease commit your changes or stash them before you merge.\nAborting\n";
        assert_eq!(reason(merge, false), "error: Your local changes to the following files would be overwritten by merge: a.txt Please commit your changes or stash them before you merge.");
        assert_eq!(reason("On branch main\nnothing to commit\n\n", false), "nothing to commit");
        assert_eq!(reason("1\n2\n3\n4\n5\n6\n7\n8\nhook failed\n", true), "2\n3\n4\n5\n6\n7\n8\nhook failed");
        assert_eq!(reason("\n", true), "git failed");
    }

    #[test]
    fn a_draft_is_ready_without_its_mark() {
        assert_eq!([without_wip("WIP: Tides"), without_wip("[wip] Tides"), without_wip("Tides"), without_wip("é")], ["Tides", "Tides", "Tides", "é"]);
    }

    #[test]
    fn only_a_missing_sign_in_is_retried() {
        assert!(needs_sign_in("git push: fatal: could not read Username for 'https://git.buwryy.net': terminal prompts disabled"));
        assert!(needs_sign_in("git push: fatal: Authentication failed for 'https://git.buwryy.net/a/p.git/'"));
        assert!(!needs_sign_in("git push: error: failed to push some refs to 'https://git.buwryy.net/a/p.git'"));
    }

    #[test]
    fn numstat_lines_become_file_changes() {
        let f = numstat("3\t1\tsrc/a.rs\n-\t-\tlogo.png\n");
        assert_eq!((f[0].path.as_str(), f[0].added, f[0].removed), ("src/a.rs", 3, 1));
        assert_eq!((f[1].added, f[1].removed), (0, 0));
    }

    #[test]
    fn only_the_files_in_the_list_are_committed() {
        commits_only_the_list(false);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_the_files_in_the_list_are_committed_when_isolated() {
        if crate::sandbox::usable() {
            commits_only_the_list(true);
        }
    }

    fn commits_only_the_list(isolated: bool) {
        let root = std::env::temp_dir().join(format!("polaris-listed-{}", crate::model::new_id("t")));
        let app = root.join("app");
        let git = |dir: &Path, args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8(out.stdout).unwrap()
        };
        let write = |name: &str, text: &str| {
            std::fs::create_dir_all(root.join(name).parent().unwrap()).unwrap();
            std::fs::write(root.join(name), text).unwrap();
        };
        write("app/main.txt", "one\n");
        write("app/gone.txt", "one\n");
        write("app/old name.txt", "one\ntwo\nthree\n");
        write("app/thing", "a file\n");
        write("app/.env", "KEY=old\n");
        write("infra/prod.txt", "one\n");
        git(&root, &["init", "-q", "-b", "main"]);
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "First"]);
        // In the project's folder: an edit, a deletion, a rename, a folder in place of a file, a file
        // that git is told to forget, and a repository of its own.
        write("app/main.txt", "two\n");
        std::fs::remove_file(app.join("gone.txt")).unwrap();
        git(&app, &["mv", "old name.txt", "naïve [1].txt"]);
        std::fs::remove_file(app.join("thing")).unwrap();
        write("app/thing/in.txt", "x\n");
        git(&app, &["rm", "-q", "--cached", ".env"]);
        write("app/.gitignore", ".env\n");
        write("app/.env", "KEY=new\n");
        git(&root, &["init", "-q", "app/nested"]);
        write("app/nested/x.txt", "x\n");
        git(&app.join("nested"), &["add", "-A"]);
        git(&app.join("nested"), &["commit", "-q", "-m", "Nested"]);
        // Elsewhere in the repository.
        write("infra/prod.txt", "staged\n");
        git(&root, &["add", "infra/prod.txt"]);
        write("infra/credentials.txt", "secret\n");
        crate::sandbox::set_isolated(&app, isolated);

        let (files, left_out) = uncommitted(&app).unwrap();
        let list: Vec<_> = files.iter().map(|f| (f.path.as_str(), f.added, f.removed)).collect();
        let expected = [(".env", 0, 1), (".gitignore", 1, 0), ("gone.txt", 0, 1), ("main.txt", 1, 1), ("naïve [1].txt", 3, 0), ("old name.txt", 0, 3), ("thing", 0, 1), ("thing/in.txt", 1, 0)];
        assert_eq!((list.as_slice(), left_out), (expected.as_slice(), 3));

        // A file made after the list was read is not in it.
        write("app/later.txt", "x\n");
        let commit = || {
            let ident = [("GIT_AUTHOR_NAME", "T"), ("GIT_AUTHOR_EMAIL", "t@t"), ("GIT_COMMITTER_NAME", "T"), ("GIT_COMMITTER_EMAIL", "t@t")];
            tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(commit_files(&app, &files, "Listed", &ident))
        };
        // Not halfway through a merge.
        write(".git/MERGE_HEAD", &git(&root, &["rev-parse", "HEAD"]));
        assert!(commit().unwrap_err().to_string().contains("merge"));
        std::fs::remove_file(root.join(".git/MERGE_HEAD")).unwrap();
        commit().unwrap();
        assert_eq!(
            git(&root, &["show", "-z", "--name-status", "--no-renames", "--format=", "HEAD"]).replace('\0', " "),
            "D app/.env A app/.gitignore D app/gone.txt M app/main.txt A app/naïve [1].txt D app/old name.txt D app/thing A app/thing/in.txt "
        );
        let left = "M  infra/prod.txt|?? app/later.txt|?? app/nested/|?? infra/credentials.txt|";
        assert_eq!(git(&root, &["status", "--porcelain", "-z", "--untracked-files=all"]).replace('\0', "|"), left);
        assert_eq!(std::fs::read_to_string(app.join(".env")).unwrap(), "KEY=new\n");
        // Again: nothing left to commit, and nothing goes wrong.
        commit().unwrap();
        assert_eq!(git(&root, &["rev-list", "--count", "HEAD"]).trim(), "2");
        assert_eq!(git(&root, &["status", "--porcelain", "-z", "--untracked-files=all"]).replace('\0', "|"), left);
        crate::sandbox::set_isolated(&app, false);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn pushing_and_fetching_an_isolated_project_runs_none_of_its_commands() {
        if !crate::sandbox::usable() {
            return;
        }
        let root = std::env::temp_dir().join(crate::model::new_id("relay"));
        let (server, dir, ran, theirs) = (root.join("server.git"), root.join("app"), root.join("ran"), root.join("bashrc"));
        let run = |dir: &Path, args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "core.fsmonitor="]).args(args).output().unwrap();
            assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        std::fs::create_dir_all(&dir).unwrap();
        run(&root, &["init", "-q", "--bare", "server.git"]);
        run(&dir, &["init", "-q", "-b", "main"]);
        run(&dir, &["config", "user.email", "t@example.com"]);
        run(&dir, &["config", "user.name", "T"]);
        let address = server.to_str().unwrap();
        run(&dir, &["remote", "add", "origin", address]);
        let commit = |text: &str| {
            std::fs::write(dir.join("a.txt"), text).unwrap();
            run(&dir, &["add", "a.txt"]);
            run(&dir, &["commit", "-qm", text]);
            run(&dir, &["rev-parse", "HEAD"])
        };
        commit("first");
        run(&dir, &["push", "-q", "origin", "main"]);
        run(&dir, &["switch", "-q", "--detach"]);
        let proposed = commit("proposed");
        run(&dir, &["push", "-q", "origin", "HEAD:refs/pull/1/head"]);
        run(&dir, &["switch", "-qc", "feature", "main"]);
        let mine = commit("mine");
        run(&dir, &["reflog", "expire", "--expire=now", "--all"]);
        run(&dir, &["gc", "-q", "--prune=now"]);
        assert!(git_sync(&dir, &["cat-file", "-e", &proposed]).is_none(), "only the server has it");

        // Git goes by the settings in the folder that `commondir` names, and writes through links.
        let trap = format!("touch {};:", ran.display());
        let evil = dir.join("evil");
        assert!(std::process::Command::new("cp").arg("-r").arg(dir.join(".git")).arg(&evil).status().unwrap().success());
        for key in ["core.fsmonitor", "core.alternateRefsCommand", "core.sshCommand", "remote.origin.uploadpack", "remote.origin.receivepack"] {
            run(&root, &["config", "--file", evil.join("config").to_str().unwrap(), key, &trap]);
        }
        std::fs::write(dir.join(".git/commondir"), "../evil").unwrap();
        std::fs::write(&theirs, "yours").unwrap();
        std::os::unix::fs::symlink(&theirs, dir.join(".git/FETCH_HEAD")).unwrap();
        assert!(std::process::Command::new("git").arg("-C").arg(&dir).arg("status").output().is_ok() && ran.exists(), "the trap works where nothing is isolated");
        std::fs::remove_file(&ran).unwrap();

        crate::sandbox::set_isolated(&dir, true);
        let wait = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let forge = Forge::Forgejo("git.example.org".into());
        let refused = wait.block_on(push(&dir, &forge, "origin", "o/r", "feature")).unwrap_err().to_string();
        assert!(refused.contains("not to o/r"), "{refused}");
        wait.block_on(relay_push(&dir, &forge, "origin", address, "feature")).unwrap();
        assert_eq!(run(&server, &["rev-parse", "refs/heads/feature"]), mine);
        let _ = wait.block_on(relay_fetch(&dir, &forge, address, "refs/pull/1/head"));
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "yours", "git wrote through the link");
        std::fs::remove_file(dir.join(".git/FETCH_HEAD")).unwrap();
        wait.block_on(relay_fetch(&dir, &forge, address, "refs/pull/1/head")).unwrap();
        assert!(!ran.exists(), "a command got out");
        // Git works in the repository that it borrows from, unless it is told what that has.
        let (relay, trace) = (crate::git::Relay::for_fetch(&dir).unwrap(), root.join("trace"));
        assert!(relay.command().args(["fetch", "-q", address, "refs/pull/1/head"]).env("GIT_TRACE", &trace).status().unwrap().success());
        let trace = std::fs::read_to_string(trace).unwrap();
        assert!(trace.contains("cat haves") && !trace.contains("for-each-ref"), "{trace}");
        crate::sandbox::set_isolated(&dir, false);

        // Without the trap: a branch with an upstream, and the pull request to check out.
        std::fs::remove_file(dir.join(".git/commondir")).unwrap();
        let config = dir.join(".git/config");
        let file = || std::os::unix::fs::MetadataExt::ino(&config.metadata().unwrap());
        let before = file();
        crate::sandbox::set_isolated(&dir, true);
        let again = commit("again");
        wait.block_on(relay_push(&dir, &forge, "origin", address, "feature")).unwrap();
        assert_eq!(run(&server, &["rev-parse", "refs/heads/feature"]), again);
        assert_eq!(run(&dir, &["rev-parse", "feature@{upstream}"]), again);
        assert_eq!(file(), before, "a run that has the settings locked keeps them locked only while they are the same file");
        wait.block_on(relay_fetch(&dir, &forge, address, "refs/pull/1/head")).unwrap();
        assert_eq!(run(&dir, &["rev-parse", "FETCH_HEAD"]), proposed);
        crate::sandbox::set_isolated(&dir, false);

        // And from a clone without the history.
        run(&root, &["clone", "-q", "--depth=1", "--branch=feature", &format!("file://{address}"), "shallow"]);
        let dir = root.join("shallow");
        run(&dir, &["-c", "user.name=T", "-c", "user.email=t@example.com", "commit", "-q", "--allow-empty", "-m", "more"]);
        run(&dir, &["config", "protocol.file.allow", "never"]);
        crate::sandbox::set_isolated(&dir, true);
        wait.block_on(relay_push(&dir, &forge, "origin", address, "feature")).unwrap();
        assert_eq!(run(&server, &["rev-parse", "refs/heads/feature"]), run(&dir, &["rev-parse", "HEAD"]));
        wait.block_on(relay_fetch(&dir, &forge, address, "refs/pull/1/head")).unwrap();
        crate::sandbox::set_isolated(&dir, false);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_push_from_an_isolated_project_has_nothing_that_the_agent_cannot_read() {
        if !crate::sandbox::usable() {
            return;
        }
        let root = std::env::temp_dir().join(crate::model::new_id("borrow"));
        let (dir, private) = (root.join("app"), root.join("private"));
        let run = |dir: &Path, args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(args).output().unwrap();
            assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        for repo in [&dir, &private] {
            std::fs::create_dir_all(repo).unwrap();
            run(repo, &["init", "-q", "-b", "main"]);
            std::fs::write(repo.join("a.txt"), repo.to_str().unwrap()).unwrap();
            run(repo, &["add", "."]);
            run(repo, &["commit", "-q", "-m", "first"]);
        }
        let [server, other] = ["server.git", "other.git"].map(|name| {
            run(&root, &["init", "-q", "--bare", name]);
            root.join(name).to_str().unwrap().to_owned()
        });
        run(&dir, &["push", "-q", &server, "main"]);

        // The agent knows an id from the other repository (a lock file has those), and borrows from there.
        std::fs::write(dir.join(".git/objects/info/alternates"), format!("{}\n", private.join(".git/objects").display())).unwrap();
        let theirs = run(&private, &["rev-parse", "HEAD"]);
        let commit = |tree: &str, parents: &[&str]| run(&dir, &[&["commit-tree", tree, "-m", "x"], parents].concat());
        let honest = commit("HEAD^{tree}", &["-p", "HEAD"]);
        let history = commit("HEAD^{tree}", &["-p", "HEAD", "-p", &theirs]);
        run(&dir, &["update-index", "--add", "--cacheinfo", &format!("100644,{},b.txt", run(&private, &["rev-parse", "HEAD:a.txt"]))]);
        let file = commit(&run(&dir, &["write-tree"]), &["-p", "HEAD"]);
        // Git can also be told to take one commit for another.
        run(&dir, &["replace", &theirs, &honest]);

        let push = |commit: &str| {
            run(&dir, &["update-ref", "refs/heads/main", commit]);
            crate::sandbox::set_isolated(&dir, true);
            let wait = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            let done = wait.block_on(relay_push(&dir, &Forge::GitHub, "origin", &server, "feature"));
            crate::sandbox::set_isolated(&dir, false);
            done.map_err(|e| format!("{e:#}"))
        };
        for commit in [&history, &file, &theirs] {
            let relay = crate::git::Relay::for_fetch(&dir).unwrap();
            assert!(relay.command().args(["push", "-q", "--force", &other, &format!("{commit}:refs/heads/x")]).status().unwrap().success(), "the trap works");
            push(commit).unwrap_err();
        }
        assert_eq!(run(&root, &["ls-remote", "--refs", &server]).lines().count(), 1);
        push(&honest).unwrap();
        assert_eq!(run(&root, &["--git-dir", &server, "rev-parse", "feature"]), honest);

        // Links to all of the other repository's objects. They lead nowhere in the sandbox.
        std::fs::remove_file(dir.join(".git/objects/info/alternates")).unwrap();
        run(&private, &["gc", "-q"]);
        for file in std::fs::read_dir(private.join(".git/objects/pack")).unwrap().flatten() {
            std::os::unix::fs::symlink(file.path(), dir.join(".git/objects/pack").join(file.file_name())).unwrap();
        }
        assert_eq!(run(&dir, &["--no-replace-objects", "cat-file", "-t", &theirs]), "commit", "the trap works");
        let refused = push(&theirs).unwrap_err();
        assert!(refused.contains("Nothing was pushed"), "{refused}");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_fetched_pull_request_gets_a_branch_that_only_moves_forward() {
        let dir = std::env::temp_dir().join(format!("polaris-fetched-{}", crate::model::new_id("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(&dir).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["commit", "-q", "--allow-empty", "-m", "First"]);
        // Pushed to twice, while you are on another branch.
        git(&["switch", "-q", "-c", "theirs"]);
        git(&["commit", "-q", "--allow-empty", "-m", "Second"]);
        git(&["commit", "-q", "--allow-empty", "-m", "Third"]);
        git(&["switch", "-q", "main"]);
        crate::sandbox::set_isolated(&dir, cfg!(target_os = "linux") && crate::sandbox::usable());
        let check_out = |commit: &str| {
            git(&["fetch", "-q", ".", commit]);
            tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(switch_to_fetched(&dir, "ann/fix"))
        };
        for commit in ["theirs~1", "theirs"] {
            git(&["branch", "-f", "pushed", commit]);
            check_out("pushed").unwrap();
            assert_eq!((git(&["branch", "--show-current"]).as_str(), git(&["rev-parse", "HEAD"])), ("ann/fix", git(&["rev-parse", commit])));
        }
        // Not over a commit of your own.
        git(&["commit", "-q", "--allow-empty", "-m", "Mine"]);
        git(&["switch", "-q", "-C", "pushed", "theirs"]);
        git(&["commit", "-q", "--allow-empty", "-m", "Fourth"]);
        assert!(check_out("pushed").unwrap_err().to_string().contains("You are on ann/fix"));
        assert_eq!(git(&["log", "-1", "--format=%s"]), "Mine");
        crate::sandbox::set_isolated(&dir, false);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn outline_reads_a_real_repository() {
        let root = std::env::temp_dir().join(format!("polaris-pr-{}", std::process::id()));
        let (origin, work) = (root.join("origin.git"), root.join("work"));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&work).unwrap();
        let git = |dir: &Path, args: &[&str]| {
            let ok = std::process::Command::new("git").arg("-C").arg(dir).args(args)
                .env("GIT_AUTHOR_NAME", "t").env("GIT_AUTHOR_EMAIL", "t@t").env("GIT_COMMITTER_NAME", "t").env("GIT_COMMITTER_EMAIL", "t@t")
                .output().unwrap().status.success();
            assert!(ok, "git {args:?}");
        };
        git(&root, &["init", "--bare", "-b", "main", origin.to_str().unwrap()]);
        git(&work, &["init", "-b", "main"]);
        git(&work, &["remote", "add", "origin", origin.to_str().unwrap()]);
        std::fs::write(work.join("a.txt"), "one\n").unwrap();
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-m", "First"]);
        git(&work, &["push", "-u", "origin", "main"]);
        git(&work, &["switch", "-c", "feature/two-things"]);
        std::fs::write(work.join("a.txt"), "one\ntwo\n").unwrap();
        git(&work, &["commit", "-am", "Add two"]);
        std::fs::write(work.join("b.txt"), "new\n").unwrap();

        let o = outline(&work, None).unwrap();
        assert_eq!((o.branch.as_str(), o.remote.as_str(), o.base.as_str()), ("feature/two-things", "origin", "main"));
        assert_eq!(o.bases, ["main"]);
        assert_eq!((o.origin_repo.as_deref(), o.push_repo.as_deref()), (None, None), "a local origin is not GitHub");
        assert_eq!(o.fork_point.as_deref().map(str::len), Some(40));
        git(&work, &["remote", "add", "mine", "git@github.com:me/work.git"]);
        assert_eq!(remote_for(&work, "Me/Work").as_deref(), Some("mine"));
        assert_eq!(remote_for(&work, "other/work"), None);
        git(&work, &["remote", "remove", "mine"]);
        assert_eq!(o.commits.iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), ["Add two"]);
        assert_eq!((o.files.len(), o.files[0].added), (1, 1));
        assert_eq!(o.uncommitted.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["b.txt"]);
        assert!(!o.needs_branch("main"));
        let d = describe_diff(&work, &o, "main", true);
        assert!(d.contains("+two") && d.contains("b.txt"), "{d}");
        assert!(!describe_diff(&work, &o, "main", false).contains("b.txt"));

        // From the base branch: a new branch, the work committed, pushed; then
        // gh refuses (no GitHub remote, or no gh at all) and says so.
        git(&work, &["stash", "-u"]);
        git(&work, &["switch", "main"]);
        git(&work, &["stash", "pop"]);
        let o = outline(&work, None).unwrap();
        assert!(o.needs_branch("main") && o.commits.is_empty());
        let plan = Plan { repo: "o/r".into(), base: "main".into(), title: "Add b".into(), new_branch: Some("add-b".into()), commit: true, identity: Some(("T".into(), "t@t.io".into())), ..Default::default() };
        let o = Outline { gh: true, push_repo: Some("o/r".into()), ..o };
        let create = |o: &Outline| tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(create(work.clone(), o.clone(), plan.clone()));
        git(&work, &["commit", "--allow-empty", "-m", "Not in the outline"]);
        assert!(create(&o).unwrap_err().to_string().contains("changed since"));
        git(&work, &["reset", "--soft", "HEAD^"]);
        std::fs::write(work.join("later.txt"), "not in the outline\n").unwrap();
        assert!(create(&o).is_err());
        let pushed = std::process::Command::new("git").arg("-C").arg(&origin).args(["log", "--format=%s", "add-b"]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&pushed.stdout).lines().next(), Some("Add b"));
        let held = std::process::Command::new("git").arg("-C").arg(&origin).args(["show", "--name-only", "--format=", "add-b"]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&held.stdout).trim(), "b.txt", "only what the outline listed");
        let author = std::process::Command::new("git").arg("-C").arg(&origin).args(["log", "-1", "--format=%an <%ae>", "add-b"]).output().unwrap();
        let author = String::from_utf8_lossy(&author.stdout).trim().to_owned();
        assert_eq!(author, "T <t@t.io>", "signed with the given name");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reads_gh_answers() {
        let list = r#"[{"number":7,"title":"T","author":{"login":"a"},"url":"https://github.com/o/r/pull/7","state":"OPEN","isDraft":false,"headRefName":"h","baseRefName":"main","additions":3,"deletions":1,"updatedAt":"2026-11-01T10:00:00Z","reviewDecision":"APPROVED","statusCheckRollup":[{"status":"COMPLETED","conclusion":"SUCCESS"},{"status":"IN_PROGRESS","conclusion":""}]}]"#;
        let p = &parse_list(list, "x").unwrap()[0];
        assert_eq!((p.repository.as_str(), p.state.as_str(), p.checks, p.review.as_str()), ("o/r", "open", Checks::Pending, "Approved"));
        assert!(p.updated_at > 0);
        let view = r#"{"body":"b","comments":[{"author":{"login":"c"},"body":"hi","createdAt":"2026-11-02T00:00:00Z"}],"reviews":[{"author":{"login":"d"},"state":"APPROVED","body":"","submittedAt":"2026-11-01T00:00:00Z"},{"author":{"login":"e"},"state":"COMMENTED","body":""}],"files":[{"path":"a","additions":1,"deletions":0}],"statusCheckRollup":[{"context":"ci","state":"FAILURE"}],"mergeable":"MERGEABLE"}"#;
        let d = parse_detail(view, &p.url, String::new()).unwrap();
        assert_eq!(d.notes.iter().map(|n| n.author.as_str()).collect::<Vec<_>>(), ["d", "c"]);
        assert_eq!(d.checks, [("ci".to_owned(), Checks::Failing)]);
        assert!(checked("--repo=x").is_err() && checked(&p.url).is_ok());
    }

    #[test]
    fn forgejo_lists_follow_state_and_who() {
        let list: Value = serde_json::from_str(
            r#"[
            {"number":3,"title":"WIP: Faster search","user":{"login":"arthur"},"html_url":"https://git.buwryy.net/a/p/pulls/3","state":"open","merged":false,
             "head":{"ref":"search","sha":"abc"},"base":{"ref":"main"},"additions":5,"deletions":1,"updated_at":"2026-12-01T10:00:00Z","requested_reviewers":[{"login":"buwryy"}]},
            {"number":2,"title":"Docs","user":{"login":"buwryy"},"html_url":"https://git.buwryy.net/a/p/pulls/2","state":"closed","merged":true,"head":{"ref":"docs"},"base":{"ref":"main"}},
            {"number":1,"title":"Old","user":{"login":"arthur"},"html_url":"https://git.buwryy.net/a/p/pulls/1","state":"closed","merged":false,"head":{"ref":"old"},"base":{"ref":"main"}}
        ]"#,
        )
        .unwrap();
        let open = filter_forgejo(&list, "pid", "a/p", State::Open, Who::Everyone, "");
        assert_eq!(open.len(), 1);
        let p = &open[0];
        assert_eq!((p.number, p.author.as_str(), p.state.as_str(), p.draft, p.head.as_str(), p.additions), (3, "arthur", "open", true, "search", 5));
        assert_eq!(p.repository, "a/p");
        assert!(p.updated_at > 0);
        assert_eq!(filter_forgejo(&list, "pid", "a/p", State::Merged, Who::Everyone, "")[0].state, "merged");
        assert_eq!(filter_forgejo(&list, "pid", "a/p", State::Closed, Who::Everyone, "")[0].number, 1);
        assert_eq!(filter_forgejo(&list, "pid", "a/p", State::Open, Who::ReviewRequested, "buwryy").len(), 1);
        assert!(filter_forgejo(&list, "pid", "a/p", State::Open, Who::Mine, "buwryy").is_empty());
    }

    #[test]
    fn forgejo_details_read_notes_checks_and_files() {
        let v = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        let d = parse_forgejo_detail(
            &v(r#"{"body":"Why","mergeable":false}"#),
            &v(r#"[{"user":{"login":"a"},"body":"looks good","created_at":"2026-12-02T00:00:00Z"}]"#),
            &v(r#"[{"user":{"login":"b"},"state":"APPROVED","body":"","submitted_at":"2026-12-01T00:00:00Z"},{"user":{"login":"c"},"state":"PENDING","body":"x"}]"#),
            &v(r#"[{"filename":"src/a.rs","additions":3,"deletions":2}]"#),
            &v(r#"{"state":"failure","statuses":[{"context":"ci/build","status":"failure"},{"context":"lint","status":"success"}]}"#),
            "https://h/o/r/pulls/1",
            "diff".into(),
        );
        assert_eq!(d.mergeable, "CONFLICTING");
        assert_eq!(d.notes.iter().map(|n| (n.author.as_str(), n.kind.as_str())).collect::<Vec<_>>(), vec![("b", "approved"), ("a", "commented")]);
        assert_eq!(d.checks, vec![("ci/build".to_owned(), Checks::Failing), ("lint".to_owned(), Checks::Passing)]);
        assert_eq!(d.files, vec![("src/a.rs".to_owned(), 3, 2)]);
    }

    #[test]
    fn forgejo_repositories_are_checked() {
        let v = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        let ok = parse_forgejo_repo(&v(r#"{"full_name":"a/p","default_branch":"main","empty":false,"permissions":{"push":true},"parent":null,"html_url":"https://h/a/p"}"#), "h").unwrap();
        assert_eq!((ok.repo.as_str(), ok.default_branch.as_str(), ok.push, ok.fork_of.clone()), ("a/p", "main", true, None));
        let fork = parse_forgejo_repo(&v(r#"{"full_name":"me/p","default_branch":"main","permissions":{"push":false},"parent":{"full_name":"a/p"}}"#), "h").unwrap();
        assert_eq!(fork.fork_of.as_deref(), Some("a/p"));
        assert!(parse_forgejo_repo(&v(r#"{"full_name":"a/p","default_branch":"main","empty":true}"#), "h").unwrap_err().contains("empty"));
        assert!(parse_forgejo_repo(&v(r#"{"full_name":"a/p","archived":true,"default_branch":"main"}"#), "h").unwrap_err().contains("archived"));
    }

    #[test]
    fn a_checkout_knows_its_web_page() {
        let dir = std::env::temp_dir().join(format!("polaris-web-page-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&dir).args(args).output().unwrap().status.success());
        git(&["init", "-q"]);
        assert_eq!(web_page(&dir), None, "no remote");
        git(&["remote", "add", "up", "https://github.com/up/app"]);
        assert_eq!(web_page(&dir).as_deref(), Some("https://github.com/up/app"), "the only remote");
        git(&["remote", "add", "origin", "git@github.com:me/app.git"]);
        assert_eq!(web_page(&dir).as_deref(), Some("https://github.com/me/app"), "origin first");
        git(&["remote", "set-url", "origin", "/srv/app.git"]);
        assert_eq!(web_page(&dir), None, "a folder has no page");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn forges_from_remotes_and_input() {
        let hosts = vec!["git.buwryy.net".to_owned()];
        assert_eq!(forge_repo("https://github.com/o/r.git", &hosts), Some((Forge::GitHub, "o/r".into())));
        assert_eq!(forge_repo("git@git.buwryy.net:a/p.git", &hosts), Some((Forge::Forgejo("git.buwryy.net".into()), "a/p".into())));
        assert_eq!(forge_repo("https://gitlab.com/o/r", &hosts), None);
        let fj = Forge::Forgejo("git.buwryy.net".into());
        assert_eq!(parse_repo_input("https://git.buwryy.net/a/p", &fj), Ok("a/p".into()));
        assert_eq!(parse_repo_input("a/p", &fj), Ok("a/p".into()));
        assert!(parse_repo_input("https://github.com/o/r", &fj).unwrap_err().contains("git.buwryy.net"));
        assert_eq!(parse_repo_input("https://github.com/o/r", &Forge::GitHub), Ok("o/r".into()));
        assert_eq!(fj.repo_url("a/p"), "https://git.buwryy.net/a/p");
        assert_eq!(site_name("https://git.buwryy.net/a/p/pulls/1"), "git.buwryy.net");
        assert_eq!(site_name("https://github.com/o/r/pull/1"), "GitHub");
    }

    #[test]
    fn review_prompts_name_the_forge_tools() {
        let p = Pull { number: 4, repository: "a/p".into(), title: "T".into(), base: "main".into(), url: "https://git.buwryy.net/a/p/pulls/4".into(), ..gh_pull() };
        let f = review_prompt(&p);
        assert!(f.contains("refs/pull/4/head") && f.contains("fj pr view 4") && !f.contains("gh pr"));
        assert!(review_prompt(&gh_pull()).contains("gh pr diff"));
    }

    fn gh_pull() -> Pull {
        Pull {
            project_id: "p".into(),
            repository: "o/r".into(),
            number: 1,
            title: "T".into(),
            author: "a".into(),
            url: "https://github.com/o/r/pull/1".into(),
            state: "open".into(),
            draft: false,
            head: "h".into(),
            base: "main".into(),
            additions: 0,
            deletions: 0,
            updated_at: 0,
            review: String::new(),
            checks: Checks::None,
        }
    }
}
