//! Claude Code's program while it runs: the way into it, what it writes, and how it leaves.
//!
//! A turn that is stopped tells it so (`interrupt`): it notes that in its session, and ends what
//! it has going in the background. Killed right away, it would leave its commands running.

use crate::provider::input::Input;
use crate::provider::leaving::Held;
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader, Lines};
use tokio::process::{Child, ChildStdout};

pub(super) struct Program {
    /// `None`: it has left.
    pub(super) child: Option<Child>,
    pub(super) lines: Option<Lines<BufReader<ChildStdout>>>,
    pub(super) input: Option<Input>,
    /// Counted among those that are waited for, until it has left.
    pub(super) held: Option<Held>,
}

impl Program {
    pub(super) fn new(mut child: Child, held: Held) -> Result<Program> {
        let input = child.stdin.take().context("no stdin")?;
        let lines = child.stdout.take().context("no stdout")?;
        Ok(Program { child: Some(child), lines: Some(BufReader::new(lines).lines()), input: Some(Input::new(input)), held: Some(held) })
    }
}

impl Drop for Program {
    /// It is still there: its turn was stopped, or it is not to stay for its work any longer. It
    /// is seen off on the side. Where there is nothing that could do so, it is killed as it drops.
    fn drop(&mut self) {
        let Some(child) = self.child.take() else { return };
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let (lines, input, held) = (self.lines.take(), self.input.take(), self.held.take());
            runtime.spawn(async move {
                see_off(child, lines, input).await;
                drop(held);
            });
        }
    }
}

/// How long it may take to end what it is at and leave. Then it is asked the system's way, and
/// killed if that does not help either.
const LEAVE_LIMIT: Duration = Duration::from_secs(4);
const GRACE: Duration = Duration::from_secs(2);

async fn see_off(mut child: Child, lines: Option<Lines<BufReader<ChildStdout>>>, input: Option<Input>) {
    // Without a way in it cannot be told anything.
    if let (Some(mut lines), Some(input)) = (lines, input) {
        let leaves = async {
            const NAME: &str = "polaris-stop";
            let stop = json!({"type": "control_request", "request_id": NAME, "request": {"subtype": "interrupt", "cancel_queued": true}});
            input.say(format!("{stop}\n"));
            let heard = |line: &str| serde_json::from_str::<Value>(line).is_ok_and(|v| v["type"] == "control_response" && v["response"]["request_id"] == NAME);
            while let Ok(Some(line)) = lines.next_line().await {
                if heard(&line) {
                    break;
                }
            }
            drop(input);
            let last_words = async {
                while let Ok(Some(_)) = lines.next_line().await {}
                // A program it started may have closed its output, or hold it open: that says nothing.
                std::future::pending::<()>().await;
            };
            tokio::select! {
                () = last_words => {}
                _ = child.wait() => {}
            }
        };
        if tokio::time::timeout(LEAVE_LIMIT, leaves).await.is_ok() {
            return;
        }
    }
    let _ = crate::platform::terminate(child, GRACE).await;
}
