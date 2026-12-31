//! A document of the Workspace: a page of blocks (paragraphs, headings, lists, to-dos, quotes,
//! code and lines between them), and what the keys do to it.
//!
//! It is saved as Markdown in `model::Doc::text` (`docs/markdown.rs`), so a Polaris from before
//! there were blocks shows the same words, and what that one saved is read as a page.

mod edit;
mod markdown;
mod menu;

use std::borrow::Borrow;
use std::sync::Arc;

pub use edit::{Act, At, Reach, Sheet, Slash, words_of};
pub use markdown::{export, file_name, read, write};
pub use menu::{COMMANDS, Command, found};

/// The longest title there is, in letters.
pub const TITLE: usize = 200;

/// What a block is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    /// 1 to 3.
    Heading(u8),
    Bullet,
    /// The number it has when it is the first of its list; the others are counted.
    Number(u32),
    /// Done or not.
    Todo(bool),
    /// With the name of its language, as it was written.
    Code(String),
    Divider,
}

impl Kind {
    /// One of a list, with something in front of it.
    pub fn is_item(&self) -> bool {
        matches!(self, Kind::Bullet | Kind::Number(_) | Kind::Todo(_))
    }

    /// The same sort of block, whatever its number, its tick or its language.
    pub fn is_like(&self, other: &Kind) -> bool {
        match (self, other) {
            (Kind::Heading(a), Kind::Heading(b)) => a == b,
            _ => std::mem::discriminant(self) == std::mem::discriminant(other),
        }
    }

    /// The next one of its kind: what Enter makes at the end of an item.
    fn next(&self) -> Kind {
        match self {
            Kind::Bullet => Kind::Bullet,
            Kind::Number(_) => Kind::Number(1),
            Kind::Todo(_) => Kind::Todo(false),
            _ => Kind::Text,
        }
    }
}

/// How letters look.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Look {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<Arc<str>>,
}

/// One of the looks that a key puts on or takes off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Bold,
    Italic,
    Strike,
    Code,
}

impl Look {
    pub fn has(&self, mark: Mark) -> bool {
        match mark {
            Mark::Bold => self.bold,
            Mark::Italic => self.italic,
            Mark::Strike => self.strike,
            Mark::Code => self.code,
        }
    }

    fn set(&mut self, mark: Mark, on: bool) {
        *match mark {
            Mark::Bold => &mut self.bold,
            Mark::Italic => &mut self.italic,
            Mark::Strike => &mut self.strike,
            Mark::Code => &mut self.code,
        } = on;
    }
}

/// Letters that look the same.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub look: Look,
}

impl Run {
    pub fn new(text: impl Into<String>, look: Look) -> Run {
        Run { text: text.into(), look }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    /// How deep in lists: what is under an item stands one deeper than the item.
    pub depth: usize,
    pub quote: bool,
    /// Its text. None is empty, and no two beside each other look the same.
    pub runs: Vec<Run>,
}

impl Block {
    pub fn new(kind: Kind, words: &str) -> Block {
        Block::of(kind, vec![Run::new(words, Look::default())])
    }

    pub fn of(kind: Kind, runs: Vec<Run>) -> Block {
        let mut block = Block { kind, depth: 0, quote: false, runs };
        block.tidy();
        block
    }

    pub fn len(&self) -> usize {
        self.runs.iter().map(|r| r.text.len()).sum()
    }

    /// Without a letter.
    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    /// An empty paragraph: nothing is lost with it.
    pub fn is_blank(&self) -> bool {
        self.kind == Kind::Text && self.is_empty()
    }

    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }

    fn tidy(&mut self) {
        let mut runs: Vec<Run> = Vec::with_capacity(self.runs.len());
        for run in self.runs.drain(..).filter(|r| !r.text.is_empty()) {
            match runs.last_mut() {
                Some(last) if last.look == run.look => last.text.push_str(&run.text),
                _ => runs.push(run),
            }
        }
        self.runs = runs;
    }

    /// Makes a border between two runs at byte `at`, and says which run begins there.
    fn border(&mut self, at: usize) -> usize {
        let mut from = 0;
        for i in 0..self.runs.len() {
            if at <= from {
                return i;
            }
            let run = &mut self.runs[i];
            let len = run.text.len();
            if at < from + len {
                let rest = Run::new(run.text.split_off(at - from), run.look.clone());
                self.runs.insert(i + 1, rest);
                return i + 1;
            }
            from += len;
        }
        self.runs.len()
    }

    /// Takes the letters from byte `from` to `to` out.
    fn cut(&mut self, from: usize, to: usize) -> Vec<Run> {
        let (a, b) = (self.border(from), self.border(to));
        let out = self.runs.drain(a..b.max(a)).collect();
        self.tidy();
        out
    }

    fn put(&mut self, at: usize, runs: Vec<Run>) {
        let a = self.border(at);
        self.runs.splice(a..a, runs);
        self.tidy();
    }

    fn dress(&mut self, from: usize, to: usize, change: impl Fn(&mut Look)) {
        let (a, b) = (self.border(from), self.border(to));
        for run in &mut self.runs[a..b.max(a)] {
            change(&mut run.look);
        }
        self.tidy();
    }

    /// The runs that have a letter between two bytes, and the part of each that lies there.
    fn within(&self, from: usize, to: usize) -> impl Iterator<Item = (&str, &Look)> {
        let mut at = 0;
        self.runs.iter().filter_map(move |run| {
            let (start, end) = (at, at + run.text.len());
            at = end;
            let (a, b) = (from.max(start), to.min(end));
            (a < b).then(|| (&run.text[a - start..b - start], &run.look))
        })
    }

    /// How a letter looks that is typed at byte `at`: like the one before it. A link ends there,
    /// unless the place is within it.
    fn look_at(&self, at: usize) -> Look {
        let after = self.within(at, usize::MAX).next().map(|(_, look)| look);
        let Some(mut look) = self.within(0, at).last().map(|(_, look)| look.clone()) else {
            return Look { link: None, ..after.cloned().unwrap_or_default() };
        };
        if after.is_none_or(|a| a.link != look.link) {
            look.link = None;
        }
        look
    }
}

/// The numbers in front of the blocks; 0 where there is none.
pub fn numbers<B: Borrow<Block>>(blocks: &[B]) -> Vec<u32> {
    counted(blocks).into_iter().map(|(number, _)| number).collect()
}

/// The numbers, and whether a block is the first of its list.
fn counted<B: Borrow<Block>>(blocks: &[B]) -> Vec<(u32, bool)> {
    // The last number at each depth of the lists that go on.
    let mut counts: Vec<Option<u32>> = Vec::new();
    let mut quote = None;
    let count = |(block, bar): (&B, Option<usize>)| {
        let block = block.borrow();
        if bar != quote {
            // Lists in a quote and those around it are not the same; the ones it stands under go on.
            counts.truncate(quote.into_iter().chain(bar).min().unwrap_or(0));
            quote = bar;
        }
        counts.resize(block.depth + 1, None);
        let last = &mut counts[block.depth];
        let begins = last.is_none();
        *last = match block.kind {
            Kind::Number(first) => Some(last.map_or(first, |n| n.saturating_add(1))),
            _ => None,
        };
        (last.unwrap_or(0), begins)
    };
    blocks.iter().zip(bars(blocks)).map(count).collect()
}

/// For each quoted block the depth at which its quote stands: that of the quote's first block. A
/// list may be in a quote, and a quote under an item; a block less deep begins a quote of its own.
pub fn bars<B: Borrow<Block>>(blocks: &[B]) -> Vec<Option<usize>> {
    let mut bar: Option<usize> = None;
    let next = |block: &B| {
        let block = block.borrow();
        bar = block.quote.then(|| bar.map_or(block.depth, |bar| bar.min(block.depth)));
        bar
    };
    blocks.iter().map(next).collect()
}

#[cfg(test)]
mod tests;
