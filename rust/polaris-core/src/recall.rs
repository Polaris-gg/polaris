//! Terminal-style recall of sent prompts in the composer (the Electron app's
//! `composerPromptHistory.ts`): the up arrow in an empty composer walks back through the
//! thread's prompts, the down arrow walks forward and empties the composer past the newest.
//!
//! It is per thread and text only, and drawn from the thread's messages on each key press, so
//! nothing of it is stored.

use crate::model::Message;

/// A prompt that can come back, with the place of its message in the thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub at: usize,
    pub prompt: String,
}

/// Where the walk is: the message recalled and the text that was put in the composer. Once the
/// composer no longer holds that text the user has edited or sent, and the walk is over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Position {
    pub at: usize,
    pub recalled: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Back,
    Forward,
}

/// What a sent message gives back: the text the user typed. What the app composed itself (a
/// plan handed over to be carried out) was not typed, so it is no history, and the comments on
/// lines at its end belong to that message.
pub fn recallable(text: &str) -> &str {
    let (_, typed) = crate::remark::split(text.trim());
    if typed.starts_with(crate::plan::IMPLEMENT_PREFIX.trim_end()) { "" } else { typed }
}

/// The thread's prompts, oldest first. The same prompt sent several times in a row is one
/// entry, the newest (a shell's `HISTCONTROL=ignoredups`); a message of attachments only has no
/// text and is left out.
pub fn entries(messages: &[Message]) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for (at, message) in messages.iter().enumerate() {
        let Message::User { text, .. } = message else { continue };
        let prompt = recallable(text);
        if prompt.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.prompt == prompt => last.at = at,
            _ => out.push(Entry { at, prompt: prompt.to_owned() }),
        }
    }
    out
}

/// The entry the walk stands on. By its place first; when that message is gone or was folded
/// into a newer one with the same words, the newest entry with those words.
fn active(entries: &[Entry], position: &Position) -> Option<usize> {
    entries.iter().position(|e| e.at == position.at && e.prompt == position.recalled).or_else(|| entries.iter().rposition(|e| e.prompt == position.recalled))
}

/// One step of the walk: where it stands afterwards and what goes into the composer. `None`:
/// the key is the caret's.
///
/// Back starts only from an empty composer and stops at the oldest entry. Forward past the
/// newest empties the composer and ends the walk. A recalled prompt that was edited no longer
/// matches `recalled`, so the next step back starts afresh.
pub fn step(direction: Direction, entries: &[Entry], position: Option<&Position>, current: &str) -> Option<(Option<Position>, String)> {
    let at = position.filter(|p| p.recalled == current).and_then(|p| active(entries, p));
    let land = |e: &Entry| (Some(Position { at: e.at, recalled: e.prompt.clone() }), e.prompt.clone());
    match direction {
        Direction::Back => {
            if at.is_none() && !current.is_empty() {
                return None;
            }
            let entry = match at {
                Some(0) => return None,
                Some(i) => entries.get(i - 1),
                None => entries.last(),
            };
            entry.map(land)
        }
        Direction::Forward => {
            let i = at?;
            Some(entries.get(i + 1).map_or((None, String::new()), land))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(text: &str) -> Message {
        Message::User { text: text.into(), attachments: vec![], at: None, steer: false }
    }

    fn said(text: &str) -> Message {
        Message::Assistant { text: text.into(), at: None }
    }

    fn walk(entries: &[Entry], keys: &[Direction]) -> (Option<Position>, String) {
        let (mut position, mut text) = (None, String::new());
        for key in keys {
            if let Some((p, t)) = step(*key, entries, position.as_ref(), &text) {
                (position, text) = (p, t);
            }
        }
        (position, text)
    }

    #[test]
    fn the_prompts_of_a_thread_are_its_history() {
        let messages = [user("first"), said("ok"), user("  second \n"), said("ok"), user(""), user("third")];
        let found = entries(&messages);
        assert_eq!(found.iter().map(|e| (e.at, e.prompt.as_str())).collect::<Vec<_>>(), [(0, "first"), (2, "second"), (5, "third")]);
    }

    #[test]
    fn a_prompt_repeated_in_a_row_is_one_entry() {
        let messages = [user("again"), said("ok"), user("again"), user("other"), user("again")];
        let found = entries(&messages);
        assert_eq!(found.iter().map(|e| (e.at, e.prompt.as_str())).collect::<Vec<_>>(), [(2, "again"), (3, "other"), (4, "again")]);
    }

    #[test]
    fn what_the_app_composed_is_no_history() {
        let plan = crate::plan::follow_up("", "# Plan\n\nDo it.").0;
        assert!(plan.starts_with(crate::plan::IMPLEMENT_PREFIX));
        assert!(entries(&[user(&plan)]).is_empty());
        assert_eq!(recallable("  typed  "), "typed");
        // Comments on lines went with that message, and stay there.
        let comment = crate::remark::on_file("a.rs", &crate::diff::FileDiff::whole("a.rs".into(), "one\n"), 1, 1, "Why?");
        assert_eq!(recallable(&crate::context::with_quotes(std::slice::from_ref(&comment), "Fix this.")), "Fix this.");
        assert!(entries(&[user(&crate::context::with_quotes(&[comment], ""))]).is_empty());
    }

    #[test]
    fn back_walks_to_the_oldest_and_stays() {
        use Direction::*;
        let found = entries(&[user("one"), user("two"), user("three")]);
        assert_eq!(walk(&found, &[Back]).1, "three");
        assert_eq!(walk(&found, &[Back, Back]).1, "two");
        assert_eq!(walk(&found, &[Back, Back, Back]).1, "one");
        // At the oldest the key is the caret's again, and the walk stays where it is.
        let (position, text) = walk(&found, &[Back, Back, Back]);
        assert_eq!(step(Back, &found, position.as_ref(), &text), None);
        assert_eq!(walk(&found, &[Back, Back, Back, Back]).1, "one");
    }

    #[test]
    fn forward_walks_back_down_and_empties_the_composer() {
        use Direction::*;
        let found = entries(&[user("one"), user("two"), user("three")]);
        assert_eq!(walk(&found, &[Back, Back, Forward]).1, "three");
        // Past the newest: an empty composer, and the walk is over.
        assert_eq!(walk(&found, &[Back, Back, Forward, Forward]), (None, String::new()));
        // Without a walk the down arrow is the caret's.
        assert_eq!(step(Forward, &found, None, ""), None);
    }

    #[test]
    fn a_draft_is_never_replaced() {
        use Direction::*;
        let found = entries(&[user("one"), user("two")]);
        // Words of the user's own in the composer: both arrows are the caret's.
        assert_eq!(step(Back, &found, None, "typing"), None);
        assert_eq!(step(Forward, &found, None, "typing"), None);
        // A recalled prompt that was edited is a draft like any other.
        let (position, _) = walk(&found, &[Back]);
        assert_eq!(step(Back, &found, position.as_ref(), "two, but changed"), None);
        assert_eq!(step(Forward, &found, position.as_ref(), "two, but changed"), None);
        // Emptied by hand, the walk starts afresh from the newest.
        assert_eq!(step(Back, &found, position.as_ref(), "").unwrap().1, "two");
        // With nothing sent yet there is nothing to recall.
        assert_eq!(step(Back, &[], None, ""), None);
    }

    #[test]
    fn the_walk_keeps_its_place_when_the_thread_changes() {
        use Direction::*;
        let before = entries(&[user("one"), user("two")]);
        let (position, text) = walk(&before, &[Back, Back]);
        assert_eq!(text, "one");
        // A message arrived meanwhile: the place is still "one", and forward goes on from it.
        let after = entries(&[user("one"), user("two"), said("done"), user("three")]);
        assert_eq!(step(Forward, &after, position.as_ref(), &text).unwrap().1, "two");
        // The message recalled is gone (the thread was cut back) but its words were sent again
        // later: the walk stands on the newest message with those words.
        let cut = entries(&[user("zero"), said("ok"), user("one")]);
        let position = Position { at: 7, recalled: "one".into() };
        assert_eq!(step(Back, &cut, Some(&position), "one").unwrap().1, "zero");
    }
}
