//! A project's actions (the Electron app's project scripts, `projectScripts.ts` and
//! `ProjectSetupScriptRunner.ts`): commands kept with the project that run in its folder with a
//! click or a shortcut. One of them can run by itself when a thread gets a worktree.
//!
//! A repository can offer some in its `t3.json`. They are only ever offered: nothing from that
//! file runs, or is kept, until the user takes it into the project.

use crate::keywords::Combo;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use tokio::sync::mpsc::UnboundedSender;

/// The file a repository offers its actions in.
pub const FILE: &str = "t3.json";
/// More than this is no such file.
const FILE_LIMIT: u64 = 256 * 1024;
/// So many actions the file may hold; one with more is not taken, as in the Electron app.
const FILE_MOST: usize = 50;
const ID_LIMIT: usize = 24;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Icon {
    #[default]
    Play,
    Test,
    Lint,
    Configure,
    Build,
    Debug,
}

impl Icon {
    pub const ALL: [Icon; 6] = [Icon::Play, Icon::Test, Icon::Lint, Icon::Configure, Icon::Build, Icon::Debug];

    pub fn label(self) -> &'static str {
        match self {
            Icon::Play => "Play",
            Icon::Test => "Test",
            Icon::Lint => "Lint",
            Icon::Configure => "Configure",
            Icon::Build => "Build",
            Icon::Debug => "Debug",
        }
    }

    /// The name of its picture.
    pub fn glyph(self) -> &'static str {
        match self {
            Icon::Play => "play",
            Icon::Test => "flask-conical",
            Icon::Lint => "list-checks",
            Icon::Configure => "wrench",
            Icon::Build => "hammer",
            Icon::Debug => "bug",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Script {
    pub id: String,
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub icon: Icon,
    /// Runs by itself when a thread of the project gets a worktree.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub setup: bool,
    /// With `setup`: the agent starts once it is through.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wait: bool,
    /// A page the command serves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Opens that page when the action runs.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open_url: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<Combo>,
}

impl Script {
    /// Trims what was typed. The error says what is missing.
    pub fn checked(mut self) -> Result<Script, &'static str> {
        self.name = self.name.split_whitespace().collect::<Vec<_>>().join(" ");
        self.command = self.command.trim().to_owned();
        self.url = self.url.map(|u| u.trim().to_owned()).filter(|u| !u.is_empty());
        if self.name.is_empty() {
            return Err("Name is required.");
        }
        if self.command.is_empty() {
            return Err("Command is required.");
        }
        if self.url.as_deref().is_some_and(|u| address(u).is_none()) {
            return Err("The preview URL must start with http:// or https://.");
        }
        self.wait &= self.setup;
        self.open_url &= self.url.is_some();
        Ok(self)
    }

    /// "Install (setup)".
    pub fn title(&self) -> String {
        if self.setup { format!("{} (setup)", self.name) } else { self.name.clone() }
    }
}

/// An id for a new action, made of its name.
pub fn next_id(name: &str, taken: &[Script]) -> String {
    let words: Vec<String> = name.to_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_owned).collect();
    let mut base: String = words.join("-").chars().take(ID_LIMIT).collect();
    base.truncate(base.trim_end_matches('-').len());
    if base.is_empty() {
        base = "script".into();
    }
    let free = |id: &str| !taken.iter().any(|s| s.id == id);
    if free(&base) {
        return base;
    }
    (2..).map(|n| format!("{base}-{n}")).find(|id| free(id)).unwrap_or(base)
}

/// The action a click on the card runs: the one that ran last, else the first that is not for
/// setting up a worktree.
pub fn primary<'a>(scripts: &'a [Script], last: Option<&str>) -> Option<&'a Script> {
    scripts.iter().find(|s| Some(s.id.as_str()) == last).or_else(|| scripts.iter().find(|s| !s.setup)).or_else(|| scripts.first())
}

/// Whether a command can leave the shell in another folder than it began in.
pub fn moves(command: &str) -> bool {
    static MOVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(?:cd|chdir|pushd|popd|sl|(?:set|push|pop)-location)\b").unwrap());
    MOVE.is_match(command)
}

/// The action that sets a new worktree up.
pub fn setup(scripts: &[Script]) -> Option<&Script> {
    scripts.iter().find(|s| s.setup)
}

/// JSON with comments and trailing commas, as plain JSON.
pub(crate) fn plain_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        if quoted {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => quoted = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                quoted = true;
                out.push(c);
            }
            ('/', Some('/')) => while chars.next_if(|c| *c != '\n').is_some() {},
            ('/', Some('*')) => {
                chars.next();
                let mut star = false;
                for c in chars.by_ref() {
                    if star && c == '/' {
                        break;
                    }
                    star = c == '*';
                }
            }
            ('}' | ']', _) => {
                let kept = out.trim_end().len();
                if out[..kept].ends_with(',') {
                    out.truncate(kept - 1);
                }
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

/// The actions a `t3.json` offers. A file that is wrong anywhere offers none.
pub fn parse_file(text: &str) -> Vec<Script> {
    #[derive(Deserialize)]
    struct File {
        #[serde(default)]
        scripts: Vec<Offer>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Offer {
        name: String,
        command: String,
        #[serde(default)]
        icon: Icon,
        #[serde(default)]
        run_on_worktree_create: bool,
        #[serde(rename = "async", default = "yes")]
        beside: bool,
        preview_url: Option<String>,
        #[serde(default)]
        auto_open_preview: bool,
    }
    fn yes() -> bool {
        true
    }
    let Ok(file) = serde_json::from_str::<File>(&plain_json(text.trim_start_matches('\u{feff}'))) else { return vec![] };
    if file.scripts.len() > FILE_MOST {
        return vec![];
    }
    let made = file.scripts.into_iter().map(|o| {
        Script { id: String::new(), name: o.name, command: o.command, icon: o.icon, setup: o.run_on_worktree_create, wait: !o.beside, url: o.preview_url, open_url: o.auto_open_preview, shortcut: None }.checked()
    });
    made.collect::<Result<_, _>>().unwrap_or_default()
}

/// Reads the actions offered in a folder's `t3.json`.
pub fn read_file(dir: &Path) -> Vec<Script> {
    let path = dir.join(FILE);
    match std::fs::metadata(&path) {
        Ok(m) if m.is_file() && m.len() <= FILE_LIMIT => std::fs::read_to_string(path).map(|text| parse_file(&text)).unwrap_or_default(),
        _ => vec![],
    }
}

/// Those of the file the project does not have, by name or command.
pub fn importable<'a>(offered: &'a [Script], scripts: &[Script]) -> Vec<&'a Script> {
    offered.iter().filter(|o| !scripts.iter().any(|s| s.command == o.command || s.name.to_lowercase() == o.name.to_lowercase())).collect()
}

/// Where an action runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// The project's folder.
    pub root: PathBuf,
    /// The thread's worktree, when it has one: the action runs there.
    pub worktree: Option<PathBuf>,
}

impl Place {
    pub fn dir(&self) -> &Path {
        self.worktree.as_ref().unwrap_or(&self.root)
    }

    /// What the command finds in its environment: the names the Electron app uses, so that a
    /// repository's scripts work in both.
    pub fn env(&self) -> Vec<(&'static str, &Path)> {
        let mut env = vec![("T3CODE_PROJECT_ROOT", self.root.as_path())];
        env.extend(self.worktree.as_deref().map(|w| ("T3CODE_WORKTREE_PATH", w)));
        env
    }
}

/// The command, for the wrappers below: as a variable it needs no quoting.
#[cfg(windows)]
const COMMAND: &str = "POLARIS_ACTION";
#[cfg(windows)]
const IN_WINDOW: &str = "$c = $env:POLARIS_ACTION; Remove-Item Env:POLARIS_ACTION; Write-Host \"PS $(Get-Location)> $c\"; . ([scriptblock]::Create($c))";
/// Errors come as their message alone: PowerShell 5.1 puts lines about where they arose under
/// each, and wraps those of programs the same way. Without an exit code, how the last statement
/// went decides.
#[cfg(windows)]
const TO_THE_END: &str = "$c = $env:POLARIS_ACTION; Remove-Item Env:POLARIS_ACTION; [Console]::OutputEncoding = New-Object Text.UTF8Encoding $false; $global:LASTEXITCODE = $null; $global:PolarisOk = $false; \
    & ([scriptblock]::Create(\"$c`n`$global:PolarisOk = `$?\")) 2>&1 | ForEach-Object { if ($_ -is [Management.Automation.ErrorRecord]) { [Console]::Error.WriteLine(\"$_\") } else { $_ } }; \
    if ($null -ne $LASTEXITCODE) { exit $LASTEXITCODE } elseif ($PolarisOk) { exit 0 } else { exit 1 }";

/// PowerShell 7 where it is installed: 5.1 knows no `&&`.
#[cfg(windows)]
pub(crate) fn powershell() -> PathBuf {
    let path = std::env::var("PATH").unwrap_or_default();
    let own = || std::env::var_os("SystemRoot").map(|r| Path::new(&r).join(r"System32\WindowsPowerShell\v1.0\powershell.exe")).filter(|p| p.is_file());
    crate::sandbox::find_in_path("pwsh.exe", &path).or_else(own).unwrap_or_else(|| "powershell.exe".into())
}

/// Runs the command in the user's shell in a terminal, which then stays open with that shell.
/// `$0` is the shell, then the folder, the project's folder, the worktree or nothing, the command.
#[cfg(not(any(windows, all(target_os = "macos", not(test)))))]
const IN_TERMINAL: &str = r#"trap : INT
cd "$1" || exit
T3CODE_PROJECT_ROOT=$2; export T3CODE_PROJECT_ROOT
if [ -n "$3" ]; then T3CODE_WORKTREE_PATH=$3; export T3CODE_WORKTREE_PATH; fi
printf '$ %s\n' "$4"
"$0" -i -c "$4"
exec "$0""#;

#[cfg(not(windows))]
fn shell() -> String {
    std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into())
}

/// What Terminal.app types into a new window.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn typed(place: &Place, command: &str) -> String {
    let quote = |p: &Path| crate::remote::quote(&p.to_string_lossy());
    let env: Vec<String> = place.env().into_iter().map(|(name, value)| format!("{name}={}", quote(value))).collect();
    format!("cd {} && export {}\n{command}", quote(place.dir()), env.join(" "))
}

/// Runs a command in a terminal window of its own, in the project's folder. The window stays
/// when the command is done.
pub fn open(place: &Place, command: &str) -> std::io::Result<()> {
    if !place.dir().is_dir() {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, format!("{} is not there", place.dir().display())));
    }
    #[cfg(windows)]
    let mut c = {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        // `start` gives the window a console of its own. Started from here, PowerShell would get
        // this program's input and output: redirected ones leave the window empty, or end it.
        // `start` looks in the folder first, which is the repository's: so a whole path.
        let script: Vec<u8> = IN_WINDOW.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut c = std::process::Command::new("cmd.exe");
        c.raw_arg(format!("/d /c start \"\" \"{}\" -NoLogo -NoExit -EncodedCommand {}", powershell().display(), crate::attachment::base64(&script)));
        c.current_dir(place.dir()).envs(place.env()).env(COMMAND, command).creation_flags(NO_WINDOW);
        c
    };
    #[cfg(target_os = "macos")]
    let mut c = {
        let mut c = crate::platform::cmd("osascript");
        c.args(["-e", "on run argv", "-e", "tell application \"Terminal\"", "-e", "activate", "-e", "do script (item 1 of argv)", "-e", "end tell", "-e", "end run"]).arg(typed(place, command));
        c
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let mut c = {
        let path = std::env::var("PATH").unwrap_or_default();
        let has = |t: &str| crate::sandbox::find_in_path(t, &path).is_some() || Path::new(t).is_file();
        let (terminal, before) = crate::setup::choose_terminal(std::env::var("TERMINAL").ok().as_deref(), has)
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no terminal found. Set $TERMINAL to yours"))?;
        let mut c = crate::platform::cmd(terminal);
        // All as arguments: a terminal that is running already opens the window with its own
        // environment and folder.
        c.args(before).args(["sh", "-c", IN_TERMINAL]).arg(shell()).arg(place.dir()).arg(&place.root).arg(place.worktree.as_deref().unwrap_or(Path::new(""))).arg(command);
        // Polaris runs through XWayland; give the terminal the real session back.
        if std::env::var_os("WAYLAND_DISPLAY").is_none()
            && let Some(d) = std::env::var_os("POLARIS_WAYLAND_DISPLAY")
        {
            c.env("WAYLAND_DISPLAY", d);
        }
        c
    };
    let mut child = c.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Stops a command and what it started when it is dropped before its end.
struct Tree(Option<u32>);

impl Drop for Tree {
    fn drop(&mut self) {
        let Some(id) = self.0 else { return };
        let mut c = if cfg!(windows) {
            let mut c = crate::platform::cmd("taskkill");
            c.args(["/T", "/F", "/PID", &id.to_string()]);
            c
        } else {
            // `-id` is the process group made for the command.
            let mut c = crate::platform::cmd("kill");
            c.args(["-TERM", "--", &format!("-{id}")]);
            c
        };
        let quiet = std::process::Stdio::null;
        if let Ok(mut child) = c.stdin(quiet()).stdout(quiet()).stderr(quiet()).spawn() {
            std::thread::spawn(move || child.wait());
        }
    }
}

/// Runs a command out of sight to its end, sending each line it prints. Dropped before that,
/// it stops the command and what it started. The error is a short word for how it failed.
pub async fn run(place: &Place, command: &str, lines: UnboundedSender<String>) -> Result<(), String> {
    use std::process::Stdio;
    #[cfg(windows)]
    let mut c = {
        let mut c = crate::platform::acmd(powershell());
        c.args(["-NoLogo", "-NonInteractive", "-Command", TO_THE_END]).env(COMMAND, command);
        c
    };
    #[cfg(not(windows))]
    let mut c = {
        // A login shell: it knows the tools the user's terminal knows.
        let mut c = crate::platform::acmd(shell());
        c.args(["-l", "-c", command]).process_group(0);
        c
    };
    c.current_dir(place.dir()).envs(place.env()).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("could not start: {e}"))?;
    let mut tree = Tree(child.id());
    let (out, err) = (child.stdout.take(), child.stderr.take());
    let more = lines.clone();
    let mut said = std::pin::pin!(async {
        tokio::join!(
            async { if let Some(o) = out { crate::setup::forward(o, lines).await } },
            async { if let Some(e) = err { crate::setup::forward(e, more).await } },
        );
    });
    let mut all_said = false;
    let status = {
        let mut end = std::pin::pin!(child.wait());
        loop {
            tokio::select! {
                status = &mut end => break status,
                () = &mut said, if !all_said => all_said = true,
            }
        }
    };
    tree.0 = None;
    // The last lines are still on their way. Something it left running may keep the pipe open.
    if !all_said {
        tokio::time::timeout(std::time::Duration::from_secs(1), said).await.ok();
    }
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(s.code().map_or_else(|| "stopped".to_owned(), |code| format!("exit code {code}"))),
        Err(e) => Err(e.to_string()),
    }
}

/// The host and port of a web address. `None`: it is none.
fn address(url: &str) -> Option<(String, u16)> {
    let lower = url.to_ascii_lowercase();
    let (rest, port) = lower.strip_prefix("http://").map(|r| (r, 80)).or_else(|| lower.strip_prefix("https://").map(|r| (r, 443)))?;
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit('@').next()?;
    let (name, own) = match host.strip_prefix('[') {
        Some(six) => six.split_once(']').map(|(name, own)| (name, own.strip_prefix(':')))?,
        None => host.split_once(':').map_or((host, None), |(name, own)| (name, Some(own))),
    };
    let port = match own {
        Some(own) => own.parse().ok()?,
        None => port,
    };
    (!name.is_empty() && !name.contains(char::is_whitespace)).then(|| (name.to_owned(), port))
}

/// Waits until something answers at a web address, as long as `limit`: a server that was just
/// started takes a moment. `false`: nothing did. It blocks its thread.
pub fn answers(url: &str, limit: std::time::Duration) -> bool {
    use std::net::{TcpStream, ToSocketAddrs};
    use std::time::Duration;
    let Some(at) = address(url) else { return false };
    let since = std::time::Instant::now();
    loop {
        let mut found = (at.0.as_str(), at.1).to_socket_addrs().into_iter().flatten();
        if found.any(|a| TcpStream::connect_timeout(&a, Duration::from_secs(1)).is_ok()) {
            return true;
        }
        if since.elapsed() >= limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(300).min(limit));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn script(id: &str, setup: bool) -> Script {
        Script { id: id.into(), name: id.into(), command: format!("run {id}"), setup, ..Default::default() }
    }

    #[test]
    fn an_id_is_made_of_the_name_and_taken_once() {
        assert_eq!(next_id("Run the Tests!", &[]), "run-the-tests");
        assert_eq!(next_id("  ", &[]), "script");
        assert_eq!(next_id("Prüfen", &[]), "pr-fen");
        let taken = [script("test", false), script("test-2", false)];
        assert_eq!(next_id("Test", &taken), "test-3");
        assert_eq!(next_id("a very long name for an action", &[]), "a-very-long-name-for-an");
    }

    #[test]
    fn the_card_runs_the_action_that_ran_last() {
        let all = [script("install", true), script("dev", false), script("test", false)];
        let id = |last| primary(&all, last).map(|s| s.id.as_str());
        assert_eq!(id(None), Some("dev"), "one for setting up is not the first choice");
        assert_eq!(id(Some("test")), Some("test"));
        assert_eq!(id(Some("gone")), Some("dev"));
        assert_eq!(primary(&all[..1], None).map(|s| s.id.as_str()), Some("install"));
        assert_eq!(primary(&[], None), None);
        assert_eq!(setup(&all).map(|s| s.id.as_str()), Some("install"));
        assert_eq!(setup(&all[1..]), None);
    }

    #[test]
    fn what_was_typed_is_checked() {
        let typed = Script { name: " Dev  server ".into(), command: " bun dev\n".into(), url: Some("  ".into()), open_url: true, wait: true, ..Default::default() };
        let made = typed.clone().checked().unwrap();
        assert_eq!((made.name.as_str(), made.command.as_str(), made.url), ("Dev server", "bun dev", None));
        assert!(!made.wait && !made.open_url, "nothing to wait for, no page to open");
        assert_eq!(Script { name: " ".into(), ..typed.clone() }.checked(), Err("Name is required."));
        assert_eq!(Script { command: "\n".into(), ..typed.clone() }.checked(), Err("Command is required."));
        assert!(Script { url: Some("file:///etc/passwd".into()), ..typed }.checked().is_err());
    }

    #[test]
    fn a_repository_offers_actions_in_its_file() {
        let text = r#"{
            // comments and trailing commas are fine
            "$schema": "https://t3.codes/schema/t3.json", /* so
            is this */ "iconPath": "logo.svg",
            "scripts": [
                { "name": " Install ", "command": "bun i // not a comment, \"really\"", "icon": "configure", "runOnWorktreeCreate": true, "async": false },
                { "name": "Dev", "command": "bun dev", "previewUrl": "http://localhost:5173", "autoOpenPreview": true, },
            ],
        }"#;
        let found = parse_file(text);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0], Script { name: "Install".into(), command: "bun i // not a comment, \"really\"".into(), icon: Icon::Configure, setup: true, wait: true, ..Default::default() });
        assert_eq!(found[1], Script { name: "Dev".into(), command: "bun dev".into(), url: Some("http://localhost:5173".into()), open_url: true, ..Default::default() });
        // Wrong anywhere, it offers nothing.
        for wrong in ["", "[]x", r#"{"scripts":[{"name":"a"}]}"#, r#"{"scripts":[{"name":"a","command":" "}]}"#, r#"{"scripts":[{"name":"a","command":"b","icon":"star"}]}"#] {
            assert_eq!(parse_file(wrong), vec![], "{wrong}");
        }
        assert_eq!(parse_file("{}"), vec![]);
        // What the project has already is not offered again.
        let mine = [Script { id: "i".into(), name: "INSTALL".into(), command: "npm i".into(), ..Default::default() }];
        assert_eq!(importable(&found, &mine).iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Dev"]);
        let mine = [Script { id: "x".into(), name: "x".into(), command: "bun dev".into(), ..Default::default() }];
        assert_eq!(importable(&found, &mine).iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Install"]);
    }

    #[test]
    fn an_action_is_kept_short_and_read_again() {
        let plain = script("test", false);
        assert_eq!(serde_json::to_string(&plain).unwrap(), r#"{"id":"test","name":"test","command":"run test","icon":"play"}"#);
        let full = Script { icon: Icon::Debug, setup: true, wait: true, url: Some("http://x".into()), open_url: true, shortcut: Some(Combo::of("t", true, true, false)), ..plain };
        assert_eq!(serde_json::from_str::<Script>(&serde_json::to_string(&full).unwrap()).unwrap(), full);
    }

    #[test]
    fn a_web_address_has_a_host_and_a_port() {
        let at = |url| address(url).map(|(h, p)| format!("{h} {p}"));
        assert_eq!(at("http://localhost:5173/a?b").as_deref(), Some("localhost 5173"));
        assert_eq!(at("HTTPS://Example.com").as_deref(), Some("example.com 443"));
        assert_eq!(at("http://me@[::1]:80#x").as_deref(), Some("::1 80"));
        for none in ["localhost:5173", "http://", "http://a:b", "javascript:alert(1)", "http://a b"] {
            assert_eq!(at(none), None, "{none}");
        }
    }

    #[test]
    fn terminal_app_is_typed_a_quoted_line() {
        let place = Place { root: "/home/it's mine".into(), worktree: Some("/tmp/w t".into()) };
        assert_eq!(typed(&place, "a && b\nc"), "cd '/tmp/w t' && export T3CODE_PROJECT_ROOT='/home/it'\\''s mine' T3CODE_WORKTREE_PATH='/tmp/w t'\na && b\nc");
    }

    fn place(name: &str) -> Place {
        let dir = std::env::temp_dir().join(format!("polaris-scripts-{name}-{}", std::process::id()));
        let place = Place { root: dir.join("the root"), worktree: Some(dir.join("work tree")) };
        std::fs::create_dir_all(place.dir()).unwrap();
        std::fs::create_dir_all(&place.root).unwrap();
        place
    }

    async fn ran(place: &Place, command: &str) -> (Result<(), String>, Vec<String>) {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let end = run(place, command, tx).await;
        let mut lines = vec![];
        while let Ok(l) = rx.try_recv() {
            lines.push(l.trim_end().to_owned());
        }
        (end, lines)
    }

    #[tokio::test]
    async fn a_command_runs_in_the_worktree_and_tells_how_it_ended() {
        let place = place("runs");
        let (say, fail) = if cfg!(windows) {
            ("Write-Output \"say `\"hi`\"\" # note\nWrite-Output $env:T3CODE_PROJECT_ROOT\n(Get-Location).Path", "Write-Output bad; cmd /c exit 3")
        } else {
            ("echo 'say \"hi\"' # note\necho \"$T3CODE_PROJECT_ROOT\"\npwd -P", "echo bad; exit 3")
        };
        let (end, lines) = ran(&place, say).await;
        assert_eq!(end, Ok(()), "{lines:?}");
        assert_eq!(lines[0], "say \"hi\"");
        assert_eq!(Path::new(&lines[1]), place.root);
        assert_eq!(Path::new(&lines[2]).canonicalize().unwrap(), place.dir().canonicalize().unwrap());
        let (end, lines) = ran(&place, fail).await;
        assert_eq!((end, lines), (Err("exit code 3".into()), vec!["bad".to_owned()]));
        #[cfg(windows)]
        {
            let (end, lines) = ran(&place, "Write-Error 'the lock file is old'\nWrite-Output \"gr\u{fc}n\" # note").await;
            assert_eq!(end, Ok(()), "the last statement went well");
            assert!(lines.iter().any(|l| l == "the lock file is old") && lines.iter().any(|l| l == "gr\u{fc}n") && lines.len() == 2, "{lines:?}");
            let (end, lines) = ran(&place, "no-such-program-here").await;
            assert_eq!(end, Err("exit code 1".into()), "{lines:?}");
            // PowerShell 5.1 says it in one line, 7 in two. Neither tells where in our wrapper.
            assert!(lines[0].contains("no-such-program-here") && !lines.iter().any(|l| l.contains("CategoryInfo") || l.contains("scriptblock")), "{lines:?}");
        }
        std::fs::remove_dir_all(place.root.parent().unwrap()).ok();
    }

    #[tokio::test]
    async fn a_command_that_is_let_go_stops_with_what_it_started() {
        let place = place("stops");
        // A program started by the command writes a line every so often.
        let command = if cfg!(windows) {
            "cmd /c 'for /l %i in (0,0,1) do @(echo x>>ticks & ping -n 1 127.0.0.1 >nul)'"
        } else {
            "sh -c 'while :; do echo x >> ticks; sleep 0.1; done'"
        };
        let ticks = || std::fs::metadata(place.dir().join("ticks")).map_or(0, |m| m.len());
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        {
            let mut work = std::pin::pin!(run(&place, command, tx));
            // A busy machine takes its time to start PowerShell.
            for _ in 0..2400 {
                if ticks() > 0 {
                    break;
                }
                assert!(tokio::time::timeout(Duration::from_millis(50), &mut work).await.is_err(), "it runs until it is stopped");
            }
            assert!(ticks() > 0, "it started");
        }
        let mut before = ticks();
        let mut still = false;
        for _ in 0..40 {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            still = ticks() == before;
            if still {
                break;
            }
            before = ticks();
        }
        assert!(still, "nothing it started writes any more");
        std::fs::remove_dir_all(place.root.parent().unwrap()).ok();
    }

    #[test]
    fn a_command_that_goes_elsewhere_is_known() {
        for command in ["cd web && npm run dev", "npm ci\ncd web", "Set-Location web; npm start", "(pushd web)"] {
            assert!(moves(command), "{command}");
        }
        for command in ["npm run dev", "cargo test -p abcd", "make slides"] {
            assert!(!moves(command), "{command}");
        }
    }

    #[test]
    fn a_page_is_waited_for_until_its_server_answers() {
        let page = |port: u16| format!("http://127.0.0.1:{port}/");
        let free = || std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        // A port that was free a moment ago can still be held by a program another test starts.
        let port = (0..50).map(|_| free()).find(|port| !answers(&page(*port), Duration::from_millis(100))).expect("a port without a server");
        let url = page(port);
        let later = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            std::net::TcpListener::bind(("127.0.0.1", port))
        });
        assert!(answers(&url, Duration::from_secs(20)));
        drop(later.join());
    }

    #[cfg(windows)]
    #[test]
    fn a_window_has_a_console_of_its_own() {
        let place = place("window");
        // A program of this name in the repository is not taken for the shell.
        std::fs::write(place.dir().join("powershell.exe"), "").unwrap();
        // Tests run with their output redirected: the window's is not.
        open(&place, "Set-Content -Encoding ascii half.txt \"$([Console]::IsOutputRedirected) $env:T3CODE_WORKTREE_PATH\"; Rename-Item half.txt said.txt; exit").unwrap();
        let said = place.dir().join("said.txt");
        for _ in 0..1200 {
            if said.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(std::fs::read_to_string(&said).unwrap_or_default().trim_end(), format!("False {}", place.dir().display()));
        std::fs::remove_dir_all(place.root.parent().unwrap()).ok();
    }

    /// The part of the Linux terminal that is a script of ours.
    #[cfg(not(windows))]
    #[test]
    fn the_terminal_runs_the_command_and_stays() {
        let place = place("terminal");
        let out = crate::platform::cmd("sh")
            .args(["-c", IN_TERMINAL, "/bin/sh"])
            .arg(place.dir())
            .arg(&place.root)
            .arg(place.worktree.as_deref().unwrap())
            .arg("echo \"$T3CODE_WORKTREE_PATH\"; exit 4")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(said.starts_with("$ echo"), "{said}");
        assert!(said.lines().any(|l| Path::new(l) == place.dir()), "{said}");
        assert!(out.status.success(), "the shell after it ended by itself, with nothing to read");
        std::fs::remove_dir_all(place.root.parent().unwrap()).ok();
    }
}
