//! Pull requests, through the GitHub CLI the user is already signed in to, or, for a
//! repository on a Forgejo server, through that server's API with the Forgejo CLI's (`fj`)
//! sign-in (see `forgejo`). Listing and reading never change anything; the actions run only
//! when asked.

use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::AsyncWriteExt;

mod acting;
mod answers;
mod branch;
mod making;
mod signing;
mod target;

pub use acting::*;
pub use answers::*;
pub use branch::*;
pub use making::*;
pub use signing::*;
pub use target::*;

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

// ------------------------------------------------------------ new pull requests

// ------------------------------------------------------- the target repository

// ------------------------------------------------- descriptions by an agent

#[cfg(test)]
mod tests;
