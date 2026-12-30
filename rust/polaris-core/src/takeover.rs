//! A thread that goes from one agent to another (the Electron app's provider handoff,
//! `ContextHandoffService.ts`). The one that had it keeps its session for when the thread comes
//! back to it. The one that takes it over is told what its own session does not know: the whole
//! talk, or what was said since it had the thread last.

use crate::context;
use crate::lineage::{Handoff, Who};
use crate::model::{ContextUse, Message, Thread};
use serde::{Deserialize, Serialize};

/// The session of an agent that had the thread, while another one has it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub who: Who,
    pub session: String,
    /// So many of the thread's messages it knows.
    pub upto: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<ContextUse>,
}

/// The thread is given to `to`, which can be the same agent on another model. Nothing is told
/// before the next prompt goes ([`take_over`]), so picking around costs nothing. `running`: a turn
/// of the agent that has it is under way, and ends as that agent's ([`turn_over`]).
pub fn give(t: &mut Thread, to: Who, running: bool) {
    let had = Who::of(t);
    t.model = to.model.clone();
    if had.same(&to) {
        return;
    }
    // The one that has it was not sent anything: who had it before did all the talking.
    let by = match unsaid(t) {
        Some(k) => t.handoffs.remove(k).by,
        None => {
            // What is still to be told (`seed`), its session does not know, unless a turn that
            // carries it is under way.
            if let Some(session) = t.session_id.take().filter(|_| running || t.seed.is_none()) {
                t.parts.retain(|p| !p.who.same(&had));
                t.parts.push(Part { who: had.clone(), session, upto: t.messages.len(), context: t.context });
            }
            had
        }
    };
    let part = t.parts.iter().position(|p| p.who.same(&to));
    let own = part.map(|k| t.parts[k].clone());
    t.provider = to.provider;
    (t.session_id, t.context) = own.map_or((None, None), |p| (Some(p.session), p.context));
    if by.same(&to) {
        // Back where it was: that agent missed nothing.
        if let Some(k) = part {
            t.parts.remove(k);
            if !running {
                t.seed = None;
            }
        }
    } else if !t.messages.is_empty() {
        t.handoffs.push(Handoff { from: None, at: t.messages.len(), upto: 0, by, to, text: String::new(), heard: false });
    }
}

/// Whether `h` gave the thread to an agent that nothing was sent to since.
fn idle(messages: &[Message], h: &Handoff) -> bool {
    h.from.is_none() && !messages.iter().skip(h.at).any(Message::is_prompt)
}

/// The handoff to the agent that has the thread, while nothing was sent to it.
fn unsaid(t: &Thread) -> Option<usize> {
    let k = t.handoffs.iter().rposition(|h| h.from.is_none())?;
    idle(&t.messages, &t.handoffs[k]).then_some(k)
}

/// The handoff to an agent that did not take the talk in yet.
fn waiting(t: &Thread) -> Option<usize> {
    t.handoffs.iter().rposition(|h| h.from.is_none() && !h.heard)
}

/// Whether the thread was given to another agent that has yet to answer.
pub fn given(t: &Thread) -> bool {
    waiting(t).is_some()
}

/// Ahead of a prompt: what the agent that was given the thread does not know of the talk becomes
/// the `seed`. Again with each prompt until it took that in (`lineage::heard`), so that one that
/// failed is told too, and a command that went to it alone (`commands::Form`).
pub fn take_over(t: &mut Thread) {
    let Some(k) = waiting(t) else { return };
    let me = Who::of(t);
    let known = t.parts.iter().find(|p| p.who.same(&me)).map_or(0, |p| p.upto.min(t.messages.len()));
    let told = context::handed(t.handoffs[k].by.provider.label(), known > 0, &t.messages[known..], &t.plans, &t.answered);
    // A new session knows nothing of what this thread began with either.
    t.seed = context::join(t.base.as_deref().filter(|_| known == 0), Some(told));
    // Nor of what forks handed back while others had it.
    t.handoffs.iter_mut().filter(|h| h.from.is_some() && h.at >= known).for_each(|h| h.heard = false);
    t.handoffs[k].to = me;
}

/// The thread went back to an earlier point ("Edit from here") and holds only what was said up
/// to there; a new session is told all of it (`context::rewound`). It is as if the agent that has
/// it now had been picked right there. `files_kept`: they were not put back.
pub fn cut(t: &mut Thread, files_kept: bool) {
    let (now, at) = (Who::of(t), t.messages.len());
    let by = t.handoffs.iter().find(|h| idle(&t.messages, h)).map(|h| h.by.clone());
    t.handoffs.retain(|h| !idle(&t.messages, h));
    if let Some(by) = by.filter(|by| at > 0 && !by.same(&now)) {
        t.handoffs.push(Handoff { from: None, at, upto: 0, by, to: now.clone(), text: String::new(), heard: true });
    }
    // A session is still good that knows nothing of what is gone, nor of files that changed since.
    t.parts.retain(|p| p.upto <= at && !files_kept);
    if let Some(k) = t.parts.iter().position(|p| p.who.same(&now)) {
        let part = t.parts.remove(k);
        // This agent had it before, and nobody said a word in between: it just goes on.
        if !t.messages[part.upto..].iter().any(|m| matches!(m, Message::User { .. } | Message::Assistant { .. } | Message::Tool { .. })) {
            t.handoffs.iter_mut().filter(|h| h.from.is_some()).for_each(|h| h.heard = h.at < part.upto);
            (t.session_id, t.context, t.seed) = (Some(part.session), part.context, None);
        }
    }
}

/// The agent of the running turn, `who`, names its session. The thread can be another's by now.
pub fn session(t: &mut Thread, who: &Who, id: String) {
    let part = t.parts.iter().position(|p| p.who.same(who));
    if let Some(k) = part {
        t.parts[k].session = id.clone();
    }
    if Who::of(t).same(who) {
        t.session_id = Some(id);
    } else if part.is_none() {
        t.parts.push(Part { who: who.clone(), session: id, upto: t.messages.len(), context: None });
    }
}

/// A turn of `who` is over, and all its messages are there. `failed`: with an error.
pub fn turn_over(t: &mut Thread, who: &Who, failed: bool) {
    if Who::of(t).same(who) {
        // Its session from before may be gone: the next try begins a new one, told everything.
        if failed && given(t) {
            t.parts.retain(|p| !p.who.same(who));
            t.session_id = None;
        }
    } else if t.seed.is_some() {
        // It never took in what its session does not know.
        t.parts.retain(|p| !p.who.same(who));
    } else if let Some(part) = t.parts.iter_mut().find(|p| p.who.same(who)) {
        part.upto = t.messages.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lineage::{heard, untold};
    use crate::model::ProviderKind::{self, Acp, Claude, Codex, Grok};

    fn who(provider: ProviderKind) -> Who {
        Who { provider, model: None }
    }

    /// A prompt, taken in and answered by the agent that has the thread.
    fn turn(t: &mut Thread, ask: &str, reply: &str, session: &str) {
        let me = Who::of(t);
        take_over(t);
        let at = Some(t.messages.len() as u64);
        t.messages.push(Message::User { text: ask.into(), attachments: vec![], at, steer: false });
        super::session(t, &me, session.into());
        t.seed = None;
        heard(t);
        t.messages.push(Message::Assistant { text: reply.into(), at: None });
        turn_over(t, &me, false);
    }

    /// One that failed before the agent took it in.
    fn failure(t: &mut Thread, ask: &str) {
        let me = Who::of(t);
        take_over(t);
        let at = Some(t.messages.len() as u64);
        t.messages.push(Message::User { text: ask.into(), attachments: vec![], at, steer: false });
        t.messages.push(Message::Error { text: "not signed in".into() });
        turn_over(t, &me, true);
    }

    fn thread() -> Thread {
        let mut t = Thread::new("t".into(), "p".into(), Claude, "Piers".into(), 0);
        turn(&mut t, "count the piers", "four", "c1");
        t
    }

    #[test]
    fn the_agent_that_takes_over_is_told_all_and_the_one_that_comes_back_what_it_missed() {
        let mut t = thread();
        t.context = Some(ContextUse { used: 900, window: None, at: 1 });
        give(&mut t, who(Codex), false);
        assert_eq!((t.provider, t.session_id.as_deref(), t.context), (Codex, None, None));
        assert_eq!(t.seed, None, "nothing is told before a prompt goes");
        take_over(&mut t);
        let seed = t.seed.clone().unwrap();
        assert!(seed.contains("Claude") && seed.contains("User: count the piers") && seed.contains("Assistant: four"), "{seed}");
        turn(&mut t, "and the berths", "forty", "x1");
        assert!(!given(&t) && t.seed.is_none());
        turn(&mut t, "paint them", "done", "x1");
        assert_eq!(t.session_id.as_deref(), Some("x1"));

        // Claude goes on in its own session.
        give(&mut t, who(Claude), false);
        take_over(&mut t);
        assert_eq!((t.session_id.as_deref(), t.context.map(|c| c.used)), (Some("c1"), Some(900)));
        let seed = t.seed.clone().unwrap();
        assert!(seed.contains("Codex") && seed.contains("and the berths") && seed.contains("paint them") && !seed.contains("count the piers"), "{seed}");
        turn(&mut t, "thanks", "sure", "c1");
        assert_eq!(t.handoffs.iter().map(|h| (h.at, h.by.provider, h.to.provider, h.heard)).collect::<Vec<_>>(), [(2, Claude, Codex, true), (6, Codex, Claude, true)]);
        assert_eq!(t.parts.iter().map(|p| (p.who.provider, p.session.as_str(), p.upto)).collect::<Vec<_>>(), [(Codex, "x1", 6)], "one that has the thread keeps no part beside it");
        assert_eq!(untold(&t), None);
    }

    #[test]
    fn picking_around_changes_nothing() {
        let mut t = thread();
        let before = t.clone();
        for p in [Codex, Grok, Claude] {
            give(&mut t, who(p), false);
        }
        assert_eq!((t.session_id.as_deref(), t.handoffs.len(), t.parts.len(), t.seed.as_deref()), (Some("c1"), 0, 0, None));
        assert_eq!(t.messages.len(), before.messages.len());
        // Nor does it if the agent goes on by itself meanwhile: the other one was sent nothing.
        give(&mut t, who(Codex), false);
        let notice = crate::background::notice(&t.messages, &[], 5);
        t.messages.push(notice);
        turn_over(&mut t, &who(Claude), false);
        assert_eq!((t.parts[0].upto, t.handoffs.len()), (t.messages.len(), 1));
        give(&mut t, who(Claude), false);
        assert_eq!((t.session_id.as_deref(), t.handoffs.len()), (Some("c1"), 0));
        // Another model of the same agent goes on with its session.
        give(&mut t, Who { provider: Claude, model: Some("claude-haiku-5-5".into()) }, false);
        assert_eq!((t.session_id.as_deref(), t.model.as_deref(), t.handoffs.len()), (Some("c1"), Some("claude-haiku-5-5"), 0));
        // Who had the talk is the one that did it, not the one picked in between.
        give(&mut t, who(Codex), false);
        give(&mut t, who(Grok), false);
        assert_eq!((t.handoffs.len(), t.handoffs[0].by.provider, t.handoffs[0].to.provider), (1, Claude, Grok));
        // With nothing said there is nothing to hand over.
        let mut new = Thread::new("n".into(), "p".into(), Claude, String::new(), 0);
        give(&mut new, who(Codex), false);
        take_over(&mut new);
        assert_eq!((new.provider, new.handoffs.len(), new.seed.as_deref()), (Codex, 0, None));
    }

    #[test]
    fn a_fork_that_changes_hands_before_its_first_prompt_keeps_what_it_is_told() {
        let mut t = thread();
        (t.session_id, t.seed, t.base) = (None, Some("This chat was forked".into()), Some("How it began.".into()));
        give(&mut t, who(Codex), false);
        give(&mut t, who(Claude), false);
        assert_eq!((t.seed.as_deref(), t.handoffs.len()), (Some("This chat was forked"), 0));
        give(&mut t, who(Codex), false);
        take_over(&mut t);
        let seed = t.seed.clone().unwrap();
        assert!(seed.starts_with("How it began.\n---\n") && seed.contains("count the piers") && !seed.contains("was forked"), "{seed}");
    }

    #[test]
    fn a_prompt_that_failed_is_told_with_the_next_one() {
        let mut t = thread();
        give(&mut t, who(Codex), false);
        failure(&mut t, "and the berths");
        assert!(given(&t));
        take_over(&mut t);
        let seed = t.seed.clone().unwrap();
        assert!(seed.contains("count the piers") && seed.contains("and the berths") && seed.contains("not signed in"), "{seed}");
        // Given to a third agent, that one is told of both. Claude missed only the second.
        give(&mut t, who(Grok), false);
        assert_eq!(t.handoffs.iter().map(|h| (h.at, h.by.provider, h.to.provider)).collect::<Vec<_>>(), [(2, Claude, Codex), (4, Codex, Grok)]);
        give(&mut t, who(Claude), false);
        take_over(&mut t);
        let seed = t.seed.clone().unwrap();
        assert!(t.session_id.as_deref() == Some("c1") && seed.contains("and the berths") && !seed.contains("count the piers"), "{seed}");
        // Its session is gone: the next try begins a new one that is told everything.
        failure(&mut t, "go on");
        assert_eq!((t.session_id.as_deref(), t.parts.len()), (None, 0));
        take_over(&mut t);
        assert!(t.seed.as_deref().unwrap().contains("count the piers"));
    }

    #[test]
    fn a_turn_that_runs_while_the_thread_is_given_away_ends_as_its_agents() {
        let mut t = thread();
        let claude = Who::of(&t);
        t.messages.push(Message::User { text: "and the berths".into(), attachments: vec![], at: Some(9), steer: false });
        give(&mut t, who(Codex), true);
        session(&mut t, &claude, "c2".into());
        t.messages.push(Message::Assistant { text: "forty".into(), at: None });
        heard(&mut t);
        assert!(given(&t), "that was the other agent");
        turn_over(&mut t, &claude, false);
        assert_eq!(t.session_id, None);
        assert_eq!((t.parts[0].session.as_str(), t.parts[0].upto), ("c2", 4));
        take_over(&mut t);
        assert!(t.seed.as_deref().unwrap().contains("forty"));
        // Taken back meanwhile, it goes on as if nothing was picked.
        give(&mut t, claude, true);
        assert_eq!((t.session_id.as_deref(), t.handoffs.len()), (Some("c2"), 0));

        // One that had no session yet, in its first turn.
        let mut t = Thread::new("n".into(), "p".into(), Claude, String::new(), 0);
        t.messages.push(Message::User { text: "hello".into(), attachments: vec![], at: Some(1), steer: false });
        give(&mut t, who(Codex), true);
        session(&mut t, &who(Claude), "c9".into());
        turn_over(&mut t, &who(Claude), false);
        assert_eq!((t.session_id.as_deref(), t.parts[0].session.as_str()), (None, "c9"));
    }

    #[test]
    fn agents_that_speak_acp_are_told_apart() {
        let acp = |id: &str| Who { provider: Acp, model: Some(format!("acp:{id}")) };
        let mut t = Thread::new("t".into(), "p".into(), Acp, "Piers".into(), 0);
        t.model = Some("acp:goose".into());
        turn(&mut t, "count the piers", "four", "g1");
        give(&mut t, acp("kiro"), false);
        assert_eq!((t.session_id.as_deref(), t.parts.len(), t.handoffs.len()), (None, 1, 1), "a session of one is nothing to the other");
        give(&mut t, acp("goose"), false);
        assert_eq!(t.session_id.as_deref(), Some("g1"));
    }

    #[test]
    fn what_forks_handed_back_is_told_to_a_new_session_again() {
        let mut t = thread();
        t.handoffs.push(Handoff { from: Some("f".into()), at: 2, upto: 5, by: who(Claude), to: who(Claude), text: "said in the fork".into(), heard: true });
        turn(&mut t, "paint them", "done", "c1");
        give(&mut t, who(Codex), false);
        take_over(&mut t);
        assert_eq!(untold(&t).as_deref(), Some("said in the fork"));
        turn(&mut t, "and now", "well", "x1");
        assert_eq!(untold(&t), None);
        // The one that heard it is not told again.
        give(&mut t, who(Claude), false);
        take_over(&mut t);
        assert_eq!(untold(&t), None);
    }

    /// A command that goes to the agent alone, with nothing ahead of it: it answers and was told nothing.
    fn command(t: &mut Thread, reply: &str, session: &str) {
        let me = Who::of(t);
        take_over(t);
        let at = Some(t.messages.len() as u64);
        t.messages.push(Message::User { text: "/harbor".into(), attachments: vec![], at, steer: false });
        super::session(t, &me, session.into());
        t.messages.push(Message::Assistant { text: reply.into(), at: None });
        turn_over(t, &me, false);
    }

    #[test]
    fn a_session_that_began_with_a_command_goes_on_and_is_told_too() {
        let mut t = thread();
        give(&mut t, who(Grok), false);
        command(&mut t, "pier seven is free", "g1");
        assert!(given(&t), "it was not told yet");
        take_over(&mut t);
        assert_eq!(t.session_id.as_deref(), Some("g1"));
        assert!(t.seed.as_deref().unwrap().contains("count the piers"));
        turn(&mut t, "and the berths", "forty", "g1");
        assert!(!given(&t));

        // One that comes back is told what it missed, in the session it went on with last.
        give(&mut t, who(Claude), false);
        turn(&mut t, "paint them", "done", "c1");
        give(&mut t, who(Grok), false);
        command(&mut t, "pier eight is free", "g2");
        take_over(&mut t);
        assert_eq!(t.session_id.as_deref(), Some("g2"));
        let seed = t.seed.clone().unwrap();
        assert!(seed.contains("paint them") && !seed.contains("count the piers"), "{seed}");
    }

    /// "Edit from here", as `Store::rewind_thread` does it.
    fn back(t: &Thread, at: usize, files_kept: bool) -> Thread {
        let mut t = t.clone();
        t.messages.truncate(at);
        (t.session_id, t.context, t.seed) = (None, None, Some("went back".into()));
        t.handoffs.retain(|h| h.at <= at);
        cut(&mut t, files_kept);
        t
    }

    #[test]
    fn going_back_undoes_the_switches_whose_prompts_are_gone() {
        let hands = |t: &Thread| t.handoffs.iter().map(|h| (h.at, h.by.provider, h.to.provider)).collect::<Vec<_>>();
        let goes_on = |t: &Thread| (t.session_id.clone().unwrap_or_default(), t.seed.clone().unwrap_or_default());
        let (new, old) = (("".to_owned(), "went back".to_owned()), |id: &str| (id.to_owned(), "".to_owned()));
        let mut all = thread();
        give(&mut all, who(Codex), false);
        turn(&mut all, "and the berths", "forty", "x1");
        give(&mut all, who(Grok), false);
        turn(&mut all, "paint them", "done", "g1");

        // To Grok's own prompt. Codex, picked now, knows exactly what is left.
        let mut t = back(&all, 4, false);
        assert_eq!((hands(&t), goes_on(&t), given(&t)), (vec![(2, Claude, Codex), (4, Codex, Grok)], new.clone(), false));
        give(&mut t, who(Codex), false);
        assert_eq!((hands(&t), goes_on(&t)), (vec![(2, Claude, Codex)], old("x1")));

        // To the one of Codex: Grok has the thread, right after Claude. What Codex knows is gone.
        let mut t = back(&all, 2, false);
        assert_eq!((hands(&t), goes_on(&t)), (vec![(2, Claude, Grok)], new.clone()));
        give(&mut t, who(Codex), false);
        assert_eq!((hands(&t), goes_on(&t).0), (vec![(2, Claude, Codex)], "".to_owned()));
        give(&mut t, who(Claude), false);
        assert_eq!((hands(&t), goes_on(&t)), (vec![], old("c1")));

        // Claude, picked before going back, is where it was too. Files that changed since it has to be told of.
        give(&mut all, who(Claude), false);
        let t = back(&all, 2, false);
        assert_eq!((hands(&t), goes_on(&t), t.parts.len()), (vec![], old("c1"), 0));
        let t = back(&all, 2, true);
        assert_eq!((hands(&t), goes_on(&t), t.parts.len()), (vec![], new.clone(), 0));
        // Somebody else spoke since.
        let t = back(&all, 4, false);
        assert_eq!((hands(&t), goes_on(&t)), (vec![(2, Claude, Codex), (4, Codex, Claude)], new.clone()));
        // Nothing is left to hand over.
        let t = back(&all, 0, false);
        assert_eq!((hands(&t), t.parts.len()), (vec![], 0));
    }

    #[test]
    fn it_is_kept_and_older_states_read_as_before() {
        let mut t = thread();
        assert!(!serde_json::to_string(&t).unwrap().contains("parts"), "only where there are some");
        give(&mut t, who(Codex), false);
        let raw = serde_json::to_string(&t).unwrap();
        assert_eq!(serde_json::from_str::<Thread>(&raw).unwrap().parts, t.parts);
    }
}
