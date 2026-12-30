//! What Grok Build says of its session in words of its own (`x.ai/…`; the Electron app's
//! `XAiAcpExtension`): the sub-agents it started, what it has going in the background
//! (`tasks.rs`), and the prompt it is at. Work that it started may be over long after the turn's
//! prompt is. Grok goes on by itself in the session then, under a prompt of its own ([`Wakes`]).

use super::words;
use crate::model::SubStatus;
use serde_json::Value;
use std::collections::HashSet;

/// One thing Grok says of a session.
#[derive(Debug, PartialEq)]
pub(super) enum News<'a> {
    /// A sub-agent has begun, in the session `child`.
    Began { child: &'a str, title: Option<&'a str>, kind: Option<&'a str> },
    /// How many tokens it has used so far.
    Used { child: &'a str, tokens: Option<u64> },
    /// It is over. `wakes`: Grok will go on with what it `found`.
    Over { child: &'a str, status: SubStatus, found: Option<&'a str>, error: Option<&'a str>, tokens: Option<u64>, wakes: bool },
    /// Something of a command or a monitor in the background ([`super::tasks::Tasks::note`]).
    Task(&'a Value),
    /// The prompt Grok is at now, by its name, if any.
    At(Option<&'a str>),
    /// The prompt of this name is over, and what is said of that.
    Done(&'a str, &'a Value),
}

/// The session a message is about, and what it says of it. Grok writes the names of its messages
/// with a `_` before them or without.
pub(super) fn news(msg: &Value) -> Option<(&str, News<'_>)> {
    let (method, params) = (msg["method"].as_str()?, &msg["params"]);
    let session = params["sessionId"].as_str()?;
    let method = method.strip_prefix('_').unwrap_or(method).strip_prefix("x.ai/")?;
    if method == "queue/changed" {
        return Some((session, News::At(words(&params["runningPromptId"]))));
    }
    // Most come under one name, those of a command under one of their own.
    let update = &params["update"];
    let child = || words(&update["child_session_id"]).or(words(&update["subagent_id"]));
    let tokens = update["tokens_used"].as_u64();
    let news = match update["sessionUpdate"].as_str()? {
        "subagent_spawned" => News::Began { child: child()?, title: words(&update["description"]), kind: words(&update["subagent_type"]) },
        "subagent_progress" => News::Used { child: child()?, tokens },
        "subagent_finished" => News::Over {
            child: child()?,
            status: match update["status"].as_str() {
                Some("failed") => SubStatus::Failed,
                Some("cancelled") => SubStatus::Stopped,
                _ => SubStatus::Completed,
            },
            found: words(&update["output"]),
            error: words(&update["error"]),
            tokens,
            wakes: update["will_wake"] == true,
        },
        "task_backgrounded" | "background_tasks" | "monitor_event" | "task_completed" => News::Task(update),
        "turn_completed" => News::Done(words(&update["prompt_id"]).or(words(&update["promptId"]))?, update),
        _ => return None,
    };
    Some((session, news))
}

/// The prompts that Polaris gives have names that begin like this.
pub(super) const OURS: &str = "polaris-";

/// Those of Grok's own: a command or a monitor is over, a sub-agent is, a monitor has news. The
/// name of the first two goes on with that of the work.
pub(super) const TASK_OVER: &str = "task-completed-";
pub(super) const HELPER_OVER: &str = "subagent-completed-";
pub(super) const TOLD: &str = "notifications-";

/// The turn that an agent began by itself without a word of that, by its records (OpenCode).
pub(super) const UNSAID: &str = "unsaid";

/// Which prompt Grok is at, beside those that it is given.
#[derive(Debug, Default)]
pub(super) struct Wakes {
    /// It has called a prompt by the name that Polaris gave it.
    named: bool,
    at: Option<String>,
    /// The prompts of its own that it has promised: one for each piece of work that wakes it.
    due: HashSet<String>,
    /// Prompts that are over: a late word of one does not begin it anew.
    over: HashSet<String>,
}

impl Wakes {
    /// It will go on under this prompt.
    pub fn promised(&mut self, prompt: String) {
        if self.at.as_ref() != Some(&prompt) && !self.over.contains(&prompt) {
            self.due.insert(prompt);
        }
    }

    /// A sub-agent has more to do, and will report again under the same name.
    pub fn afresh(&mut self, prompt: &str) {
        self.over.remove(prompt);
    }

    /// Grok says which prompt it is at.
    pub fn is_at(&mut self, prompt: Option<&str>) {
        self.named |= prompt.is_some_and(|prompt| prompt.starts_with(OURS));
        self.at = prompt.filter(|prompt| !prompt.starts_with(OURS)).map(str::to_owned);
        if let Some(prompt) = &self.at {
            self.over.remove(prompt);
            self.due.remove(prompt);
        }
    }

    /// Something of the session came under the name of `prompt`.
    pub fn heard_of(&mut self, prompt: &str) {
        if !self.over.contains(prompt) {
            self.is_at(Some(prompt));
        }
    }

    /// `prompt` is over. `true`: it was one of Grok's own.
    pub fn done(&mut self, prompt: &str) -> bool {
        self.at.take_if(|at| at == prompt);
        self.due.remove(prompt);
        self.over.insert(prompt.to_owned()) && !prompt.starts_with(OURS) && self.tells(prompt)
    }

    /// The prompt of its own that it is at.
    pub fn at(&self) -> Option<&str> {
        self.at.as_deref().filter(|at| self.tells(at))
    }

    /// Whether it has promised to go on by itself.
    pub fn due(&self) -> bool {
        !self.due.is_empty()
    }

    /// It has not kept its promise, and is not waited for any longer.
    pub fn gives_up(&mut self) {
        self.due.clear();
    }

    /// The prompt of that name is one of its own. Where Grok never says the names that it is
    /// given, any other may stand for the turn's.
    fn tells(&self, prompt: &str) -> bool {
        self.named || prompt == UNSAID || [TASK_OVER, HELPER_OVER, TOLD].iter().any(|own| prompt.starts_with(own))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_grok_goes_on_with_is_told_from_what_it_was_given() {
        let mut w = Wakes::default();
        w.is_at(Some("polaris-1"));
        assert!(w.at().is_none() && !w.done("polaris-1"));
        // Two sub-agents report, one after the other.
        w.promised("subagent-completed-a".into());
        w.is_at(Some("subagent-completed-a"));
        w.promised("subagent-completed-b".into());
        assert_eq!((w.at(), w.due()), (Some("subagent-completed-a"), true));
        assert!(w.done("subagent-completed-a"));
        assert_eq!((w.at(), w.due()), (None, true));
        w.heard_of("subagent-completed-b");
        assert_eq!((w.at(), w.due()), (Some("subagent-completed-b"), false));
        w.done("subagent-completed-b");
        // Late words of a prompt that is over are no new one, but Grok may say that it is at it again.
        w.heard_of("subagent-completed-b");
        w.heard_of("polaris-1");
        assert!(w.at().is_none());
        w.is_at(Some("subagent-completed-b"));
        assert!(w.at().is_some());
        w.is_at(None);
        assert!(w.at().is_none());
        // One that was taken up before it was promised, and one that is not kept.
        w.promised("subagent-completed-b".into());
        assert!(w.due(), "it was at it again");
        w.done("subagent-completed-b");
        w.promised("subagent-completed-b".into());
        assert!(!w.due());
        w.afresh("subagent-completed-b");
        w.promised("subagent-completed-b".into());
        assert!(w.due());
        w.gives_up();
        assert!(!w.due());
    }

    #[test]
    fn a_grok_that_names_the_turns_prompt_itself_is_at_none_of_its_own() {
        let mut w = Wakes::default();
        w.heard_of("its-own-name");
        assert!(w.at().is_none() && !w.done("its-own-name"));
        w.heard_of("task-completed-7");
        assert!(w.at() == Some("task-completed-7") && w.done("task-completed-7"));
        // One that knows our names means another prompt with another name.
        w.is_at(Some("polaris-2"));
        w.is_at(Some("some-loop"));
        assert!(w.at() == Some("some-loop") && w.done("some-loop"));
    }

    #[test]
    fn its_messages_go_by_two_names() {
        let task = json!({"sessionUpdate": "task_completed", "will_wake": true});
        for method in ["_x.ai/task_completed", "x.ai/session_notification"] {
            assert_eq!(news(&json!({"method": method, "params": {"sessionId": "s", "update": task}})), Some(("s", News::Task(&task))));
        }
        assert_eq!(news(&json!({"method": "_x.ai/queue/changed", "params": {"sessionId": "s"}})), Some(("s", News::At(None))));
        assert_eq!(news(&json!({"method": "session/update", "params": {"sessionId": "s", "update": task}})), None);
    }
}
