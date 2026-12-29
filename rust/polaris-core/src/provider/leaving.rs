//! Agents whose program is told when its turn is stopped, and is not just killed: it writes down
//! how far it came, and ends what it started. Until such a program has left, nothing else begins
//! in its session, and an app that closes waits for it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Duration;

/// How long a turn waits for the agent of the turn before to leave its session.
pub(crate) const SESSION_LIMIT: Duration = Duration::from_secs(12);

/// Those that are at a turn or on their way out of one, each with the session its turn is in
/// once that is known.
static TOLD: LazyLock<Mutex<HashMap<u64, Option<String>>>> = LazyLock::new(Default::default);

fn told() -> MutexGuard<'static, HashMap<u64, Option<String>>> {
    TOLD.lock().unwrap_or_else(|e| e.into_inner())
}

/// One of them, from the start of its turn until it has left.
pub(crate) struct Held(u64);

impl Held {
    pub(crate) fn new() -> Held {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        told().insert(id, None);
        Held(id)
    }

    /// Its turn is in `session`.
    pub(crate) fn enter(&self, session: &str) {
        told().insert(self.0, Some(session.to_owned()));
    }

    /// Waits until no other such agent is in `session`, `limit` at most.
    pub(crate) async fn alone_in(&self, session: &str, limit: Duration) -> bool {
        wait(limit, || !told().iter().any(|(id, s)| *id != self.0 && s.as_deref() == Some(session))).await
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        told().remove(&self.0);
    }
}

async fn wait(limit: Duration, done: impl Fn() -> bool) -> bool {
    let until = tokio::time::Instant::now() + limit;
    loop {
        if done() {
            return true;
        }
        if tokio::time::Instant::now() >= until {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Waits until every agent that is told of a stop has left, `limit` at most; `false` when one
/// was still there then. An app that closes while such a turn runs stops the turn and waits
/// here before it goes: the agent's process dies with the app, and OpenCode goes on with a
/// turn that just died the next time its service starts.
pub async fn left(limit: Duration) -> bool {
    wait(limit, || told().is_empty()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the app waits for before it closes, and a turn before it goes on in a session.
    #[tokio::test]
    async fn those_that_are_told_are_waited_for() {
        let brief = Duration::from_millis(60);
        let (before, next) = (Held::new(), Held::new());
        before.enter("held-test-1");
        assert!(!next.alone_in("held-test-1", brief).await, "the agent of the turn before is still in it");
        assert!(next.alone_in("held-test-2", brief).await, "another session is no reason to wait");
        assert!(before.alone_in("held-test-1", brief).await, "it does not wait for itself");
        assert!(!left(brief).await, "two are still there");
        drop(before);
        assert!(next.alone_in("held-test-1", Duration::from_secs(1)).await);
        drop(next);
        // Other tests' agents may be on their way out.
        assert!(left(Duration::from_secs(30)).await);
    }
}
