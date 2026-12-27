//! Projects that are edited in Roblox Studio itself, through the MCP server Studio brings along
//! (<https://create.roblox.com/docs/studio/mcp>). Polaris finds that server, tells Claude Code of
//! it for the turns of such a project only, and can ask it whether a Studio is connected.
//!
//! On Linux Studio runs under Vinegar, and its server with it: the launcher in `assets/roblox`
//! (see `NOTICE.md` there) starts it with Vinegar's Wine.
//!
//! An agent starts the server anew for every turn, and Studio only looks for one every three
//! seconds: asked at once, the server knows of no Studio. So agents start it through Polaris
//! ([`Server::waiting`]), which holds their first tool calls until a Studio is there.

use crate::store::{home_dir, write_private};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader, Lines};

/// The server's name with every agent (Roblox's own, so it replaces one the user added).
pub const NAME: &str = "Roblox_Studio";
/// Roblox's guide to connecting an agent.
pub const DOCS: &str = "https://create.roblox.com/docs/studio/mcp";
/// Where the launcher for Linux comes from.
pub const LAUNCHER_URL: &str = "https://github.com/Jecobe/roblox-mcp-on-vinegar";
pub const VINEGAR_URL: &str = "https://vinegarhq.org";
pub const STUDIO_URL: &str = "https://create.roblox.com";

const LAUNCHER: &str = include_str!("../assets/roblox/roblox-studio-mcp");

/// What goes ahead of the first prompt of a thread in such a project.
pub const BRIEFING: &str = "[Polaris: this project is edited directly in Roblox Studio, through the MCP server Roblox_Studio, not as files in this folder. Start with its list_roblox_studios tool and pass the studio_id it gives to the others. Read what is there before you change it, and check your work in Studio. If the server or a Studio is missing, say so and point the user to \"Roblox Studio setup\" in the project's menu; do not write the game as local files instead.]\n";

/// How to start Studio's MCP server.
#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub command: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Vinegar's data folder with a Studio in it that has the server: its own, or the Flatpak's.
fn vinegar(home: &Path, picked: Option<PathBuf>) -> Option<PathBuf> {
    let has_server = |dir: &PathBuf| {
        dir.join("kombucha/bin/wine").exists()
            && std::fs::read_dir(dir.join("versions")).is_ok_and(|all| all.flatten().any(|v| v.path().join("StudioMCP.exe").is_file()))
    };
    let usual = [home.join(".local/share/vinegar"), home.join(".var/app/org.vinegarhq.Vinegar/data/vinegar")];
    picked.into_iter().chain(usual).find(has_server)
}

/// Puts the launcher in Polaris's folder, or brings it up to date.
fn launcher(polaris: &Path) -> Result<PathBuf> {
    let path = polaris.join("roblox-studio-mcp");
    if std::fs::read_to_string(&path).is_ok_and(|now| now == LAUNCHER) {
        return Ok(path);
    }
    // Moved into place whole: a turn may be starting it.
    let new = polaris.join("roblox-studio-mcp.new");
    write_private(&new, LAUNCHER.as_bytes())?;
    #[cfg(unix)]
    std::fs::set_permissions(&new, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    std::fs::rename(&new, &path)?;
    Ok(path)
}

/// Studio's MCP server on this computer, if Studio is installed.
pub fn server() -> Option<Server> {
    let home = crate::platform::home();
    if cfg!(target_os = "windows") {
        let bat = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Roblox").join("mcp.bat");
        bat.is_file().then(|| Server { command: "cmd.exe".into(), args: vec!["/c".into(), bat.to_string_lossy().into_owned()], env: vec![] })
    } else if cfg!(target_os = "macos") {
        let program = "Applications/RobloxStudio.app/Contents/MacOS/StudioMCP";
        let command = [Path::new("/").join(program), home.join(program)].into_iter().find(|p| p.is_file())?;
        Some(Server { command, args: vec![], env: vec![] })
    } else {
        let dir = vinegar(&home, std::env::var_os("VINEGAR_DIR").map(PathBuf::from))?;
        let command = launcher(&home_dir()).ok()?;
        Some(Server { command, args: vec![], env: vec![("VINEGAR_DIR".into(), dir.to_string_lossy().into_owned())] })
    }
}

fn quoted(s: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-=:+".contains(c);
    if !s.is_empty() && s.chars().all(plain) {
        s.to_owned()
    } else if cfg!(windows) {
        format!("\"{s}\"")
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

/// `polaris --roblox-mcp` is Studio's MCP server, waiting for a Studio (see [`bridge`]).
const WAITING_ARG: &str = "--roblox-mcp";

impl Server {
    /// The same server through Polaris, which waits for Studio to connect: what agents get.
    pub fn waiting(&self) -> Server {
        match crate::platform::this_program().and_then(|p| installed(&p)) {
            Some(command) => Server { command, args: vec![WAITING_ARG.into()], env: self.env.clone() },
            None => self.clone(),
        }
    }

    fn start(&self) -> Result<tokio::process::Child> {
        crate::platform::acmd(&self.command)
            .args(&self.args)
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("could not start Roblox Studio's MCP server")
    }

    /// The `mcpServers` JSON most agents read.
    pub fn json(&self) -> String {
        let mut entry = json!({ "command": self.command, "args": self.args });
        if !self.env.is_empty() {
            entry["env"] = self.env.iter().map(|(k, v)| (k.clone(), Value::from(v.as_str()))).collect::<serde_json::Map<_, _>>().into();
        }
        serde_json::to_string_pretty(&json!({ "mcpServers": { NAME: entry } })).unwrap_or_default()
    }

    /// The command that adds the server to Codex.
    pub fn codex_command(&self) -> String {
        let mut out = format!("codex mcp add {NAME}");
        for (k, v) in &self.env {
            out += &format!(" --env {}", quoted(&format!("{k}={v}")));
        }
        out += &format!(" -- {}", quoted(&self.command.to_string_lossy()));
        for a in &self.args {
            out += &format!(" {}", quoted(a));
        }
        out
    }

    /// The file that tells Claude Code of the server for one turn (`--mcp-config`); its own
    /// settings stay as they are.
    pub fn config(&self) -> Result<PathBuf> {
        let path = home_dir().join("roblox-mcp.json");
        let text = self.json();
        if !std::fs::read_to_string(&path).is_ok_and(|now| now == text) {
            write_private(&path, text.as_bytes()).context("could not write the Roblox Studio settings")?;
        }
        Ok(path)
    }
}

/// How long the server gets to answer: Wine may have to start first.
const PATIENCE: Duration = Duration::from_secs(30);

/// Starts the server and asks which Studios are connected: their places' names. An empty list
/// means that the server works and no Studio has it turned on.
pub async fn check(server: Server) -> Result<Vec<String>, String> {
    match tokio::time::timeout(PATIENCE, ask(&server)).await {
        Ok(answer) => answer.map_err(|e| format!("{e:#}")),
        Err(_) => Err("Roblox Studio's MCP server did not answer".into()),
    }
}

async fn ask(server: &Server) -> Result<Vec<String>> {
    let mut child = server.start()?;
    let mut to = child.stdin.take().context("no input")?;
    let mut from = BufReader::new(child.stdout.take().context("no output")?).lines();
    let hello = json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "polaris", "version": env!("CARGO_PKG_VERSION") } });
    say(&mut to, json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": hello })).await?;
    answer(&mut from, 0).await?;
    say(&mut to, json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await?;
    // A Studio takes a moment to find a server that has just started.
    let mut found = vec![];
    for id in 1..=6 {
        say(&mut to, json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": "list_roblox_studios", "arguments": {} } })).await?;
        found = studios(&answer(&mut from, id).await?)?;
        if !found.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(700)).await;
    }
    // The end of its input ends it.
    drop(to);
    let _ = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
    Ok(found)
}

/// Where this app is now. Linux calls a program that was replaced while it runs "… (deleted)".
fn installed(program: &Path) -> Option<PathBuf> {
    let there = program.to_str().and_then(|p| p.strip_suffix(" (deleted)")).map(PathBuf::from);
    [Some(program.to_owned()), there].into_iter().flatten().find(|p| p.is_file())
}

/// Runs the server for an agent when the arguments ask for it, and returns the exit code.
pub fn command_line(args: &[String]) -> Option<i32> {
    if args != [WAITING_ARG] {
        return None;
    }
    let run = || -> Result<()> {
        let server = server().context("Roblox Studio was not found on this computer")?;
        tokio::runtime::Runtime::new()?.block_on(async {
            let mut child = server.start()?;
            let to = child.stdin.take().context("no input")?;
            let from = BufReader::new(child.stdout.take().context("no output")?);
            let done = bridge(BufReader::new(tokio::io::stdin()), tokio::io::stdout(), from, to, WAIT, PAUSE).await;
            // `to` is gone, and the end of its input ends the server.
            let _ = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
            // Left here: the runtime would wait for a read of our own input that never ends.
            if let Err(e) = &done {
                eprintln!("{e:#}");
            }
            std::process::exit(if done.is_ok() { 0 } else { 1 })
        })
    };
    Some(match run() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e:#}");
            1
        }
    })
}

/// How long tool calls are held for a Studio: two of its looks for a server, and some room.
const WAIT: Duration = Duration::from_secs(8);
/// Between two questions whether one is there.
const PAUSE: Duration = Duration::from_millis(250);
/// The id of our own question to the server. An agent's ids do not look like it.
const OURS: &str = "polaris-studios";

/// Our own question which Studios are connected, in the protocol of the agent's `call`: a newer
/// one says its version with every request (`_meta`).
fn question(call: &Value) -> String {
    let mut params = json!({ "name": "list_roblox_studios", "arguments": {} });
    if let Some(meta) = call["params"]["_meta"].as_object() {
        params["_meta"] = meta.iter().filter(|(k, _)| k.starts_with("io.modelcontextprotocol/")).map(|(k, v)| (k.clone(), v.clone())).collect::<serde_json::Map<_, _>>().into();
    }
    json!({ "jsonrpc": "2.0", "id": OURS, "method": "tools/call", "params": params }).to_string()
}

/// Passes lines between an agent and the server. Tool calls wait until a Studio is connected or
/// `wait` is over; then everything goes straight through.
async fn bridge(agent: impl AsyncBufRead + Unpin, mut to_agent: impl AsyncWrite + Unpin, server: impl AsyncBufRead + Unpin, mut to_server: impl AsyncWrite + Unpin, wait: Duration, pause: Duration) -> Result<()> {
    async fn pass(to: &mut (impl AsyncWrite + Unpin), line: &str) -> Result<()> {
        to.write_all(format!("{line}\n").as_bytes()).await?;
        Ok(to.flush().await?)
    }
    let mut ask = String::new();
    let (mut agent, mut server) = (agent.lines(), server.lines());
    let mut held: Vec<(Value, String)> = vec![];
    let mut ready = false;
    // Both are set by the first call that is held, whatever the agent said before it: newer
    // agents (MCP 2026-07-28) say no hello that could be waited for.
    let (mut until, mut next) = (None, None);
    loop {
        let soonest: Option<tokio::time::Instant> = if ready { None } else { [until, next].into_iter().flatten().min() };
        let mut release = false;
        tokio::select! {
            line = agent.next_line() => {
                let Some(line) = line? else { return Ok(()) };
                if ready {
                    pass(&mut to_server, &line).await?;
                    continue;
                }
                let v: Value = serde_json::from_str(&line).unwrap_or_default();
                match v["method"].as_str() {
                    Some("tools/call") => {
                        if until.is_none() {
                            let now = tokio::time::Instant::now();
                            (until, next) = (Some(now + wait), Some(now));
                            ask = question(&v);
                        }
                        held.push((v["id"].clone(), line));
                    }
                    // What the agent gave up on is not done later.
                    Some("notifications/cancelled") if held.iter().any(|(id, _)| *id == v["params"]["requestId"]) => held.retain(|(id, _)| *id != v["params"]["requestId"]),
                    _ => pass(&mut to_server, &line).await?,
                }
            }
            line = server.next_line() => {
                let Some(line) = line? else { bail!("Roblox Studio's MCP server stopped") };
                let ours = line.contains(OURS).then(|| serde_json::from_str::<Value>(&line).ok()).flatten().filter(|v| v["id"] == OURS);
                match ours {
                    None => pass(&mut to_agent, &line).await?,
                    // A server that cannot tell is not waited for.
                    Some(v) => match studios(&v["result"]) {
                        Ok(none) if none.is_empty() => next = Some(tokio::time::Instant::now() + pause),
                        _ => release = !ready,
                    },
                }
            }
            _ = tokio::time::sleep_until(soonest.unwrap_or_else(tokio::time::Instant::now)), if soonest.is_some() => {
                if until <= soonest {
                    release = true;
                } else {
                    next = None;
                    pass(&mut to_server, &ask).await?;
                }
            }
        }
        if release {
            ready = true;
            for (_, line) in held.drain(..) {
                pass(&mut to_server, &line).await?;
            }
        }
    }
}

async fn say(to: &mut tokio::process::ChildStdin, what: Value) -> Result<()> {
    to.write_all(format!("{what}\n").as_bytes()).await.context("Roblox Studio's MCP server stopped")
}

/// The answer to the request `id`; what else the server says is passed over.
async fn answer(from: &mut Lines<BufReader<tokio::process::ChildStdout>>, id: u64) -> Result<Value> {
    while let Some(line) = from.next_line().await? {
        let Ok(mut v) = serde_json::from_str::<Value>(&line) else { continue };
        if v["id"].as_u64() != Some(id) || v.get("method").is_some() {
            continue;
        }
        if let Some(e) = v["error"]["message"].as_str() {
            bail!("Roblox Studio's MCP server: {e}");
        }
        return Ok(v["result"].take());
    }
    bail!("Roblox Studio's MCP server stopped before it answered")
}

/// The names in the answer of `list_roblox_studios`: JSON inside a text.
fn studios(result: &Value) -> Result<Vec<String>> {
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    if result["isError"] == true {
        bail!("Roblox Studio's MCP server: {text}");
    }
    let v: Value = serde_json::from_str(text).context("Roblox Studio's MCP server gave an answer Polaris cannot read")?;
    let all = v["studios"].as_array().context("Roblox Studio's MCP server gave an answer Polaris cannot read")?;
    Ok(all.iter().map(|s| s["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("Roblox Studio").to_owned()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("polaris-roblox-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn studio(dir: &Path) {
        std::fs::create_dir_all(dir.join("versions/version-1")).unwrap();
        std::fs::create_dir_all(dir.join("kombucha/bin")).unwrap();
        std::fs::write(dir.join("versions/version-1/StudioMCP.exe"), "").unwrap();
        std::fs::write(dir.join("kombucha/bin/wine"), "").unwrap();
    }

    #[test]
    fn vinegar_is_found_native_first_and_only_with_a_studio() {
        let home = tmp("vinegar");
        let (native, flatpak) = (home.join(".local/share/vinegar"), home.join(".var/app/org.vinegarhq.Vinegar/data/vinegar"));
        std::fs::create_dir_all(native.join("versions")).unwrap();
        assert_eq!(vinegar(&home, None), None, "Vinegar that never started Studio has no server");
        studio(&flatpak);
        assert_eq!(vinegar(&home, None), Some(flatpak));
        studio(&native);
        assert_eq!(vinegar(&home, None), Some(native.clone()));
        let own = home.join("own");
        assert_eq!(vinegar(&home, Some(own.clone())), Some(native), "a picked folder without a Studio does not count");
        studio(&own);
        assert_eq!(vinegar(&home, Some(own.clone())), Some(own));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn agents_are_told_how_to_start_it() {
        let s = Server { command: "/home/a b/.polaris/roblox-studio-mcp".into(), args: vec![], env: vec![("VINEGAR_DIR".into(), "/v".into())] };
        let v: Value = serde_json::from_str(&s.json()).unwrap();
        assert_eq!(v["mcpServers"][NAME]["command"], "/home/a b/.polaris/roblox-studio-mcp");
        assert_eq!(v["mcpServers"][NAME]["env"]["VINEGAR_DIR"], "/v");
        let q = if cfg!(windows) { '"' } else { '\'' };
        assert_eq!(s.codex_command(), format!("codex mcp add Roblox_Studio --env VINEGAR_DIR=/v -- {q}/home/a b/.polaris/roblox-studio-mcp{q}"));
    }

    #[test]
    fn the_connected_studios_are_read() {
        let said = |text: &str| json!({ "content": [{ "type": "text", "text": text }], "isError": false });
        assert!(studios(&said(r#"{"studios":[]}"#)).unwrap().is_empty());
        assert_eq!(studios(&said(r#"{"studios":[{"id":"1","name":"Obby"},{"id":"2"}]}"#)).unwrap(), ["Obby", "Roblox Studio"]);
        assert!(studios(&said("oops")).is_err());
        assert!(studios(&json!({ "content": [{ "text": "no" }], "isError": true })).is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_server_is_asked_and_one_that_stops_is_told() {
        let dir = tmp("ask");
        let script = dir.join("server.sh");
        // Something else it says on the way is passed over.
        std::fs::write(&script, r#"read a; echo '{"jsonrpc":"2.0","method":"note"}'; echo '{"jsonrpc":"2.0","id":0,"result":{}}'; read b; read c
echo '{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"{\"studios\":[{\"name\":\"Obby\"}]}"}],"isError":false}}'"#).unwrap();
        let server = |args: Vec<String>| Server { command: "/bin/sh".into(), args, env: vec![] };
        assert_eq!(check(server(vec![script.to_string_lossy().into_owned()])).await, Ok(vec!["Obby".to_owned()]));
        assert!(check(server(vec!["-c".into(), "exit 1".into()])).await.is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A bridge with an agent and a server at its ends: what the agent says to it, what the
    /// server hears, what the server answers.
    async fn bridged(wait: Duration) -> (impl AsyncWrite, Lines<BufReader<tokio::io::DuplexStream>>, impl AsyncWrite, Lines<BufReader<tokio::io::DuplexStream>>) {
        let ((agent, a), (b, heard_by_agent)) = (tokio::io::duplex(4096), tokio::io::duplex(4096));
        let ((server, c), (d, heard_by_server)) = (tokio::io::duplex(4096), tokio::io::duplex(4096));
        tokio::spawn(async move { bridge(BufReader::new(a), b, BufReader::new(c), d, wait, Duration::from_millis(1)).await });
        (agent, BufReader::new(heard_by_server).lines(), server, BufReader::new(heard_by_agent).lines())
    }

    async fn write(to: &mut (impl AsyncWrite + Unpin), v: Value) {
        to.write_all(format!("{v}\n").as_bytes()).await.unwrap();
    }

    async fn read(from: &mut Lines<BufReader<tokio::io::DuplexStream>>) -> Value {
        let line = tokio::time::timeout(Duration::from_secs(10), from.next_line()).await.expect("nothing came").unwrap().unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn answered(names: &str) -> Value {
        json!({ "id": OURS, "result": { "content": [{ "type": "text", "text": format!(r#"{{"studios":[{names}]}}"#) }] } })
    }

    #[tokio::test]
    async fn tool_calls_wait_for_a_studio_and_nothing_else_does() {
        let (agent, mut at_server, server, mut at_agent) = bridged(Duration::from_secs(60)).await;
        let (mut agent, mut server) = (std::pin::pin!(agent), std::pin::pin!(server));
        write(&mut agent, json!({ "id": 0, "method": "initialize" })).await;
        assert_eq!(read(&mut at_server).await["method"], "initialize");
        write(&mut server, json!({ "id": 0, "result": {} })).await;
        assert_eq!(read(&mut at_agent).await["id"], 0);
        write(&mut agent, json!({ "method": "notifications/initialized" })).await;
        assert_eq!(read(&mut at_server).await["method"], "notifications/initialized");
        for id in [1, 2] {
            write(&mut agent, json!({ "id": id, "method": "tools/call" })).await;
        }
        assert_eq!(read(&mut at_server).await["id"], OURS);
        write(&mut agent, json!({ "method": "notifications/cancelled", "params": { "requestId": 1 } })).await;
        write(&mut agent, json!({ "id": 3, "method": "tools/list" })).await;
        assert_eq!(read(&mut at_server).await["id"], 3, "only tool calls are held");
        write(&mut server, answered("")).await;
        assert_eq!(read(&mut at_server).await["id"], OURS, "no Studio yet: asked again");
        write(&mut server, answered(r#"{"name":"Obby"}"#)).await;
        assert_eq!(read(&mut at_server).await["id"], 2, "the held call goes on, the cancelled one is gone");
        write(&mut server, json!({ "id": 2, "result": {} })).await;
        assert_eq!(read(&mut at_agent).await["id"], 2, "our own questions never reach the agent");
        write(&mut agent, json!({ "id": 4, "method": "tools/call" })).await;
        assert_eq!(read(&mut at_server).await["id"], 4);
    }

    /// Claude Code 2.1.358 speaks MCP 2026-07-28: no `initialize`, no `initialized`.
    #[tokio::test]
    async fn an_agent_that_says_no_hello_is_not_kept_waiting() {
        let (agent, mut at_server, server, _at_agent) = bridged(Duration::from_secs(60)).await;
        let (mut agent, mut server) = (std::pin::pin!(agent), std::pin::pin!(server));
        write(&mut agent, json!({ "id": "probe", "method": "server/discover" })).await;
        assert_eq!(read(&mut at_server).await["id"], "probe");
        let version = "io.modelcontextprotocol/protocolVersion";
        write(&mut agent, json!({ "id": 1, "method": "tools/call", "params": { "name": "x", "_meta": { version: "2026-07-28", "progressToken": 1 } } })).await;
        let asked = read(&mut at_server).await;
        assert_eq!((&asked["id"], &asked["params"]["_meta"]), (&json!(OURS), &json!({ version: "2026-07-28" })), "asked in the agent's protocol");
        write(&mut server, answered(r#"{"name":"Obby"}"#)).await;
        assert_eq!(read(&mut at_server).await["id"], 1);
    }

    #[tokio::test]
    async fn without_a_studio_the_calls_go_on_after_a_while() {
        let (agent, mut at_server, _server, _at_agent) = bridged(Duration::from_millis(50)).await;
        let mut agent = std::pin::pin!(agent);
        write(&mut agent, json!({ "id": 1, "method": "tools/call" })).await;
        // The server never answers our question.
        while read(&mut at_server).await["id"] != 1 {}
    }

    #[test]
    fn a_replaced_program_is_still_found() {
        let dir = tmp("program");
        let polaris = dir.join("polaris");
        assert_eq!(installed(&polaris), None);
        std::fs::write(&polaris, "").unwrap();
        assert_eq!(installed(&polaris), Some(polaris.clone()));
        assert_eq!(installed(&dir.join("polaris (deleted)")), Some(polaris));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn the_launcher_is_put_in_place_ready_to_run() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp("launcher");
        let path = launcher(&dir).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), LAUNCHER);
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o700);
        std::fs::write(&path, "old").unwrap();
        launcher(&dir).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), LAUNCHER, "an older one is replaced");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
