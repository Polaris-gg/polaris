//! The rows a diff is shown in, and where each stands.

use super::*;

/// One row of a file, under its head.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Row {
    /// Lines that stayed and are left out, above a hunk or after the last one.
    Gap { hunk: u32, lines: u32 },
    /// A line, in one column with those of the other side.
    Line { hunk: u32, at: u32 },
    /// What was there and what is there now, beside each other.
    Pair { hunk: u32, old: u32, new: u32 },
    /// The file ends after the line above, on these sides, without a line break.
    End { old: bool, new: bool },
    /// What there is to say in place of lines.
    Words(&'static str),
    /// Something that stands between the lines ([`Note`]): which one.
    Note(u32),
}

/// Why a file has no lines to show.
pub(super) fn why_empty(file: &FileDiff) -> &'static str {
    match file {
        FileDiff { part: Part::None, .. } => "Loading\u{2026}",
        FileDiff { part: Part::Lost, .. } => "This file could not be read.",
        FileDiff { binary: true, .. } => "This is not a text file.",
        FileDiff { kind: Kind::Renamed, .. } => "Its name changed, nothing in it did.",
        FileDiff { mode: true, .. } => "Only its permissions changed.",
        _ => "This file is empty.",
    }
}

pub(super) fn rows(file: &FileDiff, split: bool) -> Vec<Row> {
    if file.hunks.is_empty() {
        return vec![Row::Words(why_empty(file))];
    }
    let mut out = vec![];
    let mut next = 1;
    for (h, hunk) in file.hunks.iter().enumerate() {
        let start = hunk.start().1;
        if start > next {
            out.push(Row::Gap { hunk: h as u32, lines: (start - next) as u32 });
        }
        next = hunk.end().1;
        if split {
            pairs(h as u32, hunk, &mut out);
            continue;
        }
        for (at, line) in hunk.lines.iter().enumerate() {
            out.push(Row::Line { hunk: h as u32, at: at as u32 });
            if line.last {
                out.push(Row::End { old: line.side != Side::New, new: line.side != Side::Old });
            }
        }
    }
    if let Some(all) = file.lines.filter(|all| *all >= next) {
        out.push(Row::Gap { hunk: file.hunks.len() as u32, lines: (all + 1 - next) as u32 });
    }
    if file.part == Part::Some {
        out.push(Row::Words("This file is too long to show in full. The numbers above count all of it."));
    }
    out
}

/// The rows of a hunk with both sides beside each other: lines that went away stand beside those
/// that came for them.
pub(super) fn pairs(h: u32, hunk: &Hunk, out: &mut Vec<Row>) {
    let lines = &hunk.lines;
    let run = |from: usize, side: Side| from + lines[from..].iter().take_while(|l| l.side == side).count();
    let mut at = 0;
    while at < lines.len() {
        let (old, new) = match lines[at].side {
            Side::Both => (at..at + 1, at..at + 1),
            _ => {
                let middle = run(at, Side::Old);
                (at..middle, middle..run(middle, Side::New))
            }
        };
        for i in 0..old.len().max(new.len()) {
            let line = |of: &std::ops::Range<usize>| (i < of.len()).then_some(of.start + i);
            let (a, b) = (line(&old), line(&new));
            out.push(Row::Pair { hunk: h, old: a.map_or(NONE, |a| a as u32), new: b.map_or(NONE, |b| b as u32) });
            let ends = |at: Option<usize>| at.is_some_and(|at| lines[at].last);
            if ends(a) || ends(b) {
                out.push(Row::End { old: ends(a), new: ends(b) });
            }
        }
        at = old.end.max(new.end);
    }
}

/// Sizes in pixels at the text size of the settings.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Sizes {
    pub(super) head: f32,
    pub(super) row: f32,
    pub(super) gap: f32,
    /// Free under a file's last line.
    pub(super) foot: f32,
    pub(super) code: f32,
    /// What a sign of the code font takes.
    pub(super) cell: f32,
}

impl Sizes {
    pub(super) fn new(t: Tokens, font: Font, bare: bool) -> Sizes {
        let code = t.s(13.0);
        let ten = Paragraph::with_text(content("0000000000", code, code * 1.5, font));
        Sizes { head: if bare { 0.0 } else { t.s(32.0) }, row: t.s(20.0), gap: t.s(24.0), foot: 8.0, code, cell: ten.min_bounds().width / 10.0 }
    }
}

/// A side by side view has two of them, any other one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Column {
    pub(super) x: f32,
    pub(super) width: f32,
    /// Where the numbers end, and where the code begins.
    pub(super) numbers: f32,
    pub(super) code: f32,
}

/// Page between the numbers and the code.
pub(super) const SEAM: f32 = 2.0;

impl Column {
    /// How much room a row of code has.
    pub(super) fn room(&self, cell: f32) -> f32 {
        self.x + self.width - self.code - cell
    }
}

pub(super) fn columns(split: bool, width: f32, digits: usize, cell: f32) -> ([Column; 2], usize) {
    let one = |x: f32, width: f32| {
        let numbers = x + (3 + digits) as f32 * cell;
        Column { x, width, numbers, code: numbers + SEAM + cell }
    };
    if !split {
        return ([one(0.0, width); 2], 1);
    }
    let half = (width / 2.0).floor();
    ([one(0.0, half - 1.0), one(half + 1.0, width - half - 1.0)], 2)
}

/// Where a file stands in the view.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Placed {
    pub(super) top: f32,
    pub(super) bottom: f32,
    /// None while it is closed.
    pub(super) rows: Vec<Row>,
    /// Where each row begins under the head, and where the last one ends.
    pub(super) tops: Vec<f32>,
    /// Of its longest line number.
    pub(super) digits: usize,
    /// The cells of its longest line in each column, when nothing breaks them.
    pub(super) wide: [usize; 2],
}

/// Of the longest line number in a file.
pub(super) fn digits(file: &FileDiff) -> usize {
    let last = file.hunks.last().map_or((0, 0), Hunk::end);
    last.0.max(last.1).saturating_sub(1).max(file.lines.unwrap_or(0)).to_string().len().max(3)
}

/// `notes`: those of this file, with the line of each and how tall it is.
#[allow(clippy::too_many_arguments)]
pub(super) fn place(file: &FileDiff, open: bool, top: f32, s: &Sizes, split: bool, wrap: bool, width: f32, notes: &[(usize, remark::Spot, f32)]) -> Placed {
    let mut placed = Placed { top, bottom: top + s.head, ..Placed::default() };
    if !open {
        return placed;
    }
    placed.rows = rows(file, split);
    if !notes.is_empty() {
        let at: Vec<_> = notes.iter().map(|(note, at, _)| (*note, *at)).collect();
        placed.rows = notes::with_notes(placed.rows, file, split, &at);
    }
    placed.digits = digits(file);
    let (columns, count) = columns(split, width, placed.digits, s.cell);
    let room = columns.map(|c| cells_in(c.room(s.cell), s.cell));
    let mut y = 0.0;
    placed.tops.reserve(placed.rows.len() + 1);
    for row in &placed.rows {
        placed.tops.push(y);
        y += match row {
            Row::Gap { .. } => s.gap,
            Row::End { .. } | Row::Words(_) => s.row,
            Row::Note(which) => notes.iter().find(|(note, ..)| *note == *which as usize).map_or(0.0, |(.., height)| *height),
            Row::Line { .. } | Row::Pair { .. } => {
                let mut most = 1;
                for (c, room) in room.iter().enumerate().take(count) {
                    let Some(line) = line_in(file, *row, split, c) else { continue };
                    if wrap {
                        most = most.max(grid::breaks(&line.text, *room).len() + 1);
                    } else {
                        placed.wide[c] = placed.wide[c].max(grid::width(&line.text));
                    }
                }
                most as f32 * s.row
            }
        };
    }
    placed.tops.push(y);
    placed.bottom += y + s.foot;
    placed
}

pub(super) fn cells_in(room: f32, cell: f32) -> usize {
    ((room / cell + 0.01).floor() as usize).max(8)
}

/// The line that a row has in a column.
pub(super) fn line_in(file: &FileDiff, row: Row, split: bool, column: usize) -> Option<&Line> {
    let (hunk, at) = match row {
        Row::Line { hunk, at } => (hunk, at),
        Row::Pair { hunk, old, new } if split => (hunk, if column == 0 { old } else { new }),
        _ => return None,
    };
    file.hunks.get(hunk as usize)?.lines.get(at as usize)
}
