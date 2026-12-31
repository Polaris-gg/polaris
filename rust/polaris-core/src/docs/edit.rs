//! What the keys and the mouse do to a page.

use super::{Block, Kind, Look, Mark, Run, bars, counted, markdown, menu, numbers};
use crate::remark::Shift;
use std::borrow::Borrow;
use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;

/// So many steps can be taken back.
const STEPS: usize = 200;
/// How far in Tab goes in a plain text.
const INDENT: &str = "  ";

/// How the lines of a text go in, by those that do: with tabs, or so many blanks at a time.
fn indent_of(text: &str) -> &'static str {
    let (mut tabs, mut all, mut twos, mut fours) = (0, 0, 0, 0);
    for line in text.lines().take(5000) {
        let blanks = line.len() - line.trim_start_matches(' ').len();
        tabs += usize::from(line.starts_with('\t'));
        if blanks > 1 && blanks < line.len() {
            (all, twos, fours) = (all + 1, twos + usize::from(blanks % 4 == 2), fours + usize::from(blanks % 8 == 4));
        }
    }
    // (A few lines may stand under a word of the one above.)
    if tabs > all {
        "\t"
    } else if 10 * twos >= all {
        INDENT
    } else if 10 * fours >= all {
        "    "
    } else {
        "        "
    }
}
/// A pause this long begins a new step, as in the other fields.
const PAUSE: Duration = Duration::from_millis(1000);

/// A place in the page: a block, and a byte of its text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct At {
    pub block: usize,
    pub byte: usize,
}

/// How far one press of a key goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Letter,
    Word,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Type(String),
    Enter,
    /// A new line in the same block.
    Break,
    /// Takes away what is marked, else what is before the caret (`back`) or behind it.
    Erase { back: bool, reach: Reach },
    /// The caret goes to the left (`back`) or right. `mark`: what it goes over is marked.
    Step { back: bool, reach: Reach, mark: bool },
    /// The caret goes where the view says: a press, a line up or down.
    To { at: At, mark: bool },
    Mark { from: At, to: At },
    All,
    /// Puts a look on what is marked, or on what is typed next, or takes it off.
    Dress(Mark),
    /// Makes the marked blocks of this kind, or paragraphs if they are.
    Make(Kind),
    Quote,
    /// Tab and Shift+Tab: under the item above, and out again.
    Deeper,
    Higher,
    /// The box of a to-do.
    Tick(usize),
    Paste { text: String, plain: bool },
    /// This one of [`menu::COMMANDS`] in place of the "/" and what is behind it.
    Pick(usize),
    /// The menu of the "/" is closed.
    Shut,
    Undo,
    Redo,
}

/// A "/" that was typed, and what follows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Slash {
    pub at: At,
    pub query: String,
}

/// A page and its caret, at one time.
#[derive(Clone, Debug, PartialEq)]
struct Stand {
    /// It is a text as it stands, one line a block, and no document.
    plain: bool,
    blocks: Vec<Arc<Block>>,
    /// Where marking began, and the caret.
    from: At,
    to: At,
}

/// Presses that are taken back together.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Flow {
    Typing,
    Erasing,
}

#[derive(Debug)]
pub struct Sheet {
    now: Stand,
    /// The lines of the plain text end as Windows ends them.
    returns: bool,
    /// What Tab puts before a line of it.
    indent: &'static str,
    /// How the next letter looks, when that was chosen.
    next: Option<Look>,
    past: Vec<Stand>,
    future: Vec<Stand>,
    flow: Option<(Flow, Instant, At)>,
    /// What was typed has just been made into something else: Backspace takes that back.
    formed: bool,
    /// The "/" whose menu is open.
    slash: Option<At>,
    moves: u64,
    edits: u64,
}

thread_local! {
    /// What was copied last: its plain words, and what it was here.
    static COPIED: RefCell<Option<(String, Vec<Block>)>> = const { RefCell::new(None) };
}

impl Default for Sheet {
    fn default() -> Self {
        Sheet::new("")
    }
}

// ------------------------------------------------------------------ the page, seen from outside

impl Sheet {
    /// The page of a saved text, with the caret at its beginning.
    pub fn new(text: &str) -> Sheet {
        Sheet::of(false, markdown::read(text))
    }

    /// A text as it stands, such as the source of a file: a block is one line of it, and no sign
    /// means anything.
    pub fn plain(text: &str) -> Sheet {
        let mut sheet = Sheet::of(true, lines(text));
        sheet.returns = 2 * text.matches("\r\n").count() > text.matches('\n').count();
        sheet.indent = indent_of(text);
        sheet
    }

    /// The caret goes to where it was in the text that was here before, by the lines they share.
    pub fn stand_as(&mut self, before: &Sheet) {
        let At { block, byte } = before.now.to;
        let block = Shift::between(&before.now.blocks, &self.now.blocks).moved(block);
        self.act(Act::To { at: At { block, byte }, mark: false }, Instant::now());
        self.moves = before.moves;
    }

    fn of(plain: bool, blocks: Vec<Block>) -> Sheet {
        let mut now = Stand { plain, blocks: blocks.into_iter().map(Arc::new).collect(), from: At::default(), to: At::default() };
        now.settle();
        Sheet { now, returns: false, indent: INDENT, next: None, past: vec![], future: vec![], flow: None, formed: false, slash: None, moves: 0, edits: 0 }
    }

    pub fn is_plain(&self) -> bool {
        self.now.plain
    }

    /// The page as it is saved.
    pub fn text(&self) -> String {
        if !self.now.plain {
            return markdown::write(&self.now.blocks);
        }
        self.now.blocks.iter().map(|b| b.text()).collect::<Vec<_>>().join(if self.returns { "\r\n" } else { "\n" })
    }

    pub fn blocks(&self) -> &[Arc<Block>] {
        &self.now.blocks
    }

    pub fn is_blank(&self) -> bool {
        self.now.blocks.iter().all(|b| b.is_blank())
    }

    pub fn caret(&self) -> At {
        self.now.to
    }

    /// What is marked, from its beginning to its end.
    pub fn marked(&self) -> Option<(At, At)> {
        let (from, to) = self.now.ends();
        (from < to).then_some((from, to))
    }

    /// Another number each time the caret is to be in sight.
    pub fn moves(&self) -> u64 {
        self.moves
    }

    /// Another number each time the page is another one.
    pub fn edits(&self) -> u64 {
        self.edits
    }

    /// The "/" that was typed at the beginning of a word and not left yet.
    pub fn slash(&self) -> Option<Slash> {
        let at = self.slash.filter(|at| self.marked().is_none() && at.block == self.now.to.block && at.byte < self.now.to.byte)?;
        let text = self.now.blocks[at.block].text();
        let query = text.get(at.byte..self.now.to.byte)?.strip_prefix('/')?;
        (!query.contains(char::is_whitespace)).then(|| Slash { at, query: query.to_owned() })
    }

    /// The marked words for the clipboard. What they were here is kept too, so that they are
    /// that again when they are put into a page.
    pub fn copied(&self) -> Option<String> {
        let (from, to) = self.marked()?;
        let blocks = self.now.part(from, to);
        if self.now.plain {
            COPIED.set(None);
            return Some(blocks.iter().map(Block::text).collect::<Vec<_>>().join("\n"));
        }
        let words = words_of(&blocks);
        COPIED.set(Some((words.clone(), blocks)));
        Some(words)
    }

    /// Does it, and says whether the page is another one now.
    pub fn act(&mut self, act: Act, now: Instant) -> bool {
        let (formed, edits) = (std::mem::take(&mut self.formed), self.edits);
        // (Those leave the caret where it is, in sight or not.)
        if !matches!(act, Act::Tick(_) | Act::All | Act::Shut) {
            self.moves += 1;
        }
        match act {
            // In a plain text nothing has a look or is of a kind.
            Act::Dress(_) | Act::Make(_) | Act::Quote | Act::Tick(_) | Act::Pick(_) if self.now.plain => {}
            Act::Enter | Act::Break if self.now.plain => _ = self.change(None, now, Stand::new_line),
            Act::Deeper if self.now.plain => {
                let by = self.indent;
                self.change(None, now, |s| s.indent(by));
            }
            Act::Higher if self.now.plain => {
                let by = self.indent;
                self.change(None, now, |s| s.outdent(by));
            }
            Act::Type(words) => self.type_in(&words, now),
            Act::Enter => self.enter(now),
            Act::Break => {
                let heading = matches!(self.now.here().kind, Kind::Heading(_));
                if heading {
                    self.enter(now);
                } else {
                    self.change(None, now, |s| s.type_in("\n", None));
                }
            }
            Act::Erase { back: true, .. } if formed => {
                self.undo();
                self.future.clear();
            }
            Act::Erase { back, reach } => {
                // Letters go in one step; that a block goes, or loses what it is, is one of its own.
                let letters = if back { self.now.to.byte > 0 } else { self.now.to.byte < self.now.here().len() };
                let flow = (letters && self.marked().is_none()).then_some(Flow::Erasing);
                self.change(flow, now, |s| s.erase(back, reach));
            }
            Act::Step { back, reach, mark } => self.step(back, reach, mark),
            Act::To { at, mark } => {
                let at = self.now.place(at);
                self.now.to = at;
                if !mark {
                    self.now.from = at;
                }
                self.next = None;
            }
            Act::Mark { from, to } => {
                (self.now.from, self.now.to) = (self.now.place(from), self.now.place(to));
                self.next = None;
            }
            Act::All => {
                let last = self.now.blocks.len() - 1;
                self.now.from = self.now.place(At::default());
                self.now.to = At { block: last, byte: self.now.blocks[last].len() };
                self.next = None;
            }
            Act::Dress(mark) => self.dress(mark, now),
            Act::Make(kind) => _ = self.change(None, now, |s| s.make(&kind)),
            Act::Quote => _ = self.change(None, now, Stand::quote),
            Act::Deeper => _ = self.change(None, now, Stand::deeper),
            Act::Higher => _ = self.change(None, now, Stand::higher),
            Act::Tick(block) => {
                self.change(None, now, |s| {
                    if let Some(Block { kind: Kind::Todo(done), .. }) = s.blocks.get_mut(block).map(Arc::make_mut) {
                        *done = !*done;
                    }
                });
            }
            Act::Paste { text, plain } => self.paste(&text, plain, now),
            Act::Pick(command) => {
                if let (Some(slash), Some(command)) = (self.slash(), menu::COMMANDS.get(command)) {
                    self.change(None, now, |s| {
                        s.from = slash.at;
                        s.erase_marked();
                        match &command.kind {
                            Some(kind) => s.make(kind),
                            None => s.quote(),
                        }
                    });
                }
                self.slash = None;
            }
            Act::Shut => self.slash = None,
            Act::Undo => self.undo(),
            Act::Redo => {
                if let Some(stand) = self.future.pop() {
                    let now = std::mem::replace(&mut self.now, stand);
                    self.past.push(now);
                    self.stepped();
                }
            }
        }
        if self.slash.is_some() && self.slash().is_none() {
            self.slash = None;
        }
        edits != self.edits
    }

    fn undo(&mut self) {
        if let Some(stand) = self.past.pop() {
            let now = std::mem::replace(&mut self.now, stand);
            self.future.push(now);
            self.stepped();
        }
    }

    fn stepped(&mut self) {
        (self.flow, self.next) = (None, None);
        self.edits += 1;
    }

    /// Changes the page, as a step that can be taken back: one of its own, or with the ones
    /// before it in the same `flow`. Nothing happens to the steps when nothing changed.
    fn change(&mut self, flow: Option<Flow>, now: Instant, change: impl FnOnce(&mut Stand)) -> bool {
        let before = self.now.clone();
        change(&mut self.now);
        self.now.settle();
        if self.now.blocks == before.blocks {
            return false;
        }
        let with = |(f, since, at): (Flow, Instant, At)| Some(f) == flow && at == before.to && before.from == before.to && now.saturating_duration_since(since) < PAUSE;
        if !self.flow.is_some_and(with) {
            self.past.push(before);
            if self.past.len() > STEPS {
                self.past.remove(0);
            }
        }
        self.future.clear();
        self.flow = flow.map(|f| (f, now, self.now.to));
        self.next = None;
        self.edits += 1;
        true
    }

    // -------------------------------------------------------------- typing

    fn type_in(&mut self, words: &str, now: Instant) {
        let (at, text) = (self.now.to, self.now.here().text());
        let before = text[..at.byte].chars().next_back();
        let blank = words.chars().all(char::is_whitespace);
        if blank && !before.is_none_or(char::is_whitespace) {
            self.flow = None;
        }
        let look = self.next.take();
        let slash = words == "/" && self.marked().is_none() && before.is_none_or(char::is_whitespace);
        let plain = self.now.plain;
        self.change(Some(Flow::Typing), now, |s| {
            s.type_in(words, look);
            if blank && !plain {
                s.link(s.to.byte - words.len());
            }
        });
        let here = self.now.here();
        if plain || matches!(here.kind, Kind::Code(_)) || here.look_at(self.now.to.byte).code {
            return;
        }
        if slash {
            self.slash = Some(at);
        }
        self.form(now);
    }

    /// Signs that say what a block or some words are to be, as in Markdown, make them that and
    /// are gone.
    fn form(&mut self, now: Instant) {
        let At { block, byte } = self.now.to;
        let here = self.now.here();
        let text = here.text();
        if let Some(made) = begun(&text[..byte], &here.kind, text.len() == byte) {
            self.formed = self.change(None, now, |s| {
                s.at(At { block, byte: 0 });
                let here = Arc::make_mut(&mut s.blocks[block]);
                here.cut(0, byte);
                match made {
                    Some(Kind::Divider) => s.divide(),
                    Some(kind) => here.kind = kind,
                    None => here.quote = true,
                }
            });
        } else if let Some((open, sign, mark)) = closed(&text[..byte])
            && !here.within(open, byte).any(|(_, look)| look.code)
        {
            self.formed = self.change(None, now, |s| {
                let here = Arc::make_mut(&mut s.blocks[block]);
                here.cut(byte - sign, byte);
                here.dress(open + sign, byte - sign, |look| look.set(mark, true));
                here.cut(open, open + sign);
                s.at(At { block, byte: byte - 2 * sign });
            });
            let mut look = self.now.here().look_at(byte - 2 * sign);
            look.set(mark, false);
            self.next = Some(look);
        }
    }

    fn enter(&mut self, now: Instant) {
        let at = self.now.to;
        let here = self.now.here();
        let look = Look { code: false, link: None, ..self.next.clone().unwrap_or_else(|| here.look_at(at.byte)) };
        let language = here.text().strip_prefix("```").filter(|l| here.kind == Kind::Text && self.marked().is_none() && at.byte == here.len() && !l.contains(|c: char| c == '`' || c.is_whitespace())).map(str::to_owned);
        if let Some(language) = language {
            self.change(None, now, |s| {
                let here = Arc::make_mut(&mut s.blocks[at.block]);
                here.runs.clear();
                here.kind = Kind::Code(language);
                s.at(At { block: at.block, byte: 0 });
            });
            return;
        }
        let code = matches!(here.kind, Kind::Code(_));
        self.change(None, now, |s| {
            s.erase_marked();
            s.link(s.to.byte);
            s.enter();
        });
        if !code && look != Look::default() {
            self.next = Some(look);
        }
    }

    fn step(&mut self, back: bool, reach: Reach, mark: bool) {
        let (from, to) = self.now.ends();
        if !mark && from != to {
            self.now.at(if back { from } else { to });
            self.next = None;
            return;
        }
        let At { block, byte } = self.now.to;
        let text = self.now.here().text();
        if !back && !mark && byte == text.len() && self.next.is_none() {
            // Code at the end of a paragraph is left first, so that something else can follow it.
            let look = self.now.here().look_at(byte);
            if look.code {
                self.next = Some(Look { code: false, ..look });
                return;
            }
        }
        let beside = |k: &usize| self.now.blocks[*k].kind != Kind::Divider;
        let at = if back {
            if byte > 0 { At { block, byte: stride(&text, byte, back, reach) } } else { (0..block).rev().find(beside).map_or(self.now.to, |k| At { block: k, byte: self.now.blocks[k].len() }) }
        } else if byte < text.len() {
            At { block, byte: stride(&text, byte, back, reach) }
        } else {
            (block + 1..self.now.blocks.len()).find(beside).map_or(self.now.to, |k| At { block: k, byte: 0 })
        };
        self.now.to = at;
        if !mark {
            self.now.from = at;
        }
        self.next = None;
    }

    fn dress(&mut self, mark: Mark, now: Instant) {
        let Some((from, to)) = self.marked() else {
            let here = self.now.here();
            if !matches!(here.kind, Kind::Code(_)) {
                let mut look = self.next.clone().unwrap_or_else(|| here.look_at(self.now.to.byte));
                look.set(mark, !look.has(mark));
                self.next = Some(look);
            }
            return;
        };
        let spans: Vec<(usize, usize, usize)> = (from.block..=to.block)
            .filter(|k| !matches!(self.now.blocks[*k].kind, Kind::Code(_)))
            .map(|k| (k, if k == from.block { from.byte } else { 0 }, if k == to.block { to.byte } else { self.now.blocks[k].len() }))
            .collect();
        let all = spans.iter().all(|(k, a, b)| self.now.blocks[*k].within(*a, *b).all(|(text, look)| look.has(mark) || text.trim().is_empty()));
        self.change(None, now, |s| {
            for (k, a, b) in spans {
                Arc::make_mut(&mut s.blocks[k]).dress(a, b, |look| look.set(mark, !all));
            }
        });
    }

    fn paste(&mut self, text: &str, plain: bool, now: Instant) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if self.now.plain {
            self.change(None, now, |s| s.insert(lines(&text)));
            return;
        }
        let was = COPIED.with_borrow(|c| c.as_ref().filter(|(words, _)| *words == text).map(|(_, blocks)| blocks.clone()));
        let address = text.trim();
        let address = (markdown::address(address) == Some(address.len())).then(|| markdown::whole_address(address));
        let code = matches!(self.now.here().kind, Kind::Code(_));
        self.change(None, now, |s| {
            let (from, to) = s.ends();
            if plain || code {
                s.type_in(&text, None);
            } else if let Some(address) = address.filter(|_| from.block == to.block && from.byte < to.byte) {
                Arc::make_mut(&mut s.blocks[from.block]).dress(from.byte, to.byte, |look| look.link = Some(address.as_str().into()));
                s.at(to);
            } else {
                let mut blocks = was.unwrap_or_else(|| markdown::read(&text));
                if let ([Block { kind: Kind::Text, runs, .. }], false) = (&mut blocks[..], text.contains('\n')) {
                    // A few words: the blanks around them are meant.
                    if runs.iter().map(|r| r.text.len()).sum::<usize>() < text.len() {
                        *runs = markdown::inline(&text);
                    }
                }
                s.insert(blocks);
            }
        });
    }
}

/// The blocks of a plain text.
fn lines(text: &str) -> Vec<Block> {
    text.split('\n').map(|line| Block::new(Kind::Text, line.strip_suffix('\r').unwrap_or(line))).collect()
}

// ------------------------------------------------------------------ what typed signs say

/// The block that the signs before the caret begin. `Some(None)`: a quote. `alone`: nothing is
/// behind the caret.
fn begun(before: &str, kind: &Kind, alone: bool) -> Option<Option<Kind>> {
    let (text, item) = (*kind == Kind::Text, matches!(kind, Kind::Bullet | Kind::Number(_)));
    if before == "---" && text && alone {
        return Some(Some(Kind::Divider));
    }
    let sign = before.strip_suffix(' ')?;
    let heading = text || matches!(kind, Kind::Heading(_));
    let digits = sign.strip_suffix('.').filter(|d| (1..=9).contains(&d.len()) && d.bytes().all(|b| b.is_ascii_digit()));
    Some(Some(match sign {
        "#" if heading => Kind::Heading(1),
        "##" if heading => Kind::Heading(2),
        "###" if heading => Kind::Heading(3),
        "-" | "*" | "+" if text => Kind::Bullet,
        "[]" | "[ ]" if text || item => Kind::Todo(false),
        "[x]" | "[X]" if text || item => Kind::Todo(true),
        ">" if text => return Some(None),
        "***" | "___" if text && alone => Kind::Divider,
        _ if text && digits.is_some() => Kind::Number(digits?.parse().ok()?),
        _ if text && alone => Kind::Code(sign.strip_prefix("```").filter(|l| !l.contains(|c: char| c == '`' || c.is_whitespace()))?.to_owned()),
        _ => return None,
    }))
}

/// The words that the sign before the caret closes: where their opening sign stands, how long
/// each of the signs is, and what they say.
fn closed(before: &str) -> Option<(usize, usize, Mark)> {
    const SIGNS: [(&str, Mark); 6] = [("**", Mark::Bold), ("__", Mark::Bold), ("~~", Mark::Strike), ("*", Mark::Italic), ("_", Mark::Italic), ("`", Mark::Code)];
    SIGNS.iter().find_map(|(sign, mark)| {
        let inner = before.strip_suffix(sign)?;
        let open = inner.rfind(sign)?;
        let words = &inner[open + sign.len()..];
        let beside = inner[..open].chars().next_back();
        // (Of `**bold*` this is not the end yet.)
        let begins = if *mark == Mark::Code { beside != Some('`') } else { beside.is_none_or(|c| c.is_whitespace() || "([{\"'".contains(c)) };
        let own = sign.chars().next()?;
        (begins && !words.is_empty() && words.trim() == words && !words.contains(own) && !words.contains('\n')).then_some((open, sign.len(), *mark))
    })
}

/// A step of the caret within a text.
fn stride(text: &str, at: usize, back: bool, reach: Reach) -> usize {
    match (reach, back) {
        (Reach::Letter, true) => text[..at].grapheme_indices(true).next_back().map_or(0, |(i, _)| i),
        (Reach::Letter, false) => at + text[at..].graphemes(true).next().map_or(0, str::len),
        (Reach::Word, true) => text.unicode_word_indices().map(|(i, _)| i).take_while(|i| *i < at).last().unwrap_or(0),
        (Reach::Word, false) => text.unicode_word_indices().map(|(i, w)| i + w.len()).find(|end| *end > at).unwrap_or(text.len()),
    }
}

// ------------------------------------------------------------------ the page, changed

impl Stand {
    fn here(&self) -> &Block {
        &self.blocks[self.to.block]
    }

    fn ends(&self) -> (At, At) {
        (self.from.min(self.to), self.from.max(self.to))
    }

    /// The caret goes there, and nothing is marked.
    fn at(&mut self, at: At) {
        (self.from, self.to) = (at, at);
    }

    /// The nearest place where a caret can be.
    fn place(&self, at: At) -> At {
        let block = at.block.min(self.blocks.len() - 1);
        // There is always a paragraph behind a line.
        if self.blocks[block].kind == Kind::Divider {
            return self.place(At { block: block + 1, byte: 0 });
        }
        let text = self.blocks[block].text();
        let mut byte = if at.block > block { text.len() } else { at.byte.min(text.len()) };
        while !text.is_char_boundary(byte) {
            byte -= 1;
        }
        At { block, byte }
    }

    /// What holds for every page: nothing stands deeper than one under the item above it, code
    /// has no looks and a heading no second line, only the first of a list has a number of its
    /// own, and at the end there is a paragraph.
    fn settle(&mut self) {
        if self.plain {
            if self.blocks.is_empty() {
                self.blocks.push(Arc::new(Block::new(Kind::Text, "")));
            }
            (self.from, self.to) = (self.place(self.from), self.place(self.to));
            return;
        }
        let (mut most, mut bar) = (0, None);
        for block in &mut self.blocks {
            if !block.quote {
                // Nothing behind a quote stands under what is in it.
                most = bar.map_or(most, |bar: usize| most.min(bar));
            }
            let odd = match block.kind {
                Kind::Code(_) => block.runs.iter().any(|r| r.look != Look::default()),
                Kind::Heading(_) => block.runs.iter().any(|r| r.text.contains('\n')),
                Kind::Divider => !block.is_empty(),
                _ => false,
            };
            if odd || block.depth > most {
                let block = Arc::make_mut(block);
                block.depth = block.depth.min(most);
                match block.kind {
                    Kind::Code(_) => block.runs.iter_mut().for_each(|r| r.look = Look::default()),
                    Kind::Heading(_) => block.runs.iter_mut().for_each(|r| r.text = r.text.replace('\n', " ")),
                    Kind::Divider => block.runs.clear(),
                    _ => {}
                }
                block.tidy();
            }
            most = block.depth + usize::from(block.kind.is_item());
            bar = block.quote.then(|| bar.map_or(block.depth, |bar| bar.min(block.depth)));
        }
        for (i, (_, first)) in counted(&self.blocks).into_iter().enumerate() {
            if !first && matches!(self.blocks[i].kind, Kind::Number(n) if n != 1) {
                Arc::make_mut(&mut self.blocks[i]).kind = Kind::Number(1);
            }
        }
        if self.blocks.last().is_none_or(|b| b.kind != Kind::Text || b.depth > 0 || b.quote) {
            self.blocks.push(Arc::new(Block::new(Kind::Text, "")));
        }
        (self.from, self.to) = (self.place(self.from), self.place(self.to));
    }

    /// How deep block `i` can stand.
    fn most(&self, i: usize) -> usize {
        let Some(above) = i.checked_sub(1).map(|k| &self.blocks[k]) else { return 0 };
        let bar = bars(&self.blocks[..i]).pop().flatten().filter(|_| !self.blocks[i].quote);
        bar.unwrap_or(above.depth + usize::from(above.kind.is_item()))
    }

    /// The end of what stands under block `i`.
    fn under(&self, i: usize) -> usize {
        i + 1 + self.blocks[i + 1..].iter().take_while(|b| b.depth > self.blocks[i].depth).count()
    }

    /// The first and the last block that is marked, or has the caret. One of which only the
    /// beginning is reached is not meant.
    fn meant(&self) -> (usize, usize) {
        let (from, to) = self.ends();
        (from.block, if to.byte == 0 && to.block > from.block { to.block - 1 } else { to.block })
    }

    fn type_in(&mut self, words: &str, look: Option<Look>) {
        // What takes the place of something looks like it.
        let (from, to) = self.ends();
        let was = (from < to).then(|| self.blocks[from.block].within(from.byte, usize::MAX).next().map(|(_, look)| Look { link: None, ..look.clone() })).flatten();
        self.erase_marked();
        let At { block, byte } = self.to;
        let here = Arc::make_mut(&mut self.blocks[block]);
        let look = look.or(was).unwrap_or_else(|| here.look_at(byte));
        here.put(byte, vec![Run::new(words, look)]);
        self.at(At { block, byte: byte + words.len() });
    }

    /// The word that ends at byte `end` of the caret's block becomes a link, if it is an address.
    fn link(&mut self, end: usize) {
        let here = self.here();
        if matches!(here.kind, Kind::Code(_)) {
            return;
        }
        let text = here.text();
        let Some(before) = text.get(..end) else { return };
        let from = before.char_indices().rev().find(|(_, c)| c.is_whitespace() || matches!(c, '(' | '"' | '<')).map_or(0, |(i, c)| i + c.len_utf8());
        let Some(len) = markdown::address(&text[from..end]) else { return };
        if here.within(from, from + len).any(|(_, look)| look.code || look.link.is_some()) {
            return;
        }
        let address: Arc<str> = markdown::whole_address(&text[from..from + len]).into();
        Arc::make_mut(&mut self.blocks[self.to.block]).dress(from, from + len, |look| look.link = Some(address.clone()));
    }

    fn erase_marked(&mut self) {
        let (from, to) = self.ends();
        if from == to {
            return;
        }
        let whole = |s: &Stand| from == s.place(At::default()) && to == (At { block: s.blocks.len() - 1, byte: s.blocks[s.blocks.len() - 1].len() });
        if from.block < to.block && whole(self) {
            *self = Stand { plain: self.plain, blocks: vec![Arc::new(Block::new(Kind::Text, ""))], from: At::default(), to: At::default() };
            return;
        }
        if from.block == to.block {
            Arc::make_mut(&mut self.blocks[from.block]).cut(from.byte, to.byte);
        } else {
            let last = Arc::make_mut(&mut self.blocks[to.block]);
            let rest = last.cut(to.byte, usize::MAX);
            if from.byte == 0 && !rest.is_empty() {
                // The whole of the first one goes: what is left of the last one stays what it is.
                last.runs = rest;
                self.blocks.drain(from.block..to.block);
            } else {
                let first = Arc::make_mut(&mut self.blocks[from.block]);
                first.cut(from.byte, usize::MAX);
                first.put(from.byte, rest);
                self.blocks.drain(from.block + 1..=to.block);
            }
        }
        self.at(from);
    }

    fn enter(&mut self) {
        let At { block: i, byte } = self.to;
        let most = self.most(i);
        let here = Arc::make_mut(&mut self.blocks[i]);
        let len = here.len();
        if matches!(here.kind, Kind::Code(_)) {
            // The third line break at the end of code leaves it.
            if byte == len && here.text().ends_with("\n\n") {
                here.cut(len - 2, len);
                let next = Block { depth: here.depth, quote: here.quote, ..Block::new(Kind::Text, "") };
                self.blocks.insert(i + 1, Arc::new(next));
                self.at(At { block: i + 1, byte: 0 });
            } else {
                self.type_in("\n", Some(Look::default()));
            }
            return;
        }
        if len == 0 {
            if here.kind.is_item() {
                self.higher();
                return;
            }
            if here.depth > 0 {
                // An empty paragraph under an item: the next item.
                let depth = here.depth.min(most) - 1;
                let above = self.blocks[..i].iter().rfind(|b| b.depth == depth).map(|b| b.kind.next()).unwrap_or(Kind::Text);
                let here = Arc::make_mut(&mut self.blocks[i]);
                (here.kind, here.depth) = (above, depth);
                return;
            }
            if here.quote {
                here.quote = false;
                return;
            }
        }
        let rest = here.cut(byte, usize::MAX);
        let was = here.kind.clone();
        let next = match was {
            // At its beginning: what is there moves down as it is.
            Kind::Heading(_) if byte == 0 && len > 0 => std::mem::replace(&mut here.kind, Kind::Text),
            Kind::Todo(_) if byte == 0 && len > 0 => std::mem::replace(&mut here.kind, Kind::Todo(false)),
            Kind::Heading(_) if byte < len => was,
            _ => was.next(),
        };
        let next = Block { kind: next, depth: here.depth, quote: here.quote, runs: rest };
        self.blocks.insert(i + 1, Arc::new(next));
        self.at(At { block: i + 1, byte: 0 });
    }

    fn erase(&mut self, back: bool, reach: Reach) {
        if self.from != self.to {
            self.erase_marked();
            return;
        }
        let At { block: i, byte } = self.to;
        let text = self.here().text();
        if back && byte > 0 {
            let to = stride(&text, byte, back, reach);
            Arc::make_mut(&mut self.blocks[i]).cut(to, byte);
            self.at(At { block: i, byte: to });
        } else if back {
            self.join_above(i);
        } else if byte < text.len() {
            Arc::make_mut(&mut self.blocks[i]).cut(byte, stride(&text, byte, back, reach));
        } else if let Some(next) = self.blocks.get(i + 1) {
            if next.kind == Kind::Divider {
                self.blocks.remove(i + 1);
            } else if self.here().is_blank() {
                self.blocks.remove(i);
                self.at(At { block: i, byte: 0 });
            } else {
                self.join(i);
                self.at(At { block: i, byte });
            }
        }
    }

    /// The words of the block behind `i` go to the end of it.
    fn join(&mut self, i: usize) {
        let next = self.blocks.remove(i + 1);
        let here = Arc::make_mut(&mut self.blocks[i]);
        here.put(usize::MAX, next.runs.clone());
    }

    /// Backspace at the beginning of a block: first it loses what it is, then it joins the one
    /// above it.
    fn join_above(&mut self, i: usize) {
        let most = self.most(i);
        let above = i.checked_sub(1).map(|k| self.blocks[k].clone());
        let here = Arc::make_mut(&mut self.blocks[i]);
        if here.kind.is_item() {
            // The words stay where they are, as another paragraph of the item above.
            here.kind = Kind::Text;
            here.depth = (here.depth + 1).min(most);
            return;
        }
        match above {
            Some(above) if above.is_blank() && above.depth == here.depth => {
                self.blocks.remove(i - 1);
                self.at(At { block: i - 1, byte: 0 });
            }
            _ if here.kind != Kind::Text => here.kind = Kind::Text,
            Some(above) if here.quote && !above.quote => here.quote = false,
            None if here.quote => here.quote = false,
            Some(above) if above.kind == Kind::Divider => {
                self.blocks.remove(i - 1);
                self.at(At { block: i - 1, byte: 0 });
            }
            Some(above) => {
                self.join(i - 1);
                self.at(At { block: i - 1, byte: above.len() });
            }
            None => {}
        }
    }

    fn make(&mut self, kind: &Kind) {
        let (a, b) = self.meant();
        match kind {
            Kind::Divider => {
                if !self.here().is_blank() {
                    let here = Block { runs: vec![], kind: Kind::Text, ..self.here().clone() };
                    self.blocks.insert(self.to.block + 1, Arc::new(here));
                    self.at(At { block: self.to.block + 1, byte: 0 });
                }
                self.divide();
            }
            Kind::Code(_) if a < b && self.blocks[a..=b].iter().any(|b| !b.kind.is_like(kind)) => {
                // Several paragraphs are one piece of code.
                let text = self.blocks[a..=b].iter().map(|b| b.text()).collect::<Vec<_>>().join("\n");
                let first = Block { runs: vec![Run::new(text, Look::default())], kind: kind.clone(), ..(*self.blocks[a]).clone() };
                let end = At { block: a, byte: first.len() };
                self.blocks.splice(a..=b, [Arc::new(first)]);
                self.at(end);
            }
            _ => {
                let all = self.blocks[a..=b].iter().all(|b| b.kind.is_like(kind));
                for block in &mut self.blocks[a..=b] {
                    if block.kind != Kind::Divider {
                        Arc::make_mut(block).kind = if all { Kind::Text } else { kind.clone() };
                    }
                }
            }
        }
    }

    /// The caret's paragraph becomes a line, and the caret goes behind it.
    fn divide(&mut self) {
        let i = self.to.block;
        let here = Arc::make_mut(&mut self.blocks[i]);
        (here.kind, here.runs) = (Kind::Divider, vec![]);
        if i + 1 == self.blocks.len() {
            self.blocks.push(Arc::new(Block::new(Kind::Text, "")));
        }
        self.at(At { block: i + 1, byte: 0 });
    }

    /// The marked blocks go into a quote, or out of it, with what stands under them.
    fn quote(&mut self) {
        let (a, b) = self.meant();
        let all = self.blocks[a..=b].iter().all(|b| b.quote);
        let end = self.under(b);
        for block in &mut self.blocks[a..end] {
            Arc::make_mut(block).quote = !all;
        }
    }

    fn deeper(&mut self) {
        let (a, b) = self.meant();
        if a == b && matches!(self.blocks[a].kind, Kind::Code(_)) {
            self.type_in("    ", Some(Look::default()));
            return;
        }
        if self.blocks[a].kind.is_item() && self.most(a) > self.blocks[a].depth {
            for i in a..self.under(b) {
                Arc::make_mut(&mut self.blocks[i]).depth += 1;
            }
        }
    }

    fn higher(&mut self) {
        let (a, b) = self.meant();
        for i in a..self.under(b) {
            let block = Arc::make_mut(&mut self.blocks[i]);
            if block.depth > 0 {
                block.depth -= 1;
            } else if block.kind.is_item() {
                block.kind = Kind::Text;
            }
        }
    }

    /// Another line in a plain text, as far in as the one before it.
    fn new_line(&mut self) {
        self.erase_marked();
        let At { block: i, byte } = self.to;
        let here = Arc::make_mut(&mut self.blocks[i]);
        let rest = here.cut(byte, usize::MAX);
        let before = here.text();
        let blanks = &before[..before.len() - before.trim_start_matches([' ', '\t']).len()];
        let mut next = Block::of(Kind::Text, rest);
        next.put(0, vec![Run::new(blanks, Look::default())]);
        self.blocks.insert(i + 1, Arc::new(next));
        self.at(At { block: i + 1, byte: blanks.len() });
    }

    /// The marked lines go further in. Without any, blanks come where the caret is.
    fn indent(&mut self, by: &str) {
        let ((a, b), (from, to)) = (self.meant(), self.ends());
        if from.block == to.block {
            self.type_in(&by[..by.len() - self.here().text()[..from.byte].chars().count() % by.len()], None);
            return;
        }
        for block in self.blocks[a..=b].iter_mut().filter(|block| !block.is_empty()) {
            Arc::make_mut(block).put(0, vec![Run::new(by, Look::default())]);
        }
        self.shift(a, b, |byte| byte + by.len());
    }

    /// And back out: at most as far as that, or one tab.
    fn outdent(&mut self, by: &str) {
        let (a, b) = self.meant();
        let most = if by == "\t" { 4 } else { by.len() };
        for i in a..=b {
            let text = self.blocks[i].text();
            let blanks = if text.starts_with('\t') { 1 } else { text.bytes().take(most).take_while(|b| *b == b' ').count() };
            if blanks > 0 {
                Arc::make_mut(&mut self.blocks[i]).cut(0, blanks);
                self.shift(i, i, |byte| byte.saturating_sub(blanks));
            }
        }
    }

    /// The caret and the other end of what is marked stay at their letters while something
    /// happens to the beginning of these lines. The beginning of a line is no letter.
    fn shift(&mut self, a: usize, b: usize, to: impl Fn(usize) -> usize) {
        for end in [&mut self.from, &mut self.to] {
            if (a..=b).contains(&end.block) && end.byte > 0 {
                end.byte = to(end.byte);
            }
        }
    }

    /// What lies between two places, as blocks. Words out of the middle of one are only words.
    fn part(&self, from: At, to: At) -> Vec<Block> {
        let mut blocks: Vec<Block> = self.blocks[from.block..=to.block].iter().map(|b| (**b).clone()).collect();
        let last = blocks.len() - 1;
        blocks[last].cut(to.byte, usize::MAX);
        blocks[0].cut(0, from.byte);
        if last == 0 && (from.byte > 0 || to.byte < self.blocks[from.block].len()) && !matches!(blocks[0].kind, Kind::Code(_)) {
            blocks[0].kind = Kind::Text;
        }
        let least = blocks.iter().map(|b| b.depth).min().unwrap_or(0);
        for block in &mut blocks {
            block.depth -= least;
        }
        blocks
    }

    /// Puts blocks in the place of what is marked. The first joins the words before the caret
    /// when it is only words, and the words behind the caret follow the last one.
    fn insert(&mut self, blocks: Vec<Block>) {
        self.erase_marked();
        let At { block: i, byte } = self.to;
        let here = Arc::make_mut(&mut self.blocks[i]);
        let rest = here.cut(byte, usize::MAX);
        let (depth, quote) = (here.depth, here.quote);
        let mut blocks = blocks.into_iter().map(|b| Block { depth: b.depth + depth, quote: b.quote || quote, ..b }).peekable();
        let mut last = i;
        if let Some(first) = blocks.next_if(|first| here.is_empty() || first.kind == Kind::Text) {
            if first.kind == Kind::Text {
                here.put(byte, first.runs);
            } else {
                *here = first;
            }
        }
        for block in blocks {
            last += 1;
            self.blocks.insert(last, Arc::new(block));
        }
        let end = self.blocks[last].len();
        if !rest.is_empty() {
            if matches!(self.blocks[last].kind, Kind::Code(_) | Kind::Divider) {
                last += 1;
                self.blocks.insert(last, Arc::new(Block { depth, quote, ..Block::of(Kind::Text, rest) }));
                self.at(At { block: last, byte: 0 });
                return;
            }
            Arc::make_mut(&mut self.blocks[last]).put(end, rest);
        }
        self.at(At { block: last, byte: end });
    }
}

/// Blocks as plain words for other programs: lists with their signs, everything else as it reads.
pub fn words_of<B: Borrow<Block>>(blocks: &[B]) -> String {
    let numbers = numbers(blocks);
    let mut out = String::new();
    for (i, block) in blocks.iter().enumerate() {
        let block = block.borrow();
        let sign = match block.kind {
            Kind::Bullet => "- ".to_owned(),
            Kind::Number(_) => format!("{}. ", numbers[i]),
            Kind::Todo(done) => format!("[{}] ", if done { "x" } else { " " }),
            Kind::Divider => "---".to_owned(),
            _ => String::new(),
        };
        if i > 0 {
            out.push_str(if block.kind.is_item() && blocks[i - 1].borrow().kind.is_item() { "\n" } else { "\n\n" });
        }
        let sign = if blocks.len() == 1 { "" } else { &sign };
        let pad = "  ".repeat(block.depth);
        out.push_str(&format!("{pad}{sign}{}", block.text().replace('\n', &format!("\n{pad}{}", " ".repeat(sign.len())))));
    }
    out
}
