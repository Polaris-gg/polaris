//! The words of a line, colored and shaped.

use super::*;

/// What a place in a column stands on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Tone {
    Page,
    Added,
    Deleted,
    /// Nothing on this side.
    Empty,
}

pub(super) fn tone(file: &FileDiff, row: Row, split: bool, column: usize) -> Tone {
    match row {
        Row::Gap { .. } | Row::Words(_) | Row::Note(_) => Tone::Page,
        Row::End { old, new } if split => if [old, new][column] { Tone::Page } else { Tone::Empty },
        Row::End { old: true, new: false } => Tone::Deleted,
        Row::End { old: false, new: true } => Tone::Added,
        Row::End { .. } => Tone::Page,
        Row::Line { .. } | Row::Pair { .. } => match line_in(file, row, split, column).map(|l| l.side) {
            Some(Side::Both) => Tone::Page,
            Some(Side::Old) => Tone::Deleted,
            Some(Side::New) => Tone::Added,
            None => Tone::Empty,
        },
    }
}

/// How many lines are colored at a time, and from how many lines above them on a comment that is
/// still open is noticed.
pub(super) const CHUNK: usize = 1000;

pub(super) const ABOVE: usize = 200;

/// A longer line stays in one color.
pub(super) const LONG: usize = 5000;

/// Where each run of one kind ends in a line.
pub(super) type Runs = Vec<(usize, code::Kind)>;

/// The runs in `CHUNK` lines of one side of a hunk.
pub(super) fn runs_of(hunk: &Hunk, language: &str, old: bool, chunk: usize) -> Vec<Runs> {
    let other = if old { Side::New } else { Side::Old };
    let from = (chunk * CHUNK).saturating_sub(ABOVE);
    let above = chunk * CHUNK - from;
    let mut text = String::new();
    for line in hunk.lines.iter().filter(|l| l.side != other).skip(from).take(above + CHUNK) {
        if line.text.len() <= LONG {
            text.push_str(&line.text);
        }
        text.push('\n');
    }
    let ends = |runs: Vec<(&str, code::Kind)>| {
        let mut end = 0;
        runs.into_iter().map(|(part, kind)| { end += part.len(); (end, kind) }).collect()
    };
    code::lines(language, &text).into_iter().skip(above).map(ends).collect()
}

/// `content` in one line, from its top left corner on.
pub(super) fn content<C>(content: C, size: f32, line: f32, font: Font) -> text::Text<C, Font> {
    text::Text {
        content,
        bounds: Size::INFINITE,
        size: Pixels(size),
        line_height: LineHeight::Absolute(Pixels(line)),
        font,
        align_x: text::Alignment::Default,
        align_y: alignment::Vertical::Top,
        shaping: Shaping::Advanced,
        wrapping: Wrapping::None,
    }
}

/// What was shaped for the rows in sight. The renderer only borrows it, so it has to be there
/// until the frame is on the screen.
#[derive(Default)]
pub(super) struct Shaped {
    pub(super) frame: u64,
    pub(super) code: HashMap<Place, (Paragraph, u64)>,
    pub(super) words: HashMap<(String, u32, bool), (Paragraph, u64)>,
    pub(super) breaks: HashMap<(usize, usize, usize), Rc<Vec<usize>>>,
    pub(super) runs: HashMap<(usize, usize, bool, usize), Rc<Vec<Runs>>>,
    /// The colors that are in the code.
    pub(super) look: Option<(bool, Color, Font)>,
}

impl Shaped {
    /// The rows are others now.
    pub(super) fn forget(&mut self) {
        self.code.clear();
        self.breaks.clear();
        self.runs.clear();
    }

    pub(super) fn words(&mut self, words: &str, size: f32, line: f32, mono: bool) -> Paragraph {
        let font = if mono { uifont::code_font() } else { uifont::current() };
        let frame = self.frame;
        let (p, used) = self.words.entry((words.to_owned(), size.to_bits(), mono)).or_insert_with(|| (Paragraph::with_text(content(words, size, line, font)), frame));
        *used = frame;
        p.clone()
    }

    /// Lets go of what has been out of sight for a while.
    pub(super) fn sweep(&mut self) {
        let frame = self.frame;
        if self.code.len() > 600 {
            self.code.retain(|_, (_, used)| *used == frame);
            self.breaks.clear();
        }
        if self.words.len() > 1200 {
            self.words.retain(|_, (_, used)| *used == frame);
        }
    }
}
