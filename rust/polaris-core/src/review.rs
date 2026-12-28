//! What changed in a project folder, file by file and line by line, for the Diff tab: since the
//! branch began, since the last commit, in one turn, or in one commit. After the Electron app's
//! `getReviewDiffPreview` (`GitVcsDriverCore.ts`) and `CheckpointDiffQuery`.

use crate::checkpoint::TempIndex;
use crate::diff::{self, FileDiff, Kind, Part};
use crate::model::FileChange;
use anyhow::{Context, Result, bail};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

/// How much text of all changes together is read. The files after that are read one at a time.
const ALL: u64 = 2 << 20;
/// How much of one file.
const ONE: u64 = 1 << 20;

/// Git's own way to write a patch, whatever the settings say.
const PLAIN: [&str; 11] = [
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "--find-renames",
    "--minimal",
    "--submodule=short",
    "--ignore-submodules=dirty",
    // Only the project's folder, and paths as seen from there.
    "--relative",
    "-z",
];

/// What to compare the folder with.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Since {
    /// The point where the branch left another one: this one (a full name such as
    /// `refs/heads/main`), or [`Branches::base`].
    Base(Option<String>),
    /// The last commit.
    Head,
    /// A checkpoint. The changes up to a later one, or up to now.
    Checkpoint { from: String, to: Option<String> },
    /// What this commit alone changed.
    Commit(String),
}

/// Reads what changed, in git's order. `only`: of a file that [`Part::None`] is here of, all there
/// is. `hide_space`: changes of nothing but blanks are none.
pub fn read(dir: &Path, since: &Since, hide_space: bool, only: Option<&FileDiff>) -> Result<Vec<FileDiff>> {
    let (from, to) = match since {
        Since::Base(base) => {
            let base = base.clone().or_else(|| branches(dir).base);
            (base.map_or_else(|| Ok("HEAD".into()), |base| fork_point(dir, &base))?, None)
        }
        Since::Head => ("HEAD".into(), None),
        Since::Checkpoint { from, to } => (from.clone(), to.clone()),
        Since::Commit(hash) if is_hash(hash) => (format!("{hash}^1"), Some(hash.clone())),
        Since::Commit(hash) => bail!("{hash} is not a commit."),
    };
    let commit = |name: &str| git(dir, &["rev-parse", "--verify", "--quiet", &format!("{name}^{{commit}}")]);
    let from = match commit(&from) {
        Some(from) => from,
        // Before the first commit, and for the first one, everything is new.
        None if from == "HEAD" || matches!(since, Since::Commit(_)) => git(dir, &["hash-object", "-t", "tree", "--stdin"]).context("This folder is not a git repository.")?,
        None => bail!("There is no {from}."),
    };
    let to = to.map(|to| commit(&to).with_context(|| format!("There is no {to}."))).transpose()?;
    let paths: Vec<String> = match only {
        Some(file) => [Some(&file.path), file.before.as_ref()].into_iter().flatten().map(|p| format!(":(literal){p}")).collect(),
        None => vec![".".into()],
    };
    // Git passes over new files that nobody has added.
    let index = if to.is_none() { with_new_files(dir, &paths)? } else { None };
    let mut c = crate::git::command(dir)?;
    // It would lock the index to note there what it finds unchanged, in the way of the agent's git.
    c.args(["--no-optional-locks", "-c", "core.quotePath=false", "diff", "--raw", "--numstat", "--patch"]).args(PLAIN);
    if hide_space {
        c.arg("--ignore-all-space");
    }
    c.arg(from).args(to).arg("--").args(&paths);
    if let Some(index) = &index {
        c.env("GIT_INDEX_FILE", &index.0);
    }
    run(c, if only.is_some() { ONE } else { ALL })
}

/// The files that differ between two commits or checkpoints, in the folder `dir`.
pub fn files(dir: &Path, from: &str, to: &str) -> Result<Vec<FileChange>> {
    let out = crate::git::command(dir)?.args(["diff", "--raw", "--numstat"]).args(PLAIN).args([from, to, "--", "."]).output().context("could not run git diff")?;
    if !out.status.success() {
        bail!("git diff: {}", why(&out.stderr));
    }
    let mut fields = out.stdout.split(|b| *b == 0).filter(|f| !f.is_empty()).map(|f| String::from_utf8_lossy(f).into_owned());
    Ok(listed(|| fields.next()).into_iter().map(|f| FileChange { path: f.path, added: f.added, removed: f.removed }).collect())
}

/// The text of a file at the end of what is compared, for the lines that did not change.
pub fn text(dir: &Path, since: &Since, path: &str) -> Option<String> {
    let at = match since {
        Since::Base(_) | Since::Head | Since::Checkpoint { to: None, .. } => return crate::git::contents(dir, path),
        Since::Checkpoint { to: Some(to), .. } => to,
        Since::Commit(hash) if is_hash(hash) => hash,
        Since::Commit(_) => return None,
    };
    let out = crate::git::command(dir).ok()?.args(["show", "--no-textconv", &format!("{at}:./{path}")]).output().ok()?;
    out.status.success().then(|| String::from_utf8(out.stdout).ok())?
}

/// Git could take anything else for an option.
fn is_hash(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_hexdigit())
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = crate::git::command(dir).ok()?.args(args).stdin(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn fork_point(dir: &Path, base: &str) -> Result<String> {
    match git(dir, &["merge-base", base, "HEAD"]).filter(|hash| !hash.is_empty()) {
        Some(hash) => Ok(hash),
        // Nothing is committed yet.
        None if git(dir, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_none() => Ok("HEAD".into()),
        None => bail!("Could not find a common commit between '{}' and HEAD.", short(base)),
    }
}

/// A copy of the index that knows of the files nobody has added yet. `None`: there are none.
fn with_new_files(dir: &Path, paths: &[String]) -> Result<Option<TempIndex>> {
    let list = |args: &[&str]| crate::git::list(dir, &[args, &paths.iter().map(String::as_str).collect::<Vec<_>>()].concat());
    let mut new = list(&["ls-files", "--others", "--exclude-standard", "-z", "--"])?;
    // Those are repositories of their own.
    new.retain(|path| !path.ends_with('/'));
    if new.is_empty() {
        return Ok(None);
    }
    // One that git was told to forget is gone, though it is still there.
    let forgotten = list(&["diff", "--cached", "--name-only", "--diff-filter=D", "--relative", "-z", "HEAD", "--"]).unwrap_or_default();
    new.retain(|path| !forgotten.contains(path));
    let index = TempIndex::new(dir)?;
    let mut c = crate::git::command(dir)?;
    c.args(["-c", "core.splitIndex=false", "--literal-pathspecs", "add", "--intent-to-add", "--pathspec-from-file=-", "--pathspec-file-nul"]).env("GIT_INDEX_FILE", &index.0);
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().context("could not run git add")?;
    // Git stops reading when it fails. What it says then tells more than the broken pipe.
    let sent = child.stdin.take().unwrap().write_all(new.join("\0").as_bytes());
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!("git add: {}", why(&out.stderr));
    }
    sent?;
    Ok(Some(index))
}

fn why(errors: &[u8]) -> String {
    let text = String::from_utf8_lossy(errors);
    let line = text.lines().find(|l| !l.trim().is_empty() && !l.starts_with("warning:")).unwrap_or("it failed").trim();
    line.strip_prefix("fatal: ").unwrap_or(line).to_owned()
}

/// Runs `git diff --raw --numstat --patch -z` and reads what it says, up to `most` bytes of patch.
fn run(mut c: Command, most: u64) -> Result<Vec<FileDiff>> {
    let mut child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().context("could not run git diff")?;
    let mut errors = child.stderr.take().unwrap();
    let errors = std::thread::spawn(move || {
        let mut text = vec![];
        let _ = errors.read_to_end(&mut text);
        text
    });
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut files = listed(|| {
        let mut field = vec![];
        out.read_until(0, &mut field).ok()?;
        // An empty one is where the patch begins.
        field.pop().filter(|_| !field.is_empty()).map(|_| String::from_utf8_lossy(&field).into_owned())
    });
    let mut patch = vec![];
    out.by_ref().take(most + 1).read_to_end(&mut patch)?;
    let whole = patch.len() as u64 <= most;
    if !whole {
        // It would wait for somebody to read the rest.
        let _ = child.kill();
    }
    let status = child.wait()?;
    let errors = errors.join().unwrap_or_default();
    if whole && !status.success() {
        bail!("git diff: {}", why(&errors));
    }
    patch.truncate(most as usize);
    let mut read = diff::parse(&String::from_utf8_lossy(&patch));
    let cut = if whole { None } else { read.pop().map(|last| (read.len(), last)) };
    let mut lines: HashMap<String, Vec<FileDiff>> = HashMap::new();
    for file in read {
        lines.entry(file.path.clone()).or_default().push(file);
    }
    let alone = files.len() == 1;
    files.retain_mut(|file| {
        let Some(parts) = lines.remove(&file.path) else {
            file.part = if whole { Part::All } else { Part::None };
            // What is left of a file when blanks do not count.
            return file.part == Part::None || file.binary || file.kind != Kind::Changed || file.added + file.removed > 0 || file.mode;
        };
        // A file that became a link is one gone and one new.
        file.hunks = parts.into_iter().flat_map(|part| part.hunks).collect();
        true
    });
    if let (true, Some((_, last))) = (alone, cut) {
        files.iter_mut().for_each(|file| (file.hunks, file.part) = (last.hunks.clone(), Part::Some));
    }
    Ok(files)
}

/// The files that `--raw --numstat -z` lists: `next` gives one field after the other.
fn listed(mut next: impl FnMut() -> Option<String>) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = vec![];
    let mut places: HashMap<String, usize> = HashMap::new();
    while let Some(field) = next() {
        if let Some(raw) = field.strip_prefix(':') {
            // Both modes, both hashes, and what happened, with how alike the two are.
            let parts: Vec<&str> = raw.split(' ').collect();
            let &[old, new, _, _, state] = parts.as_slice() else { break };
            let Some(first) = next() else { break };
            let (kind, before) = match state.as_bytes().first() {
                Some(b'A') => (Kind::New, None),
                Some(b'D') => (Kind::Deleted, None),
                Some(b'R') => (Kind::Renamed, Some(first.clone())),
                _ => (Kind::Changed, None),
            };
            let path = if matches!(state.as_bytes().first(), Some(b'R' | b'C')) { next() } else { Some(first) };
            let Some(path) = path else { break };
            let file = FileDiff { before, kind, mode: old != new, ..FileDiff::new(path.clone()) };
            match places.get(&path) {
                Some(&at) => files[at] = file,
                None => {
                    places.insert(path, files.len());
                    files.push(file);
                }
            }
            continue;
        }
        let mut parts = field.splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) = (parts.next(), parts.next(), parts.next()) else { break };
        // A renamed one says both names after that.
        let path = if path.is_empty() { next().and_then(|_| next()) } else { Some(path.to_owned()) };
        let Some(file) = path.and_then(|path| places.get(&path)).map(|&at| &mut files[at]) else { continue };
        file.binary = added == "-";
        (file.added, file.removed) = (added.parse().unwrap_or(0), removed.parse().unwrap_or(0));
    }
    files
}

/// The branches there are to compare with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Branches {
    /// The one checked out.
    pub head: Option<String>,
    /// Full names, such as `refs/heads/main` and `refs/remotes/origin/main`. The latest first.
    pub all: Vec<String>,
    /// The one that the one checked out is based on, as far as can be told.
    pub base: Option<String>,
}

/// `refs/remotes/origin/main` as people write it.
pub fn short(name: &str) -> &str {
    ["refs/heads/", "refs/remotes/", "refs/"].iter().find_map(|p| name.strip_prefix(p)).unwrap_or(name)
}

pub fn branches(dir: &Path) -> Branches {
    let head = git(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"]);
    let refs = git(dir, &["for-each-ref", "--sort=-committerdate", "--format=%(refname) %(symref)", "refs/heads", "refs/remotes"]).unwrap_or_default();
    let remotes = git(dir, &["remote"]).unwrap_or_default();
    let configured = head.as_ref().and_then(|head| git(dir, &["config", "--get", &format!("branch.{head}.gh-merge-base")]));
    parse_branches(head, &refs, &remotes, configured)
}

/// The base: what `gh` was told, else the remote's default branch, `main` or `master`; as the remote
/// has it, else as it is here (`resolveBaseBranchForNoUpstream`).
fn parse_branches(head: Option<String>, refs: &str, remotes: &str, configured: Option<String>) -> Branches {
    let (mut all, mut default) = (vec![], None);
    let remote = remotes.lines().find(|r| *r == "origin").or_else(|| remotes.lines().next());
    let prefix = remote.map(|r| format!("refs/remotes/{r}/"));
    for line in refs.lines() {
        match line.split_once(' ') {
            // `origin/HEAD` stands for the remote's default branch.
            Some((name, to)) if !to.is_empty() => {
                if prefix.as_ref().is_some_and(|p| name.strip_prefix(p.as_str()) == Some("HEAD")) {
                    default = to.strip_prefix(prefix.as_deref().unwrap_or_default()).map(str::to_owned);
                }
            }
            other => all.push(other.map_or(line, |(name, _)| name).to_owned()),
        }
    }
    let there = |name: String| all.contains(&name).then_some(name);
    let base = head.as_ref().and_then(|head| {
        [configured, default, Some("main".into()), Some("master".into())].into_iter().flatten().filter(|c| !c.is_empty()).find_map(|candidate| {
            let own = remote.map(|r| format!("{r}/"));
            let name = ["origin/", own.as_deref().unwrap_or("origin/")].iter().find_map(|p| candidate.strip_prefix(p)).unwrap_or(&candidate);
            let theirs = prefix.as_ref().and_then(|p| there(format!("{p}{name}")));
            theirs.or_else(|| there(format!("refs/heads/{name}")).filter(|_| name != head))
        })
    });
    Branches { head, all, base }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::Side;
    use std::fs;
    use std::path::PathBuf;

    struct Repo(PathBuf);

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    impl Repo {
        fn new() -> Repo {
            let repo = Repo(std::env::temp_dir().join(crate::model::new_id("review")));
            fs::create_dir_all(&repo.0).unwrap();
            for args in [&["init", "-q", "-b", "main"][..], &["config", "user.email", "t@example.com"], &["config", "user.name", "T"], &["config", "core.autocrlf", "false"]] {
                repo.git(args);
            }
            repo
        }

        fn git(&self, args: &[&str]) -> String {
            let out = crate::git::command(&self.0).unwrap().args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        }

        fn write(&self, name: &str, text: impl AsRef<[u8]>) {
            let file = self.0.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }

        fn commit(&self, message: &str) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
        }

        fn read(&self, since: Since) -> Vec<FileDiff> {
            read(&self.0, &since, false, None).unwrap()
        }
    }

    fn about(files: &[FileDiff]) -> Vec<(&str, Kind, usize, usize)> {
        files.iter().map(|f| (f.path.as_str(), f.kind, f.added, f.removed)).collect()
    }

    fn added(file: &FileDiff) -> Vec<&str> {
        file.hunks.iter().flat_map(|h| &h.lines).filter(|l| l.side == Side::New).map(|l| &*l.text).collect()
    }

    #[test]
    fn all_that_is_not_committed_is_listed_and_the_index_stays_as_it_is() {
        let repo = Repo::new();
        repo.write("a.txt", "one\ntwo\n");
        repo.write("gone.txt", "bye\n");
        repo.write("sub/old name.txt", "1\n2\n3\n4\n5\n6\n7\n8\n");
        repo.write("logo.bin", b"\0\x01");
        repo.write("kept.env", "x\n");
        repo.write(".gitignore", "ignored\n");
        repo.commit("first");
        repo.write("a.txt", "one\n2\n");
        fs::remove_file(repo.0.join("gone.txt")).unwrap();
        fs::rename(repo.0.join("sub/old name.txt"), repo.0.join("sub/new name.txt")).unwrap();
        repo.write("logo.bin", b"\0\x02");
        repo.write("[new] \u{fc}.txt", "fresh\n");
        repo.write("ignored", "no\n");
        repo.git(&["rm", "-q", "--cached", "kept.env"]);
        let before = (repo.git(&["status", "--porcelain"]), repo.git(&["ls-files", "--stage"]));
        let files = repo.read(Since::Head);
        assert_eq!(about(&files), [
            ("[new] \u{fc}.txt", Kind::New, 1, 0),
            ("a.txt", Kind::Changed, 1, 1),
            ("gone.txt", Kind::Deleted, 0, 1),
            ("kept.env", Kind::Deleted, 0, 1),
            ("logo.bin", Kind::Changed, 0, 0),
            ("sub/new name.txt", Kind::Renamed, 0, 0),
        ]);
        assert_eq!(added(&files[0]), ["fresh"]);
        assert_eq!(added(&files[1]), ["2"]);
        assert!(files[4].binary && files.iter().all(|f| f.part == Part::All));
        assert_eq!(files[5].before.as_deref(), Some("sub/old name.txt"));
        assert_eq!((repo.git(&["status", "--porcelain"]), repo.git(&["ls-files", "--stage"])), before);

        // From a folder in it: what is in there, by its path from there.
        let inside = read(&repo.0.join("sub"), &Since::Head, false, None).unwrap();
        assert_eq!(about(&inside), [("new name.txt", Kind::Renamed, 0, 0)]);
        assert_eq!(text(&repo.0, &Since::Head, "a.txt").as_deref(), Some("one\n2\n"));
    }

    #[test]
    fn changes_go_back_to_where_the_branch_began() {
        let repo = Repo::new();
        assert_eq!(repo.read(Since::Base(None)), [], "an empty repository");
        repo.write("a.txt", "one\n");
        assert_eq!(about(&repo.read(Since::Base(None))), [("a.txt", Kind::New, 1, 0)], "before the first commit");
        repo.commit("first");
        repo.git(&["switch", "-q", "-c", "work"]);
        repo.write("mine.txt", "1\n");
        repo.commit("mine");
        repo.git(&["switch", "-q", "main"]);
        repo.write("theirs.txt", "2\n");
        repo.commit("theirs");
        repo.git(&["switch", "-q", "work"]);
        repo.write("a.txt", "one\nmore\n");
        assert_eq!(branches(&repo.0).base.as_deref(), Some("refs/heads/main"));
        let mine = [("a.txt", Kind::Changed, 1, 0), ("mine.txt", Kind::New, 1, 0)];
        assert_eq!(about(&repo.read(Since::Base(None))), mine);
        assert_eq!(about(&repo.read(Since::Base(Some("refs/heads/main".into())))), mine);
        assert_eq!(about(&repo.read(Since::Head)), mine[..1]);
        repo.commit("more");
        // Two that have nothing in common.
        repo.git(&["switch", "-q", "--orphan", "alone"]);
        repo.write("x", "x\n");
        repo.commit("x");
        let e = read(&repo.0, &Since::Base(Some("refs/heads/main".into())), false, None).unwrap_err();
        assert_eq!(e.to_string(), "Could not find a common commit between 'main' and HEAD.");
    }

    #[test]
    fn a_turn_and_a_commit_show_only_what_they_did() {
        let repo = Repo::new();
        repo.write("a.txt", "one\n");
        repo.commit("first");
        let first = repo.git(&["rev-parse", "HEAD"]);
        repo.write("before.txt", "from another turn\n");
        crate::checkpoint::capture(&repo.0, "refs/polaris/checkpoints/t/turn/1").unwrap();
        repo.write("a.txt", "one\ntwo\n");
        repo.write("new.txt", "n\n");
        crate::checkpoint::capture(&repo.0, "refs/polaris/checkpoints/t/end/1").unwrap();
        repo.write("a.txt", "one\ntwo\nthree\n");
        repo.write("after.txt", "from the next turn\n");
        let (from, to) = ("refs/polaris/checkpoints/t/turn/1".to_owned(), "refs/polaris/checkpoints/t/end/1".to_owned());
        let changed = files(&repo.0, &from, &to).unwrap();
        assert_eq!(changed.iter().map(|f| (f.path.as_str(), f.added, f.removed)).collect::<Vec<_>>(), [("a.txt", 1, 0), ("new.txt", 1, 0)]);
        assert!(files(&repo.0, &from, "refs/polaris/checkpoints/t/turn/9").is_err());
        let turn = Since::Checkpoint { from: from.clone(), to: Some(to) };
        assert_eq!(about(&repo.read(turn.clone())), [("a.txt", Kind::Changed, 1, 0), ("new.txt", Kind::New, 1, 0)]);
        assert_eq!(text(&repo.0, &turn, "a.txt").as_deref(), Some("one\ntwo\n"));
        // It still goes on. Files that git does not know yet were there before it, too.
        let now = repo.read(Since::Checkpoint { from, to: None });
        assert_eq!(about(&now), [("a.txt", Kind::Changed, 2, 0), ("after.txt", Kind::New, 1, 0), ("new.txt", Kind::New, 1, 0)]);
        let gone = Since::Checkpoint { from: "refs/polaris/checkpoints/t/turn/9".into(), to: None };
        assert!(read(&repo.0, &gone, false, None).is_err());

        repo.commit("second");
        let second = repo.git(&["rev-parse", "--short", "HEAD"]);
        assert_eq!(about(&repo.read(Since::Commit(first.clone()))), [("a.txt", Kind::New, 1, 0)], "the first one");
        assert_eq!(repo.read(Since::Commit(second)).len(), 4);
        assert_eq!(text(&repo.0, &Since::Commit(first), "a.txt").as_deref(), Some("one\n"));
        for no_hash in ["", "--output=x", "HEAD"].map(|name| Since::Commit(name.into())) {
            assert!(read(&repo.0, &no_hash, false, None).is_err() && text(&repo.0, &no_hash, "a.txt").is_none(), "{no_hash:?}");
        }
    }

    #[test]
    fn blanks_can_be_passed_over() {
        let repo = Repo::new();
        repo.write("blanks.txt", "a b\nc\n");
        repo.write("both.txt", "a b\nc\n");
        repo.commit("first");
        repo.write("blanks.txt", "a  b\n c\n");
        repo.write("both.txt", "a  b\nd\n");
        repo.write("empty", "");
        assert_eq!(about(&repo.read(Since::Head)), [("blanks.txt", Kind::Changed, 2, 2), ("both.txt", Kind::Changed, 2, 2), ("empty", Kind::New, 0, 0)]);
        assert_eq!(about(&read(&repo.0, &Since::Head, true, None).unwrap()), [("both.txt", Kind::Changed, 1, 1), ("empty", Kind::New, 0, 0)]);
    }

    #[test]
    fn what_is_too_long_together_is_read_one_file_at_a_time() {
        let repo = Repo::new();
        repo.write("x", "x\n");
        repo.commit("first");
        let line = "0123456789 0123456789 0123456789\n";
        repo.write("a.txt", "small\n");
        repo.write("b.txt", line.repeat(ONE as usize / line.len()));
        repo.write("c.txt", line.repeat(ALL as usize / line.len()));
        repo.write("d.txt", "late\n");
        let files = repo.read(Since::Head);
        let parts: Vec<_> = files.iter().map(|f| (f.path.as_str(), f.part, f.hunks.is_empty())).collect();
        assert_eq!(parts, [("a.txt", Part::All, false), ("b.txt", Part::All, false), ("c.txt", Part::None, true), ("d.txt", Part::None, true)]);
        let one = |file: &FileDiff| read(&repo.0, &Since::Head, false, Some(file)).unwrap().remove(0);
        assert_eq!((one(&files[3]).part, added(&one(&files[3]))), (Part::All, vec!["late"]));
        let long = one(&files[2]);
        assert_eq!((long.part, long.added), (Part::Some, files[2].added), "the counts are of all of it");
        assert!((1..long.added).contains(&added(&long).len()));
    }

    #[test]
    fn a_base_is_found_as_the_remote_has_it() {
        let base = |head: &str, refs: &str, configured: Option<&str>| parse_branches(Some(head.into()), refs, "up\norigin", configured.map(str::to_owned)).base;
        let refs = "refs/heads/work \nrefs/heads/main \nrefs/remotes/origin/HEAD refs/remotes/origin/dev\nrefs/remotes/origin/dev \nrefs/remotes/origin/main \nrefs/remotes/up/main ";
        assert_eq!(base("work", refs, None).as_deref(), Some("refs/remotes/origin/dev"));
        assert_eq!(base("dev", refs, None).as_deref(), Some("refs/remotes/origin/dev"), "with its own copy there");
        assert_eq!(base("work", refs, Some("origin/main")).as_deref(), Some("refs/remotes/origin/main"));
        assert_eq!(base("work", "refs/heads/work \nrefs/heads/master ", None).as_deref(), Some("refs/heads/master"));
        assert_eq!(base("main", "refs/heads/main ", None), None);
        let all = parse_branches(None, refs, "origin", None);
        assert_eq!((all.all.len(), all.base), (5, None), "without the one that stands for another");
        assert_eq!(["refs/heads/a/b", "refs/remotes/origin/main", "v1"].map(short), ["a/b", "origin/main", "v1"]);
    }

    #[test]
    fn a_conflict_shows_what_is_in_the_file() {
        let repo = Repo::new();
        repo.write("a.txt", "one\n");
        repo.commit("first");
        repo.git(&["switch", "-q", "-c", "side"]);
        repo.write("a.txt", "side\n");
        repo.commit("side");
        repo.git(&["switch", "-q", "main"]);
        repo.write("a.txt", "main\n");
        repo.commit("main");
        let merged = crate::git::command(&repo.0).unwrap().args(["merge", "-q", "side"]).output().unwrap();
        assert!(!merged.status.success());
        let files = repo.read(Since::Head);
        assert_eq!(about(&files), [("a.txt", Kind::Changed, 4, 0)]);
        assert!(added(&files[0]).contains(&"side"));
    }
}
