//! The repository a pull request goes to, and the fork it comes from.

use super::*;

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

pub(super) fn valid_repo(owner: &str, name: &str) -> bool {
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

/// `check_repo` for a Forgejo server. Forks are related when one is the other's parent or they
/// share one.
pub(super) async fn check_forgejo_repo(host: &str, repo: &str, push_repo: Option<String>, fork_point: Option<String>) -> Result<RepoCheck, String> {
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
pub(super) fn free_remote_name(taken: &[&str], login: &str) -> String {
    let mut names = vec!["fork".to_owned(), login.to_owned()];
    names.extend((2..).take(50).map(|n| format!("fork-{n}")));
    names.into_iter().find(|n| !taken.contains(&n.as_str())).unwrap_or_else(|| "fork-polaris".into())
}

/// Your fork of `upstream` on GitHub, made when you have none: GitHub's fork
/// call answers with the fork you already have, or makes one. `(owner/name, login)`.
pub(super) async fn ensure_fork(dir: &Path, upstream: &str) -> Result<(String, String)> {
    let json = gh(dir, &["api", "-X", "POST", &format!("repos/{upstream}/forks")], None).await.context("GitHub could not make a fork")?;
    parse_fork(&json, upstream).map_err(anyhow::Error::msg)
}
