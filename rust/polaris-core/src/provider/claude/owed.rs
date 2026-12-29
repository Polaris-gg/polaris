//! Which of our messages Claude Code has still to answer. Its turns do not all answer one: it goes
//! on by itself when work in the background ends, and what is said to it meanwhile waits for that,
//! or cuts it short.
//!
//! From 2.1.281 on it says which message a turn is about: it takes note of each message we gave a
//! name (`command_lifecycle`), and names it with the turn (`user_message_uuids`). Without that, its
//! results are taken for our messages in the order those were sent
//! (`isClaudeResultForOtherTurn` in the Electron app).

use serde_json::Value;

/// Whose turn ended with a result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Whose {
    /// One that answers none of ours, with some of ours open: it heard of its work.
    Another,
    /// One of ours that was cut short, as more was said to it: it goes on with that.
    CutShort,
    /// The turn that answers ours, or one it began by itself with nothing of ours open.
    Ours,
}

#[derive(Default)]
pub(super) struct Owed {
    /// Those it has not answered, by their names, the oldest first.
    open: Vec<String>,
    /// It names them.
    names: bool,
    /// Those that the turn under way is about, as far as it said.
    about: Vec<String>,
}

impl Owed {
    pub(super) fn add(&mut self, name: String) {
        self.open.push(name);
    }

    pub(super) fn is_empty(&self) -> bool {
        self.open.is_empty()
    }

    pub(super) fn forget(&mut self) {
        self.open.clear();
    }

    /// Takes in what a line says of our messages.
    pub(super) fn note(&mut self, v: &Value) {
        if v["type"] == "system" && v["subtype"] == "init" {
            self.about.clear();
        }
        if let (true, Some(name)) = (v["type"] == "command_lifecycle", v["command_uuid"].as_str()) {
            self.names = true;
            // It is through with it, or will never come to it.
            if matches!(v["state"].as_str(), Some("completed" | "cancelled")) {
                self.answered(&[name.to_owned()]);
            }
        }
        let named = named(v);
        if !named.is_empty() {
            (self.names, self.about) = (true, named);
        }
    }

    /// A turn ended with the result `v`, which was [noted](Self::note).
    pub(super) fn result(&mut self, v: &Value) -> Whose {
        let about = std::mem::take(&mut self.about);
        // Something else than a person began the turn.
        let by_itself = v["origin"]["kind"].as_str().is_some_and(|kind| kind != "human");
        let known = about.iter().any(|name| self.open.contains(name));
        match self.open.first().cloned() {
            None => return Whose::Ours,
            Some(_) if known => self.answered(&about),
            Some(_) if !about.is_empty() || self.names && by_itself => return Whose::Another,
            Some(oldest) => self.answered(&[oldest]),
        }
        let cut = matches!(v["terminal_reason"].as_str(), Some("aborted_streaming" | "aborted_tools"));
        if cut && !self.open.is_empty() { Whose::CutShort } else { Whose::Ours }
    }

    /// What was said before a message that is answered was taken in with it.
    fn answered(&mut self, names: &[String]) {
        if let Some(at) = self.open.iter().rposition(|name| names.contains(name)) {
            self.open.drain(..=at);
        }
    }
}

/// The messages that a line names as those its turn is about.
fn named(v: &Value) -> Vec<String> {
    let all: Vec<String> = v["user_message_uuids"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
    if all.is_empty() { v["user_message_uuid"].as_str().map(str::to_owned).into_iter().collect() } else { all }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn owed(names: &[&str]) -> Owed {
        let mut owed = Owed::default();
        names.iter().for_each(|name| owed.add((*name).to_owned()));
        owed
    }

    /// The result of a turn that is about `names`, begun by `origin`.
    fn result(owed: &mut Owed, names: &[&str], origin: Option<&str>, reason: &str) -> Whose {
        let mut v = json!({"type": "result", "terminal_reason": reason});
        if !names.is_empty() {
            v["user_message_uuids"] = json!(names);
        }
        if let Some(kind) = origin {
            v["origin"] = json!({"kind": kind});
        }
        owed.note(&v);
        owed.result(&v)
    }

    #[test]
    fn a_turn_that_heard_of_its_work_answers_no_prompt() {
        let mut o = owed(&["a"]);
        o.note(&json!({"type": "command_lifecycle", "command_uuid": "a", "state": "queued"}));
        assert_eq!(result(&mut o, &[], Some("task-notification"), "completed"), Whose::Another);
        assert_eq!(result(&mut o, &["x"], None, "completed"), Whose::Another);
        assert!(!o.is_empty());
        assert_eq!(result(&mut o, &["a"], None, "completed"), Whose::Ours);
        assert!(o.is_empty());
        // With nothing of ours open, the end of its turn is the end.
        assert_eq!(result(&mut o, &[], Some("task-notification"), "completed"), Whose::Ours);
    }

    #[test]
    fn one_that_names_nothing_answers_in_the_order_it_was_asked() {
        let mut o = owed(&["a", "b"]);
        // It cannot be told apart here: its only result may well be the one to our prompt.
        assert_eq!(result(&mut o, &[], Some("task-notification"), "completed"), Whose::Ours);
        assert!(!o.is_empty());
        assert_eq!(result(&mut o, &[], None, "completed"), Whose::Ours);
        assert!(o.is_empty());
    }

    #[test]
    fn what_is_said_meanwhile_cuts_a_turn_short() {
        for names in [true, false] {
            let mut o = owed(&["a", "b"]);
            assert_eq!(result(&mut o, if names { &["a"] } else { &[] }, None, "aborted_streaming"), Whose::CutShort);
            assert!(!o.is_empty());
            assert_eq!(result(&mut o, if names { &["b"] } else { &[] }, None, "completed"), Whose::Ours);
            assert!(o.is_empty());
        }
        // Without anything else to go on with it was stopped.
        assert_eq!(result(&mut owed(&["a"]), &["a"], None, "aborted_tools"), Whose::Ours);
        // One that heard of its work is cut short too.
        let mut o = owed(&["b"]);
        o.names = true;
        assert_eq!(result(&mut o, &[], Some("task-notification"), "aborted_streaming"), Whose::Another);
        assert!(!o.is_empty());
    }

    #[test]
    fn several_messages_can_have_one_answer() {
        let mut o = owed(&["a", "b", "c"]);
        // Said close together they run as one turn. Whether it names all of them does not matter.
        assert_eq!(result(&mut o, &["b"], None, "completed"), Whose::Ours);
        assert_eq!(o.open, ["c"]);
        // It named the message with the first words of its reply only.
        o.note(&json!({"type": "system", "subtype": "init"}));
        o.note(&json!({"type": "assistant", "user_message_uuid": "c"}));
        assert_eq!(result(&mut o, &[], None, "completed"), Whose::Ours);
        assert!(o.is_empty());
        // One that it never comes to.
        let mut o = owed(&["a"]);
        o.note(&json!({"type": "command_lifecycle", "command_uuid": "a", "state": "started"}));
        assert!(!o.is_empty());
        o.note(&json!({"type": "command_lifecycle", "command_uuid": "a", "state": "cancelled"}));
        assert!(o.is_empty());
    }
}
