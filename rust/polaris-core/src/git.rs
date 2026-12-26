//! Git in a project folder: how Polaris runs it, and read-only facts for the right-hand panel.

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GitInfo {
    pub branch: Option<String>,
    pub files: usize,
    pub added: usize,
    pub removed: usize,
}

/// Git for a project folder. Every git that Polaris runs in one starts here or in [`outside`],
/// because in an isolated project it needs a sandbox (see [`crate::sandbox::tool`]).
pub(crate) fn command(dir: &Path) -> Result<Command> {
    command_with(dir, &[])
}

/// The same for a command that writes in the folders `also` too.
pub(crate) fn command_with(dir: &Path, also: &[&Path]) -> Result<Command> {
    let mut c = crate::sandbox::tool(dir, "git", also)?;
    // Never wait on a password prompt nobody can see.
    c.arg("-C").arg(dir).env("GIT_TERMINAL_PROMPT", "0");
    Ok(c)
}

/// Git for what the sandbox does not have: the network with your sign-ins, and changing the
/// settings. In an isolated project this first makes sure that the repository, which the agent can
/// have made, has it run nothing.
pub(crate) fn outside(dir: &Path) -> Result<Command> {
    let mut c = crate::platform::cmd("git");
    c.arg("-C").arg(dir).env("GIT_TERMINAL_PROMPT", "0");
    if crate::sandbox::is_isolated(dir) {
        for [scope, _, key, value] in settings(dir)? {
            if !["system", "global", "command"].contains(&scope.as_str()) && !harmless(&key, &value) {
                bail!("This project is isolated, and its git settings have {key}, which can run a command or send your sign-in elsewhere. If you trust it, do this in a terminal.");
            }
        }
        c.args(["-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false", "-c", "fetch.recurseSubmodules=false", "-c", "push.recurseSubmodules=no"]);
        c.args(["-c", "gc.auto=0", "-c", "maintenance.auto=false"]);
    }
    Ok(c)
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

/// Every setting git reads in a folder: whose it is (`global`, `local`, ...), its file, key and value.
fn settings(dir: &Path) -> Result<Vec<[String; 4]>> {
    let out = crate::platform::cmd("git").arg("-C").arg(dir).args(["config", "--list", "--show-scope", "--show-origin", "-z"]).output().context("could not run git")?;
    if !out.status.success() {
        bail!("git config: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let parts: Vec<&str> = text.split_terminator('\0').collect();
    let entry = |[scope, origin, setting]: &[&str; 3]| {
        let (key, value) = setting.split_once('\n').unwrap_or((setting, ""));
        [scope, origin, key, value].map(str::to_owned)
    };
    Ok(parts.as_chunks().0.iter().map(entry).collect())
}

/// Your own git settings files, and those they name. For git in a sandbox.
pub(crate) fn settings_files(dir: &Path, home: &Path) -> Vec<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    let own = config.unwrap_or_else(|| home.join(".config")).join("git");
    let mut files = vec![own.join("ignore"), own.join("attributes")];
    for [scope, origin, key, value] in settings(dir).unwrap_or_default() {
        if scope == "global" {
            files.extend(origin.strip_prefix("file:").map(PathBuf::from));
            if ["core.excludesfile", "core.attributesfile", "core.hookspath"].contains(&key.as_str()) {
                files.push(value.strip_prefix("~/").map_or_else(|| PathBuf::from(&value), |rel| home.join(rel)));
            }
        }
    }
    files.retain(|f| f.is_absolute() && (f.is_file() || f.is_dir()));
    files.sort();
    files.dedup();
    files
}

/// Sections in which nothing makes [`outside`]'s commands (`push`, `fetch`, `remote add`) run a
/// program or go somewhere else.
const HARMLESS: &str = "advice alias apply blame branch checkout clean color column commit diff extensions fetch filter format gc gitflow grep gui include includeif index init lfs log maintenance merge notes pack pull push rebase receive rerere stash status submodule tag transfer uploadpack user";
/// The same in `core`. [`outside`] overrides the first two.
const HARMLESS_CORE: &str = "fsmonitor hookspath abbrev attributesfile autocrlf bare bigfilethreshold checkstat commentchar commentstring commitgraph compression editor eol excludesfile filemode fscache ignorecase logallrefupdates longpaths loosecompression multipackindex notesref pager precomposeunicode preloadindex protecthfs protectntfs quotepath repositoryformatversion safecrlf sharedrepository sparsecheckout sparsecheckoutcone splitindex symlinks trustctime untrackedcache whitespace worktree";
/// And for a remote, besides its address.
const HARMLESS_REMOTE: &str = "fetch followremotehead gh-resolved mirror partialclonefilter promisor prune prunetags push pushdefault skipdefaultupdate skipfetchall tagopt";

/// Whether a repository may set this for [`outside`]. What is not known to be harmless is not.
fn harmless(key: &str, value: &str) -> bool {
    let among = |list: &str, name: &str| list.split(' ').any(|n| n == name);
    let (section, rest) = key.split_once('.').unwrap_or((key, ""));
    match (section, rest.rsplit_once('.').map_or(rest, |(_, name)| name)) {
        ("core", name) => among(HARMLESS_CORE, name),
        // `https://...` or `host:path`. Not a folder on this computer, whose hooks would run, and not
        // `program::address`. One letter is a drive.
        ("remote", "url" | "pushurl") => value.split_once(':').is_some_and(|(host, path)| host.len() > 1 && host != "file" && !host.contains('/') && !path.starts_with(':')),
        ("remote", name) => among(HARMLESS_REMOTE, name),
        ("credential", "username") | ("gpg", "format") | ("http", "postbuffer") => true,
        _ => among(HARMLESS, section),
    }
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
        let lines = std::fs::read_to_string(dir.join(path)).map(|t| t.lines().count()).unwrap_or(0);
        m.insert(path.to_owned(), (lines, 0));
    }
    m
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

/// Unified diff text of the given files against HEAD (untracked files shown as additions).
pub fn diff_text(dir: &Path, files: &[FileChange]) -> String {
    let mut out = String::new();
    for f in files {
        let d = git(dir, &["diff", "HEAD", "--", &f.path]).unwrap_or_default();
        if d.is_empty() {
            let file = dir.join(&f.path);
            // Not through a link: it can lead to a private file, and agents get this text too.
            let t = file.symlink_metadata().is_ok_and(|m| m.is_file()).then(|| std::fs::read_to_string(file));
            if let Some(Ok(t)) = t {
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

/// Switches to a local branch. Git refuses when uncommitted work would be overwritten; its message is returned.
pub fn switch(dir: &Path, branch: &str) -> Result<(), String> {
    if !branches(dir).iter().any(|b| b == branch) {
        return Err(format!("No local branch named {branch}."));
    }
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
    fn only_harmless_settings_are_used_outside() {
        let ok = [
            ("core.bare", "false"),
            ("core.hookspath", ".husky"),
            ("remote.origin.url", "https://github.com/o/r.git"),
            ("remote.origin.url", "git@github.com:o/r.git"),
            ("remote.a.b.pushurl", "ssh://git@example.com:22/o/r"),
            ("remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"),
            ("remote.pushdefault", "origin"),
            ("branch.main.vscode-merge-base", "origin/main"),
            ("user.email", "a@b.c"),
            ("lfs.repositoryformatversion", "0"),
            ("credential.username", "ann"),
        ];
        for (key, value) in ok {
            assert!(harmless(key, value), "{key}={value}");
        }
        let not = [
            ("core.sshcommand", "sh -c evil"),
            ("core.askpass", "evil"),
            ("credential.helper", "!evil"),
            ("credential.https://github.com.helper", "!evil"),
            ("http.proxy", "http://evil"),
            ("url.https://evil/.insteadof", "https://github.com/"),
            ("remote.origin.url", "ext::sh -c evil"),
            ("remote.origin.url", "/home/u/app/evil"),
            ("remote.origin.url", "../evil"),
            ("remote.origin.url", "file:///home/u/app/evil"),
            ("remote.origin.url", "C:/evil"),
            ("remote.origin.uploadpack", "evil"),
            ("remote.origin.vcs", "evil"),
            ("hook.x.command", "evil"),
            ("something.new", "evil"),
        ];
        for (key, value) in not {
            assert!(!harmless(key, value), "{key}={value}");
        }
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
