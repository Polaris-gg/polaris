//! Who signs a commit, and whether that gives a private address away.

use super::*;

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
pub(super) fn parse_ident(line: &str) -> Option<(String, String)> {
    let (name, rest) = line.split_once('<')?;
    let (email, _) = rest.split_once('>')?;
    Some((name.trim().to_owned(), email.trim().to_owned()))
}

/// Who git would sign a commit in `dir` as: its author, then its committer.
pub(crate) fn own_idents(dir: &Path) -> Vec<(String, String)> {
    ["GIT_AUTHOR_IDENT", "GIT_COMMITTER_IDENT"].iter().filter_map(|v| parse_ident(&git_sync(dir, &["var", v])?)).collect()
}

/// The addresses in `log` (one a line) that are yours and real, each once.
pub(super) fn exposed_emails(log: &str, own: &[String]) -> Vec<String> {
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
pub(super) async fn commit_identity(dir: &Path, github: bool, given: Option<&(String, String)>) -> Result<Option<(String, String)>> {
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
