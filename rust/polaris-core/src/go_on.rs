//! Threads that go on by themselves: one that ran into its agent's usage limit, once that is
//! reset (`UsageLimitRecoveryWorker.ts` in the Electron app), and one whose turn was cut off
//! because Polaris was closed, updated or died (`RestartContinuation.ts`). Which they are, and
//! when; the app's `by_itself.rs` sends the words.

use crate::model::{Message, Thread};
use crate::usage::Window;

/// What goes out in the user's name.
pub const WORDS: &str = "Continue where you left off.";

/// A limit that stopped an agent can be reported a little short of all of it.
const SPENT: f32 = 99.5;

/// When the last of the limits that are spent is reset, as long as that is still to come.
pub fn reset(limits: &[&Window], now: u64) -> Option<u64> {
    limits.iter().filter(|w| w.used >= SPENT).filter_map(|w| w.resets_at).max().filter(|at| *at > now)
}

/// The time that an agent's words about its limit end with: "… usage limit reached|1798621200".
pub fn said(words: &str, now: u64) -> Option<u64> {
    parted(words).1.filter(|at| (now + 1..now + 60 * 24 * 60 * 60).contains(at))
}

/// An agent's words about an error as they are to be read: without such a time at their end.
pub fn readable(words: &str) -> &str {
    parted(words).0
}

fn parted(words: &str) -> (&str, Option<u64>) {
    let time = words.rsplit_once('|').filter(|(_, at)| at.trim().len() == 10).and_then(|(words, at)| Some((words, at.trim().parse().ok()?)));
    time.map_or((words, None), |(words, at)| (words, Some(at)))
}

/// Closes the turns that the last run of Polaris left open. Those threads are named that can go
/// on: their agent has a session that knows what it was at, and they were not put away since.
pub fn cut_off(threads: &mut [Thread]) -> Vec<String> {
    let cut = threads.iter_mut().filter_map(|t| std::mem::take(&mut t.at_work).then_some(&*t));
    cut.filter(|t| t.session_id.is_some() && !t.put_away() && !t.tried()).map(|t| t.id.clone()).collect()
}

impl Thread {
    /// It is to go on now.
    pub fn due(&self, now: u64) -> bool {
        self.resume_at.is_some_and(|at| at <= now) && !self.put_away() && self.snoozed_until.is_none_or(|until| until <= now)
    }

    /// Settled by hand or archived: it stays where it is.
    fn put_away(&self) -> bool {
        self.settled == Some(true) || self.archived.is_some()
    }

    /// It was sent on already, and nothing came of that: once more would not help, and could go
    /// on for ever.
    fn tried(&self) -> bool {
        matches!(self.messages.last(), Some(Message::User { text, .. }) if text == WORDS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ProviderKind;

    fn thread(id: &str) -> Thread {
        let mut t = Thread::new(id.into(), "p".into(), ProviderKind::Claude, "Count the piers".into(), 1000);
        t.session_id = Some("s".into());
        *t.messages = vec![Message::User { text: "Count them".into(), attachments: vec![], at: None, steer: false }];
        t
    }

    #[test]
    fn the_last_spent_limit_says_when_there_is_more() {
        let w = |used: f32, resets_at: Option<u64>| Window { label: "Session".into(), used, resets_at, minutes: None };
        let (session, week, fine) = (w(100.0, Some(5000)), w(99.6, Some(9000)), w(80.0, Some(20_000)));
        assert_eq!(reset(&[&session, &fine], 1000), Some(5000));
        assert_eq!(reset(&[&session, &week, &fine], 1000), Some(9000));
        assert_eq!(reset(&[&session], 5000), None, "that is over");
        assert_eq!((reset(&[&fine], 1000), reset(&[&w(100.0, None)], 1000), reset(&[], 1000)), (None, None, None));
    }

    #[test]
    fn the_agent_may_say_the_time_itself() {
        let now = 1_798_600_000;
        assert_eq!(said("Claude AI usage limit reached|1798621200", now), Some(1_798_621_200));
        for other in ["Claude AI usage limit reached", "limit|soon", "limit|17", "limit reached|1798500000", "a|b|99999999999"] {
            assert_eq!(said(other, now), None, "{other}");
        }
        assert_eq!(readable("Claude AI usage limit reached|1798621200"), "Claude AI usage limit reached");
        assert_eq!(["a|b", "exit code 1|17", "boom"].map(readable), ["a|b", "exit code 1|17", "boom"]);
    }

    #[test]
    fn a_thread_goes_on_at_its_time_unless_it_was_put_away() {
        let mut t = thread("a");
        assert!(!t.due(5000));
        t.resume_at = Some(5000);
        assert!(!t.due(4999) && t.due(5000));
        t.snoozed_until = Some(6000);
        assert!(!t.due(5500) && t.due(6000));
        t.settled = Some(true);
        assert!(!t.due(6000));
        (t.settled, t.archived) = (Some(false), Some(1));
        assert!(!t.due(6000));
    }

    #[test]
    fn a_turn_that_was_cut_off_is_over_and_can_go_on_once() {
        let named = |change: fn(&mut Thread)| {
            let mut t = thread("a");
            t.at_work = true;
            change(&mut t);
            let mut all = vec![t];
            let cut = cut_off(&mut all);
            assert!(!all[0].at_work && cut_off(&mut all).is_empty(), "it is over");
            !cut.is_empty()
        };
        assert!(named(|_| {}));
        assert!(!named(|t| t.at_work = false), "no turn ran");
        assert!(!named(|t| t.session_id = None), "its agent would not know what about");
        assert!(!named(|t| t.archived = Some(1)) && !named(|t| t.settled = Some(true)));
        let on = |t: &mut Thread| t.messages.push(Message::User { text: WORDS.into(), attachments: vec![], at: None, steer: false });
        assert!(!named(on), "it was sent on, and nothing came of it");
        assert!(named(|t| t.messages.extend([Message::User { text: WORDS.into(), attachments: vec![], at: None, steer: false }, Message::Thinking { text: "Three".into() }])));
    }
}
