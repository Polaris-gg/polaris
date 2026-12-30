//! The pull requests that several branches belong to, asked for together: what the rows of the
//! threads tell, and when a thread is done with its own (`ThreadSettlementService.ts`).

use super::{Listed, from_branch, pick};
use crate::pulls::{Forge, Pull, gh_env, github_pull, parse_forgejo_pull};
use crate::usage::parse_iso;
use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

/// A branch's pull request, and when it was over.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub pull: Pull,
    /// When it was merged or closed, in seconds.
    pub ended: Option<u64>,
}

impl Mark {
    /// Whether its thread is done with: it was closed, or merged if `on_merge`, and nothing was
    /// written there since. `said`: when the user last wrote something in it.
    pub fn settles(&self, said: u64, on_merge: bool) -> bool {
        let over = self.pull.state == "closed" || (on_merge && self.pull.state == "merged");
        over && self.ended.is_some_and(|at| at >= said)
    }
}

impl Listed for Mark {
    fn is_open(&self) -> bool {
        self.pull.state == "open"
    }
}

/// How many branches one question names.
const AT_ONCE: usize = 30;

/// The pull requests that these branches, pushed to `repo`, belong to: of each the open one, else
/// the one with the latest change. A branch without one is left out.
pub async fn of_branches(dir: &Path, project_id: &str, branches: &[String], repo: &(Forge, String)) -> Result<HashMap<String, Mark>> {
    let (forge, repo) = repo;
    let owner = repo.split('/').next().unwrap_or_default();
    match forge {
        Forge::GitHub => {
            let relay = crate::sandbox::is_isolated(dir).then(|| crate::git::Relay::for_gh(dir)).transpose()?;
            let mut all = HashMap::new();
            for some in branches.chunks(AT_ONCE) {
                // gh fills in the repository of the folder.
                let mut args = vec!["api".to_owned(), "graphql".into(), "-F".into(), "owner={owner}".into(), "-F".into(), "name={repo}".into(), "-f".into(), format!("query={}", question(some.len()))];
                args.extend(some.iter().enumerate().flat_map(|(i, branch)| ["-f".to_owned(), format!("b{i}={branch}")]));
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                let json = gh_env(dir, &args, None, relay.as_ref().map(|r| r.environment()).unwrap_or_default()).await?;
                all.extend(github(&json, project_id, some, owner)?);
            }
            Ok(all)
        }
        Forge::Forgejo(host) => {
            let list = crate::forgejo::get(host, &format!("repos/{repo}/pulls?state=all&sort=recentupdate&limit=50")).await?;
            Ok(forgejo(&list, project_id, branches, owner, repo))
        }
    }
}

/// The question about `n` branches. A fork's have their pull requests at the original. It is one
/// line, for a `gh` that is a script on Windows takes no more.
fn question(n: usize) -> String {
    let names: String = (0..n).map(|i| format!(", $b{i}: String!")).collect();
    let lists: String = (0..n).map(|i| format!(" b{i}: pullRequests(headRefName: $b{i}, first: 10, orderBy: {{field: UPDATED_AT, direction: DESC}}) {{ nodes {{ ...P }} }}")).collect();
    format!(
        "query($owner: String!, $name: String!{names}) {{ repository(owner: $owner, name: $name) {{ ...R parent {{ ...R }} }} }} \
         fragment R on Repository {{{lists} }} \
         fragment P on PullRequest {{ number title url state isDraft headRefName baseRefName additions deletions updatedAt reviewDecision mergedAt closedAt author {{ login }} headRepositoryOwner {{ login }} }}"
    )
}

fn github(json: &str, project_id: &str, branches: &[String], owner: &str) -> Result<HashMap<String, Mark>> {
    let v: Value = serde_json::from_str(json).context("Unexpected answer from gh")?;
    let here = &v["data"]["repository"];
    // A fork can have a branch of the same name.
    let ours = |p: &&Value| p["headRepositoryOwner"]["login"].as_str().is_none_or(|l| l.eq_ignore_ascii_case(owner));
    let mark = |p: &Value| {
        let pull = github_pull(p, project_id);
        Mark { ended: ended(p, &pull, "mergedAt", "closedAt"), pull }
    };
    let of = |(i, branch): (usize, &String)| {
        let list = format!("b{i}");
        let mut all: Vec<Mark> = [here, &here["parent"]].into_iter().filter_map(|repo| repo[&list]["nodes"].as_array()).flatten().filter(ours).map(mark).collect();
        all.sort_by_key(|m| std::cmp::Reverse(m.pull.updated_at));
        Some((branch.clone(), pick(all)?))
    };
    Ok(branches.iter().enumerate().filter_map(of).collect())
}

/// The same from a Forgejo server's list of all, the latest change first.
fn forgejo(list: &Value, project_id: &str, branches: &[String], owner: &str, repo: &str) -> HashMap<String, Mark> {
    let mark = |p: &Value| {
        let pull = parse_forgejo_pull(p, project_id, repo);
        Mark { ended: ended(p, &pull, "merged_at", "closed_at"), pull }
    };
    let all = list.as_array().map_or(&[][..], Vec::as_slice);
    branches.iter().filter_map(|branch| Some((branch.clone(), pick(all.iter().filter(|p| from_branch(p, branch, owner)).map(mark).collect())?))).collect()
}

fn ended(p: &Value, pull: &Pull, merged: &str, closed: &str) -> Option<u64> {
    let at = match pull.state.as_str() {
        "merged" => merged,
        "closed" => closed,
        _ => return None,
    };
    p[at].as_str().and_then(parse_iso)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const AT: &str = "2026-12-30T08:00:00Z";

    /// State and time of what a branch's mark says.
    fn told<'a>(marks: &'a HashMap<String, Mark>, branch: &str) -> Option<(u64, &'a str, bool, Option<u64>)> {
        marks.get(branch).map(|m| (m.pull.number, m.pull.state.as_str(), m.pull.draft, m.ended))
    }

    #[test]
    fn several_branches_are_asked_about_together() {
        let asked = question(2);
        assert!(asked.contains("$b0: String!, $b1: String!) {") && asked.contains(" b1: pullRequests(headRefName: $b1,") && !asked.contains('\n'), "{asked}");
        let depth = |s: &str| s.chars().fold(0i32, |d, c| d + i32::from(c == '{') - i32::from(c == '}'));
        assert_eq!(depth(&asked), 0);

        let pull = |number: u64, state: &str, owner: &str, updated: &str| {
            let over = |is: bool| if is { AT.into() } else { Value::Null };
            json!({ "number": number, "title": "Count the piers", "url": format!("https://github.com/harbor/app/pull/{number}"), "state": state, "isDraft": number == 7, "updatedAt": updated,
                "headRefName": "feature/piers", "baseRefName": "main", "author": { "login": "ann" }, "mergedAt": over(state == "MERGED"), "closedAt": over(state != "OPEN"), "headRepositoryOwner": { "login": owner } })
        };
        let answer = json!({ "data": { "repository": {
            "b0": { "nodes": [pull(9, "CLOSED", "Harbor", AT), pull(7, "OPEN", "harbor", AT)] },
            "b1": { "nodes": [pull(12, "OPEN", "stranger", AT), pull(11, "MERGED", "harbor", AT)] },
            "b2": { "nodes": [] },
            "parent": null
        } } });
        let branches = ["feature/piers", "feature/tides", "tidy"].map(str::to_owned);
        let marks = github(&answer.to_string(), "p", &branches, "harbor").unwrap();
        assert_eq!(told(&marks, "feature/piers"), Some((7, "open", true, None)), "an open one goes first");
        assert_eq!(told(&marks, "feature/tides"), Some((11, "merged", false, parse_iso(AT))), "another owner's branch of the same name is not ours");
        assert_eq!(told(&marks, "tidy"), None);
        let pull_ = &marks["feature/piers"].pull;
        assert_eq!((pull_.repository.as_str(), pull_.head.as_str(), pull_.base.as_str(), pull_.author.as_str(), pull_.project_id.as_str()), ("harbor/app", "feature/piers", "main", "ann", "p"));

        // From a fork, the pull request is at the original.
        let answer = json!({ "data": { "repository": { "b0": { "nodes": [pull(1, "CLOSED", "ann", "2026-12-01T08:00:00Z")] }, "parent": { "b0": { "nodes": [pull(30, "MERGED", "ann", AT), pull(29, "OPEN", "bob", AT)] } } } } });
        assert_eq!(told(&github(&answer.to_string(), "p", &branches[..1], "ann").unwrap(), "feature/piers").map(|m| m.0), Some(30), "the one with the latest change");

        assert!(github("nonsense", "p", &branches, "harbor").is_err());
        assert!(github(r#"{"data":{"repository":null}}"#, "p", &branches, "harbor").unwrap().is_empty());
    }

    #[test]
    fn a_forgejo_server_gives_one_list_of_all() {
        let pull = |number: u64, state: &str, merged: bool, branch: &str| {
            json!({ "number": number, "title": "Tides", "html_url": format!("https://git.example.com/harbor/app/pulls/{number}"), "state": state, "merged": merged, "merged_at": merged.then_some(AT), "closed_at": AT,
                "user": { "login": "ann" }, "head": { "ref": branch, "repo": { "owner": { "login": "harbor" } } }, "base": { "ref": "main" }, "updated_at": AT })
        };
        let branches = ["feature/piers", "feature/tides", "tidy"].map(str::to_owned);
        let list = json!([pull(3, "closed", true, "feature/tides"), pull(2, "closed", false, "feature/piers")]);
        let marks = forgejo(&list, "p", &branches, "harbor", "harbor/app");
        assert_eq!(told(&marks, "feature/tides"), Some((3, "merged", false, parse_iso(AT))));
        assert_eq!(told(&marks, "feature/piers"), Some((2, "closed", false, parse_iso(AT))));
        assert_eq!(told(&marks, "tidy"), None);
    }

    #[test]
    fn a_thread_is_done_with_its_pull_request_unless_more_was_said() {
        let mark = |state: &str| Mark { pull: Pull { state: state.into(), ..Pull::default() }, ended: Some(500) };
        assert!(mark("merged").settles(400, true) && mark("merged").settles(500, true));
        assert!(!mark("merged").settles(501, true), "the user went on there");
        assert!(!mark("merged").settles(400, false), "the setting is off");
        assert!(mark("closed").settles(400, false), "that is always done with");
        assert!(!mark("open").settles(400, true));
        assert!(!Mark { ended: None, ..mark("merged") }.settles(0, true), "nobody knows since when");
    }
}
