//! Pull requests that are there: listing, reading, merging, closing and checking them out.

use super::*;

pub(super) async fn forgejo_list(host: String, repo: String, project_id: String, state: State, who: Who) -> Result<Vec<Pull>> {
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

pub(super) async fn forgejo_detail(host: &str, repo: &str, number: u64, url: &str) -> Result<Detail> {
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

pub(super) async fn forgejo_act(host: &str, repo: &str, number: u64, action: Action) -> Result<()> {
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
pub(super) async fn forgejo_checkout(dir: &Path, host: &str, repo: &str, number: u64) -> Result<()> {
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
pub(super) async fn github_checkout(dir: &Path, url: &str) -> Result<()> {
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
pub(super) async fn fetch_isolated(dir: &Path, forge: &Forge, server: &str, repo: &str, number: u64) -> Result<()> {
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
pub(super) async fn switch_to_fetched(dir: &Path, branch: &str) -> Result<()> {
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

pub(super) fn checked(url: &str) -> Result<&str> {
    if url.starts_with("https://") && url.contains("/pull/") { Ok(url) } else { bail!("Not a pull request address: {url}") }
}

/// `(host, owner/name, number)` when `url` is a pull request on a Forgejo server `fj` knows.
pub(super) fn on_forgejo(url: &str) -> Option<(String, String, u64)> {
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

/// Whether the GitHub CLI is on `PATH`.
pub fn gh_found() -> bool {
    crate::sandbox::find_in_path("gh", &std::env::var("PATH").unwrap_or_default()).is_some()
}
