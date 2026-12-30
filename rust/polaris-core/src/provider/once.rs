//! A question to an agent on the side of the threads, such as for the message of a commit or a
//! thread's title.

use super::{AgentEvent, TurnRequest, run_turn};
use std::time::Duration;

/// Whether nobody goes on with a turn. The agents that can keep no session of such a one do so.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Once {
    /// It is a thread's.
    #[default]
    No,
    /// The agent may look around in the project for its answer.
    Looks,
    /// All that it needs is in the prompt. It gets no tools, where it can do without.
    Words,
}

/// What the agent answers, or what went wrong. `None`: that took longer than `limit`.
pub async fn answer(turn: TurnRequest, limit: Duration) -> Option<Result<String, String>> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let listen = async {
        let (mut said, mut wrong) = (String::new(), None);
        while let Some(event) = rx.recv().await {
            match event {
                AgentEvent::Text(words) => said.push_str(&words),
                AgentEvent::Error(why) => wrong = Some(why),
                _ => {}
            }
        }
        wrong.map_or(Ok(said), Err)
    };
    // Dropped at its end, the turn takes its agent with it.
    tokio::time::timeout(limit, async { tokio::join!(run_turn(turn, tx), listen).1 }).await.ok()
}
