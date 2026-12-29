//! The process of an ACP agent for as long as its turn runs, and how it leaves.

use super::asks::settled;
use super::conn::{Conn, FOLLOW_SETTLE};
use super::forms::form_refused;
use super::own::Own;
use super::{Stop, own};
use crate::provider::leaving::Held;
use anyhow::Result;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;

/// The agent's process and the line to it, for as long as the turn runs. Dropped before the
/// turn is over (the user stopped it, or it failed), an agent that is to be told of a stop
/// ([`Stop::Cancel`]) is wound down on the side; any other dies with its process.
pub(super) struct Link {
    pub(super) conn: Option<Conn>,
    child: Option<tokio::process::Child>,
    stop: Stop,
    /// Counted among those that are told ([`super::leaving`]) until it has gone.
    pub(super) held: Option<Held>,
}

impl Link {
    pub(super) fn new(mut child: tokio::process::Child, stop: Stop) -> Result<Link> {
        Ok(Link { conn: Some(Conn::new(&mut child)?), child: Some(child), stop, held: (stop == Stop::Cancel).then(Held::new) })
    }

    /// The turn is over: the agent goes.
    pub(super) async fn close(mut self) {
        let (Some(conn), Some(mut child)) = (self.conn.take(), self.child.take()) else { return };
        match self.stop {
            Stop::Kill => {
                drop(conn);
                let _ = child.kill().await;
            }
            Stop::Cancel => leave(conn, child).await,
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let (Some(conn), Some(child)) = (self.conn.take(), self.child.take()) else { return };
        // Somewhere that outlives the turn. Where there is no such place, or the agent is not
        // one to be told, `child` is killed as it drops here.
        if self.stop == Stop::Cancel && let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let held = self.held.take();
            runtime.spawn(async move {
                wind_down(conn, child).await;
                drop(held);
            });
        }
    }
}

/// How long a stopped agent may take to say that its prompt is over, and how long to leave
/// once its input is closed. OpenCode gives its own tools five seconds to stop.
const CANCEL_LIMIT: Duration = Duration::from_secs(8);
const LEAVE_LIMIT: Duration = Duration::from_secs(3);

/// Ends a turn the agent's own way: it is told that the prompt is cancelled, its answer to the
/// prompt is waited for (closing its input before that would cut the stop short), its
/// sub-agents are stopped where they work on by themselves ([`settle`]), and then it is left
/// to go.
async fn wind_down(mut conn: Conn, child: tokio::process::Child) {
    if let Some((session, prompt)) = conn.prompt.take() {
        let answered = async {
            conn.send(json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}})).await.ok()?;
            // What it had asked leave for is turned down with the prompt, as the protocol says.
            for (rpc, no) in std::mem::take(&mut conn.asked) {
                conn.send(json!({"jsonrpc": "2.0", "id": rpc, "result": no})).await.ok()?;
            }
            while let Ok(Some(line)) = conn.lines.next_line().await {
                let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
                if let Some(reply) = refusal(&msg) {
                    conn.send(reply).await.ok()?;
                } else if msg["method"].is_string() {
                    conn.kids.note(&msg);
                } else if msg["id"] == prompt {
                    return Some(());
                }
            }
            None
        };
        let _ = tokio::time::timeout(CANCEL_LIMIT, answered).await;
    } else {
        // The prompt was answered and the turn stayed for its sub-agents: what one of them
        // had asked leave for is turned down all the same.
        for (rpc, no) in std::mem::take(&mut conn.asked) {
            let _ = conn.send(json!({"jsonrpc": "2.0", "id": rpc, "result": no})).await;
        }
    }
    settle(&mut conn).await;
    leave(conn, child).await;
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

/// How long the sessions of a turn that is over may take to stop, how long each look at the
/// line takes meanwhile, and after how long a session that still works is told again.
const SETTLE_LIMIT: Duration = Duration::from_secs(5);
const SETTLE_TICK: Duration = Duration::from_millis(100);
const SETTLE_AGAIN: Duration = Duration::from_millis(600);

/// Stops what a turn's sub-agents still do, and what its own session does when they report, or
/// for a command ([`Family`]): each session that works is told to close, which interrupts it,
/// until the agent's records say that nothing is left. Telling the sub-agents is not enough: one that
/// is interrupted reports to the session that started it, which wakes that one (OpenCode
/// 2.6.7 then started another sub-agent). Where the records cannot be read, the sub-agents
/// the agent has not said to be over are told, and then, twice, the turn's own session.
pub(super) async fn settle(conn: &mut Conn) {
    let Some((family, session, since)) = conn.family.clone().filter(|_| conn.commanded || !conn.kids.seen.is_empty()) else { return };
    let until = tokio::time::Instant::now() + SETTLE_LIMIT;
    // When each session was last told, and how often.
    let mut told: HashMap<String, (tokio::time::Instant, u32)> = HashMap::new();
    let mut quiet: Option<tokio::time::Instant> = None;
    while tokio::time::Instant::now() < until {
        let sessions: Vec<String> = std::iter::once(&session).chain(&conn.kids.seen).cloned().collect();
        let busy: Vec<String> = match (family.busy)(&sessions, since) {
            Some(busy) => busy,
            None if !conn.kids.open.is_empty() => conn.kids.open.iter().cloned().collect(),
            None => match told.get(&session) {
                Some((at, times)) if *times >= 2 && at.elapsed() >= SETTLE_AGAIN => return,
                _ => vec![session.clone()],
            },
        };
        if !busy.is_empty() {
            quiet = None;
        } else if quiet.get_or_insert_with(tokio::time::Instant::now).elapsed() >= FOLLOW_SETTLE {
            return;
        }
        for id in busy {
            let times = match told.get(&id) {
                Some((at, _)) if at.elapsed() < SETTLE_AGAIN => continue,
                Some((_, times)) => *times,
                None => 0,
            };
            conn.next_id += 1;
            let close = json!({"jsonrpc": "2.0", "id": conn.next_id, "method": "session/close", "params": {"sessionId": id}});
            if conn.send(close).await.is_err() {
                return;
            }
            told.insert(id, (tokio::time::Instant::now(), times + 1));
        }
        match tokio::time::timeout(SETTLE_TICK, conn.lines.next_line()).await {
            Ok(Ok(Some(line))) => {
                let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
                match refusal(&msg) {
                    Some(reply) => {
                        if conn.send(reply).await.is_err() {
                            return;
                        }
                    }
                    None => conn.kids.note(&msg),
                }
            }
            // It left, or its output broke.
            Ok(_) => return,
            Err(_) => {}
        }
    }
}

/// Closes the agent's input, which is how it is told to go, and kills it only if it stays.
pub(super) async fn leave(conn: Conn, mut child: tokio::process::Child) {
    drop(conn);
    if tokio::time::timeout(LEAVE_LIMIT, child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::played::{child, command_request, marked, marks, no_sh, scripted, turn_request};
    use super::super::turn::Turn;
    use super::super::{Asks, Family};
    use crate::catalog::Access;
    use crate::provider::AgentEvent;

    /// The "agent" notes what it is told and what happens to it: a stopped prompt is cancelled
    /// by message, its answer is waited for, and only then is its input closed.
    #[tokio::test]
    async fn a_stopped_turn_is_told_and_left_to_finish() {
        if no_sh() {
            return;
        }
        let script = r#"while read -r line; do
  case "$line" in
    *'"session/request_permission"'*) ;;
    *'"session/prompt"'*) printf '%s\n' "$L1";;
    *'"session/cancel"'*) echo cancel >> "$1"; sleep 0.3; printf '{"jsonrpc":"2.0","id":1,"result":{"stopReason":"cancelled"}}\n'; echo answered >> "$1";;
    *'"cancelled"'*) echo refused >> "$1";;
  esac
done
echo left >> "$1""#;
        let run = |stop: Stop, log: std::path::PathBuf| async move {
            let _ = std::fs::remove_file(&log);
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let (_answer_tx, answers) = crate::provider::Answers::channel();
            let mut req = turn_request(crate::model::ProviderKind::Acp, Access::Supervised, false);
            req.answers = Some(answers);
            let mut turn = Turn::of(&tx, &req, Asks::Plain);
            let asks = json!({"jsonrpc": "2.0", "id": 77, "method": "session/request_permission", "params": command_request()});
            let child = scripted(script, [asks]).arg(&log).spawn().unwrap();
            let mut link = Link::new(child, stop).unwrap();
            let conn = link.conn.as_mut().unwrap();
            // The prompt never answers: the user stops it once the agent's request for leave
            // has reached them.
            let asked = async {
                while let Some(event) = rx.recv().await {
                    if matches!(event, AgentEvent::Ask(_)) {
                        return true;
                    }
                }
                false
            };
            let stopped = tokio::time::timeout(Duration::from_secs(20), async {
                tokio::select! {
                    _ = conn.call("session/prompt", json!({"sessionId": "s"}), &mut turn) => false,
                    asked = asked => asked,
                }
            })
            .await;
            assert_eq!(stopped, Ok(true), "the request reached the user while the prompt waited");
            assert!(conn.prompt.is_some() && conn.asked == [(json!(77), settled(None))]);
            drop(link);
            // The agent goes on the side: until it has left, or for as long as a killed one
            // would have needed to note anything.
            let until = std::time::Instant::now() + if stop == Stop::Cancel { Duration::from_secs(20) } else { Duration::from_secs(1) };
            loop {
                let noted = std::fs::read_to_string(&log).unwrap_or_default();
                if noted.ends_with("left\n") || std::time::Instant::now() > until {
                    return noted;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let dir = std::env::temp_dir();
        let told = run(Stop::Cancel, dir.join(format!("polaris-acp-stop-{}-told", std::process::id()))).await;
        // In the order the agent got to them: the stop, its own answer to the prompt, the
        // refusal of what it had asked, and the end of its input.
        assert_eq!(told, "cancel\nanswered\nrefused\nleft\n");
        // An agent that is not told is gone before it could note anything.
        let killed = run(Stop::Kill, dir.join(format!("polaris-acp-stop-{}-killed", std::process::id()))).await;
        assert_eq!(killed, "");
    }

    /// A turn that ended by itself: the agent that is told of stops goes when its input closes.
    #[tokio::test]
    async fn an_agent_that_is_told_of_stops_leaves_by_itself_at_the_end() {
        if no_sh() {
            return;
        }
        let log = std::env::temp_dir().join(format!("polaris-acp-leave-{}", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let child = scripted("while read -r line; do :; done; echo left >> \"$1\"", []).arg(&log).spawn().unwrap();
        Link::new(child, Stop::Cancel).unwrap().close().await;
        assert_eq!(std::fs::read_to_string(&log).unwrap_or_default(), "left\n");
    }

    /// The "agent" notes which sessions it is told to close. Its sub-agent, once closed,
    /// wakes the session that started it, as OpenCode's do. A slow machine may see one told
    /// twice, which does nothing where there is no work left.
    #[tokio::test]
    async fn a_stop_reaches_the_sub_agents_and_the_session_they_wake() {
        if no_sh() {
            return;
        }
        let log = std::env::temp_dir().join(format!("polaris-acp-settle-{}", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let script = r#"while read -r line; do
  case "$line" in
    *'"session/prompt"'*) touch "$1/stop-child"; printf '%s\n' "$L1" '{"jsonrpc":"2.0","id":1,"result":{"stopReason":"end_turn"}}';;
    *'"session/close"'*'"stop-child"'*) [ -e "$1/stop-child" ] || continue; echo "close child" >> "$2"; touch "$1/stop-session"; rm -f "$1/stop-child"; printf '%s\n' "$L2";;
    *'"session/close"'*'"stop-session"'*) [ -e "$1/stop-session" ] || continue; echo "close session" >> "$2"; rm -f "$1/stop-session";;
  esac
done
echo left >> "$2""#;
        let lines = [child("stop-child", "running"), child("stop-child", "interrupted")];
        let agent = scripted(script, lines).arg(marks()).arg(&log).spawn().unwrap();
        let mut link = Link::new(agent, Stop::Cancel).unwrap();
        let conn = link.conn.as_mut().unwrap();
        conn.family = Some((Family { busy: marked }, "stop-session".into(), 0));
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut turn = Turn::new(&tx, Access::Full);
        let stopped = tokio::time::timeout(Duration::from_secs(30), async {
            conn.call("session/prompt", json!({"sessionId": "stop-session"}), &mut turn).await.unwrap();
            // The user stops the turn while it stays for the sub-agent.
            tokio::select! {
                _ = conn.follow(&mut turn, Family { busy: marked }, "stop-session", 0) => false,
                _ = tokio::time::sleep(Duration::from_millis(600)) => true,
            }
        })
        .await;
        assert_eq!(stopped, Ok(true), "the sub-agent still worked");
        drop(link);
        let until = std::time::Instant::now() + Duration::from_secs(20);
        let noted = loop {
            let noted = std::fs::read_to_string(&log).unwrap_or_default();
            if noted.ends_with("left\n") || std::time::Instant::now() > until {
                break noted;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(noted, "close child\nclose session\nleft\n");
    }
}
