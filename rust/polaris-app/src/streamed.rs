//! A reply while it is written: how much of it shows (`polaris_core::streaming`), and which of
//! its blocks fade in as they land (`.chat-markdown[data-streaming]` in the Electron app).
//!
//! The thread keeps the text as the agent sends it. The parsed Markdown that is drawn
//! (`App::md`) holds only what shows, so a paragraph or code block appears once it is complete.

use crate::chat::Reply;
use polaris_core::streaming::{Gate, Mode};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How long after its end a reply's blocks still fade in: its last ones land with the end.
const AFTERGLOW: Duration = Duration::from_millis(700);
/// How often a reply that is being written is looked at while no text comes.
pub const LOOK: Duration = Duration::from_millis(200);
/// A block's fade, in seconds (600 ms in the Electron app).
pub const FADE: f32 = 0.6;

/// Milliseconds on a clock that only goes forward.
pub fn now() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// A thread's reply that is being written, or was a moment ago.
struct Streamed {
    /// Which of the thread's messages it is.
    at: usize,
    gate: Gate,
    /// When the agent finished it. Until then only `gate.shown` of its text is drawn.
    ended: Option<Instant>,
}

/// The replies being written, by thread.
#[derive(Default)]
pub struct Streams(HashMap<String, Streamed>);

/// Adds `text[from..to]` to what is drawn of it.
fn draw_more(reply: Option<&mut Reply>, text: &str, from: usize, to: usize) {
    if to <= from {
        return;
    }
    if let (Some(reply), Some(more), Some(whole)) = (reply, text.get(from..to), text.get(..to)) {
        reply.push_str(more, whole);
    }
}

impl Streams {
    /// The agent wrote more of the thread's message `at`, which is `text` now and was `before`
    /// bytes long. `reply`: what is drawn of it.
    pub fn wrote(&mut self, thread_id: &str, at: usize, before: usize, mode: Mode, text: &str, reply: Option<&mut Reply>, now: u64) {
        let known = self.0.get(thread_id).is_some_and(|s| s.at == at && s.ended.is_none());
        if !known {
            // Another reply, or more of one that was whole: what was there shows.
            self.0.insert(thread_id.to_owned(), Streamed { at, gate: Gate::after(before), ended: None });
        }
        self.look(thread_id, mode, text, reply, now);
    }

    /// Shows what may show by `now` of the reply being written, whose text is `text`: a
    /// paragraph that was finished during the wait, or everything a writer has that stopped.
    pub fn look(&mut self, thread_id: &str, mode: Mode, text: &str, reply: Option<&mut Reply>, now: u64) {
        let Some(s) = self.0.get_mut(thread_id).filter(|s| s.ended.is_none()) else { return };
        let from = s.gate.shown;
        let to = s.gate.grew(mode, text, now);
        draw_more(reply, text, from, to);
    }

    /// The agent finished what it was writing in the thread, or went on to something else: the
    /// reply shows whole. `text`: the message [`Streams::writing`] names.
    pub fn end(&mut self, thread_id: &str, text: &str, reply: Option<&mut Reply>) {
        let Some(s) = self.0.get_mut(thread_id).filter(|s| s.ended.is_none()) else { return };
        s.ended = Some(Instant::now());
        let from = s.gate.shown;
        let to = s.gate.done(text);
        draw_more(reply, text, from, to);
    }

    /// Which of the thread's messages is being written.
    pub fn writing(&self, thread_id: &str) -> Option<usize> {
        self.0.get(thread_id).filter(|s| s.ended.is_none()).map(|s| s.at)
    }

    /// The threads in which a reply is being written.
    pub fn threads(&self) -> Vec<String> {
        self.0.iter().filter(|(_, s)| s.ended.is_none()).map(|(id, _)| id.clone()).collect()
    }

    pub fn any(&self) -> bool {
        self.0.values().any(|s| s.ended.is_none())
    }

    /// As much of the thread's message `at` as shows: all of `text`, unless it is being written.
    pub fn shown<'a>(&self, thread_id: &str, at: usize, text: &'a str) -> &'a str {
        match self.0.get(thread_id) {
            Some(s) if s.at == at && s.ended.is_none() => text.get(..s.gate.shown).unwrap_or(text),
            _ => text,
        }
    }

    /// Nothing of the message shows yet: it is not drawn, and "Thinking" stands for it.
    pub fn unseen(&self, thread_id: &str, at: usize, text: &str) -> bool {
        self.writing(thread_id) == Some(at) && self.shown(thread_id, at, text).trim().is_empty()
    }

    /// Blocks of the message that appear now were written just now: they fade in.
    pub fn fresh(&self, thread_id: &str, at: usize) -> bool {
        self.0.get(thread_id).is_some_and(|s| s.at == at && s.ended.is_none_or(|ended| ended.elapsed() < AFTERGLOW))
    }

    /// The thread, or the messages its reply was among, are gone.
    pub fn forget(&mut self, thread_id: &str) {
        self.0.remove(thread_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polaris_core::streaming::{PACE, STALL};

    /// What an agent sends, piece by piece, and what is drawn of it.
    struct Talk {
        streams: Streams,
        text: String,
        reply: Reply,
        mode: Mode,
    }

    impl Talk {
        fn new(mode: Mode) -> Self {
            Self { streams: Streams::default(), text: String::new(), reply: Reply::parse(""), mode }
        }
        fn say(&mut self, more: &str, now: u64) -> usize {
            let before = self.text.len();
            self.text.push_str(more);
            self.streams.wrote("t", 3, before, self.mode, &self.text, Some(&mut self.reply), now);
            self.blocks()
        }
        fn look(&mut self, now: u64) -> usize {
            self.streams.look("t", self.mode, &self.text, Some(&mut self.reply), now);
            self.blocks()
        }
        fn end(&mut self) -> usize {
            self.streams.end("t", &self.text, Some(&mut self.reply));
            self.blocks()
        }
        fn blocks(&self) -> usize {
            self.reply.content.items().len()
        }
        fn shown(&self) -> &str {
            self.streams.shown("t", 3, &self.text)
        }
    }

    #[test]
    fn a_paragraph_shows_when_it_is_complete() {
        let mut talk = Talk::new(Mode::Paragraph);
        assert_eq!(talk.say("The fir", 0), 0);
        assert!(talk.streams.unseen("t", 3, &talk.text), "nothing shows: the reply is not drawn yet");
        assert_eq!(talk.say("st one.\n\nThe sec", 10), 1);
        assert_eq!(talk.shown(), "The first one.\n\n");
        assert!(!talk.streams.unseen("t", 3, &talk.text) && talk.streams.fresh("t", 3));
        // The next one is complete within the wait: it shows when that is over, by a look.
        assert_eq!(talk.say("ond.\n\n```rs\nlet a", 100), 1);
        assert_eq!(talk.look(PACE - 1), 1);
        assert_eq!(talk.look(10 + PACE), 2);
        // An open code block waits for its fence; the end shows whatever is left.
        assert_eq!(talk.say(" = 1;\n", 1000), 2);
        assert_eq!(talk.say("```\n\nDone", 2000), 3);
        assert_eq!(talk.end(), 4);
        assert_eq!(talk.shown(), talk.text);
        assert_eq!(talk.streams.writing("t"), None);
        assert!(talk.streams.fresh("t", 3), "the last block landed with the end: it still fades in");
        assert!(!talk.streams.fresh("t", 2) && !talk.streams.fresh("other", 3));
        // What is drawn is what parsing the whole text gives.
        assert_eq!(talk.blocks(), Reply::parse(&talk.text).content.items().len());
    }

    #[test]
    fn the_whole_answer_or_every_piece() {
        let mut whole = Talk::new(Mode::Turn);
        assert_eq!(whole.say("One.\n\nTwo.\n\n", 0), 0);
        assert_eq!(whole.look(10 * STALL), 0);
        assert!(whole.streams.unseen("t", 3, &whole.text));
        assert_eq!(whole.end(), 2);

        let mut pieces = Talk::new(Mode::Token);
        assert_eq!(pieces.say("On", 0), 1);
        assert_eq!(pieces.shown(), "On");
        assert_eq!(pieces.say("e.\n\nTw", 1), 2);
    }

    #[test]
    fn a_writer_that_stops_and_one_that_writes_on() {
        let mut talk = Talk::new(Mode::Paragraph);
        assert_eq!(talk.say("Half a sent", 0), 0);
        assert_eq!(talk.look(STALL - 1), 0);
        // No end was told and nothing came for a while: it shows as far as it goes.
        assert_eq!(talk.look(STALL), 1);
        assert_eq!(talk.shown(), "Half a sent");
        assert_eq!(talk.streams.writing("t"), Some(3), "it may still write on");
        assert_eq!(talk.say("ence.\n\nNext", STALL + 10), 1);
        assert_eq!(talk.end(), 2);
        // More in a reply that had ended: what was there stays, and paragraphs come as before.
        let was = talk.text.len();
        assert_eq!(talk.say("\n\nA third", 9000), 2);
        assert_eq!(talk.streams.writing("t"), Some(3));
        assert_eq!(talk.shown().len(), was + 2);
        assert_eq!(talk.end(), 3);
        // Looking at a thread where nothing is written, or ending it twice, does nothing.
        talk.look(20_000);
        talk.streams.end("t", "", None);
        talk.streams.look("none", Mode::Paragraph, "x\n\n", None, 0);
        assert_eq!(talk.blocks(), 3);
        talk.streams.forget("t");
        assert!(!talk.streams.fresh("t", 3) && !talk.streams.any());
    }

    #[test]
    fn a_message_that_is_not_the_one_written_shows_whole() {
        let mut talk = Talk::new(Mode::Paragraph);
        talk.say("One.\n\nTw", 0);
        assert_eq!(talk.streams.shown("t", 2, "An earlier reply"), "An earlier reply");
        assert_eq!(talk.streams.shown("other", 3, "Another thread's"), "Another thread's");
        assert!(!talk.streams.unseen("t", 2, ""));
        // A length that no longer fits the text (it was replaced) is no reason to fall over.
        assert_eq!(talk.streams.shown("t", 3, "é"), "é");
        assert_eq!(talk.streams.threads(), ["t"]);
    }
}
