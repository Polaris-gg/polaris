//! How a turn goes on after its prompt was answered, for an agent whose records are gone by
//! ([`Family`]), and how all of that is stopped.

use super::Standing;
use super::conn::Conn;
use super::link::refusal;
use super::turn::CHILD_UPDATE;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use tokio::time::Instant;

/// The sessions of an agent's sub-agents, as it tells of them.
#[derive(Debug, Default)]
pub(super) struct Kids {
    /// Each one it told of, in that order.
    pub(super) seen: Vec<String>,
    /// Those it has not said to be over.
    pub(super) open: HashSet<String>,
}

impl Kids {
    /// Takes in what the agent says of a sub-agent's state (OpenCode: `created`, `running`,
    /// then `completed`, `interrupted` or `failed`).
    pub(super) fn note(&mut self, msg: &Value) {
        let told = &msg["params"];
        let (Some(id), true) = (told["childSessionId"].as_str(), msg["method"] == CHILD_UPDATE && told["type"] == "status") else { return };
        if !self.seen.iter().any(|seen| seen == id) {
            self.seen.push(id.to_owned());
        }
        match told["status"].as_str() {
            Some("created" | "running") => self.open.insert(id.to_owned()),
            _ => self.open.remove(id),
        };
    }
}

/// How often the agent's records are asked, how long they must say that nothing is left, with
/// nothing arriving, before the turn is over, and how many times in a row they may stay unread
/// before the line alone is gone by.
const TICK: Duration = Duration::from_millis(250);
const QUIET: Duration = Duration::from_millis(750);
const UNREAD: u32 = 8;

/// Going by the line alone: how long nothing may arrive, once the sub-agents are over, before
/// the turn is. The session goes on a while after the last of them has reported, and a model
/// may think that long before its first word. (Tests do not wait that long.)
const BLIND: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 20 });

/// A turn that the session works on without an open prompt: its prompt was answered while
/// sub-agents it started still work, or before the command it is was worked on, or the session has
/// begun it by itself. What the session says goes on as the turn's output and what is asked is
/// answered, until the agent's records say that nothing is left, with nothing arriving.
/// Where the records stay unread the line alone is gone by: the sub-agents are over, no call is
/// open, nothing came for a while.
pub(super) struct Follow {
    heard: Instant,
    /// When to look next.
    next: Instant,
    /// Since when nothing is left, by the records.
    idle: Option<Instant>,
    unread: u32,
    /// The session works now, as far as is known. Else it is over with its answer, which is the
    /// last that the line has of it.
    works: bool,
    /// There was something to wait for.
    waited: bool,
}

/// What a look at the records and at the line says of what is left.
#[derive(Debug, PartialEq)]
pub(super) enum Left {
    More,
    /// The turn is over, and this goes on in the background.
    Nothing(Standing),
    /// The line cannot tell what the session may still be at: that is to be stopped ([`settle`]).
    Unsure,
}

impl Follow {
    /// `works`: for a command, or by itself.
    pub(super) fn new(works: bool) -> Follow {
        let now = Instant::now();
        Follow { heard: now, next: now + TICK, idle: None, unread: 0, works, waited: works }
    }

    /// The agent said something, or the user did.
    pub(super) fn heard(&mut self) {
        let now = Instant::now();
        (self.heard, self.next, self.idle) = (now, now + TICK, None);
    }

    /// When to look, if nothing comes before that.
    pub(super) fn next(&self) -> Instant {
        self.next
    }

    /// `helpers`: the turn waits for the sub-agents too. `asks`: an answer of the user's is waited
    /// for. `calls`: a call of the turn's is open.
    pub(super) fn look(&mut self, conn: &Conn, helpers: bool, asks: bool, calls: bool) -> Left {
        self.next = Instant::now() + TICK;
        self.waited |= !conn.kids.open.is_empty();
        if asks {
            self.idle = None;
            return Left::More;
        }
        let quiet = if helpers || self.works { QUIET } else { Duration::ZERO };
        match conn.standing() {
            Some(now) if now.busy.iter().any(|one| helpers || conn.session.as_ref() == Some(one)) => (self.unread, self.idle) = (0, None),
            Some(now) => {
                self.unread = 0;
                if self.idle.get_or_insert_with(Instant::now).elapsed() >= quiet && self.heard.elapsed() >= quiet {
                    return Left::Nothing(now);
                }
            }
            None => {
                self.unread += 1;
                let over = conn.kids.open.is_empty() && !calls;
                if self.unread >= UNREAD && over && (!self.waited || self.heard.elapsed() >= BLIND) {
                    return Left::Unsure;
                }
            }
        }
        Left::More
    }
}

/// How long the sessions of a turn that is over may take to stop, how long each look at the
/// line takes meanwhile, and after how long a session that still works is told again.
const SETTLE_LIMIT: Duration = Duration::from_secs(5);
const SETTLE_TICK: Duration = Duration::from_millis(100);
const SETTLE_AGAIN: Duration = Duration::from_millis(600);

/// Stops what a turn's sub-agents still do, and what its own session does when they report, or
/// for a command: each session that works is told to close, which interrupts it, until the
/// agent's records say that nothing is left. Telling the sub-agents is not enough: one that is
/// interrupted reports to the session that started it, which wakes that one (OpenCode 2.6.7 then
/// started another sub-agent). Where the records cannot be read, the sub-agents the agent has not
/// said to be over are told, and then, twice, the turn's own session.
///
/// What it only has going in the background ends with its program. Its session is at nothing then,
/// but may have just gone on.
pub(super) async fn settle(conn: &mut Conn) {
    let works = conn.commanded || !conn.kids.seen.is_empty();
    let Some(session) = conn.session.clone().filter(|_| conn.family.is_some() && (works || conn.busy)) else { return };
    let until = Instant::now() + SETTLE_LIMIT;
    // When each session was last told, and how often.
    let mut told: HashMap<String, (Instant, u32)> = HashMap::new();
    let mut quiet: Option<Instant> = None;
    while Instant::now() < until {
        let busy: Vec<String> = match conn.standing() {
            Some(now) => now.busy,
            None if !conn.kids.open.is_empty() => conn.kids.open.iter().cloned().collect(),
            None => match told.get(&session) {
                Some((at, times)) if *times >= 2 && at.elapsed() >= SETTLE_AGAIN => return,
                _ => vec![session.clone()],
            },
        };
        if !busy.is_empty() {
            quiet = None;
        } else if quiet.get_or_insert_with(Instant::now).elapsed() >= if works || !told.is_empty() { QUIET } else { Duration::ZERO } {
            return;
        }
        for id in busy {
            let times = match told.get(&id) {
                Some((at, _)) if at.elapsed() < SETTLE_AGAIN => continue,
                Some((_, times)) => *times,
                None => 0,
            };
            conn.request("session/close", json!({"sessionId": id}));
            told.insert(id, (Instant::now(), times + 1));
        }
        match tokio::time::timeout(SETTLE_TICK, conn.lines.next_line()).await {
            Ok(Ok(Some(line))) => {
                let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
                match refusal(&msg) {
                    Some(reply) => conn.say(&reply),
                    None => conn.kids.note(&msg),
                }
            }
            // It left, or its output broke.
            Ok(_) => return,
            Err(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::played::{child, says};

    #[test]
    fn sub_agents_are_kept_track_of_as_the_agent_tells_of_them() {
        let mut kids = Kids::default();
        for (session, status) in [("a", "created"), ("a", "running"), ("b", "created"), ("a", "completed")] {
            kids.note(&child(session, status));
        }
        // What a sub-agent does is no word on its state, and neither is what the session says.
        kids.note(&json!({"method": "opencode/session/child_update", "params": {"childSessionId": "c", "type": "update", "update": {"sessionUpdate": "agent_message_chunk"}}}));
        kids.note(&says("s", "agent_message_chunk", "m", "hey"));
        assert_eq!((kids.seen.clone(), kids.open.iter().cloned().collect::<Vec<_>>()), (vec!["a".to_owned(), "b".to_owned()], vec!["b".to_owned()]));
        kids.note(&child("b", "interrupted"));
        kids.note(&child("d", "failed"));
        assert!(kids.open.is_empty() && kids.seen == ["a", "b", "d"]);
    }
}
