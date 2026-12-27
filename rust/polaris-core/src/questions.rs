//! The user's answers to an agent's questions while they are being given: which options are
//! picked, what was typed instead, and which question is on show. After the Electron app's
//! `pendingUserInput.ts`.

use crate::provider::Question;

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
pub fn action_label(index: usize, last: bool, sending: bool) -> &'static str {
    match (sending, last) {
        (true, _) => "Submitting...",
        (false, false) => "Next question",
        (false, true) if index > 0 => "Submit answers",
        (false, true) => "Submit answer",
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::Choice;

    fn question(text: &str, options: &[&str], multi: bool) -> Question {
        Question { header: "Q".into(), question: text.into(), options: options.iter().map(|o| Choice { label: (*o).into(), description: String::new() }).collect(), multi }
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
        assert_eq!(action_label(0, true, false), "Submit answer");
        assert_eq!(action_label(1, true, false), "Submit answers");
        assert_eq!(action_label(0, false, false), "Next question");
        assert_eq!(action_label(2, true, true), "Submitting...");
    }

    #[test]
    fn displaced_words_go_behind_the_draft() {
        assert_eq!(carry("", "  typed  "), "typed");
        assert_eq!(carry("a draft\n", "typed"), "a draft\n\ntyped");
        assert_eq!(carry("a draft", "  "), "a draft");
    }
}
