//! Projects that are edited in Roblox Studio itself, through the MCP server Studio brings along
//! (<https://create.roblox.com/docs/studio/mcp>). Polaris finds that server, tells Claude Code of
//! it for the turns of such a project only, and can ask it whether a Studio is connected.
//!
//! On Linux Studio runs under Vinegar, and its server with it: the launcher in `assets/roblox`
//! (see `NOTICE.md` there) starts it with Vinegar's Wine.

use crate::store::{home_dir, write_private};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};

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

impl Server {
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
    let mut child = crate::platform::acmd(&server.command)
        .args(&server.args)
        .envs(server.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("could not start Roblox Studio's MCP server")?;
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
