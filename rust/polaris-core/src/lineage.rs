//! How threads belong together (the Electron app's `threadRelationships.ts`): which was forked
//! from which, and the talk a fork hands back to the thread it came from (`thread.merge_back`).
//! That thread's agent is told of it with the next prompt there.

use crate::model::{Message, ProviderKind, Thread};
use serde::{Deserialize, Serialize};
use std::ops::Range;

/// Who has a talk: an agent, and the model it runs on (`None`: the agent's own choice).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Who {
    pub provider: ProviderKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

impl Who {
    pub fn of(thread: &Thread) -> Who {
        Who { provider: thread.provider, model: thread.model.clone() }
    }

    /// The same agent, on whatever model. One that speaks ACP has its name where others have the
    /// model.
    pub fn same(&self, other: &Who) -> bool {
        self.provider == other.provider && (self.provider != ProviderKind::Acp || self.model == other.model)
    }
}

/// A point of a thread where its agent is handed a talk it did not have itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Handoff {
    /// The fork that had the talk. Nothing: another agent had this very thread (`takeover.rs`).
    /// What was said is all here then, so the handoff has no text of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// How many messages the thread had then. The line that tells of it stands ahead of the next
    /// prompt.
    pub at: usize,
    /// So many of the fork's messages are known here: merged again, it goes on from there.
    #[serde(default)]
    pub upto: usize,
    pub by: Who,
    pub to: Who,
    /// What the agent is told. It is kept: a session that starts anew is told it again.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// The agent took it in. Until then it goes ahead of each prompt.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub heard: bool,
}

/// Why a fork has nothing to hand back (the words of the button's hint).
pub const NO_RUN: &str = "Complete a run in this fork before merging it back";
pub const ALL_MERGED: &str = "This conversation is merged back already";

/// What `fork` has to hand back to `source`: the messages that thread's agent was not told, up
/// to the end of the last turn that came to its end by itself (`resolveLatestMergeBackRun`).
/// `running`: a turn runs in the fork. One merge that waits to be told gives way to the next, so
/// what it holds is part of this. The error says why there is nothing.
pub fn unmerged(source: &Thread, fork: &Thread, running: bool) -> Result<Range<usize>, &'static str> {
    let mark = fork.fork.as_ref().filter(|f| f.from == source.id && !running).ok_or(NO_RUN)?;
    let start = shared(source, fork, mark.at);
    let mut end = fork.messages.len();
    loop {
        let turn = start + fork.messages[start..end].iter().rposition(Message::starts_turn).ok_or(NO_RUN)?;
        if finished(&fork.messages[turn..end]) {
            break;
        }
        end = turn;
    }
    let known = |waiting: bool| source.handoffs.iter().filter(|h| (h.heard || waiting) && h.from.as_ref() == Some(&fork.id)).map(|h| h.upto).max().unwrap_or(0);
    if end <= known(true) {
        return Err(ALL_MERGED);
    }
    Ok(start.max(known(false))..end)
}

/// A turn that came to its end by itself, with something to show for it: it was not stopped and
/// did not fail.
fn finished(turn: &[Message]) -> bool {
    let came = turn.iter().any(|m| match m {
        Message::Assistant { text, .. } => !text.trim().is_empty(),
        Message::Worked { stopped, .. } => !stopped,
        _ => false,
    });
    came && !turn.iter().any(|m| matches!(m, Message::Worked { stopped: true, .. } | Message::Error { .. }))
}

/// How many of the messages `fork` began with (`at`) are still those of `source`. They are fewer
/// once that thread went back to before the fork's point ("Edit from here"). A prompt is the same
/// while it says the same and was sent at the same time.
fn shared(source: &Thread, fork: &Thread, at: usize) -> usize {
    fn prompt(m: Option<&Message>) -> Option<(&str, Option<u64>)> {
        if let Some(Message::User { text, at, .. }) = m { Some((text, *at)) } else { None }
    }
    let at = at.min(fork.messages.len());
    (0..at).find(|&i| prompt(fork.messages.get(i)).is_some_and(|mine| prompt(source.messages.get(i)) != Some(mine))).unwrap_or(at)
}

/// The forks made of `thread`, newest first (`orderWebThreadLineageRows`).
pub fn forks<'a>(thread: &Thread, all: &'a [Thread]) -> Vec<&'a Thread> {
    // Threads are kept in the order they were made.
    all.iter().rev().filter(|o| o.fork.as_ref().is_some_and(|f| f.from == thread.id)).collect()
}

/// What the thread's agent has to be told of the talks it was handed and did not take in yet.
pub fn untold(thread: &Thread) -> Option<String> {
    untold_since(thread, 0)
}

/// Of those that were handed over when the thread had `at` messages, or later.
pub fn untold_since(thread: &Thread, at: usize) -> Option<String> {
    thread.handoffs.iter().filter(|h| !h.heard && h.at >= at && !h.text.is_empty()).fold(None, |all, h| crate::context::join(all.as_deref(), Some(h.text.clone())))
}

/// The agent took its last prompt in, and with it the talks that were handed over before it.
/// One that came while the turn ran waits for the next prompt.
pub fn heard(thread: &mut Thread) {
    if thread.handoffs.iter().all(|h| h.heard) {
        return;
    }
    let Some(prompt) = thread.messages.iter().rposition(|m| matches!(m, Message::User { .. })) else { return };
    let mut took_over = false;
    for h in thread.handoffs.iter_mut().filter(|h| h.at <= prompt) {
        took_over |= h.from.is_none() && !h.heard;
        h.heard = true;
    }
    if took_over {
        // It has the thread again: its session is the thread's own.
        let me = Who::of(thread);
        thread.parts.retain(|p| !p.who.same(&me));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Fork;

    fn user(text: &str, at: u64) -> Message {
        Message::User { text: text.into(), attachments: vec![], at: Some(at), steer: false }
    }
    fn said(text: &str) -> Message {
        Message::Assistant { text: text.into(), at: None }
    }
    fn worked(stopped: bool) -> Message {
        Message::Worked { secs: 3, stopped }
    }
    fn thread(id: &str, messages: Vec<Message>) -> Thread {
        Thread { messages: messages.into(), ..Thread::new(id.into(), "p".into(), ProviderKind::Claude, id.into(), 1) }
    }
    fn of(from: &str, at: usize) -> Option<Fork> {
        Some(Fork { from: from.into(), at, detached: false })
    }
    fn handoff(from: &str, at: usize, upto: usize, heard: bool) -> Handoff {
        let who = Who { provider: ProviderKind::Claude, model: None };
        Handoff { from: Some(from.into()), at, upto, by: who.clone(), to: who, text: format!("{from} until {upto}"), heard }
    }

    #[test]
    fn a_fork_hands_back_what_was_said_since() {
        let mut source = thread("a", vec![user("one", 1), said("1"), user("two", 2), said("2")]);
        let mut fork = thread("b", vec![user("one", 1), said("1")]);
        fork.fork = of("a", 2);
        assert_eq!(unmerged(&source, &fork, false), Err(NO_RUN), "nothing was said in it yet");
        fork.messages.extend([user("other way", 3), said("try this"), worked(false)]);
        assert_eq!(unmerged(&source, &fork, false), Ok(2..5));
        assert_eq!(unmerged(&source, &fork, true), Err(NO_RUN), "a turn runs in it");
        // A turn that was stopped, one that failed and one without an answer are not done.
        fork.messages.extend([user("more", 4), said("half"), worked(true), user("again", 5), said("so"), Message::Error { text: "limit".into() }, user("hello?", 6)]);
        assert_eq!(unmerged(&source, &fork, false), Ok(2..5));
        // Merged, and told: only what comes after it is new.
        source.handoffs.push(handoff("b", 4, 5, true));
        assert_eq!(unmerged(&source, &fork, false), Err(ALL_MERGED));
        fork.messages.push(said("hi"));
        assert_eq!(unmerged(&source, &fork, false), Ok(5..13), "with what was stopped before it");
        // Merged, and not told yet: the next merge holds that one's part too.
        source.handoffs[0].heard = false;
        assert_eq!(unmerged(&source, &fork, false), Ok(2..13));
        source.handoffs[0].upto = 13;
        assert_eq!(unmerged(&source, &fork, false), Err(ALL_MERGED));
        // It is no fork of another thread, and a thread that is none has nothing to hand back.
        assert_eq!(unmerged(&thread("c", vec![]), &fork, false), Err(NO_RUN));
        assert_eq!(unmerged(&fork, &source, false), Err(NO_RUN));
    }

    #[test]
    fn what_a_thread_went_back_on_is_part_of_what_its_fork_hands_back() {
        let mut fork = thread("b", vec![user("one", 1), said("1"), user("two", 2), said("2"), user("other way", 3), said("try this")]);
        fork.fork = of("a", 4);
        assert_eq!(unmerged(&thread("a", vec![user("one", 1), said("1"), user("two", 2), said("2")]), &fork, false), Ok(4..6));
        // "Edit from here" on the second prompt, sent again in the same words: another turn.
        assert_eq!(unmerged(&thread("a", vec![user("one", 1), said("1")]), &fork, false), Ok(2..6));
        assert_eq!(unmerged(&thread("a", vec![user("one", 1), said("1"), user("two", 9), said("no")]), &fork, false), Ok(2..6));
    }

    #[test]
    fn a_handed_over_talk_is_told_until_the_agent_took_it_in() {
        let mut t = thread("a", vec![user("one", 1), said("1")]);
        assert_eq!(untold(&t), None);
        t.handoffs = vec![handoff("b", 2, 5, false), handoff("c", 2, 7, false)];
        assert_eq!(untold(&t).as_deref(), Some("b until 5\n---\nc until 7"), "in the order they came");
        heard(&mut t);
        assert_eq!(untold(&t).as_deref(), Some("b until 5\n---\nc until 7"), "the last prompt was sent before them");
        t.messages.push(user("two", 2));
        t.messages.push(said("so"));
        // This one comes while the turn runs: its prompt did not tell of it.
        t.handoffs.push(handoff("d", 4, 3, false));
        heard(&mut t);
        assert_eq!(untold(&t).as_deref(), Some("d until 3"));
    }

    #[test]
    fn a_threads_forks_come_newest_first() {
        let mut all: Vec<Thread> = ["a", "b", "c", "d"].map(|id| thread(id, vec![])).into();
        (all[1].fork, all[2].fork, all[3].fork) = (of("a", 0), of("b", 0), of("a", 0));
        assert_eq!(forks(&all[0], &all).iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["d", "b"]);
        assert!(forks(&all[2], &all).is_empty());
    }

    #[test]
    fn a_handoff_reads_back_and_reads_with_parts_missing() {
        let one = handoff("b", 2, 5, false);
        let raw = serde_json::to_string(&one).unwrap();
        assert!(!raw.contains("heard"), "{raw}");
        assert_eq!(serde_json::from_str::<Handoff>(&raw).unwrap(), one);
        let bare: Handoff = serde_json::from_str(r#"{"at":3,"by":{"provider":"claude"},"to":{"provider":"codex"}}"#).unwrap();
        assert_eq!((bare.from, bare.upto, bare.to.provider), (None, 0, ProviderKind::Codex));
    }
}
