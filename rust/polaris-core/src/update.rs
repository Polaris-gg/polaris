//! Updating Polaris itself from its GitHub repository. A copy that came from the releases takes
//! the next one from there ([`ready`]). And anyone with Rust can have it built here: a private
//! clone in the data folder (`<home>/source`) is brought to the latest `main`, built with the
//! user's own `cargo`, and the new `polaris` replaces the running one. Open pull requests can be
//! brought along: they are merged on top of `main` in that clone. Of this nothing runs until the
//! user asks; only git talks to the network, and `curl`, which asks GitHub for the list of open
//! pull requests.

pub mod ready;

use anyhow::{Context, Result, bail};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

/// Polaris moved here from `staraepp/polaris` on 28 December 2026. GitHub forwards nothing from
/// that address: a repository with a note stands there now.
pub const REPO: &str = "https://github.com/polaris-gg/polaris.git";
const BRANCH: &str = "main";
/// A first release build takes a few minutes; a slow machine gets more.
const BUILD_LIMIT: Duration = Duration::from_secs(40 * 60);

const PULLS_URL: &str = "https://api.github.com/repos/polaris-gg/polaris/pulls?state=open&base=main&per_page=100";

/// What this program was built from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Build {
    pub commit: Option<String>,
    /// The commit of `main` it goes back to: GitHub may never have seen `commit` itself.
    pub base: Option<String>,
    /// The pull requests an update brought into it, and their commits then.
    pub pulls: Vec<(u64, String)>,
}

/// Written into the program as it was built (`build.rs` and [`install`]), so it is right
/// however the program got here.
pub fn this_build() -> Build {
    Build {
        commit: option_env!("POLARIS_COMMIT").map(str::to_owned),
        base: option_env!("POLARIS_BASE").map(str::to_owned),
        pulls: read_pulls(option_env!("POLARIS_PULLS").unwrap_or_default()),
    }
}

/// `44@<commit> 51@<commit>`
fn read_pulls(s: &str) -> Vec<(u64, String)> {
    s.split_whitespace().filter_map(|p| p.split_once('@')).filter_map(|(n, c)| Some((n.parse().ok()?, c.to_owned()))).collect()
}

pub fn source_dir() -> PathBuf {
    crate::store::home_dir().join("source")
}

/// An open pull request.
#[derive(Clone, Debug, PartialEq)]
pub struct Pull {
    pub number: u64,
    pub title: String,
    pub author: String,
    pub draft: bool,
    /// Its newest commit when it was looked up: this one is built, or none.
    pub head: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    /// The newest commit on `main`.
    pub latest: String,
    /// Subjects of the commits this build does not have, newest first (empty when up to date).
    pub newer: Vec<String>,
    /// This build's commit is unknown, so it cannot say how far behind it is.
    pub unknown_base: bool,
    /// The open pull requests, or why they could not be listed.
    pub pulls: Result<Vec<Pull>, String>,
    /// The pull requests in this build, and their commits then.
    pub included: Vec<(u64, String)>,
    /// Those of them that were closed and are not in `main`: an update leaves them out.
    pub gone: Vec<u64>,
}

impl Check {
    pub fn open(&self) -> &[Pull] {
        self.pulls.as_deref().unwrap_or_default()
    }

    /// An update with these pull requests would build what runs already.
    pub fn current_with(&self, picked: &BTreeSet<u64>) -> bool {
        // Not listed, they cannot be compared.
        let open = self.open();
        let had: BTreeSet<(u64, &str)> = self.included.iter().filter(|(n, _)| open.iter().any(|p| p.number == *n)).map(|(n, c)| (*n, c.as_str())).collect();
        let wanted: BTreeSet<(u64, &str)> = open.iter().filter(|p| picked.contains(&p.number)).map(|p| (p.number, p.head.as_str())).collect();
        !self.unknown_base && self.newer.is_empty() && self.gone.is_empty() && had == wanted
    }
}

/// How pull requests go together.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fits {
    /// `main` with the picked ones merged in, those left out that do not fit.
    pub head: String,
    /// The ones that do not fit, with the picked one in their way (`None`: `main` itself).
    pub blocked: BTreeMap<u64, Option<u64>>,
}

async fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = crate::platform::acmd("git").arg("-C").arg(dir).args(args).output().await.context("git is not installed")?;
    if !out.status.success() {
        bail!("git {}: {}", args.first().unwrap_or(&""), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Clones the repository once (without file history, to keep it small), then fetches `main`.
async fn fetch() -> Result<PathBuf> {
    let dir = source_dir();
    if !dir.join(".git").is_dir() {
        std::fs::create_dir_all(&dir).context("could not create the source folder")?;
        let out = crate::platform::acmd("git")
            .args(["clone", "--filter=blob:none", "--branch", BRANCH, REPO])
            .arg(&dir)
            .output()
            .await
            .context("git is not installed")?;
        if !out.status.success() {
            bail!("Could not download Polaris: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
    } else {
        refresh(&dir, REPO).await?;
    }
    Ok(dir)
}

/// Fetches the newest `main` of `repo` into a clone. One made while Polaris was at another
/// address still asks there, so it is pointed at this one first.
async fn refresh(dir: &Path, repo: &str) -> Result<()> {
    git(dir, &["remote", "set-url", "origin", repo]).await?;
    git(dir, &["fetch", "origin", BRANCH]).await.map(drop)
}

fn pull_ref(number: u64) -> String {
    format!("refs/polaris/pull/{number}")
}

async fn fetch_pulls(dir: &Path, pulls: &[Pull]) -> Result<()> {
    if pulls.is_empty() {
        return Ok(());
    }
    let specs: Vec<String> = pulls.iter().map(|p| format!("+refs/pull/{0}/head:{1}", p.number, pull_ref(p.number))).collect();
    let args: Vec<&str> = ["fetch", "origin"].into_iter().chain(specs.iter().map(String::as_str)).collect();
    git(dir, &args).await.map(drop)
}

/// GitHub's list of open pull requests.
async fn list_pulls() -> Result<Vec<Pull>> {
    parse_pulls(&answer(PULLS_URL, "=https").await?)
}

/// What GitHub says there. The repository is public: nobody has to be signed in.
async fn answer(url: &str, over: &str) -> Result<String> {
    let out = crate::platform::acmd("curl")
        // `-q` first: ignore ~/.curlrc.
        .args(["-q", "-sS", "-m", "15", "--proto", over, "-H", "Accept: application/vnd.github+json", "-w", "\n%{http_code}", url])
        .output()
        .await
        .context("curl is not installed")?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let body = String::from_utf8_lossy(&out.stdout);
    let (json, code) = body.rsplit_once('\n').unwrap_or((&body, ""));
    match code.trim() {
        "200" => Ok(json.to_owned()),
        "403" | "429" => bail!("GitHub answers no more questions for now. Try again in an hour."),
        code => bail!("GitHub answered {code}"),
    }
}

fn parse_pulls(json: &str) -> Result<Vec<Pull>> {
    let all: Vec<serde_json::Value> = serde_json::from_str(json).context("GitHub's answer does not read")?;
    let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_owned();
    let pull = |v: &serde_json::Value| Pull {
        number: v["number"].as_u64().unwrap_or_default(),
        title: text(&v["title"]),
        author: text(&v["user"]["login"]),
        draft: v["draft"].as_bool().unwrap_or_default(),
        head: text(&v["head"]["sha"]),
    };
    let mut pulls: Vec<Pull> = all.iter().map(pull).filter(|p| p.number > 0 && p.head.len() >= 40 && p.head.chars().all(|c| c.is_ascii_hexdigit())).collect();
    pulls.sort_by_key(|p| p.number);
    Ok(pulls)
}

/// Looks for a newer Polaris on GitHub, and for what is on its way.
pub async fn check() -> Result<Check> {
    let (dir, pulls) = tokio::join!(fetch(), list_pulls());
    let dir = dir?;
    let pulls = match pulls {
        Ok(pulls) => fetch_pulls(&dir, &pulls).await.map(|()| pulls),
        Err(e) => Err(e),
    };
    compare(&dir, &this_build(), pulls.map_err(|e| format!("{e:#}"))).await
}

async fn knows(dir: &Path, commit: &str) -> bool {
    git(dir, &["cat-file", "-e", &format!("{commit}^{{commit}}")]).await.is_ok()
}

async fn contains(dir: &Path, commit: &str, part: &str) -> bool {
    git(dir, &["merge-base", "--is-ancestor", part, commit]).await.is_ok()
}

async fn compare(dir: &Path, build: &Build, pulls: Result<Vec<Pull>, String>) -> Result<Check> {
    let remote = format!("origin/{BRANCH}");
    let latest = git(dir, &["rev-parse", &remote]).await?;
    let mut base = None;
    for commit in [&build.commit, &build.base].into_iter().flatten() {
        if knows(dir, commit).await {
            base = Some(commit);
            break;
        }
    }
    let newer = match base {
        // Only the changes themselves: a merge says again what its commits said. A commit that
        // this build has under another name (picked over from a branch) is not new either.
        Some(b) => git(dir, &["log", "--no-merges", "--cherry-pick", "--right-only", "--format=%s", &format!("{b}...{remote}")]).await?.lines().map(str::to_owned).collect(),
        None => vec![],
    };
    let mut gone = vec![];
    if let Ok(open) = &pulls {
        for (number, commit) in &build.pulls {
            if !open.iter().any(|p| p.number == *number) && !contains(dir, &latest, commit).await {
                gone.push(*number);
            }
        }
    }
    Ok(Check { latest, newer, unknown_base: base.is_none(), pulls, included: build.pulls.clone(), gone })
}

/// Merges `head` onto `onto` without touching any file: the new commit, or `None` when they
/// change the same lines.
async fn merge(dir: &Path, onto: &str, head: &str, number: u64) -> Result<Option<String>> {
    if contains(dir, onto, head).await {
        return Ok(Some(onto.to_owned()));
    }
    let out = crate::platform::acmd("git").arg("-C").arg(dir).args(["merge-tree", "--write-tree", "--no-messages", onto, head]).output().await.context("git is not installed")?;
    match out.status.code() {
        Some(0) => {}
        Some(1) => return Ok(None),
        _ => bail!("Pull requests need git 2.38 or later: {}", String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or_default()),
    }
    let tree = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let who = ["-c", "user.name=Polaris", "-c", "user.email=polaris@localhost", "-c", "commit.gpgsign=false"];
    let what = format!("Merge pull request #{number} into this build");
    let args: Vec<&str> = who.into_iter().chain(["commit-tree", &tree, "-p", onto, "-p", head, "-m", &what]).collect();
    git(dir, &args).await.map(Some)
}

/// Which of `pulls` can be brought in when `picked` are.
pub async fn fits(latest: String, pulls: Vec<Pull>, picked: BTreeSet<u64>) -> Result<Fits> {
    fits_in(&source_dir(), &latest, &pulls, &picked).await
}

async fn fits_in(dir: &Path, latest: &str, pulls: &[Pull], picked: &BTreeSet<u64>) -> Result<Fits> {
    let mut fits = Fits { head: latest.to_owned(), blocked: BTreeMap::new() };
    // Each with `main` alone, to tell what is in the way.
    let mut alone: BTreeMap<u64, String> = BTreeMap::new();
    for p in pulls {
        match merge(dir, latest, &p.head, p.number).await? {
            Some(commit) => drop(alone.insert(p.number, commit)),
            None => drop(fits.blocked.insert(p.number, None)),
        }
    }
    let mut merged: Vec<u64> = vec![];
    let (first, then): (Vec<&Pull>, Vec<&Pull>) = pulls.iter().filter(|p| alone.contains_key(&p.number)).partition(|p| picked.contains(&p.number));
    for p in first.into_iter().chain(then) {
        match merge(dir, &fits.head, &p.head, p.number).await? {
            Some(commit) if picked.contains(&p.number) => {
                fits.head = commit;
                merged.push(p.number);
            }
            Some(_) => {}
            None => {
                let mut with = merged.last().copied();
                for other in &merged {
                    if merge(dir, &alone[other], &p.head, p.number).await?.is_none() {
                        with = Some(*other);
                        break;
                    }
                }
                fits.blocked.insert(p.number, with);
            }
        }
    }
    Ok(fits)
}

/// Where `cargo` is: on `PATH`, else rustup's usual folder.
fn cargo() -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    crate::sandbox::find_in_path("cargo", &path).or_else(|| {
        let p = crate::platform::home().join(".cargo").join("bin").join(if cfg!(windows) { "cargo.exe" } else { "cargo" });
        p.is_file().then_some(p)
    })
}

/// The running program's file. Linux marks a replaced binary "(deleted)".
pub fn running_exe() -> Result<PathBuf> {
    let exe = std::env::current_exe().context("cannot tell where Polaris runs from")?;
    let s = exe.to_string_lossy();
    Ok(PathBuf::from(s.strip_suffix(" (deleted)").unwrap_or(&s).to_owned()))
}

/// Why a build made here cannot take this copy's place, if it cannot.
pub fn blocker() -> Option<&'static str> {
    match ready::Form::of_this().ok()? {
        ready::Form::Program(_) => None,
        ready::Form::AppImage(_) => Some("This is the AppImage, which a build of your own cannot replace."),
        ready::Form::App(_) => Some("This is the macOS app, which a build of your own cannot replace."),
    }
}

/// Brings the clone to the latest `main` with these pull requests merged in, builds it and
/// puts the new program in place of the running one. Returns the path to start again.
pub async fn install(pulls: Vec<Pull>, lines: UnboundedSender<String>) -> Result<PathBuf> {
    if let Some(why) = blocker() {
        bail!("{why}");
    }
    let cargo = cargo().context("Rust's cargo was not found. Install Rust from rustup.rs, then try again.")?;
    let _ = lines.send("Downloading the latest Polaris…".into());
    let dir = fetch().await?;
    let latest = git(&dir, &["rev-parse", &format!("origin/{BRANCH}")]).await?;
    let commit = with_pulls(&dir, &latest, &pulls).await?;
    // The clone is Polaris's own: make it exactly that. The name keeps git from clearing away
    // a commit that is on no branch, which the next check compares with.
    git(&dir, &["reset", "--hard", &commit]).await?;
    git(&dir, &["update-ref", "refs/polaris/build", &commit]).await?;
    let along = if pulls.is_empty() { String::new() } else { format!(" with {}", numbers(pulls.iter().map(|p| p.number))) };
    let _ = lines.send(format!("Building {}{along} (this takes a few minutes)…", &commit[..commit.len().min(10)]));
    let mut c = crate::platform::acmd(&cargo);
    c.args(["build", "--release", "--locked", "-p", "polaris-app"]).current_dir(dir.join("rust")).env("POLARIS_COMMIT", &commit).env("POLARIS_BASE", &latest);
    c.env("POLARIS_PULLS", pulls.iter().map(|p| format!("{}@{}", p.number, p.head)).collect::<Vec<_>>().join(" "));
    if let Some(bin) = cargo.parent() {
        let path = crate::sandbox::safe_path().map(Into::into).or_else(|| std::env::var_os("PATH")).unwrap_or_default();
        c.env("PATH", std::env::join_paths(std::iter::once(bin.to_path_buf()).chain(std::env::split_paths(&path))).unwrap_or(path));
    }
    crate::setup::stream_for(c, &lines, BUILD_LIMIT).await?;
    let built = dir.join("rust").join("target").join("release").join(if cfg!(windows) { "polaris.exe" } else { "polaris" });
    if !built.is_file() {
        bail!("The build finished but made no program at {}.", built.display());
    }
    let exe = running_exe()?;
    replace(&built, &exe)?;
    let _ = lines.send(format!("Installed to {}.", exe.display()));
    Ok(exe)
}

/// `#44, #51`
pub fn numbers(pulls: impl IntoIterator<Item = u64>) -> String {
    pulls.into_iter().map(|n| format!("#{n}")).collect::<Vec<_>>().join(", ")
}

/// The commit to build: `latest` with these pull requests, exactly as they were looked up.
async fn with_pulls(dir: &Path, latest: &str, pulls: &[Pull]) -> Result<String> {
    fetch_pulls(dir, pulls).await?;
    for p in pulls {
        if git(dir, &["rev-parse", &pull_ref(p.number)]).await? != p.head {
            bail!("#{} changed since you looked. Check for updates again.", p.number);
        }
    }
    let fits = fits_in(dir, latest, pulls, &pulls.iter().map(|p| p.number).collect()).await?;
    if !fits.blocked.is_empty() {
        bail!("{} no longer fits. Check for updates again.", numbers(fits.blocked.into_keys()));
    }
    Ok(fits.head)
}

/// Copies `new` next to `exe`, then moves it over `exe`. A running program
/// keeps its old file open, so this works while Polaris runs; Windows needs
/// the old one moved aside first.
fn replace(new: &Path, exe: &Path) -> Result<()> {
    let staged = exe.with_extension("update");
    std::fs::copy(new, &staged).with_context(|| format!("could not write next to {}", exe.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
    }
    let old = exe.with_extension("old");
    if cfg!(windows) {
        let _ = std::fs::remove_file(&old);
        std::fs::rename(exe, &old).context("could not move the running program aside")?;
    }
    let placed = std::fs::rename(&staged, exe);
    if placed.is_err() && cfg!(windows) {
        let _ = std::fs::rename(&old, exe);
    }
    placed.with_context(|| format!("could not replace {}", exe.display()))
}

/// Starts the new program with the same arguments, in the same folder (`polaris .` means that one).
/// `env` is what is to be otherwise in its environment, or gone from it. The caller has saved, and
/// then quits.
pub fn restart(exe: &Path, env: &[(&str, Option<&str>)]) -> Result<()> {
    crate::instance::release();
    let mut new = crate::platform::cmd(exe);
    for (name, value) in env {
        match value {
            Some(value) => new.env(name, value),
            None => new.env_remove(name),
        };
    }
    if let Ok(here) = std::env::current_dir() {
        new.current_dir(here);
    }
    let started = new.args(std::env::args_os().skip(1)).spawn();
    if started.is_err() {
        // This window goes on.
        let _ = crate::instance::claim(None);
    }
    started.context("could not start the new Polaris")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_swaps_the_file() {
        let dir = std::env::temp_dir().join(format!("polaris-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (new, exe) = (dir.join("built"), dir.join("polaris"));
        std::fs::write(&new, "new").unwrap();
        std::fs::write(&exe, "old").unwrap();
        replace(&new, &exe).unwrap();
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "new");
        assert!(!dir.join("polaris.update").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A repository on this computer that stands in for GitHub's, and a clone of it.
    struct Hub {
        root: PathBuf,
        hub: PathBuf,
        clone: PathBuf,
    }

    impl Hub {
        async fn new(name: &str) -> Hub {
            let root = std::env::temp_dir().join(format!("polaris-update-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let (hub, clone) = (root.join("hub"), root.join("clone"));
            std::fs::create_dir_all(&hub).unwrap();
            git(&hub, &["init", "-q", "-b", "main"]).await.unwrap();
            let h = Hub { root, hub, clone };
            h.commit("a.txt", "1\n2\n3\n", "Start").await;
            git(&h.root, &["clone", "-q", "hub", "clone"]).await.unwrap();
            h
        }
        async fn commit(&self, file: &str, text: &str, subject: &str) -> String {
            std::fs::write(self.hub.join(file), text).unwrap();
            git(&self.hub, &["add", "."]).await.unwrap();
            self.own(&["commit", "-q", "-m", subject]).await;
            git(&self.hub, &["rev-parse", "HEAD"]).await.unwrap()
        }
        async fn own(&self, args: &[&str]) {
            let who = ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"];
            git(&self.hub, &who.into_iter().chain(args.iter().copied()).collect::<Vec<_>>()).await.unwrap();
        }
        /// A pull request that writes this file, from where `main` is now.
        async fn pull(&self, number: u64, file: &str, text: &str) -> Pull {
            git(&self.hub, &["checkout", "-q", "-b", &format!("b{number}"), "main"]).await.unwrap();
            let head = self.commit(file, text, &format!("Work of {number}")).await;
            git(&self.hub, &["update-ref", &format!("refs/pull/{number}/head"), &head]).await.unwrap();
            git(&self.hub, &["checkout", "-q", "main"]).await.unwrap();
            Pull { number, title: format!("Pull {number}"), author: "someone".into(), draft: false, head }
        }
        async fn latest(&self) -> String {
            git(&self.clone, &["fetch", "-q", "origin", "main"]).await.unwrap();
            git(&self.clone, &["rev-parse", "origin/main"]).await.unwrap()
        }
    }

    impl Drop for Hub {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn set(numbers: &[u64]) -> BTreeSet<u64> {
        numbers.iter().copied().collect()
    }

    #[tokio::test]
    async fn only_what_the_build_lacks_is_new() {
        let h = Hub::new("newer").await;
        let start = h.latest().await;
        let one = h.pull(1, "one.txt", "one\n").await;
        h.own(&["merge", "-q", "--no-ff", "-m", "Merge pull request #1", "b1"]).await;
        h.commit("b.txt", "b\n", "After it").await;
        let latest = h.latest().await;
        let build = |commit: &str, base: Option<&str>| Build { commit: Some(commit.into()), base: base.map(Into::into), pulls: vec![] };

        let c = compare(&h.clone, &build(&start, None), Ok(vec![])).await.unwrap();
        assert_eq!(c.newer, ["After it", "Work of 1"], "a merge is not a change of its own");
        assert!(!c.current_with(&set(&[])));
        let c = compare(&h.clone, &build(&one.head, None), Ok(vec![])).await.unwrap();
        assert_eq!(c.newer, ["After it"], "built from the branch that was merged since");
        let c = compare(&h.clone, &build(&latest, None), Ok(vec![])).await.unwrap();
        assert!(c.newer.is_empty() && c.current_with(&set(&[])));

        // A commit GitHub never saw: what counts is where it left `main`.
        let own = "0123456789012345678901234567890123456789";
        let c = compare(&h.clone, &build(own, Some(&latest)), Ok(vec![])).await.unwrap();
        assert!(c.newer.is_empty() && !c.unknown_base);
        assert!(compare(&h.clone, &build(own, None), Ok(vec![])).await.unwrap().unknown_base);

        // The same change under another name.
        git(&h.hub, &["checkout", "-q", "-b", "mine", &start]).await.unwrap();
        h.own(&["cherry-pick", "main"]).await;
        let mine = git(&h.hub, &["rev-parse", "HEAD"]).await.unwrap();
        git(&h.clone, &["fetch", "-q", "origin", "mine"]).await.unwrap();
        assert_eq!(compare(&h.clone, &build(&mine, None), Ok(vec![])).await.unwrap().newer, ["Work of 1"]);
    }

    #[tokio::test]
    async fn a_clone_from_the_old_address_follows_the_move() {
        let h = Hub::new("moved").await;
        let start = h.latest().await;
        // What stands at the old address now: another repository, of which this clone took the
        // newest commit when it looked for updates there.
        let old = h.root.join("old");
        std::fs::create_dir_all(&old).unwrap();
        git(&old, &["init", "-q", "-b", "main"]).await.unwrap();
        git(&old, &["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "It moved"]).await.unwrap();
        git(&h.clone, &["remote", "set-url", "origin", old.to_str().unwrap()]).await.unwrap();
        let build = Build { commit: Some(start.clone()), base: None, pulls: vec![] };
        assert_ne!(h.latest().await, start);
        assert_eq!(compare(&h.clone, &build, Ok(vec![])).await.unwrap().newer, ["It moved"], "what a build from before the move is offered");

        let hub = h.hub.to_str().unwrap();
        refresh(&h.clone, hub).await.unwrap();
        assert_eq!(git(&h.clone, &["remote", "get-url", "origin"]).await.unwrap(), hub);
        assert!(compare(&h.clone, &build, Ok(vec![])).await.unwrap().current_with(&set(&[])), "nothing of the old address is left");
        h.commit("b.txt", "b\n", "New here").await;
        refresh(&h.clone, hub).await.unwrap();
        assert_eq!(compare(&h.clone, &build, Ok(vec![])).await.unwrap().newer, ["New here"]);
    }

    #[tokio::test]
    async fn pull_requests_that_fit_are_built_in() {
        let h = Hub::new("pulls").await;
        let pulls = vec![h.pull(1, "a.txt", "one\n2\n3\n").await, h.pull(2, "a.txt", "two\n2\n3\n").await, h.pull(3, "c.txt", "c\n").await, h.pull(4, "b.txt", "mine\n").await];
        h.commit("b.txt", "theirs\n", "Same file").await;
        let latest = h.latest().await;
        fetch_pulls(&h.clone, &pulls).await.unwrap();
        let ask = async |picked: &[u64]| fits_in(&h.clone, &latest, &pulls, &set(picked)).await.unwrap();

        let none = ask(&[]).await;
        assert_eq!((none.head.as_str(), none.blocked), (latest.as_str(), BTreeMap::from([(4, None)])), "4 is in the way of main itself");
        assert_eq!(ask(&[1, 3]).await.blocked, BTreeMap::from([(2, Some(1)), (4, None)]));
        assert_eq!(ask(&[2, 3]).await.blocked, BTreeMap::from([(1, Some(2)), (4, None)]));

        let (one, three) = (pulls[0].clone(), pulls[2].clone());
        let commit = with_pulls(&h.clone, &latest, &[one.clone(), three.clone()]).await.unwrap();
        for (file, text) in [("a.txt", "one\n2\n3"), ("b.txt", "theirs"), ("c.txt", "c")] {
            assert_eq!(git(&h.clone, &["show", &format!("{commit}:{file}")]).await.unwrap(), text);
        }
        assert!(with_pulls(&h.clone, &latest, &pulls[..2]).await.is_err(), "two that clash");
        assert_eq!(git(&h.clone, &["status", "--porcelain"]).await.unwrap(), "", "trying them leaves the files alone");

        // That build has nothing left to get, until one of them goes on or is dropped.
        let build = Build { commit: Some(commit), base: Some(latest.clone()), pulls: vec![(1, one.head.clone()), (3, three.head.clone())] };
        let c = compare(&h.clone, &build, Ok(pulls.clone())).await.unwrap();
        assert!(c.newer.is_empty() && c.gone.is_empty());
        assert!(c.current_with(&set(&[1, 3])) && !c.current_with(&set(&[1])) && !c.current_with(&set(&[1, 2, 3])));
        let c = compare(&h.clone, &build, Ok(vec![Pull { head: latest.clone(), ..one.clone() }, three.clone()])).await.unwrap();
        assert!(!c.current_with(&set(&[1, 3])), "1 has new commits");
        let c = compare(&h.clone, &build, Ok(vec![three.clone()])).await.unwrap();
        assert_eq!(c.gone, [1], "closed, not merged");

        // Merged on GitHub: it is in `main` now and not news to this build.
        h.own(&["merge", "-q", "--no-ff", "-m", "Merge pull request #3", "b3"]).await;
        h.latest().await;
        let c = compare(&h.clone, &build, Ok(vec![one.clone()])).await.unwrap();
        assert!(c.newer.is_empty() && c.gone.is_empty() && c.current_with(&set(&[1])));

        // Pushed to after the user looked: what they saw is not what they would get.
        git(&h.hub, &["update-ref", "refs/pull/1/head", &latest]).await.unwrap();
        let e = with_pulls(&h.clone, &latest, &[one]).await.unwrap_err().to_string();
        assert!(e.starts_with("#1 changed"), "{e}");
    }

    #[test]
    fn githubs_list_reads() {
        let sha = "a".repeat(40);
        let json = format!(r#"[{{"number":51,"title":"Tests","draft":true,"user":{{"login":"x"}},"head":{{"sha":"{sha}"}}}},{{"number":44,"title":"Tabs","draft":false,"user":null,"head":{{"sha":"{sha}"}}}},{{"number":9,"title":"Odd","head":{{"sha":"--upload-pack=x"}}}}]"#);
        let pulls = parse_pulls(&json).unwrap();
        assert_eq!(pulls.iter().map(|p| (p.number, p.draft)).collect::<Vec<_>>(), [(44, false), (51, true)], "one without a real commit is left out");
        assert!(parse_pulls(r#"{"message":"no"}"#).is_err());
        assert_eq!(read_pulls("44@abc 51@def junk"), [(44, "abc".into()), (51, "def".into())]);
    }
}
