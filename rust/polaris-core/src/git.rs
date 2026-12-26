//! Git in a project folder: how Polaris runs it, and read-only facts for the right-hand panel.

use anyhow::{Context, Result, bail};
use std::collections::BTreeSet;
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

/// A repository of Polaris's own for one push or fetch of an isolated project. Those need the network
/// and your sign-ins, which git's sandbox does not have. But the agent can have made the project's
/// repository name commands for git to run, so outside git gets only the objects from there: no
/// settings, remotes, hooks or references.
pub(crate) struct Relay {
    pub(crate) folder: PathBuf,
    settings: Vec<[String; 2]>,
}

impl Relay {
    pub(crate) fn new(dir: &Path) -> Result<Relay> {
        let ask = |args: &[&str]| git(dir, args).with_context(|| format!("git {} failed in {}", args[0], dir.display()));
        let shared = repository(dir).context("This folder is not a git repository.")?.1;
        let format = ask(&["rev-parse", "--show-object-format"])?;
        let mut relay = Relay { folder: crate::store::home_dir().join("relay").join(crate::model::new_id("git")), settings: vec![] };
        crate::store::private_dir(&relay.folder)?;
        let made = own().args(["init", "--quiet", "--bare", "--template="]).arg(format!("--object-format={format}")).arg(&relay.folder).output().context("could not run git")?;
        if !made.status.success() {
            bail!("git init: {}", String::from_utf8_lossy(&made.stderr).trim());
        }
        let objects = [shared.join("objects").as_os_str().as_encoded_bytes(), b"\n"].concat();
        std::fs::write(relay.folder.join("objects/info/alternates"), objects)?;
        std::fs::write(relay.folder.join("haves"), ask(&["for-each-ref", "--format=%(objectname)", "refs/heads", "refs/remotes"])? + "\n")?;
        // Where the history of a shallow clone ends.
        let ends = shared.join("shallow");
        if ends.symlink_metadata().is_ok_and(|m| m.is_file()) {
            std::fs::copy(ends, relay.folder.join("shallow"))?;
        }
        relay.settings = your_settings(command(dir)?)?;
        Ok(relay)
    }

    /// Git in it, outside any sandbox.
    pub(crate) fn command(&self) -> Command {
        let mut c = own();
        c.arg("--git-dir").arg(&self.folder).current_dir(&self.folder).env("GIT_TERMINAL_PROMPT", "0");
        // The commits that the project has. Without this git asks for them in its repository, by the
        // settings there. It adds the path to that, which is for `:`.
        c.args(["-c", "core.alternateRefsCommand=cat haves; :", "-c", "core.hooksPath=/dev/null"]).args(NO_TIDYING);
        // By value: some of yours count only for certain folders, as the project's.
        c.env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_COUNT", self.settings.len().to_string());
        for (n, [key, value]) in self.settings.iter().enumerate() {
            c.env(format!("GIT_CONFIG_KEY_{n}"), key).env(format!("GIT_CONFIG_VALUE_{n}"), value);
        }
        c
    }

    /// The same in a sandbox, where it finds only objects that the agent can read.
    pub(crate) fn inside(&self, dir: &Path) -> Result<Command> {
        let mut c = crate::sandbox::tool(dir, "git", &[&self.folder])?;
        c.arg("--git-dir").arg(&self.folder);
        Ok(c)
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

/// Branch plus the size of the uncommitted diff. `None` when not a git repo.
pub fn info(dir: &Path) -> Option<GitInfo> {
    let branch = git(dir, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    let mut g = GitInfo { branch: Some(branch), ..Default::default() };
    // Tracked changes (staged and not), then untracked files count as added files.
    for line in git(dir, &["diff", "--numstat", "HEAD"]).unwrap_or_default().lines() {
        let mut it = line.split('\t');
        g.added += it.next().and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
        g.removed += it.next().and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
        g.files += 1;
    }
    g.files += git(dir, &["ls-files", "--others", "--exclude-standard"]).unwrap_or_default().lines().count();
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
use std::collections::HashMap;

/// Per-file uncommitted changes right now (tracked diff against HEAD, plus untracked files as all-added).
pub fn snapshot(dir: &Path) -> HashMap<String, (usize, usize)> {
    let mut m = HashMap::new();
    for line in git(dir, &["diff", "--numstat", "HEAD"]).unwrap_or_default().lines() {
        let mut it = line.splitn(3, '\t');
        let (a, r, path) = (it.next(), it.next(), it.next());
        if let Some(path) = path {
            m.insert(
                path.to_owned(),
                (a.and_then(|n| n.parse().ok()).unwrap_or(0), r.and_then(|n| n.parse().ok()).unwrap_or(0)),
            );
        }
    }
    for path in git(dir, &["ls-files", "--others", "--exclude-standard"]).unwrap_or_default().lines() {
        m.insert(path.to_owned(), (lines(&dir.join(path)), 0));
    }
    m
}

/// How many lines a new file adds. A link adds one, as in git: what it leads to can be endless.
pub(crate) fn lines(file: &Path) -> usize {
    match file.symlink_metadata() {
        Ok(m) if m.is_file() => std::fs::read_to_string(file).map_or(0, |t| t.lines().count()),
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
fn contents(dir: &Path, path: &str) -> Option<String> {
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

/// Unified diff text of the given files against HEAD (untracked files shown as additions).
pub fn diff_text(dir: &Path, files: &[FileChange]) -> String {
    let mut out = String::new();
    for f in files {
        let d = git(dir, &["diff", "HEAD", "--", &f.path]).unwrap_or_default();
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
    let out = command(dir)?.args(["diff", "--quiet", "HEAD", target, "--", ":(top)", ":(exclude)."]).output().context("could not run git")?;
    match out.status.code() {
        Some(0) => Ok(()),
        Some(1) => bail!("That also changes files outside this project's folder, which Polaris leaves alone while the project is isolated. Switch in a terminal instead."),
        _ => bail!("git diff: {}", String::from_utf8_lossy(&out.stderr).trim()),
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
