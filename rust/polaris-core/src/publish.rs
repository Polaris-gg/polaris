//! Puts a repository that has no remote on a server: on GitHub with `gh`, or on a Forgejo server with
//! the sign-in of `fj` (the publish dialog of `GitActionsControl.tsx`).

use crate::pulls::{self, Forge, HOOKS, git_run, git_sync, on_server};
use crate::{forgejo, ship};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// So long a server may take to say who you are: the dialog waits for all of them.
const ASKED: Duration = Duration::from_secs(15);

/// A server that you are signed in to, and who you are there.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub forge: Forge,
    pub owner: String,
}

/// What there is to choose from, and what goes there.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub places: Vec<Place>,
    pub branches: Vec<String>,
}

/// Asks each server who you are, so that one whose sign-in has ended is not among them.
pub async fn look(dir: PathBuf) -> Look {
    let login = |v: Value| v["login"].as_str().filter(|l| !l.is_empty()).map(str::to_owned);
    let folder = dir.clone();
    let mut asked = vec![tokio::spawn(async move {
        let said = pulls::gh(&folder, &["api", "user"], None).await.ok()?;
        Some(Place { forge: Forge::GitHub, owner: login(serde_json::from_str(&said).ok()?)? })
    })];
    asked.extend(forgejo::known_hosts().into_iter().map(|host| {
        tokio::spawn(async move {
            let owner = login(forgejo::get(&host, "user").await.ok()?)?;
            Some(Place { forge: Forge::Forgejo(host), owner })
        })
    }));
    let mut places = vec![];
    let limit = tokio::time::Instant::now() + ASKED;
    for one in asked {
        places.extend(tokio::time::timeout_at(limit, one).await.ok().and_then(|end| end.ok().flatten()));
    }
    Look { places, branches: tokio::task::spawn_blocking(move || branches(&dir)).await.unwrap_or_default() }
}

/// What is pushed: the branch that is checked out, and before it the one that the others are merged
/// into, because a server takes the first branch it gets for its default one.
fn branches(dir: &Path) -> Vec<String> {
    let there = |b: &&str| git_sync(dir, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{b}")]).is_some();
    let Some(branch) = git_sync(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"]) else { return vec![] };
    let main = ["main", "master"];
    let first = if main.contains(&branch.as_str()) { None } else { main.into_iter().find(there) };
    first.map(str::to_owned).into_iter().chain([branch]).collect()
}

/// A project's name as one that a server takes: letters, digits, `-`, `_` and dots.
pub fn name_for(project: &str) -> String {
    let words: Vec<&str> = project.split(|c: char| !(c.is_ascii_alphanumeric() || "-_.".contains(c))).filter(|w| !w.is_empty()).collect();
    words.join("-").trim_matches(['-', '.']).to_owned()
}

/// Makes the repository `owner/name` on the server, and has the one in this folder know it as `origin`.
pub async fn create(dir: &Path, place: &Place, repo: &str, private: bool) -> Result<()> {
    ready(dir)?;
    let address = match &place.forge {
        Forge::GitHub => {
            let said = pulls::gh(dir, &["repo", "create", repo, if private { "--private" } else { "--public" }], None).await?;
            // How `gh` reaches GitHub is chosen when you sign in to it.
            let way = pulls::gh(dir, &["config", "get", "git_protocol", "--host", "github.com"], None).await.unwrap_or_default();
            on_github(&said, repo, way.trim() == "ssh")
        }
        Forge::Forgejo(host) => {
            let (path, body) = wish(place, repo, private).context("Write owner/name.")?;
            let made = forgejo::json(host, "POST", &path, Some(&body)).await?;
            let said = made["clone_url"].as_str().filter(|url| forgejo::remote_repo(url, std::slice::from_ref(host)).is_some());
            said.map_or_else(|| format!("{}.git", place.forge.repo_url(repo)), str::to_owned)
        }
    };
    let noted = git_run(dir, &["remote", "add", "origin", &address], 30).await;
    noted.map(|_| ()).with_context(|| format!("{repo} is on {} now, but could not be added here as a remote", place.forge.name()))
}

/// Whether the repository in this folder can go anywhere, before one is made for it.
fn ready(dir: &Path) -> Result<()> {
    if crate::sandbox::is_isolated(dir) {
        bail!("This project is isolated. Publish it in a terminal.");
    }
    if git_sync(dir, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_none() {
        bail!("Nothing is committed yet.");
    }
    if git_sync(dir, &["remote"]).is_none_or(|all| !all.is_empty()) {
        bail!("This repository has a remote already.");
    }
    Ok(())
}

/// The address of what `gh repo create` made. It says its page, by the name that GitHub gave it.
fn on_github(said: &str, repo: &str, ssh: bool) -> String {
    let made = said.lines().rev().find_map(|line| pulls::parse_repo_input(line, &Forge::GitHub).ok()).unwrap_or_else(|| repo.to_owned());
    if ssh { format!("git@github.com:{made}.git") } else { format!("https://github.com/{made}.git") }
}

/// What a Forgejo server is asked for: a repository of yours, or one of an organization.
fn wish(place: &Place, repo: &str, private: bool) -> Option<(String, Value)> {
    let (owner, name) = repo.split_once('/')?;
    let path = if owner.eq_ignore_ascii_case(&place.owner) { "user/repos".to_owned() } else { format!("orgs/{owner}/repos") };
    Some((path, json!({ "name": name, "private": private })))
}

/// Pushes what `look` told.
pub async fn push(dir: &Path, forge: &Forge) -> Result<()> {
    let all = branches(dir);
    for branch in &all[..all.len().saturating_sub(1)] {
        let what = format!("refs/heads/{branch}:refs/heads/{branch}");
        on_server(|| crate::git::command(dir), forge, &["push", "-u", "origin", &what], HOOKS).await?;
    }
    ship::push(dir, None).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(dir: &Path, args: &[&str]) -> String {
        git_sync(dir, args).unwrap_or_else(|| panic!("git {args:?} failed"))
    }

    #[test]
    fn a_projects_name_becomes_one_that_a_server_takes() {
        let all = ["polaris", "Tide table", " Größe & Co. ", "a/b\\c", ".config", "木", "my_app-2.0"].map(name_for);
        assert_eq!(all, ["polaris", "Tide-table", "Gr-e-Co", "a-b-c", "config", "", "my_app-2.0"]);
    }

    #[test]
    fn github_says_the_name_it_gave() {
        assert_eq!(on_github("https://github.com/Harbor-Ann/tides\n", "harbor-ann/tides", false), "https://github.com/Harbor-Ann/tides.git");
        assert_eq!(on_github("https://github.com/harbor-ann/tides\n", "harbor-ann/tides", true), "git@github.com:harbor-ann/tides.git");
        assert_eq!(on_github("", "harbor-ann/tides", false), "https://github.com/harbor-ann/tides.git");
    }

    #[test]
    fn a_forgejo_server_is_asked_for_yours_or_an_organizations() {
        let place = Place { forge: Forge::Forgejo("git.example.com".into()), owner: "ann".into() };
        assert_eq!(wish(&place, "Ann/tides", true), Some(("user/repos".into(), json!({ "name": "tides", "private": true }))));
        assert_eq!(wish(&place, "harbor/tides", false), Some(("orgs/harbor/repos".into(), json!({ "name": "tides", "private": false }))));
        assert_eq!(wish(&place, "tides", false), None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_main_branch_goes_first_and_then_the_one_at_work() {
        let root = std::env::temp_dir().join(format!("polaris-publish-{}", std::process::id()));
        let (dir, server) = (root.join("tides"), root.join("server.git"));
        std::fs::create_dir_all(&dir).unwrap();
        // Its own HEAD names a branch that nobody has, so that it cannot be taken for the first one.
        run(&root, &["init", "-q", "--bare", "-b", "nobody", "server.git"]);
        run(&dir, &["init", "-q", "-b", "main"]);
        assert!(ready(&dir).unwrap_err().to_string().contains("Nothing is committed"));
        let commit = |words: &str| run(&dir, &["-c", "user.name=Ann", "-c", "user.email=ann@example.com", "commit", "-q", "--allow-empty", "-m", words]);
        commit("Begin");
        assert_eq!(branches(&dir), ["main"]);
        run(&dir, &["switch", "-q", "-c", "piers"]);
        commit("Count the piers");
        assert_eq!(branches(&dir), ["main", "piers"]);
        ready(&dir).unwrap();

        run(&dir, &["remote", "add", "origin", &server.to_string_lossy()]);
        assert!(ready(&dir).unwrap_err().to_string().contains("remote already"));
        push(&dir, &Forge::GitHub).await.unwrap();
        for branch in ["main", "piers"] {
            assert_eq!(run(&server, &["rev-parse", &format!("refs/heads/{branch}")]), run(&dir, &["rev-parse", branch]));
            assert_eq!(run(&dir, &["rev-parse", "--abbrev-ref", &format!("{branch}@{{upstream}}")]), format!("origin/{branch}"));
        }
        let s = ship::standing(&dir);
        assert_eq!((s.ahead, s.unmerged, s.copy.as_deref()), (0, 1, Some("origin/piers")));
        run(&dir, &["checkout", "-q", "--detach"]);
        assert!(branches(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
