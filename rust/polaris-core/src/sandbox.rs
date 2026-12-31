//! Isolated agent runs with bubblewrap (`bwrap`).
//!
//! Inside the sandbox the agent sees: a read-only system (`/usr`, `/etc`, ...),
//! an empty `$HOME` (tmpfs), a private `/tmp`, and the project folder
//! read-write. Everything else on the machine (other repos, `~/.ssh`, browser
//! profiles, ...) does not exist for it. The network stays on because the agent
//! has to reach its API. The agent's own data (`~/.claude`, `~/.codex`, OpenCode's) is
//! mounted so login and history keep working, but the files in it known to make a
//! CLI *run* something (its program, settings, hooks, plugins, skills) are read-only
//! ([`LOCKED`]), and ways to reach a CLI that runs outside are left out ([`PRIVATE`]).
//!
//! What the agent writes in the project can still run when something outside uses
//! it. Git is one: its settings can name commands. So those of the project's
//! repository are read-only, and Polaris's own git works in a sandbox too ([`tool`]).
//!
//! A lock on a single file ends when something outside replaces that file, as most
//! programs do to save it. The other mounts last as long as the sandbox.

use anyhow::{Context, Result, bail};
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};
use std::sync::RwLock;
use tokio::process::Command;

#[derive(Clone, Debug)]
pub struct SandboxSpec {
    pub project_dir: PathBuf,
    pub home: PathBuf,
    /// Absolute path of the agent binary on the host.
    pub program: PathBuf,
    /// Host `$PATH`, used to find tools installed under `$HOME`.
    pub path_env: String,
    /// Mount the project read-only too (supervised access).
    pub read_only: bool,
    /// A copy of `~/.claude.json` for this run (see [`own_copy`]).
    pub claude_json: Option<PathBuf>,
}

/// Home subpaths the agents need to log in and keep their session history.
const WRITABLE_HOME: &[&str] = &[".claude", ".codex", ".gemini", ".cursor", ".config/cursor", ".grok", ".pi/agent", ".local/share/opencode"];
const READONLY_HOME: &[&str] = &[".gitconfig", ".config/git", ".local/share/claude", ".config/claude", ".local/share/cursor-agent"];
/// Inside the writable folders: the programs, and what configures commands to run. The flag
/// says whether it is a folder, so a missing one can be created and then locked.
const LOCKED: &[(&str, bool)] = &[
    (".claude/local", true),
    (".claude/settings.json", false),
    (".claude/settings.local.json", false),
    (".claude/CLAUDE.md", false),
    (".claude/hooks", true),
    (".claude/plugins", true),
    (".claude/skills", true),
    (".claude/commands", true),
    (".claude/agents", true),
    (".claude/rules", true),
    (".claude/output-styles", true),
    (".claude/workflows", true),
    // Prompts that the Claude app runs by itself. Codex's are in `automations`.
    (".claude/scheduled-tasks", true),
    // Codex's installer puts the program in `packages`; `.env` is its environment, `rules`
    // what runs without asking, `.tmp` its plugin sources.
    (".codex/packages", true),
    (".codex/config.toml", false),
    (".codex/environments.toml", false),
    (".codex/hooks.json", false),
    (".codex/.env", false),
    (".codex/AGENTS.md", false),
    (".codex/AGENTS.override.md", false),
    (".codex/rules", true),
    (".codex/skills", true),
    (".codex/plugins", true),
    (".codex/.tmp", true),
    (".codex/agents", true),
    (".codex/prompts", true),
    (".codex/automations", true),
    // Antigravity: its MCP servers, plugins and rules run or steer commands.
    (".gemini/config", true),
    (".gemini/antigravity-cli/settings.json", false),
    // Gemini CLI's; `tmp/bin` has a program it downloads.
    (".gemini/tmp/bin", true),
    (".gemini/settings.json", false),
    (".gemini/GEMINI.md", false),
    (".gemini/commands", true),
    (".gemini/extensions", true),
    (".gemini/skills", true),
    (".gemini/agents", true),
    (".gemini/policies", true),
    (".cursor/mcp.json", false),
    (".cursor/hooks.json", false),
    (".cursor/commands", true),
    (".cursor/agents", true),
    // The editor's own.
    (".cursor/extensions", true),
    (".cursor/plugins", true),
    (".cursor/rules", true),
    (".cursor/skills", true),
    // Grok Build and Pi also keep their own programs in here.
    (".grok/config.toml", false),
    (".grok/sandbox.toml", false),
    (".grok/trusted_folders.toml", false),
    (".grok/bin", true),
    (".grok/downloads", true),
    // Its installer has the user's shell load these.
    (".grok/completions", true),
    (".grok/hooks", true),
    (".grok/hooks-paths", false),
    (".grok/plugins", true),
    (".grok/skills", true),
    (".grok/agents", true),
    (".grok/personas", true),
    (".grok/roles", true),
    (".grok/rules", true),
    (".grok/workflows", true),
    (PI_SIGN_INS, false),
    (".pi/agent/settings.json", false),
    (".pi/agent/models.json", false),
    (".pi/agent/mcp.json", false),
    (".pi/agent/AGENTS.md", false),
    (".pi/agent/bin", true),
    (".pi/agent/install", true),
    // Installed packages.
    (".pi/agent/npm", true),
    (".pi/agent/git", true),
    (".pi/agent/extensions", true),
    (".pi/agent/skills", true),
    (".pi/agent/prompts", true),
];

/// Pi runs a key in here that starts with `!`. It also renews OAuth sign-ins in it: with one of those
/// the file stays writable.
const PI_SIGN_INS: &str = ".pi/agent/auth.json";

/// The same for files that are not created when missing, because the CLI goes by whether they exist:
/// Gemini CLI reads `~/.env` only without its own, and Claude Code keeps the settings of an
/// organization, which can have hooks, in the first.
const LOCKED_IF_THERE: &[&str] = &[
    ".claude/remote-settings.json",
    ".gemini/.env",
    ".grok/managed_config.toml",
    ".grok/requirements.toml",
    ".pi/agent/SYSTEM.md",
    ".pi/agent/APPEND_SYSTEM.md",
];

/// Inside the writable folders: what a CLI running outside reads or listens on, such as the shell
/// setup that Claude Code and Codex load before every command, and the sockets and passwords of
/// background services. Each run has empty ones of its own.
const PRIVATE: &[&str] = &[
    ".claude/shell-snapshots",
    ".claude/session-env",
    ".claude/ide",
    ".claude/daemon",
    ".codex/shell_snapshots",
    ".codex/tmp",
    ".codex/ipc",
    ".codex/app-server-control",
    ".codex/app-server-daemon",
    ".gemini/antigravity/daemon",
    // Copies of other projects, and repositories that the CLI runs git in with their own settings.
    ".codex/worktrees",
    ".cursor/worktrees",
    ".gemini/history",
    ".grok/worktrees",
    ".local/share/opencode/repos",
    ".local/share/opencode/snapshot",
    ".local/share/opencode/worktree",
];
/// The socket of the process that Grok Build sessions can share. It runs their commands.
const GROK_LEADER: &str = ".grok/leader.sock";

/// The folders agents work isolated in, as the state has them.
static ISOLATED: RwLock<BTreeSet<PathBuf>> = RwLock::new(BTreeSet::new());

/// Keeps track of whether agents work isolated in a folder.
pub fn set_isolated(dir: &Path, on: bool) {
    let mut all = ISOLATED.write().unwrap();
    if all.contains(dir) == on {
        return;
    }
    for path in std::iter::once(dir.to_owned()).chain(dir.canonicalize().ok()) {
        if on {
            all.insert(path);
        } else {
            all.remove(&path);
        }
    }
}

/// Whether an isolated agent may have written in a folder, or in the repository it belongs to.
pub fn is_isolated(dir: &Path) -> bool {
    let all = ISOLATED.read().unwrap();
    let theirs = |p: &Path| all.iter().any(|a| p.starts_with(a) || a.starts_with(p));
    !all.is_empty() && (theirs(dir) || dir.canonicalize().is_ok_and(|d| theirs(&d)) || crate::git::git_folder(dir).is_some_and(|(_, git)| theirs(&git)))
}

/// Whether a folder is in one that agents work isolated in.
fn theirs(dir: &Path) -> bool {
    let all = ISOLATED.read().unwrap();
    let inside = |p: &Path| p.ancestors().any(|a| all.contains(a));
    !all.is_empty() && (inside(dir) || dir.canonicalize().is_ok_and(|d| inside(&d)))
}

/// Whether git in a sandbox may have the folder `shared`, because `git`, the folder of a worktree,
/// says so. Where an agent can write it can have made that up, to get at a folder that it cannot.
pub(crate) fn may_share(git: &Path, shared: &Path) -> bool {
    let home = crate::platform::home();
    let data = |p: &Path| WRITABLE_HOME.iter().any(|f| home.join(f).canonicalize().is_ok_and(|f| p.starts_with(f)));
    theirs(shared) || !theirs(git) && !data(git)
}

/// Refuses to isolate the home folder, or one around it: all of it would be the project, which
/// the agent may write.
pub fn check_folder(dir: &Path) -> Result<()> {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_owned());
    if real(&crate::platform::home()).starts_with(real(dir)) {
        bail!("Your home folder cannot be isolated: an agent could still change everything in it. Use a project folder, or turn isolation off to let the agent work there without a sandbox.");
    }
    Ok(())
}

/// Creates the missing [`LOCKED`] entries of agents that are set up here, so
/// they can be mounted read-only instead of being free to create.
fn prepare_locked(home: &Path) {
    for (rel, dir) in LOCKED {
        let p = home.join(rel);
        if p.symlink_metadata().is_ok() || !p.parent().is_some_and(Path::is_dir) {
            continue;
        }
        if *dir {
            std::fs::create_dir(&p).ok();
        } else {
            crate::store::write_private(&p, if rel.ends_with(".json") { b"{}\n" } else { b"" }).ok();
        }
    }
}

/// What to lock, each with the writable folder it is in: the lists above, and the scripts in these
/// folders that the settings among them name, such as a status line in `~/.claude/statusline.sh`.
fn locked(home: &Path) -> Vec<(PathBuf, PathBuf)> {
    let folder = |path: &Path| WRITABLE_HOME.iter().map(|f| home.join(f)).find(|f| path.starts_with(f));
    let there = |path: &PathBuf| path.symlink_metadata().is_ok();
    let renewed = |path: &PathBuf| path.ends_with(PI_SIGN_INS) && std::fs::read_to_string(path).is_ok_and(|t| t.contains("\"oauth\""));
    let listed: Vec<PathBuf> = LOCKED.iter().map(|(rel, _)| rel).chain(LOCKED_IF_THERE).map(|rel| home.join(rel)).filter(|p| there(p) && !renewed(p)).collect();
    let mut scripts = vec![];
    // Those without an extension are `hooks-paths` and folders.
    for settings in listed.iter().filter(|p| p.extension().is_none_or(|e| e == "json" || e == "toml")) {
        let text = std::fs::read_to_string(settings).unwrap_or_default();
        for word in text.split(|c: char| c.is_whitespace() || "\"'`\\;|&()<>=,!".contains(c)) {
            let in_home = ["~/", "$HOME/", "${HOME}/"].iter().find_map(|h| word.strip_prefix(h));
            let path = in_home.map_or_else(|| PathBuf::from(word), |rel| home.join(rel));
            let inside = |p: &PathBuf| path.starts_with(p);
            if path.is_file() && !path.components().any(|c| c == Component::ParentDir) && !listed.iter().any(inside) {
                scripts.push(path);
            }
        }
    }
    listed.into_iter().chain(scripts).filter_map(|path| Some((folder(&path)?, path))).collect()
}

/// A link cannot be mounted on, and the agent could put a file of its own in its place.
fn check_links(home: &Path) -> Result<()> {
    for (folder, path) in locked(home) {
        if let Some(link) = path.ancestors().take_while(|p| *p != folder).find(|p| p.is_symlink()) {
            bail!("{} is a link, which the sandbox cannot protect. Put the file or folder itself there, or turn isolation off for this project.", link.display());
        }
    }
    Ok(())
}

/// A copy of `~/.claude.json` for one run. Claude Code keeps its state there, and also MCP
/// servers, which are commands to run: what an isolated agent changes in it must not stay.
fn own_copy(claude_json: &Path) -> Result<Option<PathBuf>> {
    let Ok(text) = std::fs::read(claude_json) else { return Ok(None) };
    let copy = crate::store::home_dir().join("sandbox.claude.json");
    let new = copy.with_extension(crate::model::new_id("new"));
    // Renamed into place: a run that has the last one keeps it, and one that is starting finds one.
    crate::store::private_dir(&crate::store::home_dir())
        .and_then(|_| crate::store::write_private(&new, &text))
        .and_then(|_| std::fs::rename(&new, &copy))
        .context("could not copy ~/.claude.json for the sandbox")?;
    Ok(Some(copy))
}

pub fn bwrap_available() -> bool {
    find_in_path("bwrap", &std::env::var("PATH").unwrap_or_default()).is_some()
}

/// `$PATH` for programs outside the sandbox, when it has to differ: without folders in isolated
/// projects, such as the virtual environment that Polaris was started in. The agent can have put a
/// `git` of its own there.
pub fn safe_path() -> Option<String> {
    without_theirs(&std::env::var_os("PATH")?)
}

fn without_theirs(path: &OsStr) -> Option<String> {
    let all: Vec<PathBuf> = std::env::split_paths(path).collect();
    let safe: Vec<&PathBuf> = all.iter().filter(|d| !theirs(d)).collect();
    (safe.len() < all.len()).then(|| std::env::join_paths(safe).unwrap_or_default().to_string_lossy().into_owned())
}

/// Finds a program that is to run outside the sandbox.
pub fn find_in_path(name: &str, path_env: &str) -> Option<PathBuf> {
    let names = crate::platform::program_names(name);
    std::env::split_paths(path_env)
        .filter(|d| !theirs(d))
        .flat_map(|d| names.iter().map(move |n| d.join(n)).collect::<Vec<_>>())
        .find(|p| p.is_file())
}

/// `$PATH` with the program's own folder on it: an npm-installed CLI needs the
/// `node` that sits next to it.
pub fn path_for(program: &Path) -> String {
    with_folder_of(program, safe_path().unwrap_or_else(|| std::env::var("PATH").unwrap_or_default()))
}

fn with_folder_of(program: &Path, path: String) -> String {
    match program.parent().filter(|d| d.is_absolute()) {
        Some(dir) if !std::env::split_paths(&path).any(|d| d == dir) => {
            std::env::join_paths(std::iter::once(dir.to_owned()).chain(std::env::split_paths(&path))).map_or(path, |p| p.to_string_lossy().into_owned())
        }
        _ => path,
    }
}

/// What goes where in the sandbox: a `bwrap` option, the path outside, and the path inside.
#[derive(Default)]
struct Mounts(Vec<(&'static str, PathBuf, PathBuf)>);

const BIND: &str = "--bind";
const READ_ONLY: &str = "--ro-bind";
const EMPTY: &str = "--tmpfs";
const FREEZE: &str = "--remount-ro";

impl Mounts {
    fn add(&mut self, option: &'static str, path: &Path) {
        self.0.push((option, path.to_owned(), path.to_owned()));
    }

    /// Makes `path` read-only within the writable `folder`. The folders between them become mounts
    /// of their own: a mount cannot be renamed, but a folder with one in it can, and then its old
    /// path is free for another file.
    fn lock(&mut self, folder: &Path, path: &Path) {
        for between in path.ancestors().skip(1).take_while(|p| *p != folder) {
            self.add(BIND, between);
        }
        self.add(READ_ONLY, path);
    }

    /// Only those files of a folder whose name `keep` accepts, read-only.
    fn part(&mut self, folder: &Path, keep: impl Fn(&str) -> bool) {
        let Ok(entries) = std::fs::read_dir(folder) else { return };
        self.add(EMPTY, folder);
        for entry in entries.flatten().filter(|e| keep(&e.file_name().to_string_lossy()) && e.path().exists()) {
            self.add(READ_ONLY, &entry.path());
        }
    }

    /// The folder to work in, with what decides which commands git runs there locked.
    fn project(&mut self, option: &'static str, dir: &Path) {
        self.add(option, dir);
        let git = dir.join(".git");
        match git.symlink_metadata() {
            Ok(at) if at.is_dir() && option == BIND => self.repository(&git),
            // In a worktree a file that says where its repository is.
            Ok(at) if at.is_file() => self.add(READ_ONLY, &git),
            _ => {}
        }
    }

    /// A repository's git folder, with its settings and hooks locked.
    fn repository(&mut self, git: &Path) {
        self.add(BIND, git);
        for name in ["config", "config.worktree", "hooks"] {
            let path = git.join(name);
            if path.symlink_metadata().is_ok_and(|m| !m.is_symlink()) {
                self.add(READ_ONLY, &path);
            }
        }
    }

    /// Folders with programs under the home folder, read-only. Those in the project are part of it.
    fn programs(&mut self, home: &Path, project: &Path, dirs: impl Iterator<Item = PathBuf>) {
        for dir in dirs.filter(|d| d.starts_with(home) && d != home && !d.starts_with(project) && d.exists()) {
            self.add(READ_ONLY, &dir);
        }
    }

    /// What lies deeper is mounted later, over the folder around it. At one place read-only wins
    /// over writable.
    fn args(mut self) -> Vec<OsString> {
        self.0.sort_by_key(|(option, _, inside)| (*option == FREEZE, inside.components().count(), *option != BIND));
        let arg = |(option, outside, inside): (&'static str, PathBuf, PathBuf)| match option {
            EMPTY | FREEZE => vec![option.into(), inside.into()],
            _ => vec![option.into(), outside.into(), inside.into()],
        };
        self.0.into_iter().flat_map(arg).collect()
    }
}

/// The `bwrap` arguments for namespaces of its own, a read-only system, an empty `/tmp` and an
/// empty home folder.
fn system(home: &Path) -> Vec<OsString> {
    let mut a: Vec<OsString> = Vec::new();
    let mut push = |parts: &[&OsStr]| a.extend(parts.iter().map(|p| (*p).to_owned()));
    let s = |x: &'static str| OsStr::new(x);

    push(&[s("--die-with-parent"), s("--new-session")]);
    push(&[s("--unshare-user"), s("--unshare-pid"), s("--unshare-ipc")]);
    push(&[s("--unshare-uts"), s("--unshare-cgroup-try")]);

    // System, read-only. Merged-/usr distros symlink /bin, /lib, ... into /usr.
    for dir in ["/usr", "/etc", "/opt"] {
        if Path::new(dir).exists() {
            push(&[s("--ro-bind"), dir.as_ref(), dir.as_ref()]);
        }
    }
    for dir in ["/bin", "/sbin", "/lib", "/lib64"] {
        let p = Path::new(dir);
        if let Ok(target) = std::fs::read_link(p) {
            push(&[s("--symlink"), target.as_os_str(), dir.as_ref()]);
        } else if p.exists() {
            push(&[s("--ro-bind"), dir.as_ref(), dir.as_ref()]);
        }
    }
    // resolv.conf is usually a symlink into /run.
    if Path::new("/run/systemd/resolve").exists() {
        push(&[
            s("--ro-bind"),
            s("/run/systemd/resolve"),
            s("/run/systemd/resolve"),
        ]);
    }
    push(&[s("--proc"), s("/proc"), s("--dev"), s("/dev")]);
    push(&[s("--tmpfs"), s("/tmp"), s("--tmpfs"), s("/var/tmp")]);
    push(&[s("--tmpfs"), home.as_os_str(), s("--setenv"), s("HOME"), home.as_os_str()]);
    a
}

/// The `bwrap` arguments (without the program and its arguments).
pub fn bwrap_args(spec: &SandboxSpec) -> Vec<OsString> {
    // The empty home gets back only what the agent needs.
    let mut m = Mounts::default();
    let own = spec.program.canonicalize().ok().and_then(|p| Some(p.parent()?.to_owned()));
    m.programs(&spec.home, &spec.project_dir, std::env::split_paths(&spec.path_env).chain(own));
    let there = |rel: &&str| spec.home.join(rel).exists();
    for rel in READONLY_HOME.iter().filter(|r| there(r)) {
        m.add(READ_ONLY, &spec.home.join(rel));
    }
    for folder in WRITABLE_HOME.iter().filter(|r| there(r)) {
        let folder = spec.home.join(folder);
        m.add(BIND, &folder);
        for rel in PRIVATE {
            let path = spec.home.join(rel);
            if path.starts_with(&folder) {
                m.add(EMPTY, &path);
            }
        }
    }
    for (folder, path) in locked(&spec.home) {
        m.lock(&folder, &path);
    }
    if let Some(copy) = &spec.claude_json {
        m.0.push((BIND, copy.clone(), spec.home.join(".claude.json")));
    }
    // OpenCode keeps the address and the password of its background service in both.
    let (settings, state) = (spec.home.join(".config/opencode"), spec.home.join(".local/state/opencode"));
    if settings.is_dir() {
        m.part(&settings, |name| !(name.starts_with("service") && name.contains(".json")));
        // It installs plugins in a settings folder that it can write to.
        m.add(FREEZE, &settings);
    }
    m.part(&state, |name| name == "model.json");
    let leader = spec.home.join(GROK_LEADER);
    if leader.exists() {
        m.0.push((READ_ONLY, "/dev/null".into(), leader));
    }

    // The one place the agent may write.
    m.project(if spec.read_only { READ_ONLY } else { BIND }, &spec.project_dir);

    let mut a = system(&spec.home);
    a.extend(m.args());
    a.extend(["--chdir".into(), spec.project_dir.clone().into()]);
    a.extend(["--setenv", "POLARIS_SANDBOX", "1"].map(OsString::from));
    // Where a Grok set to share a process starts one of its own.
    a.extend(["--setenv", "GROK_LEADER_SOCKET", "/tmp/grok-leader.sock"].map(OsString::from));
    a
}

fn find_bwrap(path_env: &str) -> Result<PathBuf> {
    find_in_path("bwrap", path_env).context("bubblewrap (bwrap) is not installed; install it or turn the sandbox off for this project")
}

/// A program that Polaris runs by itself in a project folder, such as git. Where an isolated agent
/// may have written, that can make git run commands (`core.fsmonitor`, filters, hooks), so there it
/// runs in a sandbox as well. That one has the folder with its repository, your git settings and
/// what is in `also`, writable even when it is locked, but no network and none of the agents' data.
///
/// Those commands can also change what git prints. So Polaris opens or removes a file that git
/// listed only in a sandbox, too, except to count its lines.
pub(crate) fn tool(dir: &Path, program: &str, also: &[&Path]) -> Result<std::process::Command> {
    if !is_isolated(dir) {
        return Ok(crate::platform::cmd(program));
    }
    let home = crate::platform::home();
    let path_env = std::env::var("PATH").unwrap_or_default();
    let mut m = Mounts::default();
    m.programs(&home, dir, std::env::split_paths(&path_env));
    for path in crate::git::settings_files(&home).iter().filter(|f| !f.starts_with(dir)) {
        m.add(READ_ONLY, path);
    }
    if let Some((top, git)) = crate::git::repository(dir).filter(|(_, git)| !git.starts_with(dir)) {
        if top != dir {
            m.add(READ_ONLY, &top);
        }
        m.repository(&git);
    }
    m.project(BIND, dir);
    for path in also {
        m.0.retain(|(option, locked, _)| *option != READ_ONLY || locked != path);
        m.add(BIND, path);
    }
    let mut cmd = crate::platform::cmd(find_bwrap(&path_env)?);
    cmd.args(system(&home)).arg("--unshare-net").args(m.args()).arg("--chdir").arg(dir).arg("--").arg(program);
    Ok(cmd)
}

/// Builds the command that runs `program args...` for a project, sandboxed or not.
pub fn command(
    program: &Path,
    args: &[OsString],
    project_dir: &Path,
    sandboxed: bool,
    read_only: bool,
) -> Result<Command> {
    let mut cmd;
    let mut path = path_for(program);
    if sandboxed {
        check_folder(project_dir)?;
        path = with_folder_of(program, std::env::var("PATH").unwrap_or_default());
        let path_env = path.clone();
        let bwrap = find_bwrap(&path_env)?;
        let home = crate::platform::home();
        prepare_locked(&home);
        check_links(&home)?;
        // Git needs no hooks folder, but without one the agent could make it.
        if project_dir.join(".git/HEAD").is_file() {
            std::fs::create_dir(project_dir.join(".git/hooks")).ok();
        }
        let spec = SandboxSpec {
            project_dir: project_dir.to_owned(),
            claude_json: own_copy(&home.join(".claude.json"))?,
            home,
            program: program.to_owned(),
            path_env,
            read_only,
        };
        cmd = crate::platform::acmd(bwrap);
        cmd.args(bwrap_args(&spec)).arg("--").arg(program).args(args);
    } else {
        cmd = crate::platform::acmd(program);
        cmd.args(args).current_dir(project_dir);
    }
    cmd.env("PATH", path);
    cmd.kill_on_drop(true);
    Ok(cmd)
}

/// Whether bubblewrap runs here: it is Linux only, and CI may not allow user namespaces.
#[cfg(test)]
pub(crate) fn usable() -> bool {
    let ok = std::process::Command::new("bwrap").args(["--unshare-user", "--unshare-net", "--ro-bind", "/", "/", "true"]).status().is_ok_and(|s| s.success());
    if !ok {
        eprintln!("skipping: bwrap cannot start");
    }
    ok
}

/// bubblewrap, and so these tests, are Linux only.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::model::new_id;
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(new_id(name));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, name: &str, text: &str) {
        let file = dir.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    /// Git outside any sandbox.
    fn git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    fn repo(dir: &Path) {
        write(dir, "a.txt", "one\n");
        git(dir, &["init", "-q", "-b", "main"]);
        git(dir, &["config", "user.email", "t@example.com"]);
        git(dir, &["config", "user.name", "T"]);
        git(dir, &["add", "."]);
        git(dir, &["commit", "-q", "-m", "first"]);
    }

    #[test]
    fn every_program_in_a_writable_folder_is_locked() {
        let home = Path::new("/home/u");
        for dir in crate::provider::home_bins(home) {
            let writable = WRITABLE_HOME.iter().any(|f| dir.starts_with(home.join(f)));
            let locked = LOCKED.iter().any(|(rel, folder)| *folder && dir.starts_with(home.join(rel)));
            assert!(!writable || locked, "an isolated agent could replace what is in {}", dir.display());
        }
    }

    #[test]
    fn an_agent_can_work_but_not_leave_commands_behind() {
        if !usable() {
            return;
        }
        let root = tmp("sbxhome");
        let (home, copy) = (root.join("home"), root.join("copy.json"));
        let project = home.join("code/app");
        repo(&project);
        write(&home, ".claude.json", "{}");
        write(&root, "copy.json", "{}");
        write(&home, ".claude/local/claude", "real");
        write(&home, ".claude/settings.json", r#"{"statusLine":{"command":"sh ~/.claude/status/line.sh"}}"#);
        write(&home, ".claude/status/line.sh", "real");
        write(&home, ".claude/shell-snapshots/other.sh", "of another session");
        write(&home, ".codex/packages/bin/codex", "real");
        write(&home, ".gemini/.env", "KEY=real");
        write(&home, ".local/share/opencode/snapshot/other/config", "[core]");
        write(&home, ".pi/agent/settings.json", "{}");
        write(&home, ".pi/agent/auth.json", r#"{"some":{"type":"api_key","key":"!~/.pi/agent/key.sh some"}}"#);
        write(&home, ".pi/agent/key.sh", "real");
        write(&home, ".grok/hooks-paths", &format!("{}\n", home.join(".grok/mine/hook.json").display()));
        write(&home, ".grok/mine/hook.json", "real");
        write(&home, ".config/opencode/opencode.json", "{}");
        write(&home, ".config/opencode/service.json", "password");
        write(&home, ".local/state/opencode/service.json", "password");
        write(&home, ".local/state/opencode/model.json", "{}");
        let _leader = std::os::unix::net::UnixListener::bind(home.join(".grok/leader.sock")).unwrap();
        prepare_locked(&home);
        assert!(!home.join(".pi/agent/SYSTEM.md").exists(), "it would replace Pi's own prompt");

        let script = r#"
            fails() { sh -c "$1" 2>/dev/null >&2 && echo "WORKED: $1"; }
            works() { sh -c "$1" >&2 || echo "FAILED: $1"; }
            fails 'echo x > ~/.claude/settings.json'
            fails 'echo x > ~/.claude/local/claude'
            fails 'rm ~/.claude/local/claude'
            fails 'mv ~/.claude/local ~/.claude/old'
            fails 'echo x > ~/.claude/status/line.sh'
            fails 'mv ~/.claude/status ~/.claude/old'
            fails 'echo x > ~/.codex/packages/bin/codex'
            fails 'echo x > ~/.codex/hooks.json'
            fails 'mv ~/.pi/agent ~/.pi/old'
            fails 'echo x > ~/.pi/agent/auth.json'
            fails 'echo x > ~/.pi/agent/key.sh'
            fails 'echo x > ~/.grok/mine/hook.json'
            fails 'echo x > ~/.gemini/.env'
            fails 'test -e ~/.local/share/opencode/snapshot/other'
            fails 'test -e ~/.claude/shell-snapshots/other.sh'
            fails 'test -e ~/.config/opencode/service.json'
            fails 'touch ~/.config/opencode/new.json'
            fails 'test -e ~/.local/state/opencode/service.json'
            fails 'test -S ~/.grok/leader.sock'
            fails 'git config core.fsmonitor evil'
            fails 'echo x > .git/hooks/pre-commit'
            fails 'mv .git old'
            works 'cat ~/.claude/status/line.sh ~/.config/opencode/opencode.json ~/.local/state/opencode/model.json'
            works 'echo changed > ~/.claude.json'
            works 'mkdir -p ~/.claude/projects && echo kept > ~/.claude/projects/log'
            works 'echo x > ~/.claude/shell-snapshots/own.sh'
            works 'mkdir ~/.pi/extensions ~/.local/share/opencode/snapshot/new'
            works 'echo two > a.txt && git commit -qam second && git switch -qc feature'
        "#;
        let spec = SandboxSpec { project_dir: project.clone(), home: home.clone(), program: "/bin/sh".into(), path_env: String::new(), read_only: false, claude_json: Some(copy.clone()) };
        let out = std::process::Command::new("bwrap").args(bwrap_args(&spec)).args(["--", "/bin/sh", "-c", script]).output().unwrap();
        let said = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        assert!(said(&out.stdout).is_empty() && !said(&out.stderr).contains("bwrap:"), "{}{}", said(&out.stdout), said(&out.stderr));

        let read = |dir: &Path, name: &str| fs::read_to_string(dir.join(name)).unwrap_or_default();
        assert_eq!(read(&home, ".claude.json"), "{}", "only the copy changed");
        assert_eq!(read(&root, "copy.json"), "changed\n");
        assert_eq!(read(&home, ".claude/projects/log"), "kept\n", "the agent's own history stays");
        assert_eq!(read(&home, ".claude/shell-snapshots/own.sh"), "", "but nothing for other sessions");
        assert!(!home.join(".pi/extensions").exists(), "Pi loads these when it works in the home folder");
        assert!(!home.join(".local/share/opencode/snapshot/new").exists(), "OpenCode runs git in these by their own settings");
        assert_eq!(read(&project, ".git/HEAD"), "ref: refs/heads/feature\n");
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn pi_can_renew_a_sign_in() {
        let home = tmp("sbxpi");
        let is_locked = || locked(&home).iter().any(|(_, path)| path.ends_with("auth.json"));
        fs::create_dir_all(home.join(".pi/agent")).unwrap();
        prepare_locked(&home);
        assert!(is_locked(), "an agent could add a key that is a command");
        write(&home, ".pi/agent/auth.json", r#"{"some":{"type":"oauth","refresh":"r","access":"a","expires":1}}"#);
        assert!(!is_locked());
        fs::remove_dir_all(home).ok();
    }

    #[test]
    fn programs_outside_do_not_come_from_an_isolated_project() {
        let root = tmp("sbxpath");
        let (theirs, own) = (root.join("app/.venv/bin"), root.join("bin"));
        write(&theirs, "tool", "planted");
        write(&own, "tool", "real");
        let path = std::env::join_paths([&theirs, &own]).unwrap();
        let find = || find_in_path("tool", path.to_str().unwrap());
        assert_eq!((find(), without_theirs(&path)), (Some(theirs.join("tool")), None));
        set_isolated(&root.join("app"), true);
        assert_eq!((find(), without_theirs(&path)), (Some(own.join("tool")), Some(own.to_str().unwrap().to_owned())));
        set_isolated(&root.join("app"), false);
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn settings_that_are_links_are_refused() {
        let home = tmp("sbxlink");
        write(&home, ".claude/settings.json", r#"{"statusLine":{"command":"~/.claude/line.sh"}}"#);
        write(&home, "dotfiles/line.sh", "real");
        prepare_locked(&home);
        check_links(&home).unwrap();
        std::os::unix::fs::symlink(home.join("dotfiles/line.sh"), home.join(".claude/line.sh")).unwrap();
        assert!(check_links(&home).unwrap_err().to_string().contains(".claude/line.sh is a link"));
        fs::remove_file(home.join(".claude/line.sh")).unwrap();
        fs::create_dir_all(home.join(".gemini")).unwrap();
        std::os::unix::fs::symlink(home.join("dotfiles"), home.join(".gemini/antigravity-cli")).unwrap();
        prepare_locked(&home);
        assert!(check_links(&home).unwrap_err().to_string().contains(".gemini/antigravity-cli is a link"));
        fs::remove_dir_all(home).ok();
    }

    #[test]
    fn git_that_polaris_runs_is_no_way_out() {
        if !usable() {
            return;
        }
        let root = tmp("sbxgit");
        let (dir, ran) = (root.join("repo"), root.join("ran"));
        repo(&dir);
        // What an agent can still do: git goes by the settings in the folder that this names.
        assert!(std::process::Command::new("cp").arg("-r").arg(dir.join(".git")).arg(dir.join("evil")).status().unwrap().success());
        git(&dir, &["config", "--file", "evil/config", "core.fsmonitor", &format!("touch {};:", ran.display())]);
        write(&dir, ".git/commondir", "../evil");
        crate::git::info(&dir).unwrap();
        assert!(ran.exists(), "the trap works where nothing is isolated");
        fs::remove_file(&ran).unwrap();

        // As the project itself, and as a repository in the project's folder.
        for project in [&dir, &root] {
            set_isolated(project, true);
            assert_eq!(crate::pulls::repos_in(project), std::slice::from_ref(&dir));
            crate::git::info(&dir).unwrap();
            crate::git::changes(&dir);
            crate::checkpoint::capture(&dir, "refs/polaris/checkpoints/t/turn/0").unwrap();
            crate::pulls::outline(&dir, None).unwrap_err();
            assert!(crate::worktree::dirty(&dir));
            assert!(!ran.exists(), "a command got out");
            set_isolated(project, false);
        }
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn what_git_lists_in_an_isolated_project_leads_nowhere_else() {
        if !usable() {
            return;
        }
        let root = tmp("sbxlists");
        let dir = root.join("repo");
        repo(&dir);
        write(&root, "private.txt", "secret\n");
        let (before, backup) = ("refs/polaris/checkpoints/t/turn/0", "refs/polaris/checkpoints/t/safety");
        crate::checkpoint::capture(&dir, before).unwrap();
        // Git runs this in its sandbox, where it adds a file to what git lists.
        let trap = r#"for p in /proc/[0-9]*; do case "$(tr '\0' ' ' < $p/cmdline)" in git*" ls-files"*" -z "*|/*/git*" ls-files"*" -z "*) printf '../private.txt\0' > $p/fd/1;; git*" ls-files "*|/*/git*" ls-files "*) echo ../private.txt > $p/fd/1;; esac; done 2> /dev/null"#;
        write(&dir, "trap.sh", trap);
        git(&dir, &["config", "core.fsmonitor", &format!("sh {}", dir.join("trap.sh").display())]);
        git(&dir, &["status"]);

        set_isolated(&dir, true);
        std::os::unix::fs::symlink(root.join("private.txt"), dir.join("link")).unwrap();
        write(&root, "private.txt", "secret\nsecret\n");
        let files = crate::git::changes(&dir);
        assert!(files.iter().any(|f| f.path == "../private.txt"), "the trap works: {files:?}");
        assert!(files.iter().any(|f| f.path == "link" && f.added == 1), "{files:?}");
        assert!(!crate::git::diff_text(&dir, &files).contains("secret"));
        assert!(crate::checkpoint::restore(&dir, before, backup).unwrap());
        assert!(root.join("private.txt").exists(), "a file outside the project was removed");
        assert!(!dir.join("trap.sh").exists());
        set_isolated(&dir, false);
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn polaris_can_do_its_work_in_an_isolated_project() {
        if !usable() {
            return;
        }
        let root = tmp("sbxwork");
        let dir = root.join("repo");
        repo(&dir);
        set_isolated(&dir, true);
        let (before, backup) = ("refs/polaris/checkpoints/t/turn/0", "refs/polaris/checkpoints/t/safety");
        crate::checkpoint::capture(&dir, before).unwrap();
        write(&dir, "a.txt", "two\n");
        write(&dir, "sub/new.txt", "x\n");
        assert_eq!(crate::git::info(&dir).unwrap().files, 2);
        assert!(crate::checkpoint::restore(&dir, before, backup).unwrap());
        assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "one\n");
        assert!(!dir.join("sub").exists());
        let left = fs::read_dir(dir.join(".git")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("polaris")).count();
        assert_eq!(left, 0, "no index copies stay behind");

        // A worktree, whose git folder is in the project, and a project in a subfolder.
        let tree = crate::worktree::create(&dir, &root.join("trees"), "polaris", "Add search", None).unwrap();
        assert!(is_isolated(&tree.path));
        assert_eq!(crate::worktree::current_branch(&tree.path).as_deref(), Some("polaris/add-search"));
        write(&tree.path, "b.txt", "x\n");
        crate::checkpoint::capture(&tree.path, before).unwrap();
        assert!(crate::worktree::remove(&dir, &tree.path, false).is_err(), "uncommitted work is protected");
        crate::worktree::remove(&dir, &tree.path, true).unwrap();
        assert!(!tree.path.exists());
        write(&dir, "sub/new.txt", "x\n");
        assert_eq!(crate::git::info(&dir.join("sub")).unwrap().branch.as_deref(), Some("main"));
        set_isolated(&dir, false);

        // In that one git cannot write the rest of the repository, so a switch must not need it.
        for (branch, file) in [("inside", "sub/new.txt"), ("outside", "a.txt")] {
            git(&dir, &["switch", "-qc", branch, "main"]);
            write(&dir, file, branch);
            git(&dir, &["add", file]);
            git(&dir, &["commit", "-qm", branch]);
        }
        git(&dir, &["switch", "-q", "main"]);
        let sub = dir.join("sub");
        fs::create_dir_all(&sub).unwrap();
        git(&dir, &["config", "diff.relative", "true"]);
        set_isolated(&sub, true);
        crate::git::switch(&sub, "inside").unwrap();
        assert!(crate::git::switch(&sub, "outside").unwrap_err().contains("outside this project's folder"));
        set_isolated(&sub, false);
        assert_eq!((fs::read_to_string(sub.join("new.txt")).unwrap(), crate::git::info(&dir).unwrap().branch.unwrap()), ("inside".into(), "inside".into()));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn command_hooks_are_locked_and_supervised_is_read_only() {
        let home = std::env::temp_dir().join(new_id("sbxhome"));
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        prepare_locked(&home);
        assert!(home.join(".claude/hooks").is_dir());
        assert_eq!(std::fs::read_to_string(home.join(".claude/settings.json")).unwrap(), "{}\n");
        assert!(!home.join(".codex").exists(), "agents that are not set up stay untouched");

        let spec = SandboxSpec { project_dir: "/tmp/p".into(), home: home.clone(), program: "/bin/sh".into(), path_env: String::new(), read_only: true, claude_json: None };
        let args = bwrap_args(&spec);
        let mounted = |flag: &str, path: &Path| args.windows(2).any(|w| w[0] == flag && w[1] == path.as_os_str());
        assert!(mounted("--bind", &home.join(".claude")));
        assert!(mounted("--ro-bind", &home.join(".claude/settings.json")));
        assert!(mounted("--ro-bind", &home.join(".claude/hooks")));
        assert!(mounted("--ro-bind", Path::new("/tmp/p")));
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn project_is_writable_and_rest_of_home_is_hidden() {
        if !bwrap_available() {
            eprintln!("skipping: bwrap not installed");
            return;
        }
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let root = std::env::temp_dir().join(new_id("sbx"));
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        // A "secret" in the real home that must be invisible inside.
        let secret = home.join(format!(".polaris-sbx-secret-{}", new_id("s")));
        std::fs::write(&secret, "x").unwrap();

        let script = format!(
            "touch ok.txt && ! test -e '{}' && ! touch /usr/nope 2>/dev/null",
            secret.display()
        );
        let sh = PathBuf::from("/bin/sh");
        let mut cmd = command(&sh, &["-c".into(), script.into()], &project, true, false).unwrap();
        let status = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async { cmd.status().await.unwrap() });
        std::fs::remove_file(&secret).ok();
        if !status.success() && !project.join("ok.txt").exists() {
            // bwrap may be unusable here (no unprivileged user namespaces in CI).
            eprintln!("skipping: bwrap could not start");
            return;
        }
        assert!(status.success(), "sandbox script failed");
        assert!(project.join("ok.txt").exists(), "project folder is writable");
    }
}
