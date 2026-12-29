//! Prompts put aside from the composer, to go on with later in any thread (the Electron app's
//! `promptStashStore.ts`). They belong to no thread and no agent, newest first.

use crate::attachment::Attachment;
use crate::remark::Lines;
use serde::{Deserialize, Serialize};

/// The stash holds this many; one more drops the oldest (`MAX_STASH_ENTRIES`).
pub const MOST: usize = 20;
/// This much of a prompt stands in the list (`SNIPPET_MAX_CHARS`).
const SNIPPET: usize = 90;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stashed {
    pub id: String,
    /// When, in seconds since 1970.
    #[serde(default)]
    pub at: u64,
    #[serde(default)]
    pub text: String,
    /// The replies quoted ahead of it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quotes: Vec<crate::context::Quote>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
}

impl Stashed {
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.quotes.is_empty() && self.attachments.is_empty()
    }

    /// One line for the list: how the prompt begins, or what it holds instead of words.
    pub fn snippet(&self) -> String {
        let words = self.text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !words.is_empty() {
            return match words.char_indices().nth(SNIPPET) {
                Some((end, _)) => format!("{}…", words[..end].trim_end()),
                None => words,
            };
        }
        let images = self.attachments.iter().filter(|a| a.is_image()).count();
        let (n, what) = match (self.attachments.len(), images) {
            (0, _) if self.quotes.is_empty() => return "(empty)".to_owned(),
            (0, _) if self.quotes.iter().all(|q| q.lines.as_ref().is_some_and(Lines::in_terminal)) => (self.quotes.len(), "terminal excerpt"),
            (0, _) if self.quotes.iter().all(|q| q.lines.as_ref().is_some_and(|lines| !lines.in_terminal())) => (self.quotes.len(), "comment"),
            (0, _) => (self.quotes.len(), "quote"),
            (n, i) if n == i => (n, "image"),
            (n, 0) => (n, "file"),
            (n, _) => (n, "attachment"),
        };
        format!("({n} {what}{})", if n == 1 { "" } else { "s" })
    }
}

/// Puts a prompt on top. The oldest comes back when it had to make room.
pub fn put(stash: &mut Vec<Stashed>, entry: Stashed) -> Option<Stashed> {
    stash.insert(0, entry);
    if stash.len() > MOST { stash.pop() } else { None }
}

/// Takes a prompt out: `None` when it is gone already (a click and Enter at once).
pub fn take(stash: &mut Vec<Stashed>, id: &str) -> Option<Stashed> {
    let at = stash.iter().position(|e| e.id == id)?;
    Some(stash.remove(at))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, text: &str) -> Stashed {
        Stashed { id: id.into(), text: text.into(), ..Default::default() }
    }

    fn file(mime: &str) -> Attachment {
        Attachment { path: "x".into(), name: "x".into(), mime: mime.into(), bytes: 0 }
    }

    #[test]
    fn the_newest_is_on_top_and_the_oldest_makes_room() {
        let mut stash = vec![];
        for i in 0..MOST {
            assert_eq!(put(&mut stash, entry(&i.to_string(), "a")), None);
        }
        assert_eq!(put(&mut stash, entry("new", "b")).map(|e| e.id).as_deref(), Some("0"));
        assert_eq!((stash.len(), stash[0].id.as_str()), (MOST, "new"));
    }

    #[test]
    fn a_prompt_is_taken_once() {
        let mut stash = vec![entry("b", "two"), entry("a", "one")];
        assert_eq!(take(&mut stash, "a").map(|e| e.text).as_deref(), Some("one"));
        assert_eq!(take(&mut stash, "a"), None);
        assert_eq!(stash.len(), 1);
    }

    #[test]
    fn a_line_tells_what_an_entry_holds() {
        assert_eq!(entry("a", "  Fix\n\n the   build ").snippet(), "Fix the build");
        // Counted in characters: "é" is two bytes.
        assert_eq!(entry("a", &"é".repeat(91)).snippet(), format!("{}…", "é".repeat(90)));
        let holding = |attachments, quotes| Stashed { attachments, quotes, ..entry("a", " ") }.snippet();
        assert_eq!(holding(vec![file("image/png")], vec![]), "(1 image)");
        assert_eq!(holding(vec![file("text/plain"), file("text/plain")], vec![]), "(2 files)");
        assert_eq!(holding(vec![file("text/plain"), file("image/png")], vec!["q".into()]), "(2 attachments)");
        assert_eq!(holding(vec![], vec!["q".into()]), "(1 quote)");
        let comment = crate::remark::on_file("a.rs", &crate::diff::FileDiff::whole("a.rs".into(), "one\n"), 1, 1, "Why?");
        assert_eq!(holding(vec![], vec![comment.clone(), comment.clone()]), "(2 comments)");
        let excerpt = crate::remark::on_terminal("Terminal 1", "done", (2, 2));
        assert_eq!(holding(vec![], vec![excerpt.clone()]), "(1 terminal excerpt)");
        assert_eq!(holding(vec![], vec![excerpt, comment]), "(2 quotes)");
        assert_eq!(holding(vec![], vec![]), "(empty)");
    }

    #[test]
    fn a_state_file_from_before_the_stash_still_opens() {
        let state: crate::model::State = serde_json::from_str("{}").unwrap();
        assert!(state.stash.is_empty());
        assert!(!serde_json::to_string(&state).unwrap().contains("stash"));
    }
}
