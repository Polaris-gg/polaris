//! Codex's program (`codex app-server`) while it runs, and how it leaves.
//!
//! One whose turn is stopped is told so: it notes in its session how far it came, and ends what
//! it runs. Killed right away, it would leave its commands behind.

use super::turn::Turn;
use super::work::last;
use crate::provider::input::Input;
use crate::provider::leaving::Held;
use crate::provider::short;
use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader, Lines};
use tokio::process::{Child, ChildStdout};
use tokio::task::JoinHandle;
use tokio::time::timeout;

/// How long Codex may take to end what it runs. Then it is asked the system's way, and killed if
/// that does not help either.
const LEAVE_LIMIT: Duration = Duration::from_secs(4);
const GRACE: Duration = Duration::from_secs(2);

/// How long the last words of a program that has ended may take to arrive.
const LAST_WORDS: Duration = Duration::from_secs(2);

pub(super) struct Program {
    /// `None`: it has left, or is on its way.
    pub(super) child: Option<Child>,
    pub(super) lines: Option<Lines<BufReader<ChildStdout>>>,
    pub(super) input: Option<Input>,
    /// Counted among those that are waited for, until it has left.
    pub(super) held: Option<Held>,
    /// What it is at.
    pub(super) turn: Turn,
    /// The end of what it wrote to its error output, once that is closed.
    errors: JoinHandle<String>,
}

impl Program {
    pub(super) fn new(mut child: Child, held: Held) -> Result<Program> {
        let input = child.stdin.take().context("no stdin")?;
        let lines = child.stdout.take().context("no stdout")?;
        let errors = tokio::spawn(end_of(child.stderr.take().context("no stderr")?));
        Ok(Program { child: Some(child), lines: Some(BufReader::new(lines).lines()), input: Some(Input::new(input)), held: Some(held), turn: Turn::default(), errors })
    }

    /// Why it ended, as nobody asked it to.
    pub(super) async fn why(&mut self) -> anyhow::Error {
        let status = match self.child.as_mut() {
            Some(child) => timeout(LAST_WORDS, child.wait()).await.ok().and_then(Result::ok),
            None => None,
        };
        let Some(status) = status else { return anyhow!("codex does not answer any more") };
        let errors = timeout(LAST_WORDS, &mut self.errors).await.ok().and_then(Result::ok).unwrap_or_default();
        let errors = short(last(errors.trim(), 400), 400);
        anyhow!("codex exited with {status}{}{errors}", if errors.is_empty() { "" } else { ": " })
    }

    /// It has done what it was there for.
    pub(super) async fn leave(mut self) {
        if let Some(gone) = self.see_off() {
            let _ = gone.await;
        }
    }

    /// Goes on by itself, whoever waits for it. `None`: it has left already. Where there is
    /// nothing that could see it off, it is killed as it drops.
    fn see_off(&mut self) -> Option<JoinHandle<()>> {
        let mut child = self.child.take()?;
        let runtime = tokio::runtime::Handle::try_current().ok()?;
        let (lines, input, held, turn) = (self.lines.take(), self.input.take(), self.held.take(), std::mem::take(&mut self.turn));
        Some(runtime.spawn(async move {
            let ended = match (lines, input) {
                (Some(mut lines), Some(input)) => timeout(LEAVE_LIMIT, end_all(&mut lines, &input, &turn)).await.is_ok(),
                _ => true,
            };
            if ended {
                let _ = child.kill().await;
            } else {
                crate::platform::terminate(child, GRACE);
            }
            drop(held);
        }))
    }
}

/// Returns when it has ended, and its last words had time to arrive: what it started can hold its
/// output open for longer.
pub(super) async fn gone(child: &mut Child) {
    let _ = child.wait().await;
    tokio::time::sleep(LAST_WORDS).await;
}

impl Drop for Program {
    /// It is still there: its turn was stopped, or it is not to stay for its work any longer.
    fn drop(&mut self) {
        self.see_off();
    }
}

/// So much of its error output is kept.
const KEPT: usize = 4096;

async fn end_of(mut errors: impl AsyncRead + Unpin) -> String {
    let (mut kept, mut piece) = (Vec::with_capacity(2 * KEPT), [0; KEPT]);
    while let Ok(n @ 1..) = errors.read(&mut piece).await {
        kept.extend_from_slice(&piece[..n]);
        kept.drain(..kept.len().saturating_sub(KEPT));
    }
    String::from_utf8_lossy(&kept).into_owned()
}

/// Has Codex end the turns and commands that run. Returns once it has answered for all of them, or
/// has ended itself.
async fn end_all(lines: &mut Lines<impl AsyncBufRead + Unpin>, input: &Input, turn: &Turn) {
    const TERMINATE: &str = "thread/backgroundTerminals/terminate";
    // The names of the talk's own requests are far below.
    let mut name = 1_000_000_u64;
    // The requests that it has not answered yet, each with its thread.
    let mut open: HashMap<u64, String> = HashMap::new();
    let mut ask = |open: &mut HashMap<u64, String>, method: &str, thread: &str, mut about: Value| {
        name += 1;
        about["threadId"] = thread.into();
        input.say(format!("{}\n", json!({"id": name, "method": method, "params": about})));
        open.insert(name, thread.to_owned());
    };
    for (thread, id) in turn.running() {
        ask(&mut open, "turn/interrupt", thread, json!({"turnId": id}));
    }
    for (thread, process) in turn.commands.all() {
        match process {
            Some(process) => ask(&mut open, TERMINATE, thread, json!({"processId": process})),
            // It has to say first what that is.
            None => ask(&mut open, "thread/backgroundTerminals/list", thread, json!({})),
        }
    }
    while !open.is_empty() {
        let Ok(Some(line)) = lines.next_line().await else { return };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        // What it asks of us has a name as well.
        let Some(thread) = msg["id"].as_u64().filter(|_| msg.get("method").is_none()).and_then(|name| open.remove(&name)) else { continue };
        for process in msg["result"]["data"].as_array().into_iter().flatten().filter_map(|terminal| terminal["processId"].as_str()) {
            ask(&mut open, TERMINATE, &thread, json!({"processId": process}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    /// What a Codex is asked that is to leave `turn`. `answers`: its answers to each request.
    async fn asked(turn: &Turn, mut answers: impl FnMut(&Value) -> Vec<Value>) -> Vec<(String, Value)> {
        let ((to, hears), (mut says, from)) = (tokio::io::duplex(1 << 14), tokio::io::duplex(1 << 14));
        let (input, mut lines) = (Input::new(to), BufReader::new(from).lines());
        let codex = async {
            let (mut hears, mut got) = (BufReader::new(hears).lines(), vec![]);
            while let Some(line) = hears.next_line().await.unwrap() {
                let msg: Value = serde_json::from_str(&line).unwrap();
                for answer in answers(&msg) {
                    says.write_all(format!("{answer}\n").as_bytes()).await.unwrap();
                }
                got.push((msg["method"].as_str().unwrap().to_owned(), msg["params"].clone()));
            }
            got
        };
        let leaves = async {
            end_all(&mut lines, &input, turn).await;
            drop(input);
        };
        timeout(Duration::from_secs(10), async { tokio::join!(leaves, codex) }).await.expect("it answered for all of them").1
    }

    fn at_work() -> Turn {
        let mut turn = Turn::default();
        turn.own = "t".into();
        turn.begins();
        turn.told("turn/started", &json!({"threadId": "t", "turn": {"id": "u1"}}));
        turn.told("item/started", &json!({"threadId": "t", "item": {"type": "commandExecution", "id": "c1", "processId": "417", "command": "npm run dev"}}));
        turn
    }

    #[tokio::test]
    async fn it_ends_what_it_runs_before_it_is_ended() {
        let of = |thread: &str, name: &str, is: &str| json!({"threadId": thread, name: is});
        // Nothing runs: there is nothing to say.
        assert!(asked(&Turn::default(), |_| vec![]).await.is_empty());
        let mut turn = at_work();
        turn.told("turn/started", &json!({"threadId": "helper", "turn": {"id": "h1"}}));
        let all = asked(&turn, |msg| {
            // It still says and asks things of its own meanwhile.
            vec![json!({"method": "item/started", "params": {}}), json!({"id": msg["id"], "method": "item/tool/requestUserInput", "params": {}}), json!({"id": msg["id"], "result": {}})]
        })
        .await;
        let interrupt = "turn/interrupt".to_owned();
        let terminate = "thread/backgroundTerminals/terminate".to_owned();
        assert_eq!(all, [(interrupt.clone(), of("t", "turnId", "u1")), (interrupt, of("helper", "turnId", "h1")), (terminate.clone(), of("t", "processId", "417"))]);
        // One that needed leave: Codex has to say first what process that is. A request that it
        // refuses is answered, too.
        turn.told("item/started", &json!({"threadId": "t", "item": {"type": "commandExecution", "id": "c2", "processId": null, "command": "npm test"}}));
        let all = asked(&turn, |msg| match msg["method"].as_str() {
            Some("thread/backgroundTerminals/list") => vec![json!({"id": msg["id"], "result": {"data": [{"processId": "418"}], "nextCursor": null}})],
            _ => vec![json!({"id": msg["id"], "error": {"code": -32600, "message": "no active turn to interrupt"}})],
        })
        .await;
        assert_eq!(all[3..], [("thread/backgroundTerminals/list".to_owned(), json!({"threadId": "t"})), (terminate, of("t", "processId", "418"))]);
    }

    #[tokio::test]
    async fn the_end_of_its_errors_is_kept() {
        let (mut write, read) = tokio::io::duplex(64);
        let writes = async move {
            for n in 0..2000 {
                write.write_all(format!("line {n}\n").as_bytes()).await.unwrap();
            }
        };
        let kept = tokio::join!(end_of(read), writes).0;
        assert!(kept.len() == KEPT && kept.ends_with("line 1999\n"), "{} {}", kept.len(), &kept[kept.len() - 40..]);
    }
}
