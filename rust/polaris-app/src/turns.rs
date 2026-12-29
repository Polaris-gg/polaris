//! Which turn of a thread is the live one.
//!
//! A turn that is stopped or steered may still have events on their way to the app. Each turn
//! gets a number when it starts, its events carry that number, and only the live turn's events
//! are taken in: what an earlier turn still says cannot land in the turn that replaced it, or
//! end it.

use polaris_core::attachment::Attachment;
use polaris_core::model::Message;
use std::collections::HashMap;

#[derive(Default)]
pub struct Turns {
    next: u64,
    live: HashMap<String, u64>,
}

impl Turns {
    /// Starts a turn in `thread` and returns its number. An earlier turn of the thread is no
    /// longer the live one.
    pub fn begin(&mut self, thread: &str) -> u64 {
        self.next += 1;
        self.live.insert(thread.to_owned(), self.next);
        self.next
    }

    /// The thread's turn is over: nothing more of it is taken in.
    pub fn end(&mut self, thread: &str) {
        self.live.remove(thread);
    }

    /// Whether `turn` is the live turn of `thread`.
    pub fn current(&self, thread: &str, turn: u64) -> bool {
        self.live.get(thread) == Some(&turn)
    }
}

/// What a steer sends to the agent. Steered before anything came back, the agent may not have
/// taken in what was asked: the turn's unanswered messages at the end of `earlier` go along again
/// ahead of it, with their attachments.
pub fn steered(earlier: &[Message], prompt: &str, attachments: &[Attachment]) -> (String, Vec<Attachment>) {
    let mut from = earlier.len();
    while from > 0 {
        let Message::User { steer, .. } = &earlier[from - 1] else { break };
        from -= 1;
        if !steer {
            break;
        }
    }
    let (mut words, mut files) = (Vec::new(), Vec::new());
    for m in &earlier[from..] {
        if let Message::User { text, attachments, .. } = m {
            words.extend(Some(text.trim()).filter(|t| !t.is_empty()));
            files.extend(attachments.iter().cloned());
        }
    }
    words.extend(Some(prompt).filter(|p| !p.is_empty()));
    files.extend(attachments.iter().cloned());
    (words.join("\n\n"), files)
}

/// Which of a thread's messages the agent's next words belong to, of a `kind` they can go on
/// with: the last one, or the one it was `writing` when the user said something to it. `None`:
/// they begin a message of their own.
pub fn goes_on(messages: &[Message], writing: Option<usize>, kind: fn(&Message) -> bool) -> Option<usize> {
    let said = messages.iter().rev().take_while(|m| matches!(m, Message::User { steer: true, .. })).count();
    let at = messages.len().checked_sub(said + 1)?;
    (kind(&messages[at]) && (said == 0 || writing == Some(at))).then_some(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_live_turn_counts() {
        let mut turns = Turns::default();
        let first = turns.begin("a");
        assert!(turns.current("a", first));
        // Another thread's turn has a number of its own.
        let other = turns.begin("b");
        assert!(other != first && turns.current("b", other) && !turns.current("b", first) && !turns.current("a", other));
        // Steering starts the next turn of the thread: what the earlier one still says is stale.
        let second = turns.begin("a");
        assert!(turns.current("a", second) && !turns.current("a", first));
        // A stopped or finished turn takes nothing more, and a number is never used again.
        turns.end("a");
        assert!(!turns.current("a", second) && turns.current("b", other));
        let third = turns.begin("a");
        assert!(third > second && turns.current("a", third) && !turns.current("a", second));
    }

    #[test]
    fn a_sentence_is_finished_where_it_was_begun() {
        let user = |steer: bool| Message::User { text: "go".into(), attachments: vec![], at: None, steer };
        let reply = || Message::Assistant { text: "The queue dr".into(), at: None };
        let on = |talk: &[Message], writing| goes_on(talk, writing, |m| matches!(m, Message::Assistant { .. }));
        assert_eq!((on(&[], None), on(&[user(false)], None)), (None, None));
        assert_eq!(on(&[user(false), reply()], None), Some(1));
        // The user said something meanwhile, twice.
        let talk = [user(false), reply(), user(true), user(true)];
        assert_eq!(on(&talk, Some(1)), Some(1));
        // It had finished that message: what comes now is an answer.
        assert_eq!(on(&talk, None), None);
        // A new turn's words are not the last one's, and neither are those after a step.
        assert_eq!(on(&[user(false), reply(), user(false)], Some(1)), None);
        let step = Message::Tool { id: "1".into(), name: "Bash".into(), summary: String::new(), output: None, is_error: false };
        assert_eq!(on(&[user(false), reply(), step, user(true)], Some(1)), None);
        // Words are no part of a thought.
        assert_eq!(on(&[user(false), Message::Thinking { text: "It dr".into() }, user(true)], Some(1)), None);
    }

    #[test]
    fn a_steer_before_any_answer_says_again_what_was_asked() {
        let user = |text: &str, steer: bool| Message::User { text: text.into(), attachments: vec![], at: None, steer };
        let reply = || Message::Assistant { text: "ok".into(), at: None };
        // The agent has answered: its session holds what was asked.
        assert_eq!(steered(&[user("fix the bug", false), reply()], "in main.rs", &[]).0, "in main.rs");
        // Nothing came back yet: the prompt, and an earlier steer, go along again.
        assert_eq!(steered(&[user("fix the bug", false)], "in main.rs", &[]).0, "fix the bug\n\nin main.rs");
        assert_eq!(steered(&[user("a", false), reply(), user("fix the bug", false), user("quickly", true)], "in main.rs", &[]).0, "fix the bug\n\nquickly\n\nin main.rs");
        // An earlier turn that got no answer is not this one's business.
        assert_eq!(steered(&[user("old", false), user("fix the bug", false)], "in main.rs", &[]).0, "fix the bug\n\nin main.rs");
        // Attachments come along, in order.
        let file = |name: &str| Attachment { path: name.into(), name: name.into(), mime: "image/png".into(), bytes: 0 };
        let earlier = [Message::User { text: String::new(), attachments: vec![file("a.png")], at: None, steer: false }];
        let (said, files) = steered(&earlier, "what is this?", &[file("b.png")]);
        assert_eq!(said, "what is this?");
        assert_eq!(files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["a.png", "b.png"]);
    }
}
