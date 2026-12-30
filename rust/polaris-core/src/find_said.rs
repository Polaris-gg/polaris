//! Looks for words in what was said in the threads: in the prompts and the replies. The palette
//! does it while they are typed, so it goes on for a stretch of time after the other, over the
//! threads as they are in memory.

use crate::context;
use crate::model::{Message, Thread};
use crate::unseen;
use regex::{Regex, RegexBuilder};
use std::ops::Range;
use std::time::{Duration, Instant};

/// The most messages that are listed, and of one thread, so that it does not fill the list.
pub const ALL: usize = 40;
const OF_ONE: usize = 5;

/// How the words stand in a message, the best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum How {
    /// As they were typed, from the beginning of a word on.
    Begins,
    /// As they were typed, in the middle of one.
    Within,
    /// Each of them, in some place.
    Apart,
}

/// A message that has the words.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// Its thread, and which of the messages there it is.
    pub thread: String,
    pub at: usize,
    /// A line of it, and where the words are in that.
    pub line: String,
    pub hits: Vec<Range<usize>>,
    /// The words as they stand in it, to go to.
    pub words: String,
    how: How,
}

/// What is looked for.
struct Needle {
    /// The words as they were typed. Between them marks of Markdown may stand.
    whole: Regex,
    /// Each of them, the longest first. Empty if it is only one.
    words: Vec<Regex>,
}

impl Needle {
    /// `None`: too little to look for. One letter is in every message, one sign of Chinese is a word.
    fn new(typed: &str) -> Option<Needle> {
        let mut words: Vec<&str> = typed.split_whitespace().collect();
        if words.concat().chars().count() < 2 && typed.is_ascii() {
            return None;
        }
        let pattern = |text: &str| RegexBuilder::new(text).case_insensitive(true).build().ok();
        let whole = pattern(&words.iter().map(|w| regex::escape(w)).collect::<Vec<_>>().join(r"[*_`~]*\s[\s*_`~>#|-]*"))?;
        words.sort_by_key(|w| std::cmp::Reverse(w.len()));
        words.dedup();
        let words = if words.len() > 1 { words.iter().map(|w| pattern(&regex::escape(w))).collect::<Option<Vec<_>>>()? } else { vec![] };
        Some(Needle { whole, words })
    }

    /// Where it is in a text, best where it begins a word.
    fn find(&self, text: &str) -> Option<(How, Range<usize>)> {
        // The longest word is the rarest: without it there is nothing more to look at.
        if !self.words.first().is_none_or(|word| word.is_match(text)) {
            return None;
        }
        let best = |pattern: &Regex| {
            let mut all = pattern.find_iter(text).map(|m| m.range());
            let first = all.next()?;
            Some(if begins(text, &first) { (true, first) } else { all.find(|hit| begins(text, hit)).map_or((false, first), |hit| (true, hit)) })
        };
        if let Some((begins, hit)) = best(&self.whole) {
            return Some((if begins { How::Begins } else { How::Within }, hit));
        }
        let (longest, others) = self.words.split_first()?;
        others.iter().all(|word| word.is_match(text)).then(|| best(longest)).flatten().map(|(_, hit)| (How::Apart, hit))
    }

    /// Where it is in a line that is shown.
    fn marks(&self, line: &str, how: How) -> Vec<Range<usize>> {
        if how != How::Apart {
            return self.whole.find_iter(line).map(|m| m.range()).collect();
        }
        let mut all: Vec<Range<usize>> = self.words.iter().flat_map(|word| word.find_iter(line).map(|m| m.range())).collect();
        all.sort_by_key(|hit| (hit.start, std::cmp::Reverse(hit.end)));
        let mut end = 0;
        all.retain(|hit| (hit.start >= end).then(|| end = hit.end).is_some());
        all
    }
}

fn begins(text: &str, hit: &Range<usize>) -> bool {
    let letter = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    !(letter(text[..hit.start].chars().next_back()) && letter(text[hit.clone()].chars().next()))
}

/// The words of a message: those the user typed, without what they quote, or the agent's.
fn said(m: &Message) -> Option<&str> {
    match m {
        Message::User { text, .. } => Some(context::split_quotes(text).1),
        Message::Assistant { text, .. } => Some(text),
        _ => None,
    }
}

/// Words that begin farther in a line than this would be cut off: it is shown from a little before
/// them.
const FAR: usize = 36;
const LEAD: usize = 24;
/// So much is kept behind them, in signs: a row shows less.
const KEPT: usize = 160;

/// The line of `text` that has `hit`, from a little before it on, without the marks of Markdown.
fn line(text: &str, hit: &Range<usize>) -> String {
    let begin = text[..hit.start].rfind('\n').map_or(0, |at| at + 1);
    let before = &text[begin..hit.start];
    let cut = before.chars().nth(FAR).is_some();
    let from = if cut {
        let near = before.char_indices().rev().nth(LEAD).map_or(0, |(at, _)| at);
        // From the beginning of a word on, if there is one.
        if before[..near].ends_with(char::is_whitespace) { near } else { before[near..].find(char::is_whitespace).map_or(near, |at| near + at) }
    } else {
        before.len() - before.trim_start_matches(['#', '>', '-', '*', '+', ' ', '\t']).len()
    };
    let end = text[hit.end..].char_indices().nth(KEPT).map_or(text.len(), |(at, _)| hit.end + at);
    let shown = text[begin + from..end].replace("**", "").replace('`', "");
    let shown = unseen::line(&shown, FAR + KEPT);
    if cut { format!("…{shown}") } else { shown }
}

/// A search on its way through the threads.
pub struct Search {
    needle: Needle,
    /// The threads to look through, in the order their messages are listed, and the next of them.
    threads: Vec<String>,
    next: usize,
    /// So many of the messages of that one were not looked at yet; the latest come first.
    left: Option<usize>,
    /// What it has so far.
    here: Vec<(How, usize, Range<usize>)>,
    /// What was found: what stands as it was typed first, then in the order of the threads.
    pub found: Vec<Found>,
}

impl Search {
    /// `None` if there is too little to look for.
    pub fn new(typed: &str, threads: Vec<String>) -> Option<Search> {
        Some(Search { needle: Needle::new(typed)?, threads, next: 0, left: None, here: vec![], found: vec![] })
    }

    /// Every thread was looked through, or enough was found.
    pub fn ended(&self) -> bool {
        self.next >= self.threads.len()
    }

    /// Looks on for so long. `threads` are all there are, as they are now: messages may have come
    /// at the end of one, but none moves.
    pub fn go_on(&mut self, threads: &[Thread], long: Duration) {
        let until = Instant::now() + long;
        while !self.ended() {
            let thread = threads.iter().find(|t| t.id == self.threads[self.next]);
            let messages = thread.map_or(&[][..], |t| &t.messages);
            let left = self.left.unwrap_or(messages.len()).min(messages.len());
            for (at, m) in messages[..left].iter().enumerate().rev() {
                // What a prompt quotes is told apart only where there is something in it.
                let has = matches!(m, Message::User { text, .. } | Message::Assistant { text, .. } if self.needle.find(text).is_some());
                if let Some((how, hit)) = said(m).filter(|_| has).and_then(|text| self.needle.find(text)) {
                    self.here.push((how, at, hit));
                }
                // Asked after a message, so that every stretch gets somewhere.
                if at > 0 && Instant::now() >= until {
                    self.left = Some(at);
                    return;
                }
            }
            self.close(messages);
        }
    }

    /// The thread is looked through: its best are kept.
    fn close(&mut self, messages: &[Message]) {
        let mut here = std::mem::take(&mut self.here);
        here.sort_by_key(|(how, ..)| *how);
        for (how, at, hit) in here.into_iter().take(OF_ONE) {
            let Some(text) = messages.get(at).and_then(said) else { continue };
            let line = line(text, &hit);
            let hits = self.needle.marks(&line, how);
            self.found.push(Found { thread: self.threads[self.next].clone(), at, line, hits, words: text[hit].to_owned(), how });
        }
        self.found.sort_by_key(|f| f.how);
        self.found.truncate(ALL);
        (self.next, self.left) = (self.next + 1, None);
        // None can come that goes before these.
        if self.found.len() == ALL && self.found[ALL - 1].how == How::Begins {
            self.next = self.threads.len();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ProviderKind;

    fn prompt(text: &str) -> Message {
        Message::User { text: text.into(), attachments: vec![], at: None, steer: false }
    }

    fn reply(text: &str) -> Message {
        Message::Assistant { text: text.into(), at: None }
    }

    fn thread(id: &str, messages: Vec<Message>) -> Thread {
        Thread { messages: messages.into(), ..Thread::new(id.into(), "p".into(), ProviderKind::Claude, "T".into(), 0) }
    }

    fn look(threads: &[Thread], typed: &str) -> Vec<Found> {
        let mut search = Search::new(typed, threads.iter().map(|t| t.id.clone()).collect()).expect("enough was typed");
        search.go_on(threads, Duration::from_secs(60));
        assert!(search.ended());
        search.found
    }

    /// Where it was found: the threads and their messages.
    fn places(found: &[Found]) -> Vec<(&str, usize)> {
        found.iter().map(|f| (f.thread.as_str(), f.at)).collect()
    }

    /// The line of the first one, with what stands out in it.
    fn first(text: &str, typed: &str) -> (String, Vec<String>) {
        let found = look(&[thread("a", vec![reply(text)])], typed).remove(0);
        let hits = found.hits.iter().map(|hit| found.line[hit.clone()].to_owned()).collect();
        (found.line, hits)
    }

    #[test]
    fn what_stands_as_typed_goes_first() {
        let threads = [
            thread("a", vec![prompt("the offline things go into a queue"), reply("A queue."), Message::Error { text: "offline queue".into() }]),
            thread("b", vec![prompt("Make an OFFLINE  queue"), reply("The offline **queue** is there."), reply("semioffline queue")]),
        ];
        assert_eq!(places(&look(&threads, " offline queue ")), [("b", 1), ("b", 0), ("b", 2), ("a", 0)], "the later first; in the middle of a word; and apart");
        assert_eq!(places(&look(&threads, "queue")), [("a", 1), ("a", 0), ("b", 2), ("b", 1), ("b", 0)], "in the order of the threads");
        assert_eq!(places(&look(&threads, "queue semi")), [("b", 2)]);
        assert_eq!(places(&look(&threads, "error")), [], "only what was said");
        assert_eq!(places(&look(&threads, "queue (")), []);
    }

    #[test]
    fn too_little_is_not_looked_for() {
        let some = |typed: &str| Search::new(typed, vec![]).is_some();
        assert!(!some("") && !some("  ") && !some("a") && !some(" ( "));
        assert!(some("ci") && some("a b") && some("価"));
    }

    #[test]
    fn one_thread_does_not_fill_the_list() {
        let many = |id: &str| thread(id, (0..50).map(|_| reply("again and again")).collect());
        let threads: Vec<Thread> = (0..20).map(|n| many(&n.to_string())).collect();
        let found = look(&threads, "again");
        assert_eq!(found.len(), ALL);
        assert_eq!(found.iter().filter(|f| f.thread == "0").map(|f| f.at).collect::<Vec<_>>(), [49, 48, 47, 46, 45]);
        // A better one further down still comes, and goes before.
        let threads = [thread("a", (0..9).map(|_| reply("regain")).collect()), thread("b", vec![reply("gain")])];
        assert_eq!(places(&look(&threads, "gain"))[..2], [("b", 0), ("a", 8)]);
    }

    #[test]
    fn the_line_shows_where_it_is() {
        assert_eq!(first("Done.\n\n## The **offline** queue\n\nIt keeps `edits`\n until", "offline queue"), ("The offline queue It keeps edits until".into(), vec!["offline queue".into()]));
        assert_eq!(first("- [ ] nothing", "nothing").0, "[ ] nothing");
        // Far in a line it begins a little before, with a whole word.
        let (line, hits) = first(&format!("{}the retry of the offline queue", "word ".repeat(30)), "queue");
        assert_eq!((line.as_str(), hits), ("…the retry of the offline queue", vec!["queue".to_owned()]));
        // Words apart: each of them, once where one is in the other.
        assert_eq!(first("queue the edits, then an edit", "edit queue edits").1, ["queue", "edits", "edit"]);
        assert_eq!(first("価格を確認する", "確認"), ("価格を確認する".into(), vec!["確認".into()]));
        // No more of it than a row can show.
        assert!(first(&"long ".repeat(100), "long").0.len() < 200);
        // What nobody sees is written out.
        assert_eq!(first("say \u{202e}it", "say").0, "say \\u{202e}it");
    }

    #[test]
    fn what_a_prompt_quotes_is_not_the_users() {
        let quote = context::Quote { text: "the offline queue".into(), comment: String::new(), lines: None };
        let threads = [thread("a", vec![prompt(&context::with_quotes(&[quote], "why a lock?"))])];
        assert_eq!(places(&look(&threads, "queue")), []);
        let found = look(&threads, "lock");
        assert_eq!((found[0].line.as_str(), found[0].words.as_str()), ("why a lock?", "lock"));
    }

    #[test]
    fn it_goes_on_where_it_was() {
        let threads = [thread("a", (0..5).map(|n| reply(&format!("tide {n}"))).collect()), thread("gone", vec![]), thread("b", vec![reply("tide")])];
        let mut search = Search::new("tide", vec!["a".into(), "deleted".into(), "b".into()]).unwrap();
        let mut stretches = 0;
        while !search.ended() {
            search.go_on(&threads, Duration::ZERO);
            stretches += 1;
        }
        assert!(stretches > 3, "{stretches}: one message at a time");
        assert_eq!(places(&search.found), [("a", 4), ("a", 3), ("a", 2), ("a", 1), ("a", 0), ("b", 0)]);
    }
}
