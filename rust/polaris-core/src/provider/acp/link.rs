//! The process of an ACP agent for as long as it is needed, and how it leaves.

use super::asks::settled;
use super::conn::{Conn, GONE};
use super::follow::settle;
use super::forms::form_refused;
use super::own::Own;
use super::{Stop, own};
use crate::provider::ended::Errors;
use crate::provider::leaving::Held;
use anyhow::Result;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::process::Child;
use tokio::time::timeout;

/// The agent's process and the line to it. Dropped before the turn is over (the user stopped it,
/// or it failed), or while the agent has something going after it, it is seen off on the side
/// ([`see_off`]).
pub(super) struct Link {
    pub(super) conn: Option<Conn>,
    pub(super) child: Option<Child>,
    errors: Errors,
    stop: Stop,
    /// Counted among those that are waited for ([`crate::provider::leaving`]) until it has gone.
    pub(super) held: Option<Held>,
}

impl Link {
    pub(super) fn new(mut child: Child, stop: Stop) -> Result<Link> {
        let (conn, errors) = (Conn::new(&mut child)?, Errors::of(&mut child));
        Ok(Link { conn: Some(conn), child: Some(child), errors, stop, held: Some(Held::new()) })
    }

    /// It is not needed any more.
    pub(super) async fn close(mut self) {
        let (Some(mut conn), Some(mut child)) = (self.conn.take(), self.child.take()) else { return };
        match self.stop {
            _ if conn.deaf => return end(conn, child).await,
            Stop::Leave => return leave(conn, child).await,
            // What it has going in the background would outlive it.
            Stop::Close if conn.busy => {
                let _ = timeout(CLOSE_LIMIT, close_session(&mut conn)).await;
            }
            Stop::Close | Stop::Kill => {}
        }
        let _ = child.kill().await;
    }

    /// Why nothing more comes of it, as nobody asked it to go.
    pub(super) async fn why(&mut self) -> String {
        let how = match self.child.as_mut() {
            Some(child) => self.errors.how(child).await,
            None => None,
        };
        how.map_or_else(|| GONE.to_owned(), |how| format!("the agent exited with {how}"))
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let (Some(conn), Some(child)) = (self.conn.take(), self.child.take()) else { return };
        // Somewhere that outlives the turn. Where there is no such place, `child` is killed as it
        // drops here.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let (held, stop) = (self.held.take(), self.stop);
            runtime.spawn(async move {
                see_off(conn, child, stop).await;
                drop(held);
            });
        }
    }
}

/// How long a stopped agent may take to say that its prompt is over, one that is left to go
/// ([`Stop::Leave`]) and any other, to close its session, and to leave once its input is closed.
/// OpenCode gives its own tools five seconds to stop.
const LEAVES_LIMIT: Duration = Duration::from_secs(8);
const CANCEL_LIMIT: Duration = Duration::from_secs(4);
const CLOSE_LIMIT: Duration = Duration::from_secs(4);
const LEAVE_LIMIT: Duration = Duration::from_secs(3);

/// How long one that does not answer gets to end by itself when the system asks it to.
const GRACE: Duration = Duration::from_secs(2);

/// Ends a turn the agent's own way: it is told that the prompt is cancelled, and its answer to
/// that is waited for. It may note how far it came until then, and ends the commands it runs;
/// just killed, it would leave them behind. What it has going apart from the prompt is stopped as
/// well, and then it goes ([`Stop`]).
async fn see_off(mut conn: Conn, mut child: Child, stop: Stop) {
    let session = conn.session.clone().filter(|_| conn.prompt.is_some() || conn.busy);
    let limit = if stop == Stop::Leave { LEAVES_LIMIT } else { CANCEL_LIMIT };
    let mut answers = true;
    if let Some(session) = &session {
        conn.cancel(session);
        // What it had asked leave for is turned down with the prompt, as the protocol says.
        conn.decline(|_| true);
        if let Some(prompt) = conn.prompt.take() {
            answers = timeout(limit, answered(&mut conn, prompt)).await.is_ok();
        }
    } else {
        // The prompt was answered and the turn stayed for its sub-agents: what one of them had
        // asked leave for is turned down all the same.
        conn.decline(|_| true);
    }
    match stop {
        Stop::Leave => {
            settle(&mut conn).await;
            return leave(conn, child).await;
        }
        Stop::Close if session.is_some() && answers => answers = timeout(CLOSE_LIMIT, close_session(&mut conn)).await.is_ok(),
        Stop::Close | Stop::Kill => {}
    }
    if answers {
        let _ = child.kill().await;
    } else {
        end(conn, child).await;
    }
}

/// Ends one that does not answer, and waits until it has gone.
async fn end(conn: Conn, child: Child) {
    drop(conn);
    let _ = crate::platform::terminate(child, GRACE).await;
}

/// Closes the agent's session, which ends what it has going there. Where it does not know how to,
/// nothing is said.
async fn close_session(conn: &mut Conn) {
    if let Some(session) = conn.session.clone().filter(|_| conn.closes) {
        let name = conn.request("session/close", json!({"sessionId": session}));
        answered(conn, name).await;
    }
}

/// Reads on until the request of that `name` is answered, or nothing more can come. What the agent
/// asks meanwhile is turned down.
async fn answered(conn: &mut Conn, name: u64) {
    while let Ok(Some(line)) = conn.lines.next_line().await {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        if let Some(reply) = refusal(&msg) {
            conn.say(&reply);
        } else if msg["method"].is_string() {
            conn.kids.note(&msg);
        } else if msg["id"] == name {
            return;
        }
    }
}

/// The answer to what an agent asks once its turn is over: leave is not given.
pub(super) fn refusal(msg: &Value) -> Option<Value> {
    let id = msg.get("id").filter(|_| msg["method"].is_string())?;
    let method = msg["method"].as_str().unwrap_or_default();
    let result = match (method, own::request(method, &msg["params"])) {
        ("session/request_permission", _) => settled(None),
        ("elicitation/create", _) => form_refused(),
        (_, Some((Own::Questions(whose), _))) => own::stopped(whose),
        (_, Some((Own::Plan(whose), _))) => own::plan_kept(whose),
        _ => return Some(not_supported(id)),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

pub(super) fn not_supported(id: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "not supported"}})
}

/// Closes the agent's input, which is how it is told to go, and kills it only if it stays.
async fn leave(conn: Conn, mut child: Child) {
    drop(conn);
    if timeout(LEAVE_LIMIT, child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::played::{child, command_request, family, marked, marks, no_sh, scripted};
    use std::time::Instant;

    /// What the "agent" has noted by the time that it has noted `last`. One that is killed then
    /// would need a moment to note anything more.
    async fn noted(log: &std::path::Path, last: &str) -> String {
        let until = Instant::now() + Duration::from_secs(20);
        while !std::fs::read_to_string(log).is_ok_and(|noted| noted.contains(last)) && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(if last == "left\n" { 0 } else { 700 })).await;
        std::fs::read_to_string(log).unwrap_or_default()
    }

    fn log_of(name: &str) -> std::path::PathBuf {
        let log = std::env::temp_dir().join(format!("polaris-acp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_file(&log);
        log
    }

    /// The "agent" notes what it is told and what happens to it.
    #[tokio::test]
    async fn a_stopped_turn_is_told_and_its_answer_waited_for() {
        if no_sh() {
            return;
        }
        let script = r#"while read -r line; do
  case "$line" in
    *'"session/request_permission"'*) ;;
    *'"session/prompt"'*) printf '%s\n' "$L1";;
    *'"session/cancel"'*) echo cancel >> "$1"; sleep 0.3; echo answered >> "$1"; printf '{"jsonrpc":"2.0","id":1,"result":{"stopReason":"cancelled"}}\n';;
    *'"cancelled"'*) echo refused >> "$1";;
    *'"session/close"'*) echo closed >> "$1"; printf '{"jsonrpc":"2.0","id":2,"result":{}}\n';;
  esac
done
echo left >> "$1""#;
        let run = |stop: Stop, name: &str, last: &'static str| {
            let log = log_of(name);
            async move {
                let asks = json!({"jsonrpc": "2.0", "id": 77, "method": "session/request_permission", "params": command_request()});
                let mut link = Link::new(scripted(script, [asks]).arg(&log).spawn().unwrap(), stop).unwrap();
                let conn = link.conn.as_mut().unwrap();
                (conn.session, conn.closes) = (Some("s".into()), true);
                conn.prompt = Some(conn.request("session/prompt", json!({"sessionId": "s"})));
                // It asks for leave, and the user stops the turn instead.
                let asked = timeout(Duration::from_secs(20), conn.lines.next_line()).await.unwrap().unwrap().unwrap();
                assert!(asked.contains("request_permission"));
                conn.asked.push((json!(77), settled(None)));
                drop(link);
                noted(&log, last).await
            }
        };
        // In the order the agent got to them: the stop, its own answer to the prompt, the refusal of
        // what it had asked. Then it is left to go, or killed, once its session is closed or at once.
        let (leaves, closes, killed) = tokio::join!(run(Stop::Leave, "leave", "left\n"), run(Stop::Close, "close", "closed\n"), run(Stop::Kill, "kill", "answered\n"));
        assert_eq!(leaves, "cancel\nanswered\nrefused\nleft\n");
        assert_eq!(closes, "cancel\nanswered\nrefused\nclosed\n");
        assert!(killed == "cancel\nanswered\n" || killed == "cancel\nanswered\nrefused\n", "{killed}");
    }

    /// One that is at nothing is not talked to any more, and neither is one that has no session yet.
    #[tokio::test]
    async fn an_agent_that_is_done_goes_at_once() {
        if no_sh() {
            return;
        }
        let script = "while read -r line; do echo told >> \"$1\"; done; echo left >> \"$1\"";
        let log = log_of("done");
        let link = Link::new(scripted(script, []).arg(&log).spawn().unwrap(), Stop::Leave).unwrap();
        link.close().await;
        assert_eq!(std::fs::read_to_string(&log).unwrap_or_default(), "left\n", "it goes when its input closes");
        for busy in [false, true] {
            let log = log_of(if busy { "busy" } else { "idle" });
            let mut link = Link::new(scripted(script, []).arg(&log).spawn().unwrap(), Stop::Close).unwrap();
            let conn = link.conn.as_mut().unwrap();
            (conn.session, conn.closes, conn.busy) = (Some("s".into()), true, busy);
            let began = Instant::now();
            link.close().await;
            // It does not answer here, and is killed all the same.
            assert_eq!((began.elapsed() >= CLOSE_LIMIT, std::fs::read_to_string(&log).unwrap_or_default().as_str()), (busy, if busy { "told\n" } else { "" }));
        }
    }

    /// One that did not even end its prompt is not talked to any more. It is gone, with the programs
    /// that it runs as, before another one takes its place.
    #[tokio::test]
    async fn an_agent_that_does_not_hear_is_ended() {
        if no_sh() {
            return;
        }
        let log = log_of("deaf");
        let mut link = Link::new(scripted("trap '' INT TERM; while :; do echo here >> \"$1\"; sleep 0.1; done", []).arg(&log).spawn().unwrap(), Stop::Close).unwrap();
        noted(&log, "here").await;
        link.conn.as_mut().unwrap().deaf = true;
        link.close().await;
        let words = || std::fs::read_to_string(&log).unwrap().len();
        let then = words();
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(words(), then, "it is still there");
    }

    /// The "agent" notes which sessions it is told to close. Its sub-agent, once closed, wakes the
    /// session that started it, as OpenCode's do. A slow machine may see one told twice, which does
    /// nothing where there is no work left.
    #[tokio::test]
    async fn a_stop_reaches_the_sub_agents_and_the_session_they_wake() {
        if no_sh() {
            return;
        }
        let log = log_of("settle");
        let script = r#"while read -r line; do
  case "$line" in
    *'"session/close"'*'"stop-child"'*) [ -e "$1/stop-child" ] || continue; echo "close child" >> "$2"; touch "$1/stop-session"; rm -f "$1/stop-child"; printf '%s\n' "$L1";;
    *'"session/close"'*'"stop-session"'*) [ -e "$1/stop-session" ] || continue; echo "close session" >> "$2"; rm -f "$1/stop-session";;
  esac
done
echo left >> "$2""#;
        std::fs::write(marks().join("stop-child"), "").unwrap();
        let agent = scripted(script, [child("stop-child", "interrupted")]).arg(marks()).arg(&log).spawn().unwrap();
        let mut link = Link::new(agent, Stop::Leave).unwrap();
        let conn = link.conn.as_mut().unwrap();
        // The prompt was answered, and the turn stays for the sub-agent when the user stops it.
        (conn.session, conn.family) = (Some("stop-session".into()), Some((family(marked), 0)));
        conn.kids.note(&child("stop-child", "running"));
        drop(link);
        assert_eq!(noted(&log, "left\n").await, "close child\nclose session\nleft\n");
    }

    /// What it only has going in the background ends with it: nobody is told to close then, unless
    /// its session has just gone on.
    #[tokio::test]
    async fn a_stop_at_rest_ends_what_runs_in_the_background() {
        if no_sh() {
            return;
        }
        let script = r#"while read -r line; do
  case "$line" in *'"session/close"'*) echo close >> "$2"; rm -f "$1/rest-session";; esac
done
echo left >> "$2""#;
        for (name, goes_on, told) in [("rests", false, vec!["left"]), ("goes-on", true, vec!["close", "left"])] {
            let log = log_of(name);
            if goes_on {
                std::fs::write(marks().join("rest-session"), "").unwrap();
            }
            let mut link = Link::new(scripted(script, []).arg(marks()).arg(&log).spawn().unwrap(), Stop::Leave).unwrap();
            let conn = link.conn.as_mut().unwrap();
            (conn.session, conn.busy, conn.family) = (Some("rest-session".into()), true, Some((family(marked), 0)));
            drop(link);
            let noted = noted(&log, "left\n").await;
            // One that takes its time is told again.
            let mut heard: Vec<&str> = noted.lines().collect();
            heard.dedup();
            assert_eq!(heard, told);
        }
    }

    #[tokio::test]
    async fn an_agent_that_ends_by_itself_says_how() {
        if no_sh() {
            return;
        }
        let mut agent = scripted("echo 'Error: no space left' >&2; exit 3", []);
        agent.stderr(std::process::Stdio::piped());
        let mut link = Link::new(agent.spawn().unwrap(), Stop::Kill).unwrap();
        assert_eq!(link.why().await, "the agent exited with exit code: 3: Error: no space left".replace("exit code", if cfg!(windows) { "exit code" } else { "exit status" }));
    }
}
