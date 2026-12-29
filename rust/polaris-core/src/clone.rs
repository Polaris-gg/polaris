//! Creating projects: clone a repository (GitHub, GitLab, ... or any URL) or make a new folder.
//!
//! New project folders go in Polaris's own folder ([`projects_root`]) unless another is
//! picked, each named `<name>-#<n>` ([`numbered_dest`]) so two projects with one name
//! never share a folder.

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Stdio;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    GitHub,
    GitLab,
    Bitbucket,
    Forgejo,
    Azure,
    Url,
}

impl Host {
    pub fn label(self) -> &'static str {
        match self {
            Host::GitHub => "GitHub",
            Host::GitLab => "GitLab",
            Host::Bitbucket => "Bitbucket",
            Host::Forgejo => "Forgejo / Gitea",
            Host::Azure => "Azure DevOps",
            Host::Url => "Git URL",
        }
    }

    /// What to type, as in the Electron app's Add project flow.
    pub fn hint(self) -> &'static str {
        match self {
            Host::GitHub => "owner/repo",
            Host::GitLab => "group/project",
            Host::Bitbucket => "workspace/repository",
            Host::Forgejo => "https://host/owner/repo",
            Host::Azure => "https://dev.azure.com/org/project/_git/repo",
            Host::Url => "URL",
        }
    }
}

fn looks_like_url(s: &str) -> bool {
    s.contains("://") || s.starts_with("git@") || s.starts_with("ssh://")
}

/// The clone URL for what the user typed. A full URL is always used as is.
pub fn clone_url(host: Host, input: &str) -> Result<String> {
    let input = input.trim().trim_end_matches('/');
    if input.is_empty() {
        bail!("Enter a repository");
    }
    // A leading dash would be read by `git clone` as an option (for example
    // `--upload-pack=<command>`), and whitespace or control characters never
    // belong in a clone URL.
    if input.starts_with('-') || input.chars().any(|c| c.is_whitespace() || c.is_control()) {
        bail!("That is not a valid repository");
    }
    if looks_like_url(input) {
        return Ok(input.to_owned());
    }
    let valid = input.split('/').count() >= 2;
    let base = match host {
        Host::GitHub => "https://github.com/",
        Host::GitLab => "https://gitlab.com/",
        Host::Bitbucket => "https://bitbucket.org/",
        Host::Forgejo | Host::Azure | Host::Url => bail!("Enter the full clone URL"),
    };
    if !valid {
        bail!("Use the form {}", host.hint());
    }
    Ok(format!("{base}{input}.git"))
}

/// Folder name git would use: the last path segment without `.git`.
pub fn dir_name(url: &str) -> String {
    let last = url.trim_end_matches('/').rsplit(['/', ':']).next().unwrap_or("repo");
    last.strip_suffix(".git").unwrap_or(last).to_owned()
}

pub fn expand_home(p: &str) -> PathBuf {
    let p = p.trim();
    match p.strip_prefix("~/") {
        Some(rest) => crate::platform::home().join(rest),
        None if p == "~" => crate::platform::home(),
        // Git starts in another folder than Polaris.
        None => std::path::absolute(p).unwrap_or_else(|_| PathBuf::from(p)),
    }
}

/// Where `Settings.projects_in` puts the projects folder.
pub const IN_DOCUMENTS: &str = "documents";
pub const IN_HOME: &str = "home";

/// Polaris's projects folder: `~/Documents/Polaris`, or `~/Polaris` when `place` is
/// [`IN_HOME`]. Unset (`""`), Documents is used when there is one.
pub fn projects_root(place: &str) -> PathBuf {
    let home = crate::platform::home();
    let docs = home.join("Documents");
    match place {
        IN_HOME => home.join("Polaris"),
        IN_DOCUMENTS => docs.join("Polaris"),
        _ if docs.is_dir() => docs.join("Polaris"),
        _ => home.join("Polaris"),
    }
}

/// A name made fit for a folder: no path separators or control characters, and without
/// a `-#<n>` it already carries (so re-numbering `site-#1` gives `site-#2`, not `site-#1-#1`).
pub fn folder_base(name: &str) -> String {
    let clean: String = name.trim().chars().map(|c| if c == '/' || c == '\\' || c.is_control() { '-' } else { c }).collect();
    let base = match clean.rsplit_once("-#") {
        Some((base, n)) if !base.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => clean.as_str(),
    };
    base.trim().trim_matches('.').to_owned()
}

/// `<parent>/<name>-#<n>`, with the smallest `n` from 1 that no file or folder uses yet.
pub fn numbered_dest(parent: &Path, name: &str) -> Result<PathBuf> {
    let base = folder_base(name);
    if base.is_empty() {
        bail!("Enter a folder name");
    }
    (1u32..)
        .map(|n| parent.join(format!("{base}-#{n}")))
        .find(|p| std::fs::symlink_metadata(p).is_err())
        .context("no free folder name")
}

/// Clones into `<parent>/<name>-#<n>` and returns that folder. Never prompts for credentials.
pub async fn clone_repo(host: Host, input: &str, parent: &Path) -> Result<PathBuf> {
    let url = clone_url(host, input)?;
    std::fs::create_dir_all(parent).with_context(|| format!("cannot create {}", parent.display()))?;
    let name = dir_name(&url);
    if folder_base(&name).is_empty() {
        bail!("Cannot tell a folder name from that URL");
    }
    let dest = numbered_dest(parent, &name)?;
    run_clone(&url, &dest, &[], &[]).await?;
    Ok(dest)
}

/// `git clone` of `url` into `dest`, with these options for git and variables. Dropped, it is killed.
pub(crate) async fn run_clone(url: &str, dest: &Path, options: &[String], env: &[(&str, &str)]) -> Result<()> {
    let mut cmd = crate::platform::acmd("git");
    // `--` ends option parsing; the protocol allowlist blocks `ext::` (runs a
    // command) and other transports a pasted URL could use.
    cmd.args(options)
        .args(["clone", "--"])
        .arg(url)
        .arg(dest)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ALLOW_PROTOCOL", "https:http:ssh:git:file")
        // Messages in English: some are matched (`pulls::needs_sign_in`).
        .env("LANGUAGE", "en")
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let out = cmd.output().await.context("git is not installed")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("git clone failed");
        bail!("{}", last.trim());
    }
    Ok(())
}

/// Copies a project folder, everything in it (its git history too), to `<root>/<name>-#<n>`
/// and returns the copy. On Linux `cp --reflink=auto` shares the data on file systems that
/// can (Btrfs, XFS), so a large folder copies at once; elsewhere it is copied file by file.
/// Links are copied as links. A copy that fails half-way is removed.
pub async fn duplicate(src: PathBuf, root: PathBuf, name: String) -> Result<PathBuf> {
    anyhow::ensure!(src.is_dir(), "{} is gone", src.display());
    std::fs::create_dir_all(&root).with_context(|| format!("cannot create {}", root.display()))?;
    let dest = numbered_dest(&root, &name)?;
    anyhow::ensure!(!dest.starts_with(&src), "the copy cannot go inside {}", src.display());
    let result = copy_tree(&src, &dest).await;
    if result.is_err() && dest.exists() {
        let _ = std::fs::remove_dir_all(&dest);
    }
    result.map(|_| dest)
}

#[cfg(target_os = "linux")]
async fn copy_tree(src: &Path, dest: &Path) -> Result<()> {
    let out = crate::platform::acmd("cp")
        .arg("-a")
        .arg("--reflink=auto")
        .arg("--")
        .arg(src)
        .arg(dest)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .await
        .context("cp was not found")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("{}", err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("copy failed").trim());
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
async fn copy_tree(src: &Path, dest: &Path) -> Result<()> {
    let (src, dest) = (src.to_owned(), dest.to_owned());
    tokio::task::spawn_blocking(move || copy_dir(&src, &dest)).await?
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
fn copy_dir(src: &Path, dest: &Path) -> Result<()> {
    std::fs::create_dir(dest).with_context(|| format!("cannot create {}", dest.display()))?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let (from, to) = (entry.path(), dest.join(entry.file_name()));
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_dir(&from, &to)?;
        } else if kind.is_symlink() {
            let target = std::fs::read_link(&from)?;
            #[cfg(unix)]
            std::os::unix::fs::symlink(&target, &to)?;
            #[cfg(windows)]
            {
                if from.is_dir() { std::os::windows::fs::symlink_dir(&target, &to)? } else { std::os::windows::fs::symlink_file(&target, &to)? }
            }
        } else {
            std::fs::copy(&from, &to).with_context(|| format!("cannot copy {}", from.display()))?;
        }
    }
    Ok(())
}

/// Creates `<parent>/<name>` (and runs `git init` when asked).
pub fn create_folder(parent: &Path, name: &str, git_init: bool) -> Result<PathBuf> {
    let name = name.trim();
    if name.is_empty() || name.contains('/') || name.contains('\\') || name == "." || name == ".." {
        bail!("Enter a folder name");
    }
    let dest = numbered_dest(parent, name)?;
    std::fs::create_dir_all(&dest).with_context(|| format!("cannot create {}", dest.display()))?;
    if git_init {
        let _ = crate::platform::cmd("git").arg("init").arg("-q").arg(&dest).status();
    }
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert_eq!(clone_url(Host::GitHub, "staraepp/polaris").unwrap(), "https://github.com/staraepp/polaris.git");
        assert_eq!(clone_url(Host::GitLab, "g/p").unwrap(), "https://gitlab.com/g/p.git");
        assert_eq!(clone_url(Host::Url, "git@host:o/r.git").unwrap(), "git@host:o/r.git");
        assert!(clone_url(Host::GitHub, "justname").is_err());
        assert!(clone_url(Host::Forgejo, "o/r").is_err());
        assert_eq!(dir_name("https://github.com/a/b.git"), "b");
        assert_eq!(dir_name("git@host:o/r.git"), "r");
    }

    #[test]
    fn project_folders_are_numbered() {
        let dir = std::env::temp_dir().join(format!("polaris-num-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = create_folder(&dir, "site", false).unwrap();
        let b = create_folder(&dir, "site", false).unwrap();
        assert_eq!((a, b.clone()), (dir.join("site-#1"), dir.join("site-#2")));
        // A gap is filled first, and a numbered name is not numbered twice.
        std::fs::remove_dir(dir.join("site-#1")).unwrap();
        assert_eq!(numbered_dest(&dir, "site-#2").unwrap(), dir.join("site-#1"));
        assert_eq!(folder_base(" a/b-#x "), "a-b-#x");
        assert_eq!(folder_base("v-#12"), "v");
        assert!(create_folder(&dir, "..", false).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_project_is_duplicated_with_the_next_number() {
        let dir = std::env::temp_dir().join(format!("polaris-dup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let src = dir.join("site-#1");
        std::fs::create_dir_all(src.join(".git/objects")).unwrap();
        std::fs::write(src.join("a.txt"), "hi").unwrap();
        std::fs::write(src.join(".git/HEAD"), "ref").unwrap();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let copy = rt.block_on(duplicate(src.clone(), dir.clone(), "site-#1".into())).unwrap();
        assert_eq!(copy, dir.join("site-#2"));
        assert_eq!(std::fs::read_to_string(copy.join("a.txt")).unwrap(), "hi");
        assert!(copy.join(".git/HEAD").exists() && src.join("a.txt").exists());
        copy_dir(&src, &dir.join("by-hand")).unwrap();
        assert!(dir.join("by-hand/.git/HEAD").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_projects_folder_is_in_documents_or_home() {
        let home = crate::platform::home();
        assert_eq!(projects_root(IN_HOME), home.join("Polaris"));
        assert_eq!(projects_root(IN_DOCUMENTS), home.join("Documents/Polaris"));
    }

    #[test]
    fn refuses_option_injection_and_odd_input() {
        assert!(clone_url(Host::Url, "--upload-pack=touch /tmp/x://").is_err());
        assert!(clone_url(Host::Url, "-c core.sshCommand=x://y").is_err());
        assert!(clone_url(Host::GitHub, "--config=a/b").is_err());
        assert!(clone_url(Host::Url, "https://host/a b").is_err());
        assert!(clone_url(Host::Url, "https://host/a\nb").is_err());
        assert!(clone_url(Host::GitHub, "a/b").is_ok());
    }
}
