//! OpenCode. One process per turn; the conversation continues in the same session.
//!
//! 2.x is spoken to over the Agent Client Protocol (`opencode acp`, see `acp.rs`): its text
//! comes as it is written, it asks before it acts where the access level says so, and it is
//! told when a turn is stopped. (`POLARIS_OPENCODE_RUN=1` goes back to the way below.)
//! Its sub-agents work in the background: the prompt is answered while they still work, and
//! when one reports, the session goes on by itself. A turn stays until OpenCode's own records
//! say that nothing is left, and a stop reaches each of the turn's sessions that still works
//! (`acp::Family`).
//!
//! 1.x runs as `opencode run --format json`, one JSON event per line on stdout, which hands
//! text over in whole parts and cannot ask. There a stopped turn is asked to stop (SIGTERM;
//! Ctrl+C on Windows).
//!
//! Either way a stopped turn is not just killed: OpenCode 2.x marks a session as busy while a
//! turn is going, takes a turn whose process just died for unfinished work, and goes on with
//! it the next time its background service starts in that folder, with nobody there to see.
//! A turn that was told to stop is recorded as interrupted and stays stopped. An app that
//! closes while a turn runs tells it first (`leaving.rs`).

use super::acp::{self, AcpSpec};
use super::{AgentEvent, GIVEN, TurnRequest, short, whole};
use crate::catalog::Access;
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::sync::mpsc::UnboundedSender;

/// The catalog entry that means "let OpenCode pick its configured model".
pub const DEFAULT_MODEL: &str = "default";

/// `opencode --version` → whether it is 2.0 or newer, whose `run` differs.
pub(crate) fn is_v2(version: &str) -> bool {
    let major = version.split_whitespace().last().unwrap_or_default().trim_start_matches('v').split('.').next().unwrap_or_default();
    major.parse::<u32>().is_ok_and(|m| m >= 2)
}

/// Read variants from the installed CLI, with a bounded probe so discovery can finish offline.
pub async fn refresh_variants(program: &std::path::Path, version: &str) {
    let mut cmd = crate::platform::acmd(program);
    let v2 = is_v2(version);
    if v2 {
        cmd.args(["api", "GET", "/api/model"]);
    } else {
        cmd.args(["models", "--verbose"]);
    }
    cmd.stdin(Stdio::null()).kill_on_drop(true);
    let Ok(Ok(output)) = tokio::time::timeout(std::time::Duration::from_secs(5), cmd.output()).await else { return };
    if !output.status.success() {
        return;
    }
    if v2 {
        if let Ok(catalog) = serde_json::from_slice(&output.stdout) {
            crate::catalog::set_opencode_variants(&catalog);
        }
    } else {
        let catalog = verbose_catalog(&String::from_utf8_lossy(&output.stdout));
        crate::catalog::set_opencode_variants(&catalog);
    }
}

/// OpenCode 1.x prints each qualified model id followed by its JSON record.
fn verbose_catalog(output: &str) -> Value {
    let mut data = vec![];
    let mut rest = output.trim_start();
    while let Some((heading, tail)) = rest.split_once('\n') {
        rest = tail.trim_start();
        let Some((provider, id)) = heading.trim().split_once('/') else { continue };
        if heading.trim().contains(char::is_whitespace) {
            continue;
        }
        let mut stream = serde_json::Deserializer::from_str(rest).into_iter::<Value>();
        let Some(Ok(model)) = stream.next() else { continue };
        rest = rest[stream.byte_offset()..].trim_start();
        let variants: Vec<_> = model["variants"].as_object().into_iter().flatten()
            .filter(|(_, value)| value["disabled"].as_bool() != Some(true))
            .map(|(id, _)| serde_json::json!({"id": id})).collect();
        data.push(serde_json::json!({"providerID": provider, "id": id, "variants": variants}));
    }
    serde_json::json!({"data": data})
}

fn args(req: &TurnRequest, v2: bool) -> Vec<std::ffi::OsString> {
    let mut a: Vec<std::ffi::OsString> = vec!["run".into(), "--format".into(), "json".into()];
    // 2.x runs turns in a background service by default, which would sit outside
    // the sandbox and ignore this turn's permissions.
    if v2 {
        a.push("--standalone".into());
    }
    if let Some(id) = &req.session_id {
        a.push("--session".into());
        a.push(id.into());
    }
    if req.plan {
        a.extend(["--agent".into(), PLANNER.into()]);
    }
    // OpenCode's "variant" is its reasoning effort; only the ends are portable across models.
    let effort = req.effort.as_deref().filter(|&level| level != DEFAULT_MODEL);
    if let Some(m) = req.model.as_deref().filter(|m| *m != DEFAULT_MODEL) {
        a.push("--model".into());
        a.push(match effort.filter(|_| v2) {
            Some(v) => format!("{m}#{v}").into(),
            None => m.into(),
        });
    }
    if let Some(v) = effort.filter(|_| !v2) {
        a.push("--variant".into());
        a.push(v.into());
    }
    let prompt = crate::attachment::prompt_with_paths(&req.prompt, &req.attachments);
    a.push("--".into());
    a.push(prompt.into());
    a
}

/// The switch back to `opencode run` for 2.x, should its ACP server not do somewhere.
const RUN_SWITCH: &str = "POLARIS_OPENCODE_RUN";

fn no_mode(_: Access) -> Option<&'static str> {
    None
}

/// OpenCode 2.x as an agent that speaks ACP.
pub fn spec(access: Access) -> AcpSpec {
    AcpSpec {
        name: "OpenCode".into(),
        command: None,
        args: vec!["acp".into()],
        env: vec![("OPENCODE_CONFIG_CONTENT".into(), access.opencode_asking().to_string())],
        // Its one method is a sign-in in a terminal: nothing to call from here.
        auth_methods: &[],
        sign_in_hint: "Run `opencode auth login` (Settings → Providers → Sign in).".into(),
        mode_for: no_mode,
        // What its subagents do comes apart from the reply instead of mixed into it.
        client_meta: json!({"opencode/child-session-updates": true}),
        init_meta: Value::Null,
        effort: acp::Effort::ConfigOption,
        asks: acp::Asks::Plain,
        calls: acp::Calls::InputLater,
        stop: acp::Stop::Leave,
        cancel_meta: Value::Null,
        // Its question tool asks with a form.
        forms: true,
        // Its sub-agents work in the background.
        family: Some(acp::Family { busy: family_busy }),
        // Its agents are the modes of a session, and one of them plans.
        plan: acp::Plans::Option(acp::PlanMode { option: "mode", plan: PLANNER, build: "build" }),
    }
}

/// OpenCode's own agent that looks around and proposes.
const PLANNER: &str = "plan";

/// The `permission` config of a turn. One that plans edits nothing, whatever the access level:
/// the level's "allow" must not undo what OpenCode's planner is forbidden.
/// Commands stay as the level says, as in the Electron app.
fn permission(mut config: Value, plan: bool) -> String {
    if plan {
        config["permission"]["edit"] = json!("deny");
    }
    config.to_string()
}

/// What sessions had cost when OpenCode last said, for those whose records cannot be read
/// (they are on another machine).
static SPENT: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, f64>>> = std::sync::LazyLock::new(Default::default);

fn database() -> std::path::PathBuf {
    crate::import::opencode_data_dir().join("opencode.db")
}

/// What the session had cost before this turn: nothing where it is new, else what OpenCode's
/// own records say, or for a session on another machine what it said at the end of the last
/// turn. `None`: not known.
fn spent_before(req: &TurnRequest) -> Option<f64> {
    let Some(session) = &req.session_id else { return Some(0.0) };
    if req.remote.is_some() {
        return SPENT.lock().ok()?.get(session).copied();
    }
    family_cost(&records()?, session)
}

/// OpenCode's own records, to read.
fn records() -> Option<rusqlite::Connection> {
    rusqlite::Connection::open_with_flags(database(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()
}

/// Which of `sessions` still have work, by OpenCode's records ([`acp::Family`]). They are its
/// own account of it (`doorbell.ts` in its source): a session that is being worked on has
/// `time_suspended` set, one that is owed a round has its `doorbell` set, and both are written
/// with the work itself. A sub-agent that was started and has not begun has a job that runs;
/// `since` leaves out the jobs of sub-agents that an earlier turn left behind, which nothing
/// here will finish. `None`: the records are not laid out this way.
fn busy_in(db: &rusqlite::Connection, sessions: &[String], since: u64) -> Option<Vec<String>> {
    let sql = "select id from session_v2 where id in (select value from json_each(?1)) and (time_suspended is not null or doorbell = 1) \
               union select child_session_id from job where kind = 'subagent' and status = 'running' and time_created >= ?2 \
               and child_session_id is not null and session_id in (select value from json_each(?1))";
    let mut query = db.prepare(sql).ok()?;
    let busy = query.query_map(rusqlite::params![json!(sessions).to_string(), since as i64], |row| row.get::<_, String>(0)).ok()?;
    busy.collect::<Result<Vec<_>, _>>().ok()
}

fn family_busy(sessions: &[String], since: u64) -> Option<Vec<String>> {
    busy_in(&records()?, sessions, since)
}

/// The records of an OpenCode on another machine are out of reach.
fn unread(_sessions: &[String], _since: u64) -> Option<Vec<String>> {
    None
}

/// A session's cost with that of the sessions its subagents ran in, which is what OpenCode
/// reports as the session's.
fn family_cost(db: &rusqlite::Connection, session: &str) -> Option<f64> {
    let sql = "with recursive family(id) as (select ?1 union all select s.id from session_v2 s join family f on s.parent_id = f.id) \
               select sum(cost) from session_v2 where id in (select id from family)";
    db.query_row(sql, [session], |row| row.get::<_, Option<f64>>(0)).ok().flatten()
}

/// The tokens a session and those of its subagents have taken in and put out so far.
fn family_tokens(db: &rusqlite::Connection, session: &str) -> Option<(u64, u64)> {
    let sql = "with recursive family(id) as (select ?1 union all select s.id from session_v2 s join family f on s.parent_id = f.id) \
               select sum(tokens_input), sum(tokens_output) from session_v2 where id in (select id from family)";
    let (input, output) = db.query_row(sql, [session], |row| Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, Option<i64>>(1)?))).ok()?;
    Some((input? as u64, output? as u64))
}

/// As [`spent_before`], for the tokens. Those on another machine are not counted this way.
fn tokens_before(req: &TurnRequest) -> Option<(u64, u64)> {
    match &req.session_id {
        None => Some((0, 0)),
        Some(session) => family_tokens(&records().filter(|_| req.remote.is_none())?, session),
    }
}

/// What a turn took in and put out, from what the session had before and has after.
fn turn_tokens(before: (u64, u64), after: (u64, u64)) -> Option<(u64, u64)> {
    let grew = (after.0.saturating_sub(before.0), after.1.saturating_sub(before.1));
    (grew != (0, 0)).then_some(grew)
}

/// OpenCode tells what a session has cost so far: a turn's cost is what that grew by. Not
/// known where either end is not.
fn turn_cost(before: Option<f64>, after: Option<f64>) -> f64 {
    match (before, after) {
        (Some(before), Some(after)) => (after - before).max(0.0),
        _ => 0.0,
    }
}

/// A turn over ACP.
async fn converse(req: &TurnRequest, tx: &UnboundedSender<AgentEvent>) -> Result<()> {
    let started_at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis() as u64;
    let (before, counted) = (spent_before(req), tokens_before(req));
    let mut spec = spec(req.access);
    spec.env = vec![("OPENCODE_CONFIG_CONTENT".into(), permission(req.access.opencode_asking(), req.plan))];
    if req.remote.is_some() {
        spec.family = Some(acp::Family { busy: unread });
    }
    let mut ended = acp::Ended::default();
    acp::drive(req, tx, &spec, &mut |turn| ended = turn.clone()).await?;
    // A turn that stayed for its sub-agents or for a command went on after OpenCode last said
    // what it used, if it said so at all: its records have the whole of it.
    let db = if ended.followed && req.remote.is_none() { records() } else { None };
    let spent = db.as_ref().and_then(|db| family_cost(db, &ended.session)).or(ended.spent);
    let tokens = db.as_ref().and_then(|db| turn_tokens(counted?, family_tokens(db, &ended.session)?)).or(ended.tokens);
    if let (Some(total), Ok(mut known)) = (spent, SPENT.lock()) {
        known.insert(ended.session.clone(), total);
    }
    let cost_usd = turn_cost(before, spent);
    if tokens.is_some() || cost_usd > 0.0 {
        let (input_tokens, output_tokens) = tokens.unwrap_or_default();
        let model = req.model.clone().filter(|m| m != DEFAULT_MODEL).unwrap_or_else(|| "opencode".into());
        let _ = tx.send(AgentEvent::Cost { model, cost_usd, input_tokens, output_tokens });
    }
    // How much of the prompt came from the cache is in OpenCode's records only.
    let (said, window) = ended.context;
    if req.remote.is_none()
        && (said.is_some() || ended.followed)
        && let Some((latest, cache_hit)) = session_context(&database(), &ended.session, started_at)
        && let Some(used) = step_used(&latest["tokens"]).filter(|_| ended.followed).or(said)
    {
        let _ = tx.send(AgentEvent::OpenCodeContext { used, window, cache_hit });
    }
    Ok(())
}

pub async fn run(req: &TurnRequest, tx: &UnboundedSender<AgentEvent>) -> Result<()> {
    let program = super::program(req)
        .context("`opencode` was not found on PATH. Install OpenCode first.")?;
    let mut probe = match &req.remote {
        Some(r) => crate::remote::command(r, "opencode", &["--version".into()], &[], &req.project_dir.to_string_lossy())?,
        None => {
            let mut c = crate::platform::acmd(&program);
            c.arg("--version");
            c
        }
    };
    let version = probe.stdin(Stdio::null()).output().await;
    let v2 = version.is_ok_and(|o| is_v2(&String::from_utf8_lossy(&o.stdout)));
    if v2 && std::env::var_os(RUN_SWITCH).is_none() {
        return converse(req, tx).await;
    }
    if req.compacts() {
        anyhow::bail!("OpenCode compacts a session from here from version 2.0 on. Update OpenCode, or start a new chat with fresh context.");
    }
    // Nobody can be asked through `opencode run`: what needs leave is refused.
    let req = &TurnRequest { answers: None, ..req.clone() };
    // It takes its prompt as an argument: it may not start before the prompt may go.
    req.ready().await;
    let mut cmd = super::spawn_command(req, &program, &args(req, v2), &[("OPENCODE_CONFIG_CONTENT", permission(req.access.opencode_permission(), req.plan))])?;
    let started_at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis() as u64;
    let mut turn = Turn(Some(cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("could not start opencode")?));
    let child = turn.0.as_mut().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let err_task = tokio::spawn(async move {
        let mut s = String::new();
        stderr.read_to_string(&mut s).await.ok();
        s
    });
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut session = None;
    let mut errored = false;
    let mut step_used = None;
    let mut started = std::collections::HashSet::new();

    while let Some(line) = lines.next_line().await? {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        if session.is_none() {
            if let Some(id) = msg["sessionID"].as_str() {
                session = Some(id.to_owned());
                let _ = tx.send(AgentEvent::Session(id.to_owned()));
            }
        }
        let part = &msg["part"];
        match msg["type"].as_str() {
            Some("text") => {
                let t = part["text"].as_str().unwrap_or_default();
                if !t.is_empty() {
                    // `run` hands a part over when it is complete.
                    let _ = tx.send(AgentEvent::Text(t.to_owned()));
                    let _ = tx.send(AgentEvent::Said);
                }
            }
            Some("reasoning") => {
                let t = part["text"].as_str().unwrap_or_default();
                if !t.is_empty() {
                    let _ = tx.send(AgentEvent::Thinking(t.to_owned()));
                }
            }
            Some("tool_use") => {
                let id = part["callID"].as_str().or(part["id"].as_str()).unwrap_or_default().to_owned();
                let state = &part["state"];
                // A call to the list of steps (`todowrite`) is told by what it does to the list.
                let listed = todo_of(part);
                if started.insert(id.clone()) {
                    let name = tool_name(part["tool"].as_str().unwrap_or("tool"));
                    let summary = listed.as_ref().map_or_else(|| summary(&state["input"]), |op| short(&op.summary(), 160));
                    let _ = tx.send(AgentEvent::ToolUse { id: id.clone(), name, summary });
                }
                if let Some(op) = listed {
                    let _ = tx.send(AgentEvent::Todo(op));
                }
                match state["status"].as_str() {
                    Some("completed") => {
                        let out = state["output"].as_str().unwrap_or_default().to_owned();
                        let _ = tx.send(AgentEvent::ToolResult { id, output: out, is_error: false });
                    }
                    Some("error") => {
                        let out = state["error"].as_str().unwrap_or_default().to_owned();
                        let _ = tx.send(AgentEvent::ToolResult { id, output: out, is_error: true });
                    }
                    _ => {}
                }
            }
            Some("step_finish") => {
                let tokens = &part["tokens"];
                if let Some(AgentEvent::Context { used, window }) = step_context(tokens) {
                    step_used = used;
                    let _ = tx.send(AgentEvent::Context { used, window });
                }
                let model = req.model.clone().filter(|m| m != DEFAULT_MODEL).unwrap_or_else(|| "opencode".into());
                let _ = tx.send(AgentEvent::Cost {
                    model,
                    cost_usd: part["cost"].as_f64().unwrap_or(0.0),
                    input_tokens: tokens["input"].as_u64().unwrap_or(0),
                    output_tokens: tokens["output"].as_u64().unwrap_or(0),
                });
            }
            Some("error") => {
                errored = true;
                let e = &msg["error"];
                let m = e["data"]["message"].as_str().or(e["message"].as_str()).or(e["name"].as_str()).unwrap_or("opencode reported an error");
                let _ = tx.send(AgentEvent::Error(short(m, 400)));
            }
            _ => {}
        }
    }
    let status = child.wait().await?;
    if !status.success() && !errored {
        let err = err_task.await.unwrap_or_default();
        let m = if err.trim().is_empty() { format!("opencode exited with {status}") } else { short(err.trim(), 400) };
        let _ = tx.send(AgentEvent::Error(m));
    }
    if status.success() && !errored && v2 && req.remote.is_none()
        && let Some(session) = session
        && let Some((latest, cache_hit)) = session_context(&database(), &session, started_at)
        && let Some(AgentEvent::Context { used: Some(used), .. }) = step_context(&latest["tokens"])
    {
        let model = &latest["model"];
        // This runs outside the sandbox, so not in the folder of an isolated project: OpenCode would
        // load the plugins there.
        let dir = if req.sandbox { crate::platform::home() } else { req.project_dir.clone() };
        let window = model_window(&program, &dir, model).await;
        let _ = tx.send(AgentEvent::OpenCodeContext { used: step_used.unwrap_or(used), window, cache_hit });
    }
    Ok(())
}

/// The turn's process. Dropped before it exits (the turn was stopped), it is asked to stop
/// so OpenCode records the interruption instead of resuming the turn on its next start.
struct Turn(Option<tokio::process::Child>);

impl Drop for Turn {
    fn drop(&mut self) {
        if let Some(child) = self.0.take() {
            crate::platform::terminate(child, std::time::Duration::from_secs(5));
        }
    }
}

/// OpenCode 2.x can omit step_finish from stdout. Read completed assistant
/// messages from its local session, newest first, without writing to the database.
fn session_context(path: &std::path::Path, session: &str, started_at: u64) -> Option<(Value, Option<f64>)> {
    let db = rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    read_session_context(&db, session, started_at)
}

fn read_session_context(db: &rusqlite::Connection, session: &str, started_at: u64) -> Option<(Value, Option<f64>)> {
    let mut stmt = db.prepare("select data from session_message where session_id = ?1 and type = 'assistant' order by seq desc").ok()?;
    let rows = stmt.query_map([session], |row| row.get::<_, String>(0)).ok()?;
    let mut latest = None;
    let (mut prompt, mut read) = (0.0, 0.0);
    for row in rows {
        let Ok(message) = serde_json::from_str::<Value>(&row.ok()?) else { continue };
        let tokens = &message["tokens"];
        let Some(input) = tokens["input"].as_u64() else { continue };
        let cached = tokens["cache"]["read"].as_u64().unwrap_or_default() as f64;
        read += cached;
        prompt += input as f64 + cached + tokens["cache"]["write"].as_u64().unwrap_or_default() as f64;
        if latest.is_none() && message["time"]["created"].as_u64().is_some_and(|created| created >= started_at) {
            latest = Some(message);
        }
    }
    Some((latest?, (prompt > 0.0).then(|| 100.0 * read / prompt)))
}

async fn model_window(program: &std::path::Path, dir: &std::path::Path, model: &Value) -> Option<u64> {
    let mut cmd = crate::platform::acmd(program);
    cmd.current_dir(dir).args(["api", "GET", "/api/model"]).stdin(Stdio::null()).kill_on_drop(true);
    let output = tokio::time::timeout(std::time::Duration::from_secs(5), cmd.output()).await.ok()?.ok()?;
    if !output.status.success() {
        return None;
    }
    context_limit(&serde_json::from_slice(&output.stdout).ok()?, model)
}

fn context_limit(catalog: &Value, model: &Value) -> Option<u64> {
    let provider = model["providerID"].as_str()?;
    let id = model["id"].as_str()?;
    catalog["data"].as_array()?.iter()
        .find(|entry| entry["providerID"].as_str() == Some(provider) && entry["id"].as_str() == Some(id))?
        ["limit"]["context"].as_u64().filter(|&n| n > 0)
}

/// Each step reports its own context, including cached tokens. Do not sum steps.
fn step_context(tokens: &Value) -> Option<AgentEvent> {
    Some(AgentEvent::Context { used: Some(step_used(tokens)?), window: None })
}

fn step_used(tokens: &Value) -> Option<u64> {
    tokens["total"].as_u64().filter(|&total| total > 0).or_else(|| {
        let input = tokens["input"].as_u64()?;
        Some(
            input.saturating_add(tokens["output"].as_u64().unwrap_or(0))
                .saturating_add(tokens["reasoning"].as_u64().unwrap_or(0))
                .saturating_add(tokens["cache"]["read"].as_u64().unwrap_or(0))
                .saturating_add(tokens["cache"]["write"].as_u64().unwrap_or(0)),
        )
    })
}

/// The agent's list of steps, if this tool call writes it: OpenCode's `todowrite` takes the
/// whole list, in the shape of Claude Code's `TodoWrite`.
fn todo_of(part: &Value) -> Option<crate::todo::Op> {
    let input = &part["state"]["input"];
    (part["tool"] == "todowrite" && input["todos"].is_array()).then(|| crate::todo::op("", "TodoWrite", input)).flatten()
}

/// OpenCode's lowercase tool ids, shown under the names the other drivers use.
fn tool_name(tool: &str) -> String {
    match tool {
        "bash" | "shell" => "Bash".into(),
        "edit" | "write" | "patch" => "Edit".into(),
        "read" => "Read".into(),
        "grep" => "Grep".into(),
        "glob" => "Glob".into(),
        other => other.to_owned(),
    }
}

fn summary(input: &Value) -> String {
    for key in ["command", "filePath", "pattern", "path", "url", "description"] {
        if let Some(s) = input[key].as_str() {
            return whole(s, GIVEN);
        }
    }
    if input.is_null() { String::new() } else { whole(&input.to_string(), GIVEN) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_list_of_steps_is_read_from_the_todowrite_tool() {
        use crate::todo::{Op, Status, Todo};
        let part = json!({"type":"tool","callID":"c1","tool":"todowrite","state":{"status":"completed","input":{"todos":[
            {"content":"Read the config","status":"completed","priority":"high","id":"1"},
            {"content":"Bump the engine","status":"in_progress","priority":"high","id":"2"},
            {"content":"Dropped","status":"cancelled","priority":"low","id":"3"}]},"output":"[]"}});
        let list = Op::Write(vec![
            Todo { text: "Read the config".into(), status: Status::Completed },
            Todo { text: "Bump the engine".into(), status: Status::Running },
            Todo { text: "Dropped".into(), status: Status::Pending },
        ]);
        assert_eq!(todo_of(&part), Some(list));
        // Its step in the thread says what is worked on.
        assert_eq!(todo_of(&part).map(|op| op.summary()).as_deref(), Some("Bump the engine"));
        // Before the input is there, and for any other tool: nothing.
        assert_eq!(todo_of(&json!({"tool":"todowrite","state":{"status":"pending","input":{}}})), None);
        assert_eq!(todo_of(&json!({"tool":"bash","state":{"input":{"todos":[]}}})), None);
    }

    #[test]
    fn names_and_summaries() {
        assert_eq!(tool_name("bash"), "Bash");
        assert_eq!(tool_name("webfetch"), "webfetch");
        assert_eq!(summary(&json!({"command":"ls -la"})), "ls -la");
        assert_eq!(summary(&Value::Null), "");
    }

    #[test]
    fn version_two_is_spoken_to_over_acp() {
        use crate::catalog::Access::{Auto, AutoEdits, Full, Supervised};
        let permission = |access| spec(access).env.into_iter().find(|(name, _)| name == "OPENCODE_CONFIG_CONTENT").map(|(_, value)| serde_json::from_str::<Value>(&value).unwrap()["permission"].clone());
        // What the access level does not allow outright is asked for, not refused.
        assert_eq!(permission(Supervised), Some(json!({"edit": "ask", "bash": "ask"})));
        assert_eq!(permission(AutoEdits), Some(json!({"edit": "allow", "bash": "ask"})));
        assert_eq!((permission(Auto), permission(Full)), (Some(json!({"edit": "allow", "bash": "allow"})), Some(json!({"edit": "allow", "bash": "allow"}))));
        let spec = spec(Supervised);
        assert_eq!(spec.args, ["acp"]);
        assert_eq!((spec.calls, spec.stop, spec.effort), (acp::Calls::InputLater, acp::Stop::Leave, acp::Effort::ConfigOption));
        assert_eq!(spec.client_meta["opencode/child-session-updates"], true);
        assert!(spec.family.is_some(), "its sub-agents outlast the prompt");
        // Somebody can be asked now; `run`, which cannot ask, still refuses.
        assert!(super::super::test_request(crate::model::ProviderKind::OpenCode, Supervised, true).can_ask());
        assert_eq!(Supervised.opencode_permission()["permission"], json!({"edit": "deny", "bash": "deny"}));
    }

    #[test]
    fn a_turns_cost_is_what_the_sessions_cost_grew_by() {
        assert_eq!(turn_cost(Some(0.5), Some(0.75)), 0.25);
        assert_eq!(turn_cost(Some(0.0), Some(0.0)), 0.0);
        // Not known before, or never said: nothing is put down rather than the whole session.
        assert_eq!((turn_cost(None, Some(3.0)), turn_cost(Some(1.0), None)), (0.0, 0.0));
        assert_eq!(turn_cost(Some(2.0), Some(1.5)), 0.0);

        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch("create table session_v2 (id text, parent_id text, cost real);
            insert into session_v2 values ('s', null, 0.5), ('child', 's', 0.25), ('grandchild', 'child', 0.125), ('other', null, 9.0);").unwrap();
        // With what its subagents spent, as OpenCode counts a session's cost.
        assert_eq!(family_cost(&db, "s"), Some(0.875));
        assert_eq!(family_cost(&db, "child"), Some(0.375));
        assert_eq!(family_cost(&db, "missing"), None);
        // OpenCode 1.x keeps no such table.
        assert_eq!(family_cost(&rusqlite::Connection::open_in_memory().unwrap(), "s"), None);
        // Its tokens the same way, where the records count them.
        assert_eq!(family_tokens(&db, "s"), None);
        db.execute_batch("alter table session_v2 add column tokens_input integer not null default 0; alter table session_v2 add column tokens_output integer not null default 0;
            update session_v2 set tokens_input = 4578, tokens_output = 16 where id = 's'; update session_v2 set tokens_input = 22, tokens_output = 4 where id = 'child';").unwrap();
        assert_eq!((family_tokens(&db, "s"), family_tokens(&db, "missing")), (Some((4600, 20)), None));
        assert_eq!((turn_tokens((100, 5), (4600, 20)), turn_tokens((4600, 20), (4600, 20)), turn_tokens((9, 9), (0, 0))), (Some((4500, 15)), None, None));
        // A new session has cost nothing yet.
        let new = super::super::test_request(crate::model::ProviderKind::OpenCode, crate::catalog::Access::Full, false);
        assert_eq!((spent_before(&new), tokens_before(&new)), (Some(0.0), Some((0, 0))));
    }

    #[test]
    fn a_turn_that_plans_edits_nothing_at_any_access_level() {
        use crate::catalog::Access;
        for access in [Access::Supervised, Access::AutoEdits, Access::Auto, Access::Full] {
            for config in [access.opencode_asking(), access.opencode_permission()] {
                let planned: Value = serde_json::from_str(&permission(config.clone(), true)).unwrap();
                assert_eq!((&planned["permission"]["edit"], &planned["permission"]["bash"]), (&json!("deny"), &config["permission"]["bash"]));
                assert_eq!(permission(config.clone(), false), config.to_string());
            }
        }
        let mut req = super::super::test_request(crate::model::ProviderKind::OpenCode, Access::Full, false);
        assert!(!args(&req, true).iter().any(|arg| arg == "--agent"));
        req.plan = true;
        assert!(args(&req, false).windows(2).any(|pair| pair[0] == "--agent" && pair[1] == "plan"));
    }

    #[test]
    fn a_session_has_work_for_as_long_as_opencodes_records_say() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch("create table session_v2 (id text, parent_id text, time_suspended integer, doorbell integer);
            create table job (id text, session_id text, child_session_id text, kind text, status text, time_created integer);
            insert into session_v2 values ('s', null, null, 0), ('working', 's', 1798402739362, 0), ('rung', 's', null, 1), ('done', 's', null, 0), ('stranger', null, 1798402739362, 0);
            insert into job values ('begun', 's', 'begun', 'subagent', 'running', 2000), ('left-behind', 's', 'left-behind', 'subagent', 'running', 500),
                ('shell', 's', 'shell', 'shell', 'running', 2000), ('over', 's', 'over', 'subagent', 'completed', 2000);").unwrap();
        let busy = |sessions: &[&str]| {
            let mut busy = busy_in(&db, &sessions.iter().map(|session| session.to_string()).collect::<Vec<_>>(), 1000).unwrap();
            busy.sort();
            busy
        };
        // Being worked on, owed a round, or started in this turn and not begun.
        assert_eq!(busy(&["s", "working", "rung", "done"]), ["begun", "rung", "working"]);
        // Only what was asked about: another session's work is not this turn's.
        assert_eq!((busy(&["done"]), busy(&["s"])), (vec![], vec!["begun".to_owned()]));
        // Records laid out another way are not read at all.
        assert_eq!(busy_in(&rusqlite::Connection::open_in_memory().unwrap(), &["s".to_owned()], 0), None);
        assert_eq!(unread(&["s".to_owned()], 0), None);
    }

    #[test]
    fn version_two_runs_standalone() {
        assert!(is_v2("opencode v2.4.5\n") && is_v2("2.0.0") && !is_v2("1.14.2") && !is_v2(""));
    }

    #[test]
    fn sends_exact_variant_and_leaves_default_alone() {
        let mut req = TurnRequest {
            provider: crate::model::ProviderKind::OpenCode,
            model: Some("opencode-go/example".into()),
            effort: Some("none".into()),
            service_tier: None,
            project_dir: ".".into(), prompt: "test".into(), command: None, attachments: vec![],
            session_id: None, access: Default::default(), sandbox: false, remote: None, acp: None,
            from: None,
            anew: None,
            answers: None, steers: None, next: None, allowed: vec![], plan: false, planning: None, hold: None, seat: None, mcp: None,
        };
        assert!(args(&req, true).iter().any(|arg| arg == "opencode-go/example#none"));
        assert!(args(&req, false).windows(2).any(|pair| pair[0] == "--variant" && pair[1] == "none"));
        req.effort = Some("default".into());
        assert!(args(&req, true).iter().any(|arg| arg == "opencode-go/example"));
        assert!(!args(&req, false).iter().any(|arg| arg == "--variant"));
    }

    #[test]
    fn reports_step_context_with_cached_tokens() {
        let mut tokens = json!({"input": 100, "output": 20, "reasoning": 10, "cache": {"read": 1000, "write": 50}});
        assert_eq!(step_context(&tokens), Some(AgentEvent::Context { used: Some(1180), window: None }));
        tokens["total"] = json!(1170);
        assert_eq!(step_context(&tokens), Some(AgentEvent::Context { used: Some(1170), window: None }));
        assert_eq!(step_context(&Value::Null), None);
    }

    #[test]
    fn reads_current_context_and_session_cache_rate() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch("create table session_message (session_id text, type text, seq integer, data text)").unwrap();
        for (seq, created, input, read, write) in [(1, 100, 50, 30, 20), (2, 200, 60, 40, 0)] {
            let message = json!({"time": {"created": created}, "tokens": {"input": input, "cache": {"read": read, "write": write}}});
            db.execute("insert into session_message values ('session', 'assistant', ?1, ?2)", rusqlite::params![seq, message.to_string()]).unwrap();
        }
        let (latest, rate) = read_session_context(&db, "session", 150).unwrap();
        assert_eq!(step_context(&latest["tokens"]), Some(AgentEvent::Context { used: Some(100), window: None }));
        assert_eq!(rate, Some(35.0));
        assert!(read_session_context(&db, "session", 201).is_none());
    }

    #[test]
    fn looks_up_context_limit_for_the_actual_provider_and_model() {
        let catalog = json!({"data": [
            {"providerID": "opencode", "id": "deepseek", "limit": {"context": 100000}},
            {"providerID": "opencode-go", "id": "deepseek", "limit": {"context": 1000000}}
        ]});
        assert_eq!(context_limit(&catalog, &json!({"providerID": "opencode-go", "id": "deepseek"})), Some(1000000));
        assert_eq!(context_limit(&catalog, &json!({"providerID": "other", "id": "deepseek"})), None);
    }
}
