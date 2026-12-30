//! Where the turns of a thread are in their agent's own session. With that an agent can go on
//! from an earlier point: after "Edit from here", and in a thread that was forked, it goes on in a
//! copy of its session that ends there (what `rollbackThread` and `forkThread` of the Electron
//! app's provider adapters are for). It still knows what it read and did up to there. A new
//! session that is told the talk (`context.rs`) knows the words alone: that is what is left for an
//! agent that cannot copy its session, and when the session is gone.
//!
//! The session that a copy is made of stays as it is. So what is noted here of it stays true, for
//! this thread and for every other one that came of it.

use crate::model::{Message, ProviderKind, Thread};
use crate::{context, lineage};
use serde::{Deserialize, Serialize};

/// A point in an agent's session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    pub session: String,
    /// The last thing up to there, by the agent's own name for it: a turn of Codex's, a message
    /// of Claude Code's.
    pub last: String,
}

/// How far an agent came in its session with a turn of the thread.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    /// Where the turn's prompt is among the thread's messages.
    pub at: usize,
    pub provider: ProviderKind,
    pub point: Point,
}

/// The next prompt goes on from an earlier point.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Back {
    /// The last turn that the agent is to know.
    pub to: Mark,
    /// The files were left as they were, so they can hold what was done after it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub files_kept: bool,
}

/// The agent of the turn that runs, one of `provider`'s, came to `point`.
pub fn note(t: &mut Thread, provider: ProviderKind, point: Point) {
    let Some(at) = t.messages.iter().rposition(Message::starts_turn) else { return };
    let mark = Mark { at, provider, point };
    match t.marks.last_mut() {
        Some(last) if last.at == at => *last = mark,
        _ => t.marks.push(mark),
    }
}

/// The thread went back and ends at an earlier point, or it was made of another one and begins
/// with what was said there. Its agent goes on from the end of its last turn, if that is known.
pub fn back(t: &Thread, files_kept: bool) -> Option<Back> {
    let turn = t.messages.iter().rposition(Message::starts_turn)?;
    // A turn of another agent's, or one that never came so far, this one was not told of.
    let to = t.marks.last().filter(|m| m.at == turn && m.provider == t.provider)?;
    Some(Back { to: to.clone(), files_kept })
}

/// Where the next prompt goes on from, if that is an earlier point.
pub fn start(t: &Thread) -> Option<&Back> {
    // It can have been given to another agent since, or come back from one that said nothing.
    t.back.as_ref().filter(|b| b.to.provider == t.provider && !crate::takeover::given(t))
}

/// What the agent has to be told when it goes on from there: that the files are not as it left
/// them, and what a fork handed back since (`lineage.rs`).
fn untold(t: &Thread, back: &Back) -> Option<String> {
    context::join(back.files_kept.then_some(context::FILES_KEPT), lineage::untold_since(t, back.to.at + 1))
}

/// What goes out with the next prompt.
#[derive(Debug, PartialEq, Eq)]
pub struct Next {
    /// The agent goes on from here, in a copy. `None`: in the session that the thread has, or in
    /// a new one.
    pub from: Option<Point>,
    /// What that one does not know of the talk.
    pub untold: Option<String>,
    /// What a new one has to be told in place of that, should the session be gone. `None`: it is
    /// a new one anyway.
    pub anew: Option<String>,
}

pub fn next(t: &Thread) -> Next {
    // The chat this one took the place of, the thread it was forked from, what was said before it
    // went back or to another agent, what a fork handed back.
    let all = context::join(t.seed.as_deref(), lineage::untold(t));
    match start(t) {
        Some(back) => Next { from: Some(back.to.point.clone()), untold: untold(t, back), anew: all },
        None => {
            // That the files hold more than what was said is nowhere in the talk.
            let files = t.seed.as_deref().filter(|seed| *seed == context::FILES_KEPT);
            Next { from: None, untold: all, anew: t.session_id.is_some().then(|| context::join(Some(&context::lost(t)), files.map(str::to_owned))).flatten() }
        }
    }
}

/// The agent works in the copy from here on. `told`: it took in what it had to be told with that.
/// Otherwise the next prompt carries it.
pub fn copied(t: &mut Thread, told: bool) {
    let Some(back) = t.back.take() else { return };
    t.seed = (back.files_kept && !told).then(|| context::FILES_KEPT.to_owned());
    t.handoffs.iter_mut().filter(|h| h.at <= back.to.at).for_each(|h| h.heard = true);
    if told {
        lineage::heard(t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lineage::{Handoff, Who};
    use ProviderKind::{Claude, Codex};

    fn point(session: &str, last: &str) -> Point {
        Point { session: session.into(), last: last.into() }
    }
    fn user(text: &str, steer: bool) -> Message {
        Message::User { text: text.into(), attachments: vec![], at: Some(1), steer }
    }
    fn said(text: &str) -> Message {
        Message::Assistant { text: text.into(), at: None }
    }

    #[test]
    fn a_turn_ends_where_its_agent_came_last() {
        let mut t = Thread::new("t".into(), "p".into(), Claude, "T".into(), 1);
        note(&mut t, Claude, point("s1", "a"));
        assert!(t.marks.is_empty(), "no turn runs");
        t.messages.push(user("fix it", false));
        note(&mut t, Claude, point("s1", "a"));
        t.messages.push(user("in main.rs", true));
        note(&mut t, Claude, point("s1", "b"));
        assert_eq!(t.marks, [Mark { at: 0, provider: Claude, point: point("s1", "b") }], "what steers a turn is part of it");
        t.messages.extend([said("fixed"), user("and test it", false)]);
        assert_eq!(back(&t, false), None, "nobody knows how far that came");
        note(&mut t, Claude, point("s1", "c"));
        assert_eq!(back(&t, true), Some(Back { to: Mark { at: 3, provider: Claude, point: point("s1", "c") }, files_kept: true }));
        // Another agent has nothing of that session's.
        t.provider = Codex;
        assert_eq!(back(&t, true), None);
    }

    /// Two turns of Claude's, and a fork merged back after each.
    fn merged_twice() -> Thread {
        let mut t = Thread::new("t".into(), "p".into(), Claude, "T".into(), 1);
        *t.messages = vec![user("fix it", false), said("fixed"), user("and test it", false), said("tested")];
        t.marks = vec![Mark { at: 0, provider: Claude, point: point("s1", "a") }, Mark { at: 2, provider: Claude, point: point("s1", "c") }];
        let who = Who { provider: Claude, model: None };
        let merged = |at: usize, text: &str| Handoff { from: Some("fork".into()), at, upto: 0, by: who.clone(), to: who.clone(), text: text.into(), heard: false };
        t.handoffs = vec![merged(2, "What the first fork said."), merged(4, "What the second fork said.")];
        t
    }

    #[test]
    fn an_agent_is_told_what_came_after_the_point_it_goes_on_from() {
        let mut t = merged_twice();
        (t.seed, t.back) = (Some("What was said.".into()), back(&t, false));
        let out = next(&t);
        assert_eq!(out.from, Some(point("s1", "c")));
        assert_eq!(out.untold.as_deref(), Some("What the second fork said."), "it heard the first with the prompt it was told with");
        assert_eq!(out.anew.as_deref(), Some("What was said.\n---\nWhat the first fork said.\n---\nWhat the second fork said."), "a new session knows nothing");
        t.back = back(&t, true);
        assert_eq!(next(&t).untold.unwrap(), format!("{}\n---\nWhat the second fork said.", context::FILES_KEPT));
        t.handoffs.clear();
        t.back = back(&t, false);
        assert_eq!(next(&t).untold, None);
    }

    #[test]
    fn a_session_that_is_gone_is_made_up_for() {
        let mut t = merged_twice();
        t.seed = Some("What was said.".into());
        let out = next(&t);
        assert_eq!((out.from, out.anew), (None, None), "it is a new one, and is told all");
        assert!(out.untold.unwrap().starts_with("What was said.\n---\nWhat the first"));
        (t.session_id, t.seed) = (Some("s1".into()), None);
        t.handoffs.iter_mut().for_each(|h| h.heard = true);
        let out = next(&t);
        assert_eq!((out.from, out.untold), (None, None), "it goes on as it did");
        let anew = out.anew.unwrap();
        for part in ["is gone", "User: fix it", "Assistant: tested", "What the first fork said.", "What the second fork said."] {
            assert!(anew.contains(part), "{part}: {anew}");
        }
    }

    #[test]
    fn once_the_copy_is_there_the_thread_goes_on_with_it() {
        let mut t = merged_twice();
        t.back = back(&t, true);
        let heard = |t: &Thread| t.handoffs.iter().map(|h| h.heard).collect::<Vec<_>>();
        // A command that went to it alone could not tell it anything.
        let mut alone = t.clone();
        alone.messages.push(user("/compact", false));
        (alone.session_id, alone.seed) = (Some("s2".into()), Some("What was said.".into()));
        copied(&mut alone, false);
        assert_eq!((alone.back.as_ref(), heard(&alone)), (None, vec![true, false]));
        let out = next(&alone);
        assert_eq!((out.from, out.untold.unwrap()), (None, format!("{}\n---\nWhat the second fork said.", context::FILES_KEPT)));
        let anew = out.anew.unwrap();
        assert!(anew.ends_with(context::FILES_KEPT) && anew.contains("User: fix it") && !anew.contains("/compact"), "{anew}");
        // Any other prompt did.
        t.messages.push(user("paint it", false));
        (t.session_id, t.seed) = (Some("s2".into()), Some("What was said.".into()));
        copied(&mut t, true);
        assert_eq!((t.back.as_ref(), t.seed.as_ref(), heard(&t)), (None, None, vec![true, true]));
        assert_eq!(next(&t).untold, None);
        // A turn like any other tells nothing of this.
        t.seed = Some("What was said.".into());
        copied(&mut t, true);
        assert!(t.seed.is_some());
    }

    #[test]
    fn it_counts_for_the_agent_it_was_noted_for() {
        let mut t = Thread::new("t".into(), "p".into(), Claude, "T".into(), 1);
        *t.messages = vec![user("fix it", false), said("fixed")];
        t.marks = vec![Mark { at: 0, provider: Claude, point: point("s1", "a") }];
        (t.back, t.seed) = (back(&t, false), Some("This chat went back.".into()));
        assert!(start(&t).is_some());
        // Picking around changes nothing.
        crate::takeover::give(&mut t, Who { provider: Codex, model: None }, false);
        assert_eq!(start(&t), None);
        crate::takeover::give(&mut t, Who { provider: Claude, model: None }, false);
        assert!(start(&t).is_some() && t.seed.is_some());
        // Another agent was asked something in between, and that one has to be told of.
        crate::takeover::give(&mut t, Who { provider: Codex, model: None }, false);
        t.messages.extend([user("and test it", false), Message::Error { text: "not signed in".into() }]);
        crate::takeover::give(&mut t, Who { provider: Claude, model: None }, false);
        assert_eq!(start(&t), None);
    }
}
