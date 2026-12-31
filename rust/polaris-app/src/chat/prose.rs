//! Markdown as the chat shows it.

use super::*;
use iced::widget::column;

/// Markdown in the theme's colors, with the web's inline code chips (`.chat-markdown`).
pub fn md_style(t: Tokens) -> markdown::Style {
    let mut style = markdown::Style::from(&t.iced_theme());
    style.font = uifont::current();
    style.inline_code_font = uifont::code_font();
    style.code_block_font = uifont::code_font();
    style.inline_code_highlight.background = Background::Color(t.muted);
    style.inline_code_highlight.border = Border { color: t.border, width: 1.0, radius: 6.0.into() };
    style.inline_code_padding = Padding { top: 1.0, bottom: 1.0, left: 0.0, right: 0.0 };
    style.inline_code_color = t.foreground;
    style.link_color = t.primary_text;
    style
}

/// The sizes of a reply: 14 px text, headings from 20 px down, 10.4 px between blocks.
pub fn md_settings(t: Tokens) -> markdown::Settings {
    let px = |n: f32| iced::Pixels(t.s(n));
    markdown::Settings { text_size: px(BODY), h1_size: px(20.0), h2_size: px(18.0), h3_size: px(16.0), h4_size: px(14.0), h5_size: px(14.0), h6_size: px(14.0), code_size: px(13.0), spacing: iced::Pixels(10.4), style: md_style(t) }
}

/// Gives every inline code span (it has a highlight) a link that copies its text, at the web's
/// smaller size, in its own colour, with a no-break space at each side for the chip's padding (a
/// span's own padding only widens what is painted, over its neighbours).
///
/// A line of smaller letters would be a lower line: they get the height that the text's lines have
/// (`line`), and their chip the one it has in the browser, in the middle of that.
pub(super) fn copyable_spans(spans: Vec<Span>, code_ink: Color, code_size: f32, line: f32) -> Vec<Span> {
    let around = (code_size * 1.3 + 5.2 - line) / 2.0;
    spans
        .into_iter()
        .map(|mut s| {
            if s.highlight.is_some() && s.link.is_none() {
                s.link = Some(format!("{COPY_LINK}{}", s.text));
                s.text = format!("\u{a0}{}\u{a0}", s.text).into();
                s.color = Some(code_ink);
                s.size = Some(iced::Pixels(code_size));
                s.line_height = Some(iced::widget::text::LineHeight::Absolute(line.into()));
                s.padding = Padding { top: around, bottom: around, ..s.padding };
            }
            s
        })
        .collect()
}

/// Bold runs in the app's own bold face (the default names a weight the font may not have).
pub(super) fn weighted(spans: Vec<Span>) -> Vec<Span> {
    spans
        .into_iter()
        .map(|mut s| {
            if let Some(f) = s.font.filter(|f| f.weight == iced::font::Weight::Bold && s.highlight.is_none()) {
                s.font = Some(iced::Font { style: f.style, ..uifont::bold() });
            }
            s
        })
        .collect()
}

/// What the reader switched on single blocks of replies. A block is known by its text.
#[derive(Default)]
pub struct Blocks {
    /// Lines of code do not wrap unless their block is switched to it.
    pub straight: bool,
    /// Code that was switched to the other way.
    pub turned: std::collections::HashSet<u64>,
    /// Tables whose cells are cut to one line.
    pub collapsed: std::collections::HashSet<u64>,
    /// The diagrams, and which of them show their code.
    pub diagrams: crate::diagrams::Diagrams,
}

impl Blocks {
    /// Whether long lines of a block of code go on in the next row.
    pub(crate) fn wraps(&self, key: u64) -> bool {
        self.turned.contains(&key) == self.straight
    }
}

/// What tells one block of a reply from the others: its text.
pub(crate) fn block_key(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// A reply's Markdown, parsed once: iced's items, and its tables read again for our own layout.
#[derive(Debug)]
pub struct Reply {
    pub content: markdown::Content,
    pub tables: Vec<crate::mdtable::Table>,
    /// What tells the files of one name that it names apart.
    pub apart: Apart,
}

impl Reply {
    pub fn parse(text: &str) -> Self {
        let text = crate::html::read(text);
        let mut reply = Self { content: markdown::Content::parse(&text), tables: crate::mdtable::tables(&text, Vec::new()), apart: Apart::new() };
        reply.tell_apart();
        reply
    }

    /// More of the reply arrived: `chunk`, which made it `whole`.
    pub fn push_str(&mut self, chunk: &str, whole: &str) {
        // What a tag is depends on all that is around it.
        if let std::borrow::Cow::Owned(_) = crate::html::read(whole) {
            *self = Self::parse(whole);
            return;
        }
        self.content.push_str(chunk);
        self.tables = crate::mdtable::tables(whole, std::mem::take(&mut self.tables));
        // The end of a piece of code, or of a link.
        if chunk.contains(['`', ')']) {
            self.tell_apart();
        }
    }

    fn tell_apart(&mut self) {
        let cells = self.tables.iter().flat_map(|table| table.head.iter().chain(table.rows.iter().flatten()));
        self.apart = crate::named::apart(&self.content, cells);
    }
}

/// A proposed plan's Markdown, parsed once: all of it, and its first lines for the card of a
/// long one while that is folded.
pub struct PlanMd {
    pub full: Reply,
    pub preview: Option<Reply>,
}

impl PlanMd {
    pub fn parse(plan: &Plan) -> Self {
        use polaris_core::plan::{PREVIEW_LINES, displayed, folds, preview};
        Self { full: Reply::parse(&displayed(&plan.markdown)), preview: folds(&plan.markdown).then(|| Reply::parse(&preview(&plan.markdown, PREVIEW_LINES))) }
    }
}

/// `a`, `b` … `z`, `aa`: the marks of a numbered list inside another.
pub(super) fn alpha(mut n: u64) -> String {
    let mut out = Vec::new();
    while n > 0 {
        n -= 1;
        out.push(b'a' + (n % 26) as u8);
        n /= 26;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// `i`, `ii`, `iii`, `iv`: the marks of a numbered list two deep.
pub(super) fn roman(mut n: u64) -> String {
    const PARTS: [(u64, &str); 13] = [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")];
    if n == 0 || n >= 4000 {
        return n.to_string();
    }
    let mut out = String::new();
    for (value, mark) in PARTS {
        while n >= value {
            out.push_str(mark);
            n -= value;
        }
    }
    out
}

/// The mark of a bullet: a disc, a ring one list deeper, a square below that (the web's `ul`).
pub(super) fn dot<'a>(t: Tokens, depth: usize) -> El<'a> {
    let ink = fade(t.foreground, 0.8);
    let side = t.s(5.0);
    let mark = container(space().width(side).height(side)).style(move |_| match depth {
        0 => surface(ink, Color::TRANSPARENT, side / 2.0),
        1 => surface(Color::TRANSPARENT, ink, side / 2.0),
        _ => surface(ink, Color::TRANSPARENT, 0.0),
    });
    container(mark).padding(Padding { left: t.s(8.0), ..Padding::ZERO }).into()
}

/// A task's checkbox, where its bullet would be.
pub(super) fn tick<'a>(t: Tokens, done: bool) -> El<'a> {
    let side = t.s(13.0);
    if done {
        container(icon("check", t.s(10.0), t.primary_foreground)).center(side).style(move |_| surface(t.primary, Color::TRANSPARENT, 3.0)).into()
    } else {
        container(space()).width(side).height(side).style(move |_| surface(Color::TRANSPARENT, t.input, 3.0)).into()
    }
}

/// Where the signs in the boxes of a page's tasks are in its text, in the order they are drawn in.
pub(crate) fn boxes(text: &str) -> Vec<usize> {
    crate::html::events(text).filter_map(|(event, at)| matches!(event, pulldown_cmark::Event::TaskListMarker(_)).then_some(at.start + 1)).collect()
}

/// How many of them are drawn.
pub(crate) fn drawn_boxes(items: &[markdown::Item]) -> usize {
    let of = |item: &markdown::Item| match item {
        markdown::Item::List { bullets, .. } => bullets.iter().map(|bullet| match bullet {
            markdown::Bullet::Point { items } => drawn_boxes(items),
            markdown::Bullet::Task { items, .. } => 1 + drawn_boxes(items),
        }).sum(),
        markdown::Item::Quote(items) => drawn_boxes(items),
        _ => 0,
    };
    items.iter().map(of).sum()
}

/// Markdown in replies as the web draws it: links open, inline code and code blocks copy.
pub(crate) struct CopyViewer<'b> {
    pub t: Tokens,
    pub copied: Option<&'b str>,
    /// The switches of single blocks. Without them code wraps, cells are whole, diagrams are code,
    /// and none has a switch.
    pub(super) blocks: Option<&'b Blocks>,
    /// More of the text is still to come: its diagrams wait until it is whole.
    pub(super) writing: bool,
    /// A click runs a command that stands by itself in a block of code.
    pub(super) runs: bool,
    /// The reply's tables, and how many of them are drawn.
    pub(super) tables: &'b [crate::mdtable::Table],
    pub(super) drawn: Cell<usize>,
    /// The reply's width, and how much of it the lists and quotes around the block being drawn take.
    pub(super) width: f32,
    pub(super) indent: Cell<f32>,
    /// How deep in bulleted and in numbered lists the block being drawn is.
    pub(super) depth: Cell<(usize, usize)>,
    /// The text being drawn is a table's cell: (semibold, wrapping, the first of its row).
    pub(super) cell: Cell<Option<(bool, bool, bool)>>,
    /// The text being drawn is a quote's.
    pub(super) quoted: Cell<bool>,
    /// The reply the text is part of (its place in the thread), for citing a selection.
    pub(super) source: Option<u64>,
    /// The folder that the text names files from, if they are on this computer.
    pub(super) folder: Option<std::path::PathBuf>,
    pub(super) apart: Option<&'b Apart>,
    /// Who hears of a click on a task's box: its place among all of them. And how many are drawn.
    pub(super) ticks: Option<Box<dyn Fn(usize) -> Msg + 'b>>,
    pub(super) boxes: Cell<usize>,
}

impl<'b> CopyViewer<'b> {
    pub(crate) fn new(t: Tokens, copied: Option<&'b str>) -> Self {
        Self { t, copied, blocks: None, writing: false, runs: false, tables: &[], drawn: Cell::new(0), width: LANE - 8.0, indent: Cell::new(0.0), depth: Cell::new((0, 0)), cell: Cell::new(None), quoted: Cell::new(false), source: None, folder: None, apart: None, ticks: None, boxes: Cell::new(0) }
    }

    /// For a reply in the chat: its blocks can be switched, its tables are laid out to `width`.
    pub(crate) fn reply(self, blocks: &'b Blocks, reply: &'b Reply, width: f32, at: usize) -> Self {
        Self { source: Some(at as u64), ..self.card(blocks, reply, width) }
    }

    /// For Markdown in a card of the chat (a proposed plan): drawn as a reply's, but part of
    /// none, so a selection of it is not cited.
    pub(crate) fn card(mut self, blocks: &'b Blocks, md: &'b Reply, width: f32) -> Self {
        self.blocks = Some(blocks);
        self.tables = &md.tables;
        self.apart = Some(&md.apart);
        self.width = width;
        self
    }

    pub(crate) fn writing(mut self, writing: bool) -> Self {
        self.writing = writing;
        self
    }

    /// Its commands can be run in a terminal under the chat.
    pub(crate) fn runs(mut self, runs: bool) -> Self {
        self.runs = runs;
        self
    }

    /// Its tasks can be ticked.
    pub(crate) fn ticks(mut self, on: Option<impl Fn(usize) -> Msg + 'b>) -> Self {
        self.ticks = on.map(|on| Box::new(on) as _);
        self
    }

    /// The text names files from this folder on.
    pub(crate) fn within(mut self, folder: Option<std::path::PathBuf>) -> Self {
        self.folder = folder;
        self
    }

    /// The files that a text names, and its links to the web, as chips. `at`: its size, and the
    /// height of its lines.
    fn named(&self, spans: Vec<Span>, at: (f32, f32)) -> (Vec<Span>, Vec<crate::chips::Chip<'static, Msg>>) {
        let spans = crate::web_links::found(crate::html::broken(spans), self.t.primary_text);
        crate::named::chips(self.t, at, spans, self.folder.as_deref().zip(self.apart))
    }

    /// Body text at 80 %; inline `code` copies itself when clicked (just that text). In a table
    /// it is a cell: semibold in the header, on one line where cells are cut.
    fn words<'a>(&self, settings: markdown::Settings, spans: Vec<Span>) -> El<'a>
    where
        'b: 'a,
    {
        let size = settings.text_size.0;
        let line = size * BODY_LINE;
        let (spans, chips) = self.named(spans, (size, line));
        let mut spans = weighted(copyable_spans(spans, self.t.foreground, self.t.s(12.0), line));
        let cell = self.cell.get();
        let (strong, wraps, _) = cell.unwrap_or((false, true, true));
        if strong {
            for (_, s) in spans.iter_mut().enumerate().filter(|(k, s)| s.highlight.is_none() && !chips.iter().any(|chip| chip.spans.start == *k)) {
                s.font = Some(uifont::semibold());
            }
        }
        // Copied, a cell follows the one before it in its row, and a list's item the line above.
        let sep = match cell {
            Some((_, _, false)) => Sep::Cell,
            Some(_) => Sep::Line,
            None if self.depth.get() != (0, 0) => Sep::Line,
            None => Sep::Block,
        };
        crate::select::rich(spans, mark(self.t))
            .size(size)
            .line_height(BODY_LINE)
            .color(if self.quoted.get() { self.t.muted_foreground } else { fade(self.t.foreground, 0.8) })
            .wrapping(if wraps { Wrapping::WordOrGlyph } else { Wrapping::None })
            .sep(sep)
            .beside(cell.is_some())
            .source(self.source)
            .on_link_click(<Self as markdown::Viewer<'a, Msg>>::on_link_click)
            .chips(chips)
            .into()
    }

    /// The items of a list, each behind its mark in a gutter. `mark` gets the item's place, and of
    /// a task the place of its box among all of them, and whether it is done.
    fn list<'a>(&self, settings: markdown::Settings, gutter: f32, bullets: &'a [markdown::Bullet], mark: impl Fn(usize, Option<(usize, bool)>) -> El<'a>) -> El<'a>
    where
        'b: 'a,
    {
        let line = settings.text_size.0 * BODY_LINE;
        self.indent.set(self.indent.get() + gutter);
        let mut list = Column::new();
        let mut loose = false;
        for (k, bullet) in bullets.iter().enumerate() {
            let (items, done) = match bullet {
                markdown::Bullet::Point { items } => (items, None),
                markdown::Bullet::Task { items, done } => (items, Some((self.boxes.replace(self.boxes.get() + 1), *done))),
            };
            let lead = container(mark(k, done)).width(gutter).height(line).align_y(Alignment::Center);
            let item = row![lead, markdown::view_with(items, settings, self)];
            // 4 px between items; after one that ends in a block of its own, that block's margin.
            let gap = if k == 0 { 0.0 } else if loose { settings.spacing.0 } else { 4.0 };
            loose = items.len() > 1;
            list = list.push(container(item).padding(Padding { top: gap, ..Padding::ZERO }));
        }
        self.indent.set(self.indent.get() - gutter);
        list.into()
    }

    /// A table as iced lays it out: columns as wide as their content. For tables our own reading
    /// of the reply did not find.
    fn plain_table<'a>(&self, settings: markdown::Settings, columns: &'a [markdown::Column], rows: &'a [markdown::Row]) -> El<'a>
    where
        'b: 'a,
    {
        let t = self.t;
        let cells = markdown::Settings { text_size: iced::Pixels(t.s(12.0)), spacing: iced::Pixels(14.0), ..settings };
        // The table draws its lines in the theme's strong background: a theme of its own whose
        // strong background is our hairline.
        let line = crate::theme::edge(t.background, if t.dark { Color { a: 0.06, ..Color::WHITE } } else { t.border });
        let theme = iced::Theme::custom_with_fn(
            "Polaris table".to_string(),
            t.iced_theme().palette(),
            move |palette| {
                let mut all = iced::theme::palette::Extended::generate(palette);
                all.background.strong.color = line;
                all
            },
        );
        iced::widget::themer(Some(theme), markdown::table(self, cells, columns, rows)).into()
    }
}

/// Links with this prefix copy the rest instead of opening anything.
pub(super) const COPY_LINK: &str = "polaris-copy:";

impl<'a, 'b: 'a> markdown::Viewer<'a, Msg> for CopyViewer<'b> {
    fn on_link_click(url: markdown::Uri) -> Msg {
        match url.strip_prefix(COPY_LINK) {
            Some(code) => Msg::CopyCode(code.to_owned()),
            None => Msg::LinkClicked(url),
        }
    }

    fn paragraph(&self, settings: markdown::Settings, text: &markdown::Text) -> El<'a> {
        self.words(settings, text.spans(settings.style).to_vec())
    }

    /// Headings are semibold, in the full text color, 20 px after what came before.
    fn heading(&self, settings: markdown::Settings, level: &'a markdown::HeadingLevel, text: &'a markdown::Text, index: usize) -> El<'a> {
        use markdown::HeadingLevel as H;
        let size = match level {
            H::H1 => settings.h1_size,
            H::H2 => settings.h2_size,
            H::H3 => settings.h3_size,
            H::H4 => settings.h4_size,
            H::H5 => settings.h5_size,
            H::H6 => settings.h6_size,
        };
        let ink = if matches!(level, H::H6) { self.t.muted_foreground } else { self.t.foreground };
        let (mut spans, chips) = self.named(text.spans(settings.style).to_vec(), (size.0, size.0 * 1.3));
        for (_, s) in spans.iter_mut().enumerate().filter(|(k, s)| s.highlight.is_none() && !chips.iter().any(|chip| chip.spans.start == *k)) {
            s.font = Some(uifont::semibold());
        }
        container(crate::select::rich(spans, mark(self.t)).size(size).line_height(1.3).color(ink).source(self.source).on_link_click(Self::on_link_click).chips(chips))
            .padding(Padding { top: if index > 0 { 9.6 } else { 0.0 }, ..Padding::ZERO })
            .into()
    }

    /// Pictures on this machine are shown; anything remote stays a link, so
    /// reading a reply never fetches from the network.
    fn image(&self, settings: markdown::Settings, url: &'a markdown::Uri, _title: &'a str, alt: &markdown::Text) -> El<'a> {
        let (mut words, mut name) = crate::html::before_picture(alt.spans(settings.style).to_vec());
        let Some(picture) = crate::viewer::Picture::of_url(url, &crate::viewer::joined(&name), self.folder.as_deref()) else {
            if name.is_empty() {
                name.push(Span::new(url.clone()));
            }
            for span in name.iter_mut().filter(|span| span.link.is_none()) {
                span.link = Some(url.clone());
                span.color = Some(settings.style.link_color);
            }
            if !words.is_empty() {
                words.push(Span::new(" "));
            }
            words.extend(name);
            return self.words(settings, words);
        };
        let shown = container(iced::widget::image(iced::widget::image::Handle::from_path(&picture.path)).border_radius(10.0)).max_height(420).max_width(640);
        let shown = iced::widget::mouse_area(shown).on_press(Msg::Viewer(crate::viewer::ViewerMsg::OpenIn(picture, self.source))).interaction(iced::mouse::Interaction::ZoomIn);
        match words.is_empty() {
            true => shown.into(),
            false => column![self.words(settings, words), shown].spacing(settings.spacing).into(),
        }
    }

    /// A code block (`MarkdownCodeBlock`): its file or its language at the top left, line wrap and
    /// Copy at the top right, the code under them in the syntax theme's colors. A diagram is shown
    /// as such, until its code is asked for (`MarkdownMermaidCodeBlock`).
    fn code_block(&self, settings: markdown::Settings, language: Option<&'a str>, code: &'a str, _lines: &'a [markdown::Text]) -> El<'a> {
        let t = self.t;
        let source = code.trim_end_matches('\n');
        let key = block_key(source);
        let wraps = self.blocks.is_none_or(|b| b.wraps(key));
        let (language, file) = crate::code::fence(language.unwrap_or_default());
        let mut tools = Row::new().spacing(2).align_y(Alignment::Center);
        if let Some(blocks) = self.blocks.filter(|_| !self.writing && language.eq_ignore_ascii_case("mermaid") && !source.trim().is_empty()) {
            if !blocks.diagrams.as_code(key) {
                return crate::diagrams::shown(t, &blocks.diagrams, source, self.copied, (self.width - self.indent.get()).max(1.0));
            }
            tools = tools.push(mini(t, "workflow", "Show diagram", t.muted_foreground, Msg::Diagram(crate::diagrams::DiagramMsg::Switch(key))));
        }
        if self.blocks.is_some() {
            tools = tools.push(press_mini(t, "text-wrap", if wraps { "Disable line wrap" } else { "Wrap lines" }, wraps, Msg::ToggleWrap(key)));
        }
        if let Some(command) = polaris_core::terminal::command_in(language, code).filter(|_| self.runs && !self.writing) {
            tools = tools.push(mini(t, "play", "Run in terminal", t.muted_foreground, Msg::Term(crate::terminals::TermMsg::Run(command.to_owned()))));
        }
        tools = tools.push(copy_mini(t, source, self.copied, "Copy code"));
        // A language with an icon of its own is told by that alone (`MarkdownCodeBlockTitleContent`).
        let words = |words: &'a str| fit(words, t.s(11.0)).color(fade(t.foreground, 0.72)).font(uifont::code_font());
        let title: El<'a> = match (file, crate::file_icons::language_icon(t, language, t.s(14.0))) {
            (Some(file), _) => row![crate::file_icons::file_icon(t, file, t.s(14.0)), words(file)].spacing(6).align_y(Alignment::Center).into(),
            (None, Some(icon)) => ui::tip(t, icon, language, None, Position::Top),
            (None, None) => words(if language.is_empty() { "text" } else { language }).into(),
        };
        let head = row![container(title).width(Length::Fill), tools].spacing(8).align_y(Alignment::Center).height(t.s(24.0));
        let size = settings.code_size;
        let lines = crate::code::lines(language, source).into_iter().enumerate().map(|(k, line)| {
            let mut spans: Vec<iced::advanced::text::Span<'a, markdown::Uri>> = line.into_iter().map(|(run, kind)| iced::advanced::text::Span::new(run).color(crate::code::ink(kind, t.dark, t.foreground))).collect();
            if spans.is_empty() {
                // An empty line keeps its height.
                spans.push(iced::advanced::text::Span::new(" "));
            }
            let line: El<'a> = crate::select::rich(spans, mark(t))
                .font(uifont::code_font())
                .size(size)
                .line_height(17.9 / 13.0)
                .wrapping(if wraps { Wrapping::WordOrGlyph } else { Wrapping::None })
                .sep(if k == 0 { Sep::Block } else { Sep::Line })
                .source(self.source)
                .into();
            line
        });
        let pre = container(Column::with_children(lines)).padding(Padding { top: 12.8, right: 14.4, bottom: 12.8, left: 14.4 });
        let body: El<'a> = if wraps {
            pre.width(Length::Fill).into()
        } else {
            iced::widget::scrollable(pre).direction(iced::widget::scrollable::Direction::Horizontal(iced::widget::scrollable::Scrollbar::new().width(4).scroller_width(4))).into()
        };
        let bg = Color { a: if t.dark { 0.026 } else { 0.03 }, ..t.foreground };
        let edge = if t.dark { Color::TRANSPARENT } else { fade(t.border, 0.7) };
        let block = container(column![container(head).padding(Padding { top: 6.0, right: 6.0, bottom: 0.0, left: 12.0 }), body]).width(Length::Fill).style(move |_| surface(bg, edge, 10.0));
        crate::winter::frost(block, 10.0).snow(6.0).el()
    }

    /// A bulleted list (`.chat-markdown ul`): the mark in a 20 px gutter, 4 px between items.
    fn unordered_list(&self, settings: markdown::Settings, bullets: &'a [markdown::Bullet]) -> El<'a> {
        let t = self.t;
        let (bulleted, numbered) = self.depth.get();
        self.depth.set((bulleted + 1, numbered));
        let list = self.list(settings, t.s(20.0), bullets, |_, task| match (task, &self.ticks) {
            (Some((n, done)), Some(on)) => {
                let room = container(tick(t, done)).width(t.s(20.0)).height(Length::Fill).align_y(Alignment::Center);
                mouse_area(room).on_press(on(n)).interaction(iced::mouse::Interaction::Pointer).into()
            }
            (Some((_, done)), None) => tick(t, done),
            (None, _) => dot(t, bulleted),
        });
        self.depth.set((bulleted, numbered));
        list
    }

    /// A numbered list (`.chat-markdown ol`): numbers, then letters and roman numerals by depth.
    fn ordered_list(&self, settings: markdown::Settings, start: u64, bullets: &'a [markdown::Bullet]) -> El<'a> {
        let t = self.t;
        let size = settings.text_size.0;
        let (bulleted, numbered) = self.depth.get();
        let mark = move |n: u64| match numbered {
            0 => n.to_string(),
            1 => alpha(n),
            _ => roman(n),
        };
        // One character fits the usual gutter; more widen it to their count plus one, in digits.
        let widest = (0..bullets.len() as u64).map(|k| mark(start + k).chars().count()).max().unwrap_or(1);
        let gutter = if widest <= 1 { t.s(20.0) } else { (widest as f32 + 1.0) * size * 0.54 };
        self.depth.set((bulleted, numbered + 1));
        let list = self.list(settings, gutter, bullets, |k, _| text(format!("{}.", mark(start + k as u64))).size(size).line_height(BODY_LINE).color(fade(t.foreground, 0.8)).width(gutter - size * 0.27).align_x(Alignment::End).into());
        self.depth.set((bulleted, numbered));
        list
    }

    /// A quote: a 2 px line at its left, its words quieter. Or an alert, whose line has the color
    /// of its kind, with a title and words like any others.
    fn quote(&self, settings: markdown::Settings, contents: &'a [markdown::Item]) -> El<'a> {
        let t = self.t;
        let first = if let Some(markdown::Item::Paragraph(text)) = contents.first() { text.spans(settings.style).to_vec() } else { vec![] };
        let alert = crate::alerts::of(&first);
        let (line, gap) = alert.map_or((t.border, 12.8), |(alert, _)| (alert.inks(t).1, 12.0));
        let bar = container(space().width(2)).height(Length::Fill).style(move |_| surface(line, Color::TRANSPARENT, 0.0));
        let before = (self.indent.get(), self.quoted.get());
        self.indent.set(before.0 + 2.0 + gap);
        self.quoted.set(alert.is_none());
        let mut body = Column::new().spacing(settings.spacing.0);
        if let Some((alert, mark)) = alert {
            let ink = alert.inks(t).0;
            let title = crate::select::plain(alert.title(), self::mark(t)).size(settings.text_size).line_height(BODY_LINE).font(uifont::medium()).color(ink).source(self.source);
            body = body.push(row![icon(alert.icon(), t.s(14.0), ink), title].spacing(t.s(6.0)).align_y(Alignment::Center));
            if first.len() > mark {
                body = body.push(self.words(settings, first[mark..].to_vec()));
            }
        }
        // An alert's mark is in its first paragraph.
        let rest = contents.iter().enumerate().skip(usize::from(alert.is_some()));
        let body = body.extend(rest.map(|(i, c)| markdown::item(self, settings, c, i)));
        self.indent.set(before.0);
        self.quoted.set(before.1);
        row![bar, body].spacing(gap).height(Length::Shrink).into()
    }

    fn rule(&self, _settings: markdown::Settings) -> El<'a> {
        hairline(self.t.border)
    }

    /// A table (`MarkdownTable`): as wide as the reply, 12 px cells, a hairline under every row;
    /// under it the switch that cuts its cells to one line, and Copy.
    fn table(&self, settings: markdown::Settings, columns: &'a [markdown::Column], rows: &'a [markdown::Row]) -> El<'a> {
        let t = self.t;
        // Ours is the next one with these headers.
        let titles: Vec<String> = columns.iter().map(|c| crate::mdtable::plain(&c.header)).collect();
        let tables: &'b [crate::mdtable::Table] = self.tables;
        let from = self.drawn.get().min(tables.len());
        let Some(found) = tables[from..].iter().position(|x| x.titles == titles) else {
            return self.plain_table(settings, columns, rows);
        };
        self.drawn.set(from + found + 1);
        let table = &tables[from + found];
        let key = block_key(&table.source);
        let whole = self.blocks.is_none_or(|b| !b.collapsed.contains(&key));
        let cells = markdown::Settings { text_size: iced::Pixels(t.s(12.0)), spacing: iced::Pixels(4.0), ..settings };
        let side = |k: usize| match table.align.get(k) {
            Some(Align::Center) => Alignment::Center,
            Some(Align::Right) => Alignment::End,
            _ => Alignment::Start,
        };
        let mut all: Vec<El<'a>> = Vec::with_capacity((table.rows.len() + 1) * table.head.len());
        for (k, c) in table.head.iter().enumerate() {
            self.cell.set(Some((true, false, k == 0)));
            all.push(container(markdown::view_with(c.items(), cells, self)).padding(Padding { top: 8.8, bottom: 8.8, left: 12.0, right: 12.0 }).align_x(side(k)).clip(true).into());
        }
        for row in &table.rows {
            for (k, c) in row.iter().enumerate() {
                self.cell.set(Some((false, whole, k == 0)));
                all.push(container(markdown::view_with(c.items(), cells, self)).padding(Padding { top: 7.2, bottom: 7.2, left: 12.0, right: 12.0 }).align_x(side(k)).clip(true).into());
            }
        }
        self.cell.set(None);
        // A cell asks for 384 px at most; the header's are whole unless cells are cut.
        let cap = t.s(384.0);
        let sheet = crate::mdtable::grid(all, table.head.len(), (self.width - self.indent.get()).max(0.0), (if whole { f32::INFINITY } else { cap }, cap), fade(t.border, 0.6));
        let sheet = iced::widget::scrollable(sheet).direction(iced::widget::scrollable::Direction::Horizontal(iced::widget::scrollable::Scrollbar::new().width(4).scroller_width(4)));
        let mut foot = Row::new().align_y(Alignment::Center);
        if self.blocks.is_some() {
            foot = foot.push(press_mini(t, if whole { "minimize-2" } else { "maximize-2" }, if whole { "Collapse table cells" } else { "Expand table cells" }, whole, Msg::ToggleCells(key)));
        }
        foot = foot.push(space::horizontal()).push(copy_mini(t, &table.source.replace(crate::html::BREAK, "<br>"), self.copied, "Copy table"));
        column![sheet, foot].spacing(2).into()
    }
}
