//! Updates that are ready made. GitHub builds the packages and keeps them in the releases; a copy
//! that came from there takes the next one from there too, so nobody needs Rust for it.
//!
//! `curl` asks and downloads, over https only. What came has to have the checksum GitHub names for
//! it, and the new program has to start before it takes the old one's place.

use super::{Build, answer, replace, running_exe, this_build};
use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

const RELEASES: &str = "https://api.github.com/repos/polaris-gg/polaris/releases";
/// The tag of the build of `main` that is made anew with every change, and how the others begin.
const NEWEST: &str = "rust-latest";
const NUMBERED: &str = "rust-v";

/// Which of the builds a copy takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    /// The numbered releases.
    Releases,
    /// The newest build of `main`: every change, as soon as it is in.
    Newest,
}

/// What this copy came from. The workflow writes the release's tag into the packages it makes;
/// nothing is in one that was built elsewhere.
pub fn line() -> Option<Line> {
    line_of(option_env!("POLARIS_RELEASE").unwrap_or_default())
}

fn line_of(tag: &str) -> Option<Line> {
    if tag == NEWEST { Some(Line::Newest) } else { tag.starts_with(NUMBERED).then_some(Line::Releases) }
}

/// The build that lies ready.
#[derive(Clone, Debug, PartialEq)]
pub struct Ready {
    pub line: Line,
    /// The number of a release, the commit of a build of `main`.
    pub name: String,
    /// Where it says what is new.
    pub page: String,
    /// This copy is older.
    pub newer: bool,
    /// What this copy would be replaced with, where there is such a package.
    pub package: Option<Package>,
    /// Why it cannot replace itself, if it cannot.
    pub obstacle: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    pub name: String,
    pub size: u64,
    url: String,
    sha256: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// So many bytes have come.
    Got(u64),
    /// Everything is there: it is checked, unpacked and put in.
    Placing,
}

/// Whom to ask, and over what. The tests have one on this computer.
struct Hub {
    releases: String,
    over: &'static str,
}

impl Hub {
    fn github() -> Self {
        Self { releases: RELEASES.into(), over: "=https" }
    }
}

/// What a copy of Polaris is: it says which package it needs, and what that takes the place of.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Form {
    Program(PathBuf),
    AppImage(PathBuf),
    /// `Polaris.app`
    App(PathBuf),
}

impl Form {
    pub(super) fn of_this() -> Result<Self> {
        let var = |name| std::env::var_os(name).map(PathBuf::from);
        Ok(Self::of(running_exe()?, var("APPIMAGE"), var("APPDIR")))
    }

    fn of(exe: PathBuf, image: Option<PathBuf>, mounted: Option<PathBuf>) -> Self {
        // Started from the terminal of another app that is an AppImage, it has the variables of that.
        if let (Some(image), Some(mounted)) = (image, mounted) && exe.starts_with(mounted) {
            return Self::AppImage(image);
        }
        let app = exe.ancestors().find(|p| p.ends_with("Contents/MacOS")).and_then(|p| p.ancestors().nth(2)).map(Path::to_owned);
        app.map_or(Self::Program(exe), Self::App)
    }

    fn place(&self) -> &Path {
        match self {
            Self::Program(p) | Self::AppImage(p) | Self::App(p) => p,
        }
    }

    fn package(&self) -> String {
        let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
        match self {
            Self::AppImage(_) => format!("Polaris-linux-{arch}.AppImage"),
            Self::App(_) => "Polaris-macos-universal.zip".into(),
            Self::Program(_) => format!("Polaris-{os}-{arch}.{}", if cfg!(windows) { "zip" } else { "tar.gz" }),
        }
    }

    fn obstacle(&self) -> Option<String> {
        let place = self.place();
        let folder = place.parent()?;
        let probe = folder.join(format!(".polaris-update-{}", std::process::id()));
        let may_write = std::fs::File::create(&probe).is_ok();
        let _ = std::fs::remove_file(&probe);
        if may_write {
            return None;
        }
        // macOS runs an app that was never moved from a place of its own that nobody can write to.
        let unmoved = matches!(self, Self::App(_)) && (place.starts_with("/Volumes") || place.to_string_lossy().contains("/AppTranslocation/"));
        Some(if unmoved {
            "Drag Polaris into your Applications folder and open it from there first: where it is now it cannot replace itself.".into()
        } else {
            format!("Polaris may not write to {}, so it cannot replace itself. Download the new one and install it over this one.", folder.display())
        })
    }
}

/// Asks GitHub for the newest build of that line.
pub async fn look(line: Line) -> Result<Ready> {
    look_at(&Hub::github(), line, &Form::of_this()?, &this_build(), env!("CARGO_PKG_VERSION")).await
}

async fn look_at(hub: &Hub, line: Line, form: &Form, build: &Build, version: &str) -> Result<Ready> {
    let which = if line == Line::Newest { format!("tags/{NEWEST}") } else { "latest".into() };
    let said = answer(&format!("{}/{which}", hub.releases), hub.over).await?;
    let mut ready = read(&said, line, &form.package(), build, version)?;
    ready.obstacle = form.obstacle();
    Ok(ready)
}

fn read(json: &str, line: Line, package: &str, build: &Build, version: &str) -> Result<Ready> {
    let v: serde_json::Value = serde_json::from_str(json).context("GitHub's answer does not read")?;
    let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_owned();
    let mut page = text(&v["html_url"]);
    let (name, newer) = match line {
        Line::Releases => {
            let tag = text(&v["tag_name"]);
            let (name, number) = tag.strip_prefix(NUMBERED).and_then(|n| Some((n, number(n)?))).context("There is no numbered release yet.")?;
            (name.to_owned(), Some(number) > self::number(version))
        }
        Line::Newest => {
            let body = text(&v["body"]);
            let commit = commit_in(&body).context("The newest build does not say what it was made from.")?;
            if let Some(ours) = build.commit.as_deref().filter(|c| *c != commit) {
                page = format!("https://github.com/polaris-gg/polaris/compare/{ours}...{commit}");
            }
            (commit.to_owned(), build.commit.as_deref() != Some(commit))
        }
    };
    let file = v["assets"].as_array().into_iter().flatten().find(|f| f["name"] == package);
    let package = file.and_then(|f| {
        let sha256 = f["digest"].as_str()?.strip_prefix("sha256:")?.to_ascii_lowercase();
        Some(Package { name: package.to_owned(), size: f["size"].as_u64()?, url: text(&f["browser_download_url"]), sha256 })
    });
    Ok(Ready { line, name, page, newer, package, obstacle: None })
}

/// `0.10.1`, to be compared.
fn number(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.splitn(3, '.').map(|p| p.parse().ok());
    Some([parts.next()??, parts.next()??, parts.next()??])
}

/// The commit the text of the release names (`packaging/release-notes.sh`).
fn commit_in(text: &str) -> Option<&str> {
    let hex = |s: &str| s.find(|c: char| !c.is_ascii_hexdigit()).unwrap_or(s.len());
    text.split("/commit/").skip(1).map(|rest| &rest[..hex(rest)]).find(|c| c.len() == 40)
}

/// Downloads the package and puts what is in it in this copy's place. Returns what to start then.
pub async fn install(package: Package, steps: UnboundedSender<Step>) -> Result<PathBuf> {
    put(&Hub::github(), &Form::of_this()?, &package, &crate::store::home_dir().join("update"), &steps).await
}

async fn put(hub: &Hub, form: &Form, package: &Package, dir: &Path, steps: &UnboundedSender<Step>) -> Result<PathBuf> {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).with_context(|| format!("could not make {}", dir.display()))?;
    let done = put_in(hub, form, package, dir, steps).await;
    let _ = std::fs::remove_dir_all(dir);
    done
}

async fn put_in(hub: &Hub, form: &Form, package: &Package, dir: &Path, steps: &UnboundedSender<Step>) -> Result<PathBuf> {
    let file = dir.join(&package.name);
    download(hub, package, &file, steps).await?;
    let _ = steps.send(Step::Placing);
    let sum = tokio::task::spawn_blocking({
        let file = file.clone();
        move || sum_of(&file)
    });
    if sum.await?? != package.sha256 {
        bail!("What came is not what GitHub has: the checksums differ. Look for updates again.");
    }
    let new = unpack(form, &file, dir).await?;
    starts(&inside(form, &new)).await?;
    match form {
        Form::App(app) => swap(&new, app).await?,
        Form::Program(p) | Form::AppImage(p) => {
            let (new, p) = (new.clone(), p.clone());
            tokio::task::spawn_blocking(move || replace(&new, &p)).await??;
        }
    }
    Ok(inside(form, form.place()))
}

/// The program of what lies at `place`.
fn inside(form: &Form, place: &Path) -> PathBuf {
    if matches!(form, Form::App(_)) { place.join("Contents").join("MacOS").join("polaris") } else { place.to_owned() }
}

async fn download(hub: &Hub, package: &Package, to: &Path, steps: &UnboundedSender<Step>) -> Result<()> {
    let mut curl = crate::platform::acmd("curl");
    curl.args(["-q", "-fsSL", "--proto", hub.over, "--proto-redir", hub.over, "--retry", "2", "--connect-timeout", "20"]);
    // Nothing for a minute: that line is dead.
    curl.args(["--speed-limit", "1", "--speed-time", "60", "-o"]).arg(to).arg(&package.url).kill_on_drop(true);
    let run = curl.output();
    tokio::pin!(run);
    let out = loop {
        tokio::select! {
            out = &mut run => break out.context("curl is not installed")?,
            () = tokio::time::sleep(Duration::from_millis(250)) => {
                let _ = steps.send(Step::Got(std::fs::metadata(to).map_or(0, |m| m.len())));
            }
        }
    };
    if !out.status.success() {
        bail!("{} could not be downloaded. {}", package.name, String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

fn sum_of(file: &Path) -> Result<String> {
    let mut file = std::fs::File::open(file).context("the download is gone")?;
    let (mut sum, mut some) = (Sha256::new(), vec![0; 1 << 16]);
    loop {
        match file.read(&mut some)? {
            0 => return Ok(sum.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => sum.update(&some[..n]),
        }
    }
}

/// Unpacks what came, with the system's own tools, and says where the new one lies.
async fn unpack(form: &Form, file: &Path, dir: &Path) -> Result<PathBuf> {
    let out = dir.join("new");
    std::fs::create_dir_all(&out)?;
    let (mut tool, new) = match form {
        Form::AppImage(_) => {
            #[cfg(unix)]
            std::fs::set_permissions(file, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
            return Ok(file.to_owned());
        }
        Form::App(_) => {
            let mut ditto = crate::platform::acmd("/usr/bin/ditto");
            ditto.arg("-xk").arg(file).arg(&out);
            (ditto, None)
        }
        Form::Program(_) => {
            // Windows' own reads zip files; one that came along with git may not.
            let own = std::env::var_os("SystemRoot").map(|root| Path::new(&root).join("System32").join("tar.exe")).filter(|_| cfg!(windows));
            let mut tar = crate::platform::acmd(own.unwrap_or_else(|| "tar".into()));
            tar.arg("-xf").arg(file).arg("-C").arg(&out);
            (tar, Some(if cfg!(windows) { out.join("Polaris").join("polaris.exe") } else { out.join("polaris-rust") }))
        }
    };
    let ran = tool.output().await.context("nothing to unpack the download with")?;
    // An app is known by its ending. Its name is "Polaris Rust.app" now, and may be another one.
    let app = || std::fs::read_dir(&out).ok()?.flatten().map(|entry| entry.path()).find(|path| path.extension().is_some_and(|end| end == "app"));
    match new.or_else(app).filter(|new| ran.status.success() && new.exists()) {
        Some(new) => Ok(new),
        None => bail!("{} could not be unpacked. {}", file.file_name().unwrap_or_default().to_string_lossy(), String::from_utf8_lossy(&ran.stderr).trim()),
    }
}

/// Whether the new program runs on this computer at all: it is asked for its version.
async fn starts(program: &Path) -> Result<()> {
    let run = crate::platform::acmd(program).arg("--version").kill_on_drop(true).output();
    let why = match tokio::time::timeout(Duration::from_secs(60), run).await {
        Ok(Ok(out)) if out.status.success() => return Ok(()),
        Ok(Ok(out)) => String::from_utf8_lossy(&out.stderr).lines().next().map_or_else(|| out.status.to_string(), str::to_owned),
        Ok(Err(e)) => e.to_string(),
        Err(_) => "it does not answer".into(),
    };
    bail!("The new version does not run on this computer, so nothing was changed: {why}")
}

/// `EPERM`.
const NOT_PERMITTED: i32 = 1;

/// Puts the new app where the old one is. The running one keeps the files it has open.
async fn swap(new: &Path, app: &Path) -> Result<()> {
    let [next, old] = ["update", "old"].map(|end| app.with_extension(format!("app.{end}")));
    for left in [&next, &old] {
        let _ = std::fs::remove_dir_all(left);
    }
    // First to the same disk, as only that makes the change one of a moment.
    let copied = crate::platform::acmd("/usr/bin/ditto").arg(new).arg(&next).output().await?;
    if !copied.status.success() {
        let _ = std::fs::remove_dir_all(&next);
        bail!("Could not write next to {}: {}", app.display(), String::from_utf8_lossy(&copied.stderr).trim());
    }
    if let Err(e) = std::fs::rename(app, &old) {
        let _ = std::fs::remove_dir_all(&next);
        // The folder may be written to, or there would be no copy in it: macOS itself guards its apps.
        if e.raw_os_error() == Some(NOT_PERMITTED) {
            bail!("macOS does not let Polaris replace itself. Allow it in System Settings, under Privacy & Security, App Management, and press Update again.");
        }
        return Err(e).context("could not move the running app aside");
    }
    if let Err(e) = std::fs::rename(&next, app) {
        let _ = std::fs::rename(&old, app);
        return Err(e).with_context(|| format!("could not replace {}", app.display()));
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

#[cfg(test)]
mod tests;
