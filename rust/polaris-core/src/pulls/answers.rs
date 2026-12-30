//! Reads what GitHub and Forgejo answer.

use super::*;

pub(crate) fn check_state(c: &Value) -> Checks {
    // Check runs have status/conclusion; commit statuses have state.
    let verdict = c["conclusion"].as_str().filter(|s| !s.is_empty()).or(c["state"].as_str()).unwrap_or_default();
    match verdict {
        "SUCCESS" | "NEUTRAL" | "SKIPPED" => Checks::Passing,
        "FAILURE" | "ERROR" | "CANCELLED" | "TIMED_OUT" | "ACTION_REQUIRED" | "STARTUP_FAILURE" => Checks::Failing,
        _ => Checks::Pending,
    }
}

pub(super) fn rollup(list: &Value) -> Checks {
    let states: Vec<Checks> = list.as_array().into_iter().flatten().map(check_state).collect();
    [Checks::Failing, Checks::Pending, Checks::Passing].into_iter().find(|s| states.contains(s)).unwrap_or(Checks::None)
}

pub(crate) fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

pub(super) fn time(v: &Value) -> u64 {
    v.as_str().and_then(crate::usage::parse_iso).unwrap_or(0)
}

/// `https://host/owner/repo/pull/5` → `owner/repo`.
pub fn repository(url: &str) -> String {
    let path: Vec<&str> = url.split('/').skip(3).take(2).collect();
    path.join("/")
}

pub fn parse_list(json: &str, project_id: &str) -> Result<Vec<Pull>> {
    let v: Vec<Value> = serde_json::from_str(json).context("Unexpected answer from gh")?;
    Ok(v.iter().map(|p| github_pull(p, project_id)).collect())
}

/// One as gh's lists give it, or GitHub itself.
pub(crate) fn github_pull(p: &Value, project_id: &str) -> Pull {
    Pull {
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
    }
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
pub(super) fn without_wip(title: &str) -> &str {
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
