//! Git in a project folder: how Polaris runs it, and read-only facts for the right-hand panel.

use anyhow::{Context, Result, bail};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GitInfo {
    pub branch: Option<String>,
    pub files: usize,
    pub added: usize,
    pub removed: usize,
}

/// Git for a project folder. Every git that Polaris runs in one starts here, because in an isolated
/// project it needs a sandbox (see [`crate::sandbox::tool`]), and for the network a [`Relay`].
pub(crate) fn command(dir: &Path) -> Result<Command> {
    command_with(dir, &[])
}

/// The same for a command that writes in the folders `also` too.
pub(crate) fn command_with(dir: &Path, also: &[&Path]) -> Result<Command> {
    let mut c = crate::sandbox::tool(dir, "git", also)?;
    // Never wait on a password prompt nobody can see.
    c.arg("-C").arg(dir).env("GIT_TERMINAL_PROMPT", "0");
    if crate::sandbox::is_isolated(dir) {
        // Git tidies up in the background, which ends with the sandbox.
        c.args(NO_TIDYING);
    }
    Ok(c)
}

const NO_TIDYING: [&str; 4] = ["-c", "gc.auto=0", "-c", "maintenance.auto=false"];

/// Git for your own settings. It starts in the home folder, not in a project.
pub(crate) fn own() -> Command {
    crate::platform::cmd("git")
}

/// A repository of Polaris's own for one push or fetch of an isolated project, or for `gh`. Those need
/// the network and your sign-ins, which git's sandbox does not have. But the agent can have made the
/// project's repository name commands for git to run, so outside git gets none of its settings, hooks
/// and references.
pub(crate) struct Relay {
    pub(crate) folder: PathBuf,
    settings: Vec<[String; 2]>,
}

fn relays() -> PathBuf {
    // Tests stay out of the folder of a Polaris that is in use.
    if cfg!(test) { std::env::temp_dir().join("polaris-relay") } else { crate::store::home_dir().join("relay") }
}

/// Removes what is left of pushes and fetches that were cut short. Not while another Polaris runs.
pub fn remove_relays() {
    let _ = std::fs::remove_dir_all(relays());
}

impl Relay {
    /// An empty one that goes by your own settings.
    pub(crate) fn new(dir: &Path) -> Result<Relay> {
        let format = git(dir, &["rev-parse", "--show-object-format"]).context("This folder is not a git repository.")?;
        let mut relay = Relay { folder: relays().join(crate::model::new_id("git")), settings: vec![] };
        crate::store::private_dir(&relay.folder)?;
        let made = own().args(["init", "--quiet", "--bare", "--template="]).arg(format!("--object-format={format}")).arg(&relay.folder).output().context("could not run git")?;
        if !made.status.success() {
            bail!("git init: {}", String::from_utf8_lossy(&made.stderr).trim());
        }
        relay.settings = your_settings(command(dir)?)?;
        Ok(relay)
    }

    /// One for a fetch: with the commits that the project has, so that only what is new is fetched.
    pub(crate) fn for_fetch(dir: &Path) -> Result<Relay> {
        let relay = Relay::new(dir)?;
        let shared = repository(dir).context("This folder is not a git repository.")?.1;
        let objects = [shared.join("objects").as_os_str().as_encoded_bytes(), b"\n"].concat();
        std::fs::write(relay.folder.join("objects/info/alternates"), objects)?;
        let commits = git(dir, &["for-each-ref", "--format=%(objectname)", "refs/heads", "refs/remotes"]).context("could not read the branches")?;
        std::fs::write(relay.folder.join("haves"), commits + "\n")?;
        // Where the history of a shallow clone ends.
        let ends = shared.join("shallow");
        if ends.symlink_metadata().is_ok_and(|m| m.is_file()) {
            std::fs::copy(ends, relay.folder.join("shallow"))?;
        }
        Ok(relay)
    }

    /// One for `gh`, with the project's remotes: it asks git for them to find the repository.
    pub(crate) fn for_gh(dir: &Path) -> Result<Relay> {
        let mut relay = Relay::new(dir)?;
        // It also asks ssh about their servers, and your ssh settings can put such a name in a command.
        let plain = |url: &str| url.chars().all(|c| c.is_ascii_alphanumeric() || "-._~:/@%+".contains(c)) && !url.split(['/', ':', '@']).any(|part| part.starts_with('-'));
        for line in git(dir, &["remote", "-v"]).unwrap_or_default().lines() {
            if let Some((name, url)) = line.split_once(" (fetch)").and_then(|(remote, _)| remote.split_once('\t')).filter(|(_, url)| plain(url)) {
                relay.settings.push([format!("remote.{name}.url"), url.to_owned()]);
            }
        }
        // What `gh repo set-default` picked.
        for line in git(dir, &["config", "--get-regexp", r"^remote\..*\.gh-resolved$"]).unwrap_or_default().lines() {
            if let Some((key, value)) = line.split_once(' ').filter(|(key, _)| key.starts_with("remote.") && key.ends_with(".gh-resolved")) {
                relay.settings.push([key.to_owned(), value.to_owned()]);
            }
        }
        Ok(relay)
    }

    /// Copies all of the project's objects into it, for a push. The agent can have made the repository
    /// borrow the objects of another one, or link to them, and it cannot read that one itself. So the
    /// copying is done in the sandbox, and git outside looks nowhere else.
    pub(crate) fn copy_objects(&self, dir: &Path) -> Result<Command> {
        const SCRIPT: &str = r#"bad=0; cp -rL "$1/objects/." "$2/objects" || bad=1; chmod -R u+w "$2/objects"; rm -f "$2/objects/info/alternates" || bad=1
            if [ -f "$1/shallow" ]; then cp "$1/shallow" "$2" || bad=1; fi; exit $bad"#;
        let shared = repository(dir).context("This folder is not a git repository.")?.1;
        let mut c = crate::sandbox::tool(dir, "sh", &[&self.folder])?;
        c.args(["-c", SCRIPT, "sh"]).args([&shared, &self.folder]);
        Ok(c)
    }

    /// What makes git use it, for a program that runs git by itself.
    pub(crate) fn environment(&self) -> Vec<(String, OsString)> {
        // Your settings by value: some of them count only for certain folders, as the project's.
        let fixed = [("GIT_DIR", self.folder.clone().into()), ("GIT_CONFIG_GLOBAL", "/dev/null".into()), ("GIT_CONFIG_COUNT", self.settings.len().to_string().into())];
        let settings = self.settings.iter().enumerate().flat_map(|(n, [key, value])| [(format!("GIT_CONFIG_KEY_{n}"), key.into()), (format!("GIT_CONFIG_VALUE_{n}"), value.into())]);
        fixed.map(|(name, value)| (name.to_owned(), value)).into_iter().chain(settings).collect()
    }

    /// Git in it, outside any sandbox.
    pub(crate) fn command(&self) -> Command {
        let mut c = own();
        c.current_dir(&self.folder).envs(self.environment()).env("GIT_TERMINAL_PROMPT", "0");
        // The commits that the project has. Without this git asks for them in its repository, by the
        // settings there. It adds the path to that, which is for `:`.
        c.args(["-c", "core.alternateRefsCommand=cat haves; :", "-c", "core.hooksPath=/dev/null"]).args(NO_TIDYING);
        c
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// Changes settings of an isolated project's repository, which are locked. In place: git would replace
/// the file, and then a run that has it locked could write it.
pub(crate) fn set(dir: &Path, settings: &[(&str, &str)]) -> Result<()> {
    const SCRIPT: &str = r#"set -e; file=$1; shift; cd /tmp; cp "$file" new; while [ $# != 0 ]; do git config --file new --replace-all "$1" "$2"; shift 2; done; cat new > "$file""#;
    let file = repository(dir).context("This folder is not a git repository.")?.1.join("config");
    if !file.symlink_metadata().is_ok_and(|m| m.is_file()) {
        bail!("{} is not a file of its own", file.display());
    }
    let mut c = crate::sandbox::tool(dir, "sh", &[&file])?;
    let out = c.args(["-c", SCRIPT, "sh"]).arg(&file).args(settings.iter().flat_map(|(key, value)| [key, value])).output().context("could not run git")?;
    if !out.status.success() {
        bail!("git config: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// The folder around `dir` with a `.git`, and the git folder: that, or the one it names. (In a
/// worktree and in a submodule it is a file.)
pub(crate) fn git_folder(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let top = dir.ancestors().find(|d| d.join(".git").symlink_metadata().is_ok())?;
    let git = top.join(".git");
    let named = std::fs::read_to_string(&git).ok().and_then(|text| Some(top.join(text.strip_prefix("gitdir:")?.trim())));
    Some((top.to_owned(), named.map_or(git, |n| n.canonicalize().unwrap_or(n))))
}

/// The same for showing it to git in a sandbox, with the git folder that all worktrees share. An
/// agent can have written the `.git` file, so a folder elsewhere only counts when that says it
/// belongs to this one.
pub(crate) fn repository(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let (top, git) = git_folder(dir)?;
    // Not all of the home folder for one project in it.
    if top != dir {
        crate::sandbox::check_folder(&top).ok()?;
    }
    let file = top.join(".git");
    if git == file {
        return file.symlink_metadata().is_ok_and(|m| m.is_dir()).then_some((top, git));
    }
    // A worktree's names the worktree. A submodule's is inside that of the repository around it.
    let worktree = std::fs::read_to_string(git.join("gitdir")).ok().map(|back| git.join(back.trim()));
    if worktree.is_some_and(|back| back.canonicalize().is_ok_and(|b| file.canonicalize().is_ok_and(|f| b == f))) {
        let shared = git.parent()?.parent()?.to_owned();
        return crate::sandbox::may_share(&git, &shared).then_some((top, shared));
    }
    let around = |d: &Path| {
        let folder = d.join(".git");
        folder.symlink_metadata().is_ok_and(|m| m.is_dir()) && folder.canonicalize().is_ok_and(|f| git.starts_with(f))
    };
    top.ancestors().skip(1).any(around).then_some((top, git))
}

/// Your own settings that a git goes by, in order: keys and values. What the project's repository
/// sets is not among them, nor what the system does.
fn your_settings(mut git: Command) -> Result<Vec<[String; 2]>> {
    let out = git.args(["config", "--list", "--show-scope", "-z"]).output().context("could not run git")?;
    if !out.status.success() {
        bail!("git config: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let parts: Vec<&str> = text.split_terminator('\0').collect();
    let yours = |[scope, setting]: &[&str; 2]| {
        // A key alone means yes. What another file adds is listed itself.
        let (key, value) = setting.split_once('\n').unwrap_or((setting, "true"));
        let counts = ["global", "command"].contains(scope) && !key.starts_with("include");
        counts.then(|| [key, value].map(str::to_owned))
    };
    Ok(parts.as_chunks().0.iter().filter_map(yours).collect())
}

/// Your own git settings files, with those they include (some only for certain folders) and the files
/// they name. For git in a sandbox.
pub(crate) fn settings_files(home: &Path) -> Vec<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    let folder = config.unwrap_or_else(|| home.join(".config")).join("git");
    let mut files = BTreeSet::from([folder.join("ignore"), folder.join("attributes")]);
    let mut settings = std::env::var_os("GIT_CONFIG_GLOBAL").map_or_else(|| vec![folder.join("config"), home.join(".gitconfig")], |f| vec![f.into()]);
    while let Some(file) = settings.pop() {
        if !file.is_file() || !files.insert(file.clone()) {
            continue;
        }
        let listed = own().args(["config", "--list", "-z", "--file"]).arg(&file).output().map(|out| out.stdout).unwrap_or_default();
        for (key, value) in String::from_utf8_lossy(&listed).split_terminator('\0').filter_map(|entry| entry.split_once('\n')) {
            let path = value.strip_prefix("~/").map_or_else(|| file.with_file_name(value), |rel| home.join(rel));
            match key {
                "core.excludesfile" | "core.attributesfile" | "core.hookspath" => _ = files.insert(path),
                "include.path" => settings.push(path),
                _ if key.starts_with("includeif.") && key.ends_with(".path") => settings.push(path),
                _ => {}
            }
        }
    }
    files.into_iter().filter(|f| f.is_absolute() && f.exists()).collect()
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = command(dir).ok()?.args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Branch plus the size of the uncommitted work: the sum of what [`changes`] lists, new files
/// included, so the card's Changes row says what the list it opens adds up to (the Electron app's
/// `readBranchChangeTotals`). `None` when not a git repo.
pub fn info(dir: &Path) -> Option<GitInfo> {
    // `symbolic-ref` names the branch before its first commit too. With none checked out it is "HEAD".
    let branch = git(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"]).or_else(|| git(dir, &["rev-parse", "--abbrev-ref", "HEAD"]))?;
    let mut g = GitInfo { branch: Some(branch), ..Default::default() };
    for (added, removed) in snapshot(dir).into_values() {
        g.files += 1;
        g.added += added;
        g.removed += removed;
    }
    Some(g)
}

/// Commits the branch is ahead of and behind its upstream, from the last fetch (nothing is
/// fetched here). `None` without an upstream.
pub fn ahead_behind(dir: &Path) -> Option<(usize, usize)> {
    parse_ahead_behind(&git(dir, &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"])?)
}

fn parse_ahead_behind(out: &str) -> Option<(usize, usize)> {
    let mut it = out.split_whitespace().map(|n| n.parse::<usize>().ok());
    Some((it.next()??, it.next()??))
}

/// Per-file uncommitted changes, sorted by path (see `snapshot`).
pub fn changes(dir: &Path) -> Vec<FileChange> {
    let mut v: Vec<FileChange> = snapshot(dir).into_iter().map(|(path, (added, removed))| FileChange { path, added, removed }).collect();
    v.sort_by(|a, b| a.path.cmp(&b.path));
    v
}

use crate::model::FileChange;
use std::collections::{BTreeMap, HashMap};

/// Per-file uncommitted changes right now (see [`uncommitted`]). None where git cannot tell.
pub fn snapshot(dir: &Path) -> HashMap<String, (usize, usize)> {
    uncommitted(dir).map(|(files, _)| files.into_iter().collect()).unwrap_or_default()
}

/// What a git command run with `-z` lists. Without it git quotes unusual names.
pub(crate) fn list(dir: &Path, args: &[&str]) -> Result<Vec<String>> {
    let out = command(dir)?.args(args).output().context("could not run git")?;
    if !out.status.success() {
        bail!("git {}: {}", args[0], String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).split_terminator('\0').map(str::to_owned).collect())
}

/// Each uncommitted change in the folder `dir`, by its path from there: what git tracks against the
/// last commit (against nothing before the first one), then new files with every line added. A
/// renamed file is one gone and one new, so each name is a file that can be shown. Nothing from
/// elsewhere in the repository is listed. The number counts the repositories of their own in the
/// folder: git names those and does not look inside.
pub(crate) fn uncommitted(dir: &Path) -> Result<(BTreeMap<String, (usize, usize)>, usize)> {
    let tracked = |from: &str| list(dir, &["diff", "--numstat", "-z", "--no-renames", "--relative", "--ignore-submodules=dirty", from, "--", "."]);
    let tracked = match tracked("HEAD") {
        Ok(lines) => lines,
        Err(e) => match unborn(dir) {
            Some(nothing) => tracked(&nothing)?,
            None => return Err(e),
        },
    };
    let mut files: BTreeMap<String, (usize, usize)> = tracked.iter().filter_map(|l| numstat_line(l)).collect();
    let mut nested = 0;
    for path in list(dir, &["ls-files", "--others", "--exclude-standard", "-z", "--", "."])? {
        if path.ends_with('/') {
            nested += 1;
            continue;
        }
        files.entry(path.clone()).or_default().0 = lines(&dir.join(&path));
    }
    Ok((files, nested))
}

fn numstat_line(line: &str) -> Option<(String, (usize, usize))> {
    let mut it = line.splitn(3, '\t');
    let (added, removed, path) = (it.next()?, it.next()?, it.next()?);
    Some((path.to_owned(), (added.parse().unwrap_or(0), removed.parse().unwrap_or(0))))
}

/// In a repository whose branch has no commit yet: the tree with nothing in it, which every file
/// there is new against.
fn unborn(dir: &Path) -> Option<String> {
    git(dir, &["symbolic-ref", "--quiet", "HEAD"])?;
    if git(dir, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_some() {
        return None;
    }
    git(dir, &["hash-object", "-t", "tree", "--stdin"]).filter(|hash| !hash.is_empty())
}

/// How many lines a new file adds. A link adds one, as in git: what it leads to can be endless. A very
/// large file counts as none, like one that is not text.
pub(crate) fn lines(file: &Path) -> usize {
    const MOST: u64 = 32 << 20;
    let read = || {
        let mut text = String::new();
        std::fs::File::open(file)?.take(MOST + 1).read_to_string(&mut text)?;
        std::io::Result::Ok(text)
    };
    match file.symlink_metadata() {
        Ok(m) if m.is_file() => read().ok().filter(|text| text.len() as u64 <= MOST).map_or(0, |text| text.lines().count()),
        Ok(m) if m.is_symlink() => 1,
        _ => 0,
    }
}

/// Files whose change differs between two snapshots, sorted by path.
pub fn delta(before: &HashMap<String, (usize, usize)>, after: &HashMap<String, (usize, usize)>) -> Vec<FileChange> {
    let mut out: Vec<FileChange> = vec![];
    for (path, &(a, r)) in after {
        let (ba, br) = before.get(path).copied().unwrap_or((0, 0));
        if (a, r) != (ba, br) {
            out.push(FileChange { path: path.clone(), added: a.saturating_sub(ba), removed: r.saturating_sub(br) + ba.saturating_sub(a) });
        }
    }
    for (path, &(ba, br)) in before {
        if !after.contains_key(path) {
            out.push(FileChange { path: path.clone(), added: 0, removed: ba + br });
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// The text of a file that git listed. Agents get it too, so it must not be a private one: a link can
/// lead there, and in an isolated project the agent can make git list any path.
pub(crate) fn contents(dir: &Path, path: &str) -> Option<String> {
    let file = dir.join(path);
    if !file.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return None;
    }
    if !crate::sandbox::is_isolated(dir) {
        return std::fs::read_to_string(file).ok();
    }
    let out = crate::sandbox::tool(dir, "cat", &[]).ok()?.arg("--").arg(file).output().ok()?;
    out.status.success().then(|| String::from_utf8(out.stdout).ok())?
}

/// Unified diff text of the given files against HEAD (untracked files shown as additions). A name is
/// taken as it is: `[1].txt` is that file, not a pattern for `1.txt`.
pub fn diff_text(dir: &Path, files: &[FileChange]) -> String {
    let mut out = String::new();
    for f in files {
        let d = git(dir, &["diff", "--relative", "HEAD", "--", &format!(":(literal){}", f.path)]).unwrap_or_default();
        if d.is_empty() {
            if let Some(t) = contents(dir, &f.path) {
                out.push_str(&format!("+++ {}\n", f.path));
                for l in t.lines() {
                    out.push('+');
                    out.push_str(l);
                    out.push('\n');
                }
            }
        } else {
            out.push_str(&d);
            out.push('\n');
        }
    }
    out
}

/// One commit for the project panel's history.
#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    pub hash: String,
    pub subject: String,
    pub author: String,
    pub when: String,
}

const SEP: char = '\u{1f}';

/// The last `n` commits on the current branch, newest first.
pub fn commits(dir: &Path, n: usize) -> Vec<Commit> {
    let format = format!("--format=%h{SEP}%s{SEP}%an{SEP}%cr");
    parse_commits(&git(dir, &["log", "-n", &n.to_string(), &format]).unwrap_or_default())
}

fn parse_commits(out: &str) -> Vec<Commit> {
    out.lines()
        .filter_map(|line| {
            let mut it = line.split(SEP);
            Some(Commit { hash: it.next()?.to_owned(), subject: it.next()?.to_owned(), author: it.next()?.to_owned(), when: it.next()?.to_owned() })
        })
        .collect()
}

/// Local branches, the most recently committed first.
pub fn branches(dir: &Path) -> Vec<String> {
    git(dir, &["for-each-ref", "--sort=-committerdate", "--format=%(refname:short)", "refs/heads"])
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Refuses to switch to `target` when that changes files outside the folder of an isolated project. Git
/// in its sandbox cannot write those, but it would go on without and report no failure.
pub(crate) fn check_switch(dir: &Path, target: &str) -> Result<()> {
    if !crate::sandbox::is_isolated(dir) || repository(dir).is_none_or(|(top, _)| top == dir) {
        return Ok(());
    }
    // Not `git diff`, which goes by your settings (`diff.relative`).
    let out = command(dir)?.args(["diff-tree", "-r", "--quiet", "HEAD", target, "--", ":(top)", ":(exclude)."]).output().context("could not run git")?;
    match out.status.code() {
        Some(0) => Ok(()),
        Some(1) => bail!("That also changes files outside this project's folder, which Polaris leaves alone while the project is isolated. Switch in a terminal instead."),
        _ => bail!("git diff-tree: {}", String::from_utf8_lossy(&out.stderr).trim()),
    }
}

/// Switches to a local branch. Git refuses when uncommitted work would be overwritten; its message is returned.
pub fn switch(dir: &Path, branch: &str) -> Result<(), String> {
    if !branches(dir).iter().any(|b| b == branch) {
        return Err(format!("No local branch named {branch}."));
    }
    check_switch(dir, &format!("refs/heads/{branch}")).map_err(|e| format!("{e:#}"))?;
    let out = command(dir).map_err(|e| format!("{e:#}"))?.args(["switch", "--no-guess", branch]).output().map_err(|e| format!("git: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_owned()) }
}

/// One commit's message, file list and patch. Only hex hashes are accepted.
pub fn show(dir: &Path, hash: &str) -> String {
    if hash.is_empty() || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return String::new();
    }
    git(dir, &["show", "--stat", "--patch", "--format=commit %H%nAuthor: %an%nDate:   %ad%n%n    %s%n", hash]).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commits_parse_and_skip_broken_lines() {
        let out = format!("abc123{SEP}Fix it{SEP}Ann{SEP}2 hours ago\nbroken line\n");
        let c = parse_commits(&out);
        assert_eq!(c.len(), 1);
        assert_eq!((c[0].hash.as_str(), c[0].subject.as_str(), c[0].when.as_str()), ("abc123", "Fix it", "2 hours ago"));
    }

    #[test]
    fn ahead_behind_parses() {
        assert_eq!(parse_ahead_behind("2\t5\n"), Some((2, 5)));
        assert_eq!(parse_ahead_behind(""), None);
        assert_eq!(parse_ahead_behind("x 1"), None);
    }

    /// A new folder, as the system names it.
    fn tmp() -> PathBuf {
        let dir = std::env::temp_dir().join(crate::model::new_id("git"));
        std::fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    #[test]
    fn a_shared_git_folder_counts_when_the_agent_did_not_make_it_up() {
        let root = tmp();
        let folder = |rel: &str| {
            std::fs::create_dir_all(root.join(rel)).unwrap();
            root.join(rel)
        };
        let link = |dir: &Path, git: &Path| std::fs::write(dir.join(".git"), format!("gitdir: {}\n", git.display())).unwrap();
        let names = |git: &Path, dir: &Path| std::fs::write(git.join("gitdir"), format!("{}\n", dir.join(".git").display())).unwrap();
        let (app, sub) = (folder("app"), folder("app/sub"));
        let git = folder("app/.git");
        assert_eq!(repository(&app), Some((app.clone(), git.clone())));
        assert_eq!(repository(&sub), Some((app.clone(), git.clone())), "a project in a folder of a repository");

        let (tree, own) = (folder("tree"), folder("app/.git/worktrees/tree"));
        link(&tree, &own);
        assert_eq!(repository(&tree), None, "the repository does not know this worktree");
        names(&own, &tree);
        assert_eq!(repository(&tree), Some((tree.clone(), git.clone())));
        let (module, own) = (folder("app/module"), folder("app/.git/modules/module"));
        link(&module, &own);
        assert_eq!(repository(&module), Some((module.clone(), own)));

        // An agent that made both halves up would get the folder around its project.
        let (theirs, own) = (folder("theirs"), folder("theirs/x"));
        link(&theirs, &own);
        names(&own, &theirs);
        crate::sandbox::set_isolated(&theirs, true);
        assert_eq!(repository(&theirs), None);
        assert!(crate::sandbox::is_isolated(&theirs));
        crate::sandbox::set_isolated(&theirs, false);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn settings_files_include_those_for_certain_folders() {
        let home = std::env::temp_dir().join(crate::model::new_id("git"));
        std::fs::create_dir_all(&home).unwrap();
        let write = |name: &str, text: &str| std::fs::write(home.join(name), text).unwrap();
        write(".gitconfig", "[core]\n\texcludesFile = ~/ignore\n[includeIf \"gitdir:~/work/\"]\n\tpath = work\n");
        write("work", "[include]\n\tpath = deeper\n[include]\n\tpath = work\n[include]\n\tpath = gone\n");
        write("deeper", "[user]\n\tname = Ann\n");
        write("ignore", "*.log\n");
        let found = settings_files(&home);
        if std::env::var_os("GIT_CONFIG_GLOBAL").is_none() {
            assert_eq!(found.iter().filter(|f| f.starts_with(&home)).count(), 4, "{found:?}");
        }
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn your_settings_come_in_order_and_without_the_projects() {
        let dir = std::env::temp_dir().join(crate::model::new_id("git"));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
        // The more specific file comes last, and first by its name.
        write("yours", "[core]\n\tsshCommand = any\n[includeIf \"onbranch:m*\"]\n\tpath = work\n[includeIf \"onbranch:main\"]\n\tpath = app\n[includeIf \"onbranch:x\"]\n\tpath = gone\n");
        write("work", "[core]\n\tsshCommand = work\n[some]\n\tswitch\n");
        write("app", "[core]\n\tsshCommand = app\n");
        assert!(own().args(["init", "-q", "-b", "main"]).arg(&dir).status().unwrap().success());
        assert!(own().arg("-C").arg(&dir).args(["config", "core.sshCommand", "theirs"]).status().unwrap().success());
        let mut git = own();
        git.arg("-C").arg(&dir).env("GIT_CONFIG_GLOBAL", dir.join("yours"));
        let found = your_settings(git).unwrap();
        let found: Vec<_> = found.iter().map(|[key, value]| (key.as_str(), value.as_str())).collect();
        assert_eq!(found, [("core.sshcommand", "any"), ("core.sshcommand", "work"), ("some.switch", "true"), ("core.sshcommand", "app")]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn gh_gets_the_remotes_of_a_project_and_none_of_its_other_settings() {
        let dir = tmp();
        let git = |args: &[&str]| assert!(own().arg("-C").arg(&dir).args(args).status().unwrap().success(), "git {args:?}");
        git(&["init", "-q"]);
        git(&["remote", "add", "origin", "https://me%40work:key@git.example.org/me/app.git"]);
        git(&["remote", "add", "work", "git@work-alias:me/app.git"]);
        // Names that a shell or ssh would take for something else.
        git(&["remote", "add", "shell", "ssh://git@$(touch${IFS}x)/o/r"]);
        git(&["remote", "add", "option", "ssh://-Fconfig/o/r"]);
        git(&["config", "remote.origin.gh-resolved", "up/app"]);
        git(&["config", "core.sshCommand", "theirs"]);

        let relay = Relay::for_gh(&dir).unwrap();
        let ask = |args: &[&str]| String::from_utf8(crate::platform::cmd("git").args(args).envs(relay.environment()).output().unwrap().stdout).unwrap();
        // The two that gh runs.
        let remotes = ask(&["remote", "-v"]);
        let remotes: Vec<_> = remotes.lines().filter(|l| l.ends_with(" (fetch)")).collect();
        assert_eq!(remotes, ["origin\thttps://me%40work:key@git.example.org/me/app.git (fetch)", "work\tgit@work-alias:me/app.git (fetch)"]);
        assert_eq!(ask(&["config", "--get-regexp", r"^remote\..*\.gh-resolved$"]), "remote.origin.gh-resolved up/app\n");
        assert_ne!(ask(&["config", "core.sshCommand"]), "theirs\n");
        let folder = relay.folder.clone();
        drop(relay);
        assert!(!folder.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Git as a test runs it, outside any sandbox.
    fn run(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    /// A new repository with nothing committed, where git leaves line ends alone.
    fn repo() -> PathBuf {
        let dir = std::env::temp_dir().join(crate::model::new_id("git"));
        std::fs::create_dir_all(&dir).unwrap();
        for args in [&["init", "-q", "-b", "main"][..], &["config", "user.email", "t@example.com"], &["config", "user.name", "T"], &["config", "core.autocrlf", "false"]] {
            run(&dir, args);
        }
        dir
    }

    #[test]
    fn the_totals_are_the_sum_of_the_list_with_new_files() {
        let dir = repo();
        std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(dir.join("[1].txt"), "one\n").unwrap();
        std::fs::write(dir.join("1.txt"), "another\n").unwrap();
        run(&dir, &["add", "."]);
        run(&dir, &["commit", "-q", "-m", "first"]);
        assert_eq!(info(&dir), Some(GitInfo { branch: Some("main".into()), ..Default::default() }));

        std::fs::write(dir.join("a.txt"), "one\n2\n3\n").unwrap();
        std::fs::write(dir.join("[1].txt"), "uno\n").unwrap();
        std::fs::write(dir.join("new.txt"), "x\ny\nz\n").unwrap();
        let listed: Vec<_> = changes(&dir).into_iter().map(|f| (f.path, f.added, f.removed)).collect();
        assert_eq!(listed, [("[1].txt".to_owned(), 1, 1), ("a.txt".to_owned(), 2, 1), ("new.txt".to_owned(), 3, 0)]);
        let g = info(&dir).unwrap();
        assert_eq!((g.files, g.added, g.removed), (3, 6, 2), "a new file's lines count, as in the list");

        // A name is that file and no pattern: `[1].txt` is not `1.txt`.
        let diff = diff_text(&dir, &[FileChange { path: "[1].txt".into(), added: 1, removed: 1 }]);
        assert!(diff.contains("-one") && diff.contains("+uno") && !diff.contains("another"), "{diff}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_repository_without_a_commit_has_a_branch_and_changes() {
        let dir = repo();
        assert_eq!(info(&dir), Some(GitInfo { branch: Some("main".into()), ..Default::default() }));
        std::fs::write(dir.join("staged.txt"), "one\ntwo\n").unwrap();
        run(&dir, &["add", "staged.txt"]);
        std::fs::write(dir.join("new.txt"), "x\n").unwrap();
        let listed: Vec<_> = changes(&dir).into_iter().map(|f| (f.path, f.added, f.removed)).collect();
        assert_eq!(listed, [("new.txt".to_owned(), 1, 0), ("staged.txt".to_owned(), 2, 0)]);
        let g = info(&dir).unwrap();
        assert_eq!((g.branch.as_deref(), g.files, g.added, g.removed), (Some("main"), 2, 3, 0));
        assert!(diff_text(&dir, &changes(&dir)).contains("+two"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_very_large_new_file_is_not_read_for_its_lines() {
        let dir = tmp();
        let file = dir.join("new.txt");
        std::fs::write(&file, "one\ntwo").unwrap();
        assert_eq!(lines(&file), 2);
        std::fs::File::options().write(true).open(&file).unwrap().set_len(33 << 20).unwrap();
        assert_eq!(lines(&file), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn git_in_a_project_starts_here() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut folders = vec![source.join("../../polaris-app/src"), source];
        while let Some(folder) = folders.pop() {
            for path in std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()) {
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                // These two work in folders of Polaris's own, and in a clone that does not exist yet.
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                let code = text.split("#[cfg(test)]").next().unwrap_or_default();
                if !["git.rs", "update.rs", "clone.rs"].contains(&name.as_str()) {
                    assert!(!code.contains(r#"cmd("git")"#), "{name} runs git without the sandbox that an isolated project needs");
                }
            }
        }
    }

    #[test]
    fn show_refuses_anything_but_a_hash() {
        let dir = std::env::temp_dir();
        assert_eq!(show(&dir, "--output=/tmp/x"), "");
        assert_eq!(show(&dir, ""), "");
    }

    #[test]
    fn delta_only_reports_new_work() {
        let mut before = HashMap::new();
        before.insert("a.rs".to_owned(), (3, 1));
        before.insert("same.rs".to_owned(), (2, 2));
        let mut after = before.clone();
        after.insert("a.rs".to_owned(), (10, 1));
        after.insert("new.rs".to_owned(), (5, 0));
        let d = delta(&before, &after);
        let names: Vec<&str> = d.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(names, ["a.rs", "new.rs"]);
        assert_eq!(d[0].added, 7);
        assert_eq!(d[1].added, 5);
    }
}
