//! What Codex is told, be it a turn's prompt or what the user says while one runs (`steerTurn` in
//! the Electron app's `CodexAdapterV2`). The turn that runs takes it in with its next call of the
//! model and goes on (`turn/steer`). Without one, or where it came too late for that, it gets a
//! turn of its own: nothing that was said is lost.

use crate::attachment::Attachment;
use crate::provider::Prompt;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The requests made here have a name after this one.
const BEFORE: u64 = 9;

/// Where a turn is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage<'a> {
    /// It was asked for, and has not begun.
    Ahead,
    /// It runs, under this name.
    On(&'a str),
    /// None does.
    Over,
}

/// What was said and may not have reached Codex yet. Each has the name of the request it goes
/// with, which is given in the order in which it was said.
#[derive(Default)]
pub(super) struct Aside {
    waiting: BTreeMap<u64, Prompt>,
    /// On its way to the turn that runs.
    sent: BTreeMap<u64, Prompt>,
    /// The turn that runs takes nothing in. `Some`: it was asked to stop for what waits.
    deaf: Option<Option<u64>>,
    /// The request for the last turn.
    start: Option<u64>,
    made: u64,
}

impl Aside {
    pub(super) fn say(&mut self, said: Prompt) {
        let name = self.name();
        self.waiting.insert(name, said);
    }

    /// Codex knows all that was said.
    pub(super) fn is_empty(&self) -> bool {
        self.waiting.is_empty() && !self.unsure()
    }

    /// Codex has not said yet whether the turn takes in what was said.
    pub(super) fn unsure(&self) -> bool {
        !self.sent.is_empty()
    }

    /// Nor will it: that is said again.
    pub(super) fn unheard(&mut self) {
        self.waiting.append(&mut self.sent);
    }

    /// What Codex does not know of is not said to it any more.
    pub(super) fn forget(&mut self) {
        self.waiting.clear();
        self.sent.clear();
    }

    /// What is said from here on is not for the turn that runs, which is stopped for it.
    pub(super) fn apart(&mut self) {
        self.deaf = self.deaf.or(Some(None));
    }

    /// A name for a request whose answer says nothing.
    pub(super) fn name(&mut self) -> u64 {
        self.made += 1;
        BEFORE + self.made
    }

    /// The name of the request for the next turn.
    pub(super) fn begins(&mut self) -> u64 {
        let name = self.name();
        (self.deaf, self.start) = (None, Some(name));
        name
    }

    /// `name` is that of the request for the last turn.
    pub(super) fn began(&self, name: u64) -> bool {
        self.start == Some(name)
    }

    /// What to ask of Codex now, as far as `stage` lets it hear anything. `start`: what a turn is
    /// asked for with, but for its words.
    pub(super) fn requests(&mut self, thread: &str, stage: Stage<'_>, start: &Value) -> Vec<Value> {
        if self.waiting.is_empty() {
            return vec![];
        }
        match (stage, self.deaf) {
            (Stage::Ahead, _) | (Stage::On(_), Some(Some(_))) => vec![],
            (Stage::On(turn), None) => {
                let asked = |(name, said): (&u64, &Prompt)| {
                    json!({"id": name, "method": "turn/steer", "params": {"threadId": thread, "expectedTurnId": turn, "input": input(&said.text, &said.attachments)}})
                };
                let all = self.waiting.iter().map(asked).collect();
                self.sent.append(&mut self.waiting);
                all
            }
            (Stage::On(turn), Some(None)) => {
                let name = self.name();
                self.deaf = Some(Some(name));
                vec![json!({"id": name, "method": "turn/interrupt", "params": {"threadId": thread, "turnId": turn}})]
            }
            // The turn may have taken in what is on its way: that is told first.
            (Stage::Over, _) if self.unsure() => vec![],
            (Stage::Over, _) => {
                let name = self.begins();
                let mut next = start.clone();
                next["input"] = std::mem::take(&mut self.waiting).into_values().flat_map(|said| input(&said.text, &said.attachments)).collect();
                vec![json!({"id": name, "method": "turn/start", "params": next})]
            }
        }
    }

    /// Codex answered the request `name`. False: it is not one that may be `refused` here.
    pub(super) fn answered(&mut self, name: u64, refused: bool) -> bool {
        if name <= BEFORE || self.began(name) {
            return false;
        }
        if let Some(said) = self.sent.remove(&name).filter(|_| refused) {
            self.waiting.insert(name, said);
            self.deaf = self.deaf.or(Some(None));
        }
        true
    }
}

/// A prompt as Codex takes it. Each attachment is named by its path; images also go inline, as
/// far as they can be read.
pub(super) fn input(prompt: &str, attachments: &[Attachment]) -> Vec<Value> {
    let words = crate::attachment::prompt_with_paths(prompt, attachments);
    let images = attachments.iter().filter(|a| a.inline_image()).filter_map(|a| a.data_url().ok());
    std::iter::once(json!({"type": "text", "text": words, "text_elements": []})).chain(images.map(|url| json!({"type": "image", "url": url}))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(words: &str) -> Prompt {
        Prompt { text: words.into(), ..Default::default() }
    }

    fn words(request: &Value) -> Vec<&str> {
        request["params"]["input"].as_array().into_iter().flatten().filter_map(|part| part["text"].as_str()).collect()
    }

    /// `message_steering` among the Electron app's recordings of Codex.
    #[test]
    fn the_turn_that_runs_takes_it_in() {
        let mut aside = Aside::default();
        let start = json!({"threadId": "t", "effort": "high", "input": [{"type": "text", "text": "Fix it"}]});
        assert!(aside.requests("t", Stage::On("u"), &start).is_empty() && aside.requests("t", Stage::Over, &start).is_empty(), "nothing was said");
        // Before the turn has begun there is nobody to hear it.
        aside.say(said("in main.rs"));
        assert!(aside.requests("t", Stage::Ahead, &start).is_empty() && !aside.unsure());
        aside.say(said("quickly"));
        let asked = aside.requests("t", Stage::On("u"), &start);
        assert_eq!(asked[0], json!({"id": 10, "method": "turn/steer", "params": {"threadId": "t", "expectedTurnId": "u", "input": [{"type": "text", "text": "in main.rs", "text_elements": []}]}}));
        assert_eq!((asked.len(), words(&asked[1]), asked[1]["id"].as_u64()), (2, vec!["quickly"], Some(11)));
        assert!(aside.unsure() && aside.requests("t", Stage::On("u"), &start).is_empty(), "each goes once");
        assert!(aside.answered(10, false) && aside.unsure() && aside.answered(11, false) && !aside.unsure());
        assert!(aside.is_empty());
        // The requests from before the first turn are not made here: a refusal of theirs ends it all.
        assert!(!aside.answered(3, true));
    }

    #[test]
    fn what_comes_too_late_gets_a_turn_of_its_own() {
        let mut aside = Aside::default();
        let start = json!({"threadId": "t", "effort": "high", "input": [{"type": "text", "text": "Fix it"}]});
        aside.say(said("in main.rs"));
        aside.requests("t", Stage::On("u"), &start);
        aside.say(said("quickly"));
        // The turn ended meanwhile. It may have heard the first words before.
        assert!(aside.requests("t", Stage::Over, &start).is_empty());
        assert!(aside.answered(10, true));
        let asked = aside.requests("t", Stage::Over, &start);
        assert_eq!((asked.len(), asked[0]["method"].as_str(), asked[0]["params"]["effort"].as_str()), (1, Some("turn/start"), Some("high")));
        assert_eq!(words(&asked[0]), ["in main.rs", "quickly"], "in the order in which it was said");
        let name = asked[0]["id"].as_u64().unwrap();
        assert!(!aside.answered(name, true) && aside.began(name), "a turn that does not begin is a failure");
        assert!(aside.is_empty(), "it is with Codex now");
        // That turn hears like any other.
        aside.say(said("and test it"));
        assert_eq!(aside.requests("t", Stage::On("v"), &start)[0]["method"], "turn/steer");
        // Without an answer nobody knows: it is said again.
        aside.unheard();
        assert_eq!(words(&aside.requests("t", Stage::Over, &start)[0]), ["and test it"]);
        // Nothing of it is, after a turn that failed.
        aside.say(said("once more"));
        aside.forget();
        assert!(aside.is_empty() && aside.requests("t", Stage::Over, &start).is_empty());
    }

    #[test]
    fn a_turn_that_takes_nothing_in_is_stopped_for_it() {
        let mut aside = Aside::default();
        let start = json!({"threadId": "t"});
        aside.say(said("stop that"));
        aside.requests("t", Stage::On("u"), &start);
        assert!(aside.answered(10, true));
        let asked = aside.requests("t", Stage::On("u"), &start);
        assert_eq!(asked, [json!({"id": 11, "method": "turn/interrupt", "params": {"threadId": "t", "turnId": "u"}})]);
        assert!(aside.requests("t", Stage::On("u"), &start).is_empty(), "asked once");
        assert!(aside.answered(11, true), "it may be over by then");
        aside.say(said("do this"));
        let asked = aside.requests("t", Stage::Over, &start);
        assert_eq!((asked[0]["method"].as_str(), words(&asked[0])), (Some("turn/start"), vec!["stop that", "do this"]));
    }

    #[test]
    fn a_turn_is_stopped_for_what_is_not_meant_for_it() {
        let mut aside = Aside::default();
        aside.apart();
        aside.say(said("with another model"));
        assert_eq!(aside.requests("t", Stage::On("u"), &json!({}))[0]["method"], "turn/interrupt");
        assert_eq!(words(&aside.requests("t", Stage::Over, &json!({}))[0]), ["with another model"]);
        // The next one hears again.
        aside.say(said("and test it"));
        assert_eq!(aside.requests("t", Stage::On("v"), &json!({}))[0]["method"], "turn/steer");
    }

    #[test]
    fn an_image_goes_inline_and_by_its_path() {
        let path = std::env::temp_dir().join(format!("polaris-steer-{}.png", std::process::id()));
        std::fs::write(&path, b"pier").unwrap();
        let image = Attachment { path: path.clone(), name: "pier.png".into(), mime: "image/png".into(), bytes: 4 };
        let parts = input("Look", std::slice::from_ref(&image));
        assert!(parts[0]["text"].as_str().is_some_and(|text| text.starts_with("Look") && text.contains("pier.png")));
        assert_eq!(parts[1..], [json!({"type": "image", "url": "data:image/png;base64,cGllcg=="})]);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(input("Look", &[image]).len(), 1, "one that is gone is named all the same");
    }
}
