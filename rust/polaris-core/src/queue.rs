//! Messages that wait behind a running turn (the Electron app's `QueuedRunsControl.tsx`, and
//! the queue rules of its orchestrator).
//!
//! A message sent while a turn runs either waits in the thread's queue or steers the turn, by
//! the "Follow-up behavior" setting; Ctrl or ⌘ does the other for one message. Queued messages
//! go one at a time, each when the turn before it has ended. The queue is held, until it is
//! resumed, after a turn that was stopped by hand or that failed, and when the app starts with
//! messages still in it: nothing is sent to an agent that nobody is there to see.

use crate::model::{FollowUp, Message, Queued, Thread};

/// What sending does while a turn runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Queue,
    Steer,
}

/// `other`: the opposite of the setting was asked for, for this one message.
pub fn mode(follow_up: FollowUp, other: bool) -> Mode {
    match (follow_up, other) {
        (FollowUp::Queue, false) | (FollowUp::Steer, true) => Mode::Queue,
        (FollowUp::Steer, false) | (FollowUp::Queue, true) => Mode::Steer,
    }
}

/// How a turn ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Done,
    Failed,
    /// Stopped by hand.
    Stopped,
}

/// How the turn that `messages` end with came out: it failed if an error was noted since it
/// started, or since something was last said to it.
pub fn ended(messages: &[Message]) -> Ended {
    for m in messages.iter().rev() {
        match m {
            Message::Error { .. } => return Ended::Failed,
            Message::User { .. } => break,
            m if m.starts_turn() => break,
            _ => {}
        }
    }
    Ended::Done
}

impl Thread {
    /// A turn of the thread ended. After one that was stopped or failed, what is queued waits.
    pub fn turn_ended(&mut self, how: Ended) {
        if how != Ended::Done && !self.queued.is_empty() {
            self.queue_held = true;
        }
    }

    /// Takes the message that goes next. `None`: nothing is queued, or the queue is held.
    pub fn next_queued(&mut self) -> Option<Queued> {
        if self.queue_held || self.queued.is_empty() {
            return None;
        }
        Some(self.queued.remove(0))
    }

    /// Puts back a message that could not be sent: it is first in line again, and the queue
    /// waits.
    pub fn requeue(&mut self, message: Queued) {
        self.queued.insert(0, message);
        self.queue_held = true;
    }

    /// Takes message `i` out of the queue. An empty queue is not held.
    pub fn unqueue(&mut self, i: usize) -> Option<Queued> {
        if i >= self.queued.len() {
            return None;
        }
        let message = self.queued.remove(i);
        if self.queued.is_empty() {
            self.queue_held = false;
        }
        Some(message)
    }

    /// Puts message `from` in the place of message `to`; those between move up. `false`: there
    /// is nothing to move.
    pub fn move_queued(&mut self, from: usize, to: usize) -> bool {
        if from == to || from.max(to) >= self.queued.len() {
            return false;
        }
        let message = self.queued.remove(from);
        self.queued.insert(to, message);
        true
    }

    /// The queue waits for "Resume".
    pub fn queue_waits(&self) -> bool {
        self.queue_held && !self.queued.is_empty()
    }
}

/// The app has started and no turn runs: every queue with messages in it waits. `true`: one
/// of them did not before.
pub fn hold_all(threads: &mut [Thread]) -> bool {
    let mut changed = false;
    for t in threads.iter_mut().filter(|t| !t.queued.is_empty() && !t.queue_held) {
        t.queue_held = true;
        changed = true;
    }
    changed
}

/// Where message `at` is once message `from` was put in the place of `to`.
pub fn moved(at: usize, from: usize, to: usize) -> usize {
    match at {
        _ if at == from => to,
        _ if from < at && at <= to => at - 1,
        _ if to <= at && at < from => at + 1,
        _ => at,
    }
}

/// What each message is known by while the list is on screen, wherever it stands: its content,
/// and for the same message queued twice, which of the two it is.
pub fn keys(queued: &[Queued]) -> Vec<u64> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut keys: Vec<u64> = Vec::with_capacity(queued.len());
    for (i, q) in queued.iter().enumerate() {
        let twin = queued[..i].iter().filter(|before| *before == q).count();
        let mut h = DefaultHasher::new();
        (twin, &q.text, &q.quotes).hash(&mut h);
        for a in &q.attachments {
            (&a.name, &a.path).hash(&mut h);
        }
        keys.push(h.finish());
    }
    keys
}

/// One line that tells a queued message from the others in the list.
pub fn preview(message: &Queued) -> String {
    let words = message.text.split_whitespace().collect::<Vec<_>>().join(" ");
    if !words.is_empty() {
        return words;
    }
    if let Some(quote) = message.quotes.first() {
        let words = quote.label().split_whitespace().collect::<Vec<_>>().join(" ");
        return match &quote.lines {
            Some(lines) if lines.in_terminal() => format!("{}: {words}", lines.label()),
            Some(_) => format!("Comment: {words}"),
            None => format!("Quote: {words}"),
        };
    }
    match message.attachments.as_slice() {
        [] => "Queued message".to_owned(),
        [one] => one.name.clone(),
        many => format!("{} attachments", many.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ProviderKind;

    fn thread() -> Thread {
        Thread::new("t".into(), "p".into(), ProviderKind::Claude, "Queue".into(), 0)
    }

    fn message(text: &str) -> Queued {
        Queued { text: text.into(), ..Default::default() }
    }

    #[test]
    fn the_setting_decides_and_the_modifier_flips_it() {
        assert_eq!(mode(FollowUp::default(), false), Mode::Queue, "the Electron app's default");
        assert_eq!(mode(FollowUp::Queue, true), Mode::Steer);
        assert_eq!(mode(FollowUp::Steer, false), Mode::Steer);
        assert_eq!(mode(FollowUp::Steer, true), Mode::Queue);
    }

    #[test]
    fn queued_messages_go_in_order_one_per_turn() {
        let mut t = thread();
        assert_eq!(t.next_queued(), None);
        t.queued.push(message("first"));
        t.queued.push(message("second"));
        t.turn_ended(Ended::Done);
        assert_eq!(t.next_queued().unwrap().text, "first");
        t.turn_ended(Ended::Done);
        assert_eq!(t.next_queued().unwrap().text, "second");
        assert_eq!(t.next_queued(), None);
    }

    #[test]
    fn a_stopped_or_failed_turn_holds_the_queue_until_it_is_resumed() {
        for how in [Ended::Stopped, Ended::Failed] {
            let mut t = thread();
            t.queued.push(message("later"));
            t.turn_ended(how);
            assert!(t.queue_waits(), "{how:?}");
            assert_eq!(t.next_queued(), None, "{how:?}");
            // A turn that ends well does not release it either: only "Resume" does.
            t.turn_ended(Ended::Done);
            assert_eq!(t.next_queued(), None);
            t.queue_held = false;
            assert_eq!(t.next_queued().unwrap().text, "later");
        }
        // With nothing queued there is nothing to hold.
        let mut t = thread();
        t.turn_ended(Ended::Stopped);
        assert!(!t.queue_held);
    }

    #[test]
    fn a_message_that_cannot_start_is_first_in_line_again() {
        let mut t = thread();
        t.queued.push(message("first"));
        t.queued.push(message("second"));
        let first = t.next_queued().unwrap();
        t.requeue(first);
        assert!(t.queue_waits());
        assert_eq!(t.queued.iter().map(|q| q.text.as_str()).collect::<Vec<_>>(), ["first", "second"]);
    }

    #[test]
    fn a_message_put_elsewhere_in_line_goes_when_its_place_is_due() {
        let texts = |t: &Thread| t.queued.iter().map(|q| q.text.clone()).collect::<Vec<_>>().join("");
        for (from, to, after) in [(0, 2, "bcad"), (3, 0, "dabc"), (1, 2, "acbd"), (2, 2, "abcd"), (0, 4, "abcd"), (9, 0, "abcd")] {
            let mut t = thread();
            t.queued = ["a", "b", "c", "d"].map(message).to_vec();
            assert_eq!(t.move_queued(from, to), after != "abcd", "{from} to {to}");
            assert_eq!(texts(&t), after, "{from} to {to}");
            // Whoever pointed at a message finds it again.
            if after != "abcd" {
                for (i, text) in ["a", "b", "c", "d"].into_iter().enumerate() {
                    assert_eq!(t.queued[moved(i, from, to)].text, text, "{text}, {from} to {to}");
                }
            }
        }
        let mut t = thread();
        t.queued = ["a", "b"].map(message).to_vec();
        t.move_queued(1, 0);
        assert_eq!(t.next_queued().unwrap().text, "b");
    }

    #[test]
    fn a_message_is_known_wherever_it_stands() {
        let mut t = thread();
        t.queued = ["a", "same", "same", "b"].map(message).to_vec();
        let before = keys(&t.queued);
        assert_eq!(before.iter().collect::<std::collections::HashSet<_>>().len(), 4, "two of the same are two");
        t.move_queued(0, 3);
        assert_eq!(keys(&t.queued), [before[1], before[2], before[3], before[0]]);
        // A quote makes it another message.
        let quoting = Queued { text: "a".into(), quotes: vec!["said".into()], ..Default::default() };
        assert_ne!(keys(&[quoting])[0], before[0]);
    }

    #[test]
    fn removing_the_last_message_releases_the_hold() {
        let mut t = thread();
        t.queued.push(message("a"));
        t.queued.push(message("b"));
        t.turn_ended(Ended::Stopped);
        assert_eq!(t.unqueue(5), None);
        assert_eq!(t.unqueue(0).unwrap().text, "a");
        assert!(t.queue_held);
        assert_eq!(t.unqueue(0).unwrap().text, "b");
        assert!(!t.queue_held && !t.queue_waits());
    }

    #[test]
    fn a_turn_failed_if_an_error_came_after_its_prompt() {
        let user = |text: &str| Message::User { text: text.into(), attachments: vec![], at: None, steer: false };
        let said = Message::Assistant { text: "ok".into(), at: None };
        let error = Message::Error { text: "no sign-in".into() };
        assert_eq!(ended(&[]), Ended::Done);
        assert_eq!(ended(&[user("a"), said.clone(), Message::Worked { secs: 3, stopped: false }]), Ended::Done);
        assert_eq!(ended(&[user("a"), error.clone(), Message::Worked { secs: 1, stopped: false }]), Ended::Failed);
        // An error of an earlier turn does not count against this one.
        assert_eq!(ended(&[user("a"), error, user("b"), said]), Ended::Done);
    }

    #[test]
    fn queues_wait_when_the_app_starts() {
        let (mut with, mut held, without) = (thread(), thread(), thread());
        with.queued.push(message("a"));
        held.queued.push(message("b"));
        held.queue_held = true;
        let mut all = [with, held, without];
        assert!(hold_all(&mut all));
        assert_eq!(all.iter().map(|t| t.queue_held).collect::<Vec<_>>(), [true, true, false]);
        assert!(!hold_all(&mut all), "nothing left to change");
    }

    #[test]
    fn a_queue_survives_the_state_file_and_old_files_have_none() {
        let mut t = thread();
        t.queued.push(Queued { text: "ship it".into(), quotes: vec!["the plan".into()], attachments: vec![] });
        t.queue_held = true;
        let json = serde_json::to_string(&t).unwrap();
        let back: Thread = serde_json::from_str(&json).unwrap();
        assert_eq!(back.queued, t.queued);
        assert!(back.queue_held);
        // A thread without a queue writes neither field, and reads back without them.
        let plain = serde_json::to_string(&thread()).unwrap();
        assert!(!plain.contains("queue"), "{plain}");
        assert!(serde_json::from_str::<Thread>(&plain).unwrap().queued.is_empty());
    }

    #[test]
    fn a_row_says_what_the_message_is() {
        assert_eq!(preview(&message("  fix the\n  flaky test ")), "fix the flaky test");
        assert_eq!(preview(&Queued { quotes: vec!["the\nplan".into()], ..Default::default() }), "Quote: the plan");
        let comment = crate::remark::on_file("a.rs", &crate::diff::FileDiff::whole("a.rs".into(), "one\n"), 1, 1, "Why\nthis?");
        assert_eq!(preview(&Queued { quotes: vec![comment], ..Default::default() }), "Comment: Why this?");
        let excerpt = crate::remark::on_terminal("Terminal 1", "error:\n  no such file", (4, 5));
        assert_eq!(preview(&Queued { quotes: vec![excerpt], ..Default::default() }), "Terminal 1 lines 4-5: error: no such file");
        assert_eq!(preview(&Queued::default()), "Queued message");
    }
}
