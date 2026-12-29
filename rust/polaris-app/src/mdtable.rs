//! Tables in replies, laid out as the web lays them out: as wide as the reply, every column as
//! wide as its content asks, a hairline under every row (`.chat-markdown table`).
//!
//! iced's Markdown keeps a table's cells to itself, so a reply's tables are read a second time
//! here, from its text. The viewer matches them to iced's by their headers; a table this reading
//! missed is drawn iced's own way.

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay};
use iced::widget::markdown;
use iced::{Border, Color, Element, Event, Length, Point, Rectangle, Shadow, Size, Vector, mouse};

/// How a column's cells sit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// A table as its Markdown says it: cells are still text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Raw {
    pub align: Vec<Align>,
    pub head: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// The table's own lines.
    pub source: String,
}

/// A table of a reply, its cells parsed.
#[derive(Debug)]
pub struct Table {
    pub align: Vec<Align>,
    pub head: Vec<markdown::Content>,
    pub rows: Vec<Vec<markdown::Content>>,
    /// The header's cells as plain words: what tells this table from the reply's others.
    pub titles: Vec<String>,
    pub source: String,
}

/// What a cell's Markdown starts with, so that a cell holding `#` or `1.` stays a cell and does
/// not become a heading or a list: a word joiner, which has no width.
const LEAD: char = '\u{2060}';

impl Table {
    fn of(raw: Raw) -> Table {
        let cell = |s: &String| markdown::Content::parse(&format!("{LEAD}{s}"));
        Table { head: raw.head.iter().map(cell).collect(), rows: raw.rows.iter().map(|r| r.iter().map(cell).collect()).collect(), titles: raw.head.iter().map(|s| unmarked(s)).collect(), align: raw.align, source: raw.source }
    }

    /// The table as comma-separated values, cells as the reader sees them.
    pub fn csv(&self) -> String {
        let cell = |c: &markdown::Content| {
            let words = plain(c.items());
            if words.contains([',', '"', '\n']) { format!("\"{}\"", words.replace('"', "\"\"")) } else { words }
        };
        let line = |cells: &[markdown::Content]| cells.iter().map(cell).collect::<Vec<_>>().join(",");
        std::iter::once(line(&self.head)).chain(self.rows.iter().map(|r| line(r))).collect::<Vec<_>>().join("\n")
    }
}

/// The tables of `text`; `old` gives back the ones that did not change, so a reply that is still
/// arriving parses only the table that grows.
pub fn tables(text: &str, old: Vec<Table>) -> Vec<Table> {
    if !text.contains('|') {
        return Vec::new();
    }
    let mut old: Vec<Option<Table>> = old.into_iter().map(Some).collect();
    scan(text)
        .into_iter()
        .map(|raw| match old.iter_mut().find(|t| t.as_ref().is_some_and(|t| t.source == raw.source)) {
            Some(kept) => kept.take().unwrap_or_else(|| Table::of(raw)),
            None => Table::of(raw),
        })
        .collect()
}

/// The words of Markdown items, without their marks.
pub fn plain(items: &[markdown::Item]) -> String {
    fn read(items: &[markdown::Item], out: &mut Vec<String>) {
        use markdown::{Bullet, Item};
        let style = markdown::Style::from_palette(iced::Theme::Dark.palette());
        for item in items {
            match item {
                Item::Paragraph(text) | Item::Heading(_, text) => out.push(text.spans(style).iter().map(|span| span.text.as_ref()).collect()),
                Item::CodeBlock { code, .. } => out.push(code.clone()),
                Item::Quote(items) => read(items, out),
                Item::List { bullets, .. } => bullets.iter().for_each(|(Bullet::Point { items } | Bullet::Task { items, .. })| read(items, out)),
                _ => {}
            }
        }
    }
    let mut out = vec![];
    read(items, &mut out);
    out.join(" ").replace(crate::html::BREAK, "\n").trim_start_matches(LEAD).trim().to_owned()
}

/// A cell's words without the marks of emphasis, code and links: close to what is shown.
fn unmarked(cell: &str) -> String {
    plain(markdown::Content::parse(&format!("{LEAD}{cell}")).items())
}

/// A line without what a quote put before it, and whether one did.
fn bare(line: &str) -> (&str, bool) {
    let mut s = line.trim_start();
    let mut quoted = false;
    while let Some(rest) = s.strip_prefix('>') {
        s = rest.trim_start();
        quoted = true;
    }
    (s.trim_end(), quoted)
}

/// The cells of a row: cut at every `|` that is not escaped. Pipes at the ends are the frame.
fn cells(row: &str) -> Vec<String> {
    let row = row.trim();
    let row = row.strip_prefix('|').unwrap_or(row);
    let row = if row.ends_with('|') && !row.ends_with("\\|") { &row[..row.len() - 1] } else { row };
    let mut out = vec![String::new()];
    let mut chars = row.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                chars.next();
                out.last_mut().expect("never empty").push('|');
            }
            '|' => out.push(String::new()),
            c => out.last_mut().expect("never empty").push(c),
        }
    }
    out.into_iter().map(|c| c.trim().to_owned()).collect()
}

/// The row under a header: `---`, `:--`, `:-:` or `--:` for every column.
fn delimiter(row: &str) -> Option<Vec<Align>> {
    if !row.contains('-') || !row.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t')) {
        return None;
    }
    cells(row)
        .iter()
        .map(|c| {
            let dashes = c.trim_matches(':');
            if dashes.is_empty() || !dashes.chars().all(|x| x == '-') {
                return None;
            }
            Some(match (c.starts_with(':'), c.ends_with(':')) {
                (true, true) => Align::Center,
                (false, true) => Align::Right,
                _ => Align::Left,
            })
        })
        .collect()
}

/// A line that starts something else than a table row.
fn other_block(line: &str) -> bool {
    let marker = |s: &str| s.starts_with("- ") || s.starts_with("* ") || s.starts_with("+ ") || s.split_once(['.', ')']).is_some_and(|(n, rest)| !n.is_empty() && n.len() < 10 && n.chars().all(|c| c.is_ascii_digit()) && rest.starts_with(' '));
    line.starts_with('#') || line.starts_with("```") || line.starts_with("~~~") || (!line.starts_with('|') && marker(line))
}

/// Every table in `text` that is not inside a code fence.
pub fn scan(text: &str) -> Vec<Raw> {
    let lines: Vec<(&str, bool)> = text.lines().map(bare).collect();
    let mut out = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut i = 0;
    while i < lines.len() {
        let (line, quoted) = lines[i];
        let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'));
        let run = mark.map_or(0, |m| line.chars().take_while(|c| *c == m).count());
        match fence {
            Some((m, len)) => {
                if mark == Some(m) && run >= len && line.chars().all(|c| c == m) {
                    fence = None;
                }
                i += 1;
                continue;
            }
            None if run >= 3 => {
                fence = mark.map(|m| (m, run));
                i += 1;
                continue;
            }
            None => {}
        }
        let head = cells(line);
        let align = lines.get(i + 1).filter(|next| next.1 == quoted && line.contains('|')).and_then(|next| delimiter(next.0)).filter(|a| a.len() == head.len());
        let Some(align) = align else {
            i += 1;
            continue;
        };
        let mut rows = Vec::new();
        let mut j = i + 2;
        while j < lines.len() && !lines[j].0.is_empty() && lines[j].1 == quoted && !other_block(lines[j].0) {
            let mut row = cells(lines[j].0);
            row.resize(head.len(), String::new());
            rows.push(row);
            j += 1;
        }
        let source = lines[i..j].iter().map(|l| l.0).collect::<Vec<_>>().join("\n");
        out.push(Raw { align, head, rows, source });
        i = j;
    }
    out
}

/// The widths of a table's columns: what each asks for, stretched in proportion when together
/// they need less than `width` (a browser's automatic table layout).
pub fn spread(natural: &[f32], width: f32) -> Vec<f32> {
    let total: f32 = natural.iter().sum();
    if total <= 0.0 {
        return vec![width / natural.len().max(1) as f32; natural.len()];
    }
    if total >= width {
        return natural.to_vec();
    }
    natural.iter().map(|w| w * width / total).collect()
}

/// How wide the table is with columns of these widths. Those that share out `width` may come to a
/// hair more than it, and that is nothing to scroll.
fn across(columns: &[f32], width: f32) -> f32 {
    let all: f32 = columns.iter().sum();
    if (all - width).abs() < 0.5 { width } else { all }
}

/// Cells in rows of `columns`, each column as wide as its widest cell, a line under every row.
pub struct Grid<'a, M, T, R> {
    cells: Vec<Element<'a, M, T, R>>,
    columns: usize,
    width: f32,
    /// The widest a cell of the header, and a cell under it, may ask to be.
    caps: (f32, f32),
    line: Color,
}

/// `cells` row by row, the header first; the table is at least `width` wide.
pub fn grid<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(cells: Vec<Element<'a, M, T, R>>, columns: usize, width: f32, caps: (f32, f32), line: Color) -> Element<'a, M, T, R> {
    Element::new(Grid { cells, columns: columns.max(1), width, caps, line })
}

impl<M, T, R: iced::advanced::Renderer> Widget<M, T, R> for Grid<'_, M, T, R> {
    fn children(&self) -> Vec<Tree> {
        self.cells.iter().map(|c| Tree::new(c)).collect()
    }
    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.cells);
    }
    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }
    fn layout(&mut self, tree: &mut Tree, renderer: &R, _: &layout::Limits) -> layout::Node {
        let cols = self.columns;
        // What every cell would take, left to itself.
        let mut natural = vec![0.0f32; cols];
        for (k, (cell, state)) in self.cells.iter_mut().zip(&mut tree.children).enumerate() {
            let cap = if k < cols { self.caps.0 } else { self.caps.1 };
            let node = cell.as_widget_mut().layout(state, renderer, &layout::Limits::new(Size::ZERO, Size::new(cap, f32::INFINITY)));
            natural[k % cols] = natural[k % cols].max(node.size().width);
        }
        let widths = spread(&natural, self.width);
        // Every cell at its column's width; a row is as tall as its tallest cell, plus its line.
        let mut nodes = Vec::with_capacity(self.cells.len());
        let mut y = 0.0;
        for from in (0..self.cells.len()).step_by(cols) {
            let to = (from + cols).min(self.cells.len());
            let row: Vec<layout::Node> =
                (from..to).map(|k| self.cells[k].as_widget_mut().layout(&mut tree.children[k], renderer, &layout::Limits::new(Size::new(widths[k - from], 0.0), Size::new(widths[k - from], f32::INFINITY)))).collect();
            let height = row.iter().map(|n| n.size().height).fold(0.0, f32::max);
            let mut x = 0.0;
            for (j, node) in row.into_iter().enumerate() {
                let down = (height - node.size().height) / 2.0;
                nodes.push(node.move_to(Point::new(x, y + down)));
                x += widths[j];
            }
            y += height + 1.0;
        }
        layout::Node::with_children(Size::new(across(&widths, self.width), y), nodes)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &R, op: &mut dyn Operation) {
        op.container(None, layout.bounds());
        op.traverse(&mut |op| {
            self.cells.iter_mut().zip(&mut tree.children).zip(layout.children()).for_each(|((cell, state), layout)| cell.as_widget_mut().operate(state, layout, renderer, op));
        });
    }
    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &R, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, M>, viewport: &Rectangle) {
        for ((cell, state), layout) in self.cells.iter_mut().zip(&mut tree.children).zip(layout.children()) {
            cell.as_widget_mut().update(state, event, layout, cursor, renderer, clipboard, shell, viewport);
        }
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &R) -> mouse::Interaction {
        self.cells.iter().zip(&tree.children).zip(layout.children()).map(|((cell, state), layout)| cell.as_widget().mouse_interaction(state, layout, cursor, viewport, renderer)).max().unwrap_or_default()
    }
    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, renderer: &R, viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, M, T, R>> {
        overlay::from_children(&mut self.cells, tree, layout, renderer, viewport, translation)
    }
    fn draw(&self, tree: &Tree, renderer: &mut R, theme: &T, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let bounds = layout.bounds();
        let at: Vec<Layout<'_>> = layout.children().collect();
        for from in (0..self.cells.len()).step_by(self.columns) {
            let to = (from + self.columns).min(self.cells.len());
            // Cells are centered on the tallest of their row, which ends where the row does.
            let mut foot = bounds.y;
            for k in from..to {
                self.cells[k].as_widget().draw(&tree.children[k], renderer, theme, style, at[k], cursor, viewport);
                foot = foot.max(at[k].bounds().y + at[k].bounds().height);
            }
            renderer.fill_quad(Quad { bounds: Rectangle { x: bounds.x, y: foot, width: bounds.width, height: 1.0 }, border: Border::default(), shadow: Shadow::default(), snap: true }, self.line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_is_read_from_its_markdown() {
        let text = "Before\n\n| Case | What **happens** |\n| :-- | --: |\n| a \\| b | `x` |\n| short |\n\nAfter";
        let found = scan(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].head, ["Case", "What **happens**"]);
        assert_eq!(found[0].align, [Align::Left, Align::Right]);
        assert_eq!(found[0].rows, [vec!["a | b".to_owned(), "`x`".to_owned()], vec!["short".to_owned(), String::new()]], "an escaped pipe stays in its cell; a short row is filled up");
        assert_eq!(found[0].source, "| Case | What **happens** |\n| :-- | --: |\n| a \\| b | `x` |\n| short |");
    }

    #[test]
    fn only_real_tables_are_found() {
        // Inside a fence it is code.
        assert!(scan("```\n| a | b |\n| - | - |\n```").is_empty());
        // The header and the row under it must agree on the columns.
        assert!(scan("| a | b |\n| - |").is_empty());
        // A rule under a paragraph is no table.
        assert!(scan("a\n---").is_empty());
        // Two in a row, the second in a quote; a heading ends the first.
        let found = scan("a | b\n--|--\n1 | 2\n# Next\n> | c |\n> |---|\n> | 3 |");
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].rows.len(), found[1].head.clone(), found[1].rows.clone()), (1, vec!["c".to_owned()], vec![vec!["3".to_owned()]]));
    }

    #[test]
    fn unchanged_tables_are_kept_while_a_reply_arrives() {
        let first = tables("| a |\n|---|\n| 1 |", Vec::new());
        assert_eq!((first.len(), first[0].titles.clone(), first[0].rows.len()), (1, vec!["a".to_owned()], 1));
        let kept = first[0].rows[0][0].items().as_ptr();
        let again = tables("| a |\n|---|\n| 1 |\n\nmore words", first);
        assert_eq!(again[0].rows[0][0].items().as_ptr(), kept, "the same table is not parsed again");
        let grown = tables("| a |\n|---|\n| 1 |\n| 2 |", again);
        assert_eq!(grown[0].rows.len(), 2);
        assert!(tables("no pipes here", Vec::new()).is_empty());
    }

    #[test]
    fn cells_keep_their_marks_as_words() {
        // A cell that would be a heading or a list on a line of its own stays text.
        let t = tables("| # | **Name** |\n|---|---|\n| 1. | `x`, \"y\" |", Vec::new());
        assert_eq!(t[0].titles, ["#", "Name"]);
        assert_eq!(plain(t[0].rows[0][0].items()), "1.");
        assert_eq!(t[0].csv(), "#,Name\n1.,\"x, \"\"y\"\"\"");
    }

    #[test]
    fn columns_share_spare_room_by_what_they_ask() {
        assert_eq!(spread(&[100.0, 300.0], 800.0), [200.0, 600.0]);
        // Too wide: every column keeps what it asked for, and the table scrolls.
        assert_eq!(spread(&[500.0, 500.0], 800.0), [500.0, 500.0]);
        assert_eq!(spread(&[0.0, 0.0], 100.0), [50.0, 50.0]);
        // As wide as the reply, not a hair wider.
        for third in 0..200 {
            assert_eq!(across(&spread(&[64.3, 120.7, third as f32 * 1.37], 728.0), 728.0), 728.0);
        }
        assert_eq!(across(&[500.0, 500.0], 800.0), 1000.0);
    }
}
