//! Commits, pushes and opens a pull request, and has its description written.

use super::*;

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
pub(super) async fn push(dir: &Path, forge: &Forge, remote: &str, repo: &str, branch: &str) -> Result<()> {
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

pub(super) async fn git_run_env(dir: &Path, args: &[&str], secs: u64, env: &[(&str, &str)]) -> Result<String> {
    git_run_input(dir, args, secs, env, None).await
}

pub(super) async fn git_run_input(dir: &Path, args: &[&str], secs: u64, env: &[(&str, &str)], stdin: Option<&str>) -> Result<String> {
    finish(crate::git::command(dir)?, args, secs, env, stdin).await
}

pub(super) async fn finish(git: std::process::Command, args: &[&str], secs: u64, env: &[(&str, &str)], stdin: Option<&str>) -> Result<String> {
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
pub(super) fn reason(text: &str, hooks: bool) -> String {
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

pub(super) const HOOK_LINES: usize = 8;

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
pub(super) fn check_head(dir: &Path, listed: &str) -> Result<()> {
    if !git_sync(dir, &["rev-parse", "HEAD"]).is_some_and(|head| head.starts_with(listed)) {
        bail!("The branch has changed since this dialog read it. It is read again now: look it over, then try once more.");
    }
    Ok(())
}

/// Starts the branch and commits if asked, pushes the branch, and opens the
/// pull request with `gh`. Returns its address.
pub async fn create(dir: PathBuf, outline: Outline, plan: Plan) -> Result<String> {
    let head = publish(&dir, &outline, &plan).await?;
    if let Forge::Forgejo(host) = &outline.forge {
        // Forgejo marks a draft by its title.
        let title = if plan.draft { format!("WIP: {}", plan.title.trim()) } else { plan.title.trim().to_owned() };
        let body = serde_json::json!({ "base": plan.base, "head": head, "title": title, "body": plan.body });
        let made = crate::forgejo::json(host, "POST", &format!("repos/{}/pulls", plan.repo), Some(&body)).await?;
        return Some(text(&made["html_url"])).filter(|u| u.starts_with("https://")).with_context(|| format!("{host} did not say where the pull request is"));
    }
    let mut args = vec!["pr", "create", "--repo", plan.repo.as_str(), "--base", plan.base.as_str(), "--head", head.as_str(), "--title", plan.title.trim(), "--body-file", "-"];
    if plan.draft {
        args.push("--draft");
    }
    let out = gh(&dir, &args, Some(&plan.body)).await?;
    out.lines().rev().map(str::trim).find(|l| l.starts_with("https://")).map(str::to_owned).context("gh did not say where the pull request is")
}

/// What comes before the pull request itself: the new branch, the commit and the push. Gives the
/// branch by the name that the server knows it by.
pub(super) async fn publish(dir: &Path, outline: &Outline, plan: &Plan) -> Result<String> {
    check_plan(outline, plan).map_err(anyhow::Error::msg)?;
    let commit = plan.commit && !outline.uncommitted.is_empty();
    // Everything that can be checked is checked before anything changes.
    check_head(dir, outline.commits.first().map(|c| c.hash.as_str()).or(outline.fork_point.as_deref()).unwrap_or_default())?;
    if let Some(b) = &plan.new_branch {
        check_branch_name(dir, b).await?;
    }
    let ident = if commit { signed(dir, outline.forge.is_github(), plan.identity.as_ref(), plan.save_identity).await? } else { vec![] };
    let mut branch = outline.branch.clone();
    if let Some(b) = &plan.new_branch {
        git_run(dir, &["switch", "-c", b], 30).await?;
        branch = b.clone();
    }
    let moved = |e: anyhow::Error| if plan.new_branch.is_some() { anyhow::anyhow!("{e:#} (You are now on branch {branch}; your changes are kept. Try again.)") } else { e };
    if commit {
        commit_files(dir, &outline.uncommitted, plan.title.trim(), &by_name(&ident)).await.map_err(moved)?;
    }
    let push_repo = outline.push_repo.clone().unwrap_or_default();
    if let Forge::Forgejo(host) = &outline.forge
        && plan.via_fork
    {
        return Err(moved(anyhow::anyhow!("You cannot push to {}. Fork it on {host}, add your fork as a remote, push your branch there and try again.", plan.repo)));
    }
    // The repository the branch ends up in, for naming the head.
    let pushed_to = if plan.via_fork {
        let listed = git_sync(dir, &["rev-parse", "HEAD"]).unwrap_or_default();
        let (fork, login) = ensure_fork(dir, &push_repo).await.map_err(moved)?;
        let remote = match remote_for(dir, &fork) {
            Some(r) => r,
            None => {
                let remotes = git_sync(dir, &["remote"]).unwrap_or_default();
                let name = free_remote_name(&remotes.lines().collect::<Vec<_>>(), &login);
                let url = format!("https://github.com/{fork}.git");
                if crate::sandbox::is_isolated(dir) {
                    let of = |what: &str| format!("remote.{name}.{what}");
                    crate::git::set(dir, &[(&of("url"), &url), (&of("fetch"), &format!("+refs/heads/*:refs/remotes/{name}/*"))]).map_err(moved)?;
                } else {
                    git_run(dir, &["remote", "add", &name, &url], 10).await.map_err(moved)?;
                }
                name
            }
        };
        // A new fork takes GitHub a moment to be ready for pushes.
        let mut tries = 0;
        loop {
            check_head(dir, &listed).map_err(moved)?;
            match push(dir, &outline.forge, &remote, &fork, &branch).await {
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
        push(dir, &outline.forge, &outline.remote, &push_repo, &branch).await.map_err(moved)?;
        outline.push_repo.clone()
    };
    // From another repository (a fork) the head is named with its owner (`owner:branch`).
    Ok(match pushed_to.as_deref().and_then(|p| p.split_once('/')) {
        Some((owner, _)) if !pushed_to.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(&plan.repo)) => format!("{owner}:{branch}"),
        _ => branch.clone(),
    })
}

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
