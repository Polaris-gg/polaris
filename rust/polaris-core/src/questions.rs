//! The user's answers to an agent's questions while they are being given: which options are
//! picked, what was typed instead, and which question is on show. After the Electron app's
//! `pendingUserInput.ts`. The answers given stay with the thread ([`note`]).

use crate::model::{Answered, Message, Thread};
use crate::provider::{Ask, AskKind, Question};
use serde::{Deserialize, Serialize};

/// Answers in the making to the questions of one request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    /// The question on show.
    pub index: usize,
    /// The options picked, by question, in the order they were picked.
    picked: Vec<Vec<String>>,
    /// An answer in the user's own words, by question. It outranks the options.
    custom: Vec<String>,
}

impl Draft {
    pub fn new(questions: &[Question]) -> Draft {
        Draft { index: 0, picked: vec![vec![]; questions.len()], custom: vec![String::new(); questions.len()] }
    }

    /// The options picked for a question.
    pub fn picked(&self, i: usize) -> &[String] {
        self.picked.get(i).map_or(&[], Vec::as_slice)
    }

    /// What the user typed as the answer to a question.
    pub fn custom(&self, i: usize) -> &str {
        self.custom.get(i).map_or("", String::as_str)
    }

    /// Picks an option; where several may be picked, a picked one is taken back. An answer in
    /// the user's own words gives way to it, and is handed back for the caller to keep elsewhere.
    pub fn toggle(&mut self, questions: &[Question], i: usize, label: &str) -> String {
        let (Some(q), Some(picked), Some(custom)) = (questions.get(i), self.picked.get_mut(i), self.custom.get_mut(i)) else { return String::new() };
        if !q.multi {
            *picked = vec![label.to_owned()];
        } else if let Some(at) = picked.iter().position(|p| p == label) {
            picked.remove(at);
        } else {
            picked.push(label.to_owned());
        }
        std::mem::take(custom).trim().to_owned()
    }

    /// Sets the answer in the user's own words. Words put the picked options aside.
    pub fn set_custom(&mut self, i: usize, text: &str) {
        let (Some(picked), Some(custom)) = (self.picked.get_mut(i), self.custom.get_mut(i)) else { return };
        if !text.trim().is_empty() {
            picked.clear();
        }
        *custom = text.to_owned();
    }

    /// The answer to a question as it stands: the user's own words, or what was picked (several
    /// joined by ", ", as the Electron app hands them to Claude). `None`: not answered yet.
    pub fn answer(&self, questions: &[Question], i: usize) -> Option<String> {
        let q = questions.get(i)?;
        let custom = self.custom(i).trim();
        if !custom.is_empty() {
            return Some(custom.to_owned());
        }
        // Only what the question offers counts.
        let picked: Vec<&str> = self.picked(i).iter().map(String::as_str).filter(|p| q.options.iter().any(|o| o.label == *p)).collect();
        match (q.multi, picked.as_slice()) {
            (_, []) => None,
            (true, all) => Some(all.join(", ")),
            (false, [first, ..]) => Some((*first).to_owned()),
        }
    }

    /// The question on show, kept within the questions there are.
    pub fn at(&self, questions: &[Question]) -> usize {
        self.index.min(questions.len().saturating_sub(1))
    }

    pub fn is_last(&self, questions: &[Question]) -> bool {
        self.at(questions) + 1 >= questions.len()
    }

    /// The question on show is answered: the next one may come.
    pub fn can_advance(&self, questions: &[Question]) -> bool {
        self.answer(questions, self.at(questions)).is_some()
    }

    /// Every question's text with the answer to it, once all are answered.
    pub fn answers(&self, questions: &[Question]) -> Option<Vec<(String, String)>> {
        questions.iter().enumerate().map(|(i, q)| Some((q.question.clone(), self.answer(questions, i)?))).collect()
    }
}

/// What the composer's button says while questions wait (`formatPendingPrimaryActionLabel`).
/// `compact`: the composer is narrow, and a word must do.
pub fn action_label(index: usize, last: bool, sending: bool, compact: bool) -> &'static str {
    match (sending, compact, last) {
        (true, ..) => "Submitting...",
        (false, true, false) => "Next",
        (false, true, true) => "Submit",
        (false, false, false) => "Next question",
        (false, false, true) if index > 0 => "Submit answers",
        (false, false, true) => "Submit answer",
    }
}

/// Under this width of the composer its buttons for an agent's questions are the short ones
/// (`COMPOSER_FOOTER_WIDE_ACTIONS_COMPACT_BREAKPOINT_PX`).
pub const COMPACT_UNDER: f32 = 780.0;

/// The option a key picks: the digits 1 to 9 pick the first nine options, by their place.
pub fn digit(typed: &str, options: usize) -> Option<usize> {
    let mut chars = typed.chars();
    let digit = chars.next().filter(|_| chars.next().is_none())?.to_digit(10)? as usize;
    (1..=options.min(9)).contains(&digit).then(|| digit - 1)
}

/// A draft the user had in the composer, with an answer that gave way to an option after it
/// (`carryDisplacedCustomAnswerIntoPrompt`): typed words are never lost to a click.
pub fn carry(draft: &str, displaced: &str) -> String {
    let displaced = displaced.trim();
    match (draft.trim().is_empty(), displaced.is_empty()) {
        (_, true) => draft.to_owned(),
        (true, false) => displaced.to_owned(),
        (false, false) => format!("{}\n\n{displaced}", draft.trim_end()),
    }
}

/// The tool that puts questions to the user, by the name Claude Code gives it: the steps made
/// here have it too.
pub const TOOL: &str = "AskUserQuestion";

/// The questions of an agent that goes on without the answer ([`Ask::later`]): they wait in the
/// thread when its turn is over, and while Polaris is closed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Open {
    /// The step that asked.
    pub id: String,
    #[serde(default)]
    pub questions: Vec<Question>,
}

impl Open {
    pub fn ask(&self) -> Ask {
        Ask { id: self.id.clone(), kind: AskKind::Questions, tool: TOOL.to_owned(), questions: self.questions.clone(), later: true, ..Default::default() }
    }
}

/// What is said to an agent that does not wait for the answers: each under its question
/// (`dispatchRuntimeRequestRespond` in the Electron app).
pub fn message(pairs: &[(String, String)]) -> String {
    pairs.iter().map(|(question, answer)| format!("{question}\n{}", answer.trim())).collect::<Vec<_>>().join("\n\n")
}

/// Keeps what the user answered to `ask` with the step that asked: the one under the request's
/// own id, or one that put questions and has neither a result nor an answer yet (Claude Code
/// names a call and the request for its answer differently), the one with this question before
/// any other. An agent that tells of no step for its questions gets one here. True: a step was
/// added.
pub fn note(thread: &mut Thread, ask: &Ask, pairs: Vec<(String, String)>) -> bool {
    // One that did not wait may have asked turns ago.
    let from = if ask.later { 0 } else { thread.messages.iter().rposition(Message::starts_turn).map_or(0, |at| at + 1) };
    let steps = || thread.messages[from..].iter().rev();
    let named = steps().find_map(|m| if let Message::Tool { id, .. } = m { (*id == ask.id).then_some(id) } else { None });
    let open = |m| match m {
        &Message::Tool { ref id, ref name, ref summary, output: None, .. } => (name == TOOL && !thread.answered.iter().any(|a| a.id == *id)).then_some((id, summary)),
        _ => None,
    };
    // A long question is cut in its step.
    let first = ask.questions.first().map(|q| q.question.trim()).unwrap_or_default();
    let same = |summary: &str| !summary.trim().is_empty() && first.starts_with(summary.trim_end_matches('…').trim());
    let asking = || steps().filter_map(open).find(|(_, summary)| same(summary)).or_else(|| steps().find_map(open)).map(|(id, _)| id);
    if let Some(id) = named.or_else(asking).cloned() {
        thread.answered.retain(|a| a.id != id);
        thread.answered.push(Answered { id, pairs });
        return false;
    }
    // Some agents count their requests anew in every turn.
    let taken = |id: &str| thread.messages.iter().any(|m| matches!(m, Message::Tool { id: step, .. } if step == id));
    let id = if taken(&ask.id) { format!("{}-{}", ask.id, thread.messages.len()) } else { ask.id.clone() };
    let output = message(&pairs);
    let summary = pairs.first().map(|(question, _)| question.clone()).unwrap_or_default();
    thread.messages.push(Message::Tool { id: id.clone(), name: TOOL.to_owned(), summary, output: Some(output), is_error: false });
    thread.answered.push(Answered { id, pairs });
    true
}

/// A step under this id was made here for the questions of the turn that runs: the agent's own
/// news of it is no second step.
pub fn made(thread: &Thread, id: &str) -> bool {
    let turn = thread.messages.iter().rev().take_while(|m| !m.starts_turn());
    thread.answered.iter().any(|a| a.id == id) && turn.into_iter().any(|m| matches!(m, Message::Tool { id: step, .. } if step == id))
}

/// Those of `answered` whose step is among `messages`.
pub fn kept(messages: &[Message], answered: &[Answered]) -> Vec<Answered> {
    answered.iter().filter(|a| messages.iter().any(|m| matches!(m, Message::Tool { id, .. } if *id == a.id))).cloned().collect()
}

impl Answered {
    /// The questions on one line (`getQuestionTextPreview`).
    pub fn asked(&self) -> String {
        line(self.pairs.iter().map(|(question, _)| question))
    }

    /// The answers on one line (`getQuestionAnswerPreview`).
    pub fn given(&self) -> String {
        line(self.pairs.iter().map(|(_, answer)| answer))
    }
}

/// What is said, each on one line, joined by a dot.
fn line<'a>(said: impl Iterator<Item = &'a String>) -> String {
    said.map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::Choice;

    fn question(text: &str, options: &[&str], multi: bool) -> Question {
        Question { header: "Q".into(), question: text.into(), options: options.iter().map(|o| Choice { label: (*o).into(), description: String::new() }).collect(), multi, choices_only: false }
    }

    fn ask(id: &str, questions: &[&str]) -> Ask {
        Ask { id: id.into(), kind: crate::provider::AskKind::Questions, tool: "question".into(), questions: questions.iter().map(|q| question(q, &[], false)).collect(), ..Default::default() }
    }

    #[test]
    fn answers_stay_with_the_step_that_asked() {
        let mut t = Thread::new("t".into(), "p".into(), crate::model::ProviderKind::Claude, "T".into(), 1);
        let step = |id: &str, name: &str, done: bool| Message::Tool { id: id.into(), name: name.into(), summary: "Which one?".into(), output: done.then(|| "ok".to_owned()), is_error: false };
        let user = || Message::User { text: "go".into(), attachments: vec![], at: None, steer: false };
        let said = |a: &str| vec![("Which one?".to_owned(), a.to_owned())];
        // Claude Code: the request has a name of its own, the call waits for its result.
        *t.messages = vec![user(), step("old", TOOL, false), user(), step("toolu_1", TOOL, true), step("toolu_2", TOOL, false), step("read", "Read", true)];
        assert!(!note(&mut t, &ask("req_7", &["Which one?"]), said("the first")));
        assert_eq!(t.answered, [Answered { id: "toolu_2".into(), pairs: said("the first") }]);
        // Two calls at once: the one that asked this, and not the one that has its answer.
        t.messages.truncate(3);
        t.answered.clear();
        let other = Message::Tool { id: "toolu_4".into(), name: TOOL.into(), summary: "How many of them, and by wh…".into(), output: None, is_error: false };
        t.messages.extend([step("toolu_1", TOOL, true), other, step("toolu_2", TOOL, false), step("read", "Read", true)]);
        assert!(!note(&mut t, &ask("req_8", &["How many of them, and by when?"]), said("two")));
        assert!(!note(&mut t, &ask("req_7", &["Which one?"]), said("the first")));
        assert_eq!(t.answered.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["toolu_4", "toolu_2"]);
        t.answered.remove(0);
        t.messages.remove(4);
        // An agent whose request has the name of its step, whatever that step is called.
        t.messages.push(step("call_3", "question", false));
        assert!(!note(&mut t, &ask("call_3", &["Which one?"]), said("the second")));
        assert_eq!((t.answered.len(), t.answered[1].id.as_str(), t.messages.len()), (2, "call_3", 7));
        assert!(made(&t, "call_3") && !made(&t, "read"));
        // One that tells of no step gets one, which older versions of the app can show too.
        t.messages.push(user());
        assert!(!made(&t, "call_3"), "a turn before");
        assert!(note(&mut t, &ask("form#1", &["Which one?"]), vec![("Which one?".into(), "a".into()), ("And why?".into(), "because".into())]));
        let Some(Message::Tool { id, name, summary, output, is_error: false }) = t.messages.last() else { panic!("no step") };
        assert_eq!((id.as_str(), name.as_str(), summary.as_str(), output.as_deref()), ("form#1", TOOL, "Which one?", Some("Which one?\na\n\nAnd why?\nbecause")));
        assert!(made(&t, "form#1"));
        // The next turn counts its requests from one again.
        t.messages.push(user());
        assert!(note(&mut t, &ask("form#1", &["Which one?"]), said("b")));
        let ids: Vec<&str> = t.answered.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["toolu_2", "call_3", "form#1", "form#1-10"]);
        // A fork, or a thread that went back, keeps those of the steps it has.
        assert_eq!(kept(&t.messages[..7], &t.answered).len(), 2);
        // Older states have none, and one without any does not name them.
        let none = Thread::new("t".into(), "p".into(), crate::model::ProviderKind::Claude, "T".into(), 1);
        let json = serde_json::to_string(&none).unwrap();
        assert!(!json.contains("answered"));
        assert!(serde_json::from_str::<Thread>(&json).unwrap().answered.is_empty());
        assert_eq!(serde_json::from_str::<Thread>(&serde_json::to_string(&t).unwrap()).unwrap().answered, t.answered);
    }

    #[test]
    fn a_question_nobody_waits_on_is_answered_in_a_message() {
        let mut t = Thread::new("t".into(), "p".into(), crate::model::ProviderKind::Codex, "T".into(), 1);
        let user = || Message::User { text: "go".into(), attachments: vec![], at: None, steer: false };
        let step = Message::Tool { id: "m_1".into(), name: TOOL.into(), summary: "Which one?".into(), output: Some(String::new()), is_error: false };
        t.open_questions = vec![Open { id: "m_1".into(), questions: vec![question("Which one?", &["this", "that"], false)] }];
        // It is kept with the thread, and a thread without any does not name them.
        let json = serde_json::to_string(&t).unwrap();
        let again: Thread = serde_json::from_str(&json).unwrap();
        assert_eq!(again.open_questions, t.open_questions);
        let ask = again.open_questions[0].ask();
        assert_eq!((ask.id.as_str(), ask.kind, ask.later, ask.questions.len()), ("m_1", AskKind::Questions, true, 1));
        t.open_questions.clear();
        assert!(!serde_json::to_string(&t).unwrap().contains("open_questions"));
        // The answer stays with the step that asked, however many turns ago that was.
        *t.messages = vec![user(), step, user(), user()];
        let pairs = vec![("Which one?".to_owned(), " that\n".to_owned()), ("And why?".to_owned(), "because".to_owned())];
        assert_eq!(message(&pairs), "Which one?\nthat\n\nAnd why?\nbecause");
        assert!(!note(&mut t, &ask, pairs.clone()));
        assert_eq!((t.messages.len(), t.answered.clone()), (4, vec![Answered { id: "m_1".into(), pairs }]));
    }

    #[test]
    fn a_line_has_every_question_and_every_answer() {
        let pairs = [("Which\n  library? ", "date-fns"), ("Name?", ""), ("Outputs?", "CSV, JSON")].map(|(q, a)| (q.to_owned(), a.to_owned())).to_vec();
        let a = Answered { id: "x".into(), pairs };
        assert_eq!((a.asked().as_str(), a.given().as_str()), ("Which library? · Name? · Outputs?", "date-fns · CSV, JSON"));
    }

    #[test]
    fn one_option_is_the_answer_and_the_next_pick_replaces_it() {
        let qs = [question("Which library?", &["date-fns", "dayjs"], false)];
        let mut d = Draft::new(&qs);
        assert_eq!(d.answer(&qs, 0), None);
        assert!(!d.can_advance(&qs) && d.is_last(&qs));
        d.toggle(&qs, 0, "date-fns");
        d.toggle(&qs, 0, "dayjs");
        assert_eq!(d.picked(0), ["dayjs"]);
        assert_eq!(d.answers(&qs), Some(vec![("Which library?".into(), "dayjs".into())]));
        // What the question does not offer is no answer.
        d.toggle(&qs, 0, "moment");
        assert_eq!(d.answer(&qs, 0), None);
    }

    #[test]
    fn several_options_are_joined_in_the_order_they_were_picked() {
        let qs = [question("Which features?", &["Sync", "Export", "Share"], true)];
        let mut d = Draft::new(&qs);
        d.toggle(&qs, 0, "Share");
        d.toggle(&qs, 0, "Sync");
        assert_eq!(d.answer(&qs, 0).as_deref(), Some("Share, Sync"));
        // A second click takes an option back.
        d.toggle(&qs, 0, "Share");
        assert_eq!(d.answer(&qs, 0).as_deref(), Some("Sync"));
        d.toggle(&qs, 0, "Sync");
        assert_eq!(d.answer(&qs, 0), None);
    }

    #[test]
    fn the_users_own_words_outrank_the_options_and_give_way_to_a_click() {
        let qs = [question("Which library?", &["date-fns", "dayjs"], false)];
        let mut d = Draft::new(&qs);
        d.toggle(&qs, 0, "dayjs");
        d.set_custom(0, "  Temporal, no library  ");
        assert_eq!(d.picked(0), [] as [String; 0]);
        assert_eq!(d.answer(&qs, 0).as_deref(), Some("Temporal, no library"));
        // Blank words are no answer, and leave what is picked alone.
        d.set_custom(0, "   ");
        assert_eq!(d.answer(&qs, 0), None);
        d.toggle(&qs, 0, "dayjs");
        d.set_custom(0, "");
        assert_eq!(d.answer(&qs, 0).as_deref(), Some("dayjs"));
        // A click on an option takes the place of typed words, which are handed back.
        d.set_custom(0, "my own");
        assert_eq!(d.toggle(&qs, 0, "date-fns"), "my own");
        assert_eq!((d.custom(0), d.answer(&qs, 0).as_deref()), ("", Some("date-fns")));
    }

    #[test]
    fn all_questions_must_be_answered_before_the_answers_go() {
        let qs = [question("One?", &["a", "b"], false), question("Two?", &["c", "d"], true)];
        let mut d = Draft::new(&qs);
        d.toggle(&qs, 0, "a");
        assert!(d.can_advance(&qs) && !d.is_last(&qs));
        assert_eq!(d.answers(&qs), None);
        d.index = 1;
        assert!(!d.can_advance(&qs) && d.is_last(&qs));
        d.set_custom(1, "neither");
        assert_eq!(d.answers(&qs), Some(vec![("One?".into(), "a".into()), ("Two?".into(), "neither".into())]));
        // An index past the end shows the last question.
        d.index = 7;
        assert_eq!(d.at(&qs), 1);
        assert_eq!(Draft::new(&[]).at(&[]), 0);
    }

    #[test]
    fn the_button_says_what_pressing_it_does() {
        assert_eq!(action_label(0, true, false, false), "Submit answer");
        assert_eq!(action_label(1, true, false, false), "Submit answers");
        assert_eq!(action_label(0, false, false, false), "Next question");
        assert_eq!(action_label(2, true, true, false), "Submitting...");
        // In a narrow composer a word must do.
        assert_eq!([action_label(0, false, false, true), action_label(1, true, false, true), action_label(1, true, true, true)], ["Next", "Submit", "Submitting..."]);
    }

    #[test]
    fn a_digit_picks_the_option_at_its_place() {
        assert_eq!([digit("1", 3), digit("3", 3), digit("4", 3), digit("0", 3)], [Some(0), Some(2), None, None]);
        // Only the first nine have a digit, and only a digit alone picks.
        assert_eq!([digit("9", 12), digit("12", 12), digit("a", 3), digit("", 3)], [Some(8), None, None, None]);
    }

    #[test]
    fn displaced_words_go_behind_the_draft() {
        assert_eq!(carry("", "  typed  "), "typed");
        assert_eq!(carry("a draft\n", "typed"), "a draft\n\ntyped");
        assert_eq!(carry("a draft", "  "), "a draft");
    }
}
