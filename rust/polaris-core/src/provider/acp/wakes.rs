//! What Grok Build says of its session in words of its own (`x.ai/…`; the Electron app's
//! `XAiAcpExtension`): the sub-agents it started, and the prompt it is at. The call that starts a
//! sub-agent returns at once, so the turn's prompt may be over long before the sub-agent is; and
//! when that one reports, Grok goes on by itself in the session, under a prompt of its own. The
//! turn stays for both ([`Wakes`]).

use super::conn::FOLLOW_SETTLE;
use super::words;
use crate::model::SubStatus;
use serde_json::Value;
use std::collections::HashSet;
use std::time::Duration;

/// One thing Grok says of a session.
#[derive(Debug, PartialEq)]
pub(super) enum News<'a> {
    /// A sub-agent has begun, in the session `child`.
    Began { child: &'a str, title: Option<&'a str>, kind: Option<&'a str> },
    /// How many tokens it has used so far.
    Used { child: &'a str, tokens: Option<u64> },
    /// It is over. `wakes`: Grok will go on with what it `found`.
    Over { child: &'a str, status: SubStatus, found: Option<&'a str>, error: Option<&'a str>, tokens: Option<u64>, wakes: bool },
    /// The prompt Grok is at now, by its name, if any.
    At(Option<&'a str>),
    /// The prompt of this name is over, and what is said of that.
    Done(&'a str, &'a Value),
}

/// The session a message is about, and what it says of it. Grok writes the names of its messages
/// with a `_` before them or without.
pub(super) fn news(msg: &Value) -> Option<(&str, News<'_>)> {
    let (method, params) = (msg["method"].as_str()?, &msg["params"]);
    let news = match method.strip_prefix('_').unwrap_or(method) {
        "x.ai/queue/changed" => News::At(words(&params["runningPromptId"])),
        "x.ai/session_notification" | "x.ai/session/update" => {
            let update = &params["update"];
            let child = || words(&update["child_session_id"]).or(words(&update["subagent_id"]));
            let tokens = update["tokens_used"].as_u64();
            match update["sessionUpdate"].as_str()? {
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
                "turn_completed" => News::Done(words(&update["prompt_id"]).or(words(&update["promptId"]))?, update),
                _ => return None,
            }
        }
        _ => return None,
    };
    Some((params["sessionId"].as_str()?, news))
}

/// How long Grok may take to go on with what a sub-agent reported, where it said it would.
/// (Tests do not wait that long.)
const DUE_LIMIT: Duration = Duration::from_millis(if cfg!(test) { 1500 } else { 10_000 });

/// What may still come in Grok's session once the turn's prompt is answered.
#[derive(Debug, Default)]
pub(super) struct Wakes {
    /// The turn's own prompt, by the name it was given, and whether Grok has called it that.
    ours: String,
    named: bool,
    /// The sub-agents at work, by their sessions.
    open: HashSet<String>,
    /// The prompts of its own that Grok has promised: one for each sub-agent that wakes it.
    due: HashSet<String>,
    /// The prompt of its own that it is at.
    at: Option<String>,
    /// Prompts that are over: a late word of one does not begin it anew.
    over: HashSet<String>,
}

impl Wakes {
    pub fn new(ours: &str) -> Wakes {
        Wakes { ours: ours.to_owned(), ..Wakes::default() }
    }

    pub fn began(&mut self, child: &str) {
        self.open.insert(child.to_owned());
    }

    pub fn ended(&mut self, child: &str, wakes: bool) {
        self.open.remove(child);
        let prompt = format!("subagent-completed-{child}");
        if wakes && self.at.as_ref() != Some(&prompt) {
            self.due.insert(prompt);
        }
    }

    /// Grok says which prompt it is at.
    pub fn is_at(&mut self, prompt: Option<&str>) {
        self.named |= prompt == Some(self.ours.as_str());
        self.at = prompt.filter(|prompt| *prompt != self.ours).map(str::to_owned);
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
        if prompt == self.ours {
            self.named = true;
            return false;
        }
        self.at.take_if(|at| at == prompt);
        self.due.remove(prompt);
        self.over.insert(prompt.to_owned())
    }

    /// The turn's prompt is answered. Where Grok did not call it by its name, what it was at
    /// until now was that one.
    pub fn answered(&mut self) {
        if !self.named {
            self.over.extend(self.at.take());
        }
    }

    /// Whether there is anything to stay for.
    pub fn any(&self) -> bool {
        self.at.is_some() || !self.open.is_empty() || !self.due.is_empty()
    }

    /// Whether to stay on, when nothing has come for `quiet`.
    pub fn go_on(&self, quiet: Duration) -> bool {
        self.at.is_some() || !self.open.is_empty() || quiet < if self.due.is_empty() { FOLLOW_SETTLE } else { DUE_LIMIT }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(3600);

    #[test]
    fn a_turn_stays_for_sub_agents_and_for_what_grok_does_with_their_reports() {
        let mut w = Wakes::new("ours");
        w.is_at(Some("ours"));
        w.done("ours");
        w.answered();
        assert!(!w.any(), "an ordinary turn is over with its answer");

        w.began("a");
        w.began("b");
        assert!(w.any() && w.go_on(LONG), "they may take as long as they need");
        w.ended("a", true);
        w.is_at(Some("subagent-completed-a"));
        w.ended("b", true);
        assert!(w.go_on(LONG), "a model may think for long");
        assert!(w.done("subagent-completed-a"));
        // The other's report is still to come: it is waited for, but not for ever.
        assert!(w.go_on(FOLLOW_SETTLE) && !w.go_on(DUE_LIMIT));
        w.heard_of("subagent-completed-b");
        assert!(w.go_on(LONG));
        w.done("subagent-completed-b");
        assert!(!w.any() && w.go_on(Duration::ZERO) && !w.go_on(FOLLOW_SETTLE), "a last look at the line");
        // Late words of a prompt that is over are no new one, but Grok may say that it is at it again.
        w.heard_of("subagent-completed-b");
        assert!(!w.any());
        w.is_at(Some("subagent-completed-b"));
        assert!(w.any());
        w.is_at(None);
        assert!(!w.any());
    }

    #[test]
    fn one_that_wakes_nobody_is_not_waited_for() {
        let mut w = Wakes::new("ours");
        w.began("a");
        w.ended("a", false);
        assert!(!w.any());
        // Its report was taken up before it was said to be over.
        w.began("b");
        w.is_at(Some("subagent-completed-b"));
        w.ended("b", true);
        w.done("subagent-completed-b");
        assert!(!w.any());
    }

    #[test]
    fn a_grok_that_names_the_turns_prompt_itself_does_not_hold_the_turn() {
        let mut w = Wakes::new("ours");
        w.heard_of("its-own-name");
        w.answered();
        assert!(!w.any());
        w.heard_of("its-own-name");
        assert!(!w.any(), "nor do its late words");
        // One that knows our name may have gone on before the answer came.
        let mut w = Wakes::new("ours");
        w.is_at(Some("ours"));
        w.began("a");
        w.ended("a", true);
        w.done("ours");
        w.is_at(Some("subagent-completed-a"));
        w.answered();
        assert!(w.any());
    }
}
