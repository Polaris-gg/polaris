//! How an open file looks in the right panel (the lower half of `FilePreviewPanel.tsx`,
//! `fileSurfaceChrome.tsx` in the Electron app): a bar that says where it is
//! and how it is shown, the file, and the project's files at its right. What is open and what is
//! read of it is `file_tab.rs`'s business, and the path in the bar is `file_crumbs.rs`'s.

use crate::anim::{Seek, Show, To, smooth_scroll_show, smooth_scroll_written};
use crate::app::*;
use crate::chat::{CopyViewer, md_settings};
use crate::diff_view::file_view;
use crate::doc_view::{CARET, Tell};
use crate::file_menu::reveal_label;
use crate::file_tab::{FilesMsg, OpenFile, Shown, Way};
use crate::file_table::table_view;
use crate::icons::{self, icon};
use crate::remarks::Field;
use crate::theme::Tokens;
use crate::ui::{self, IconBtn, Position, fade};
use crate::uifont::{self, Wrapping, text};
use crate::view::*;
use iced::widget::{Column, Row, button, column, container, markdown, row, space};
use iced::{Alignment, Background, Border, Color, ContentFit, Length};
use polaris_core::attachment::size_words;
use polaris_core::files::{Unread, launches_something};
use polaris_core::model::{FileLook, Project};
use polaris_core::table;
use std::path::Path;

/// The project's files at its right take this part of the page, but no less and no more than these.
const BESIDE: f32 = 0.46;
const BESIDE_LEAST: f32 = 256.0;
const BESIDE_MOST: f32 = 352.0;
/// Markdown as it reads is no wider than this, with the free edge around it.
const READING: f32 = 896.0;

/// "1,048,577".
fn separated(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// What there is to say about a file of which not everything is shown.
fn limits(file: &OpenFile, look: FileLook) -> Vec<String> {
    let Some(Ok(Shown::Text { bytes, cut, table, .. })) = &file.shown else { return vec![] };
    let mut out: Vec<String> = file.fixed.map(str::to_owned).into_iter().collect();
    if *cut {
        out.push(format!("Preview limited to the first 1 MB of a {} byte file.", separated(*bytes)));
    }
    if file.way(look) == Way::Table && table.as_ref().is_some_and(|table| table.cut) {
        out.push(format!("Table limited to the first {} rows and {} columns. Switch to source for the rest.", table::ROWS, table::COLUMNS));
    }
    out
}

fn why(unread: &Unread) -> String {
    match unread {
        Unread::Gone => "This file is not there any more.".into(),
        Unread::NotAFile => "This is not a file.".into(),
        Unread::Outside => "This leads to a file outside of the project, which is not opened from here.".into(),
        Unread::Binary(_) => "This is not a text file.".into(),
        Unread::Failed(why) => why.clone(),
    }
}

impl OpenFile {
    /// It is one of the project's files.
    fn inside(&self) -> bool {
        self.path.starts_with(&self.dir)
    }
}

impl App {
    pub(crate) fn file_page<'a>(&'a self, t: Tokens, id: u32, p: &'a Project, fits: bool) -> El<'a> {
        let Some(file) = self.files.get(id) else { return space().into() };
        let look = self.settings().file;
        let whole = self.surface_room();
        let beside = (file.inside() && !look.alone && !self.panel.stacked()).then(|| (whole * BESIDE).min(t.s(BESIDE_MOST)).max(t.s(BESIDE_LEAST)).round());
        let mut strips: Vec<El<'_>> = limits(file, look).into_iter().map(|words| warning(t, words)).collect();
        if file.writing.as_ref().is_some_and(|writing| writing.clash) {
            let words = warning(t, "Something else changed this file while you were writing.".into());
            let button = |words: &'static str, msg: FilesMsg| ui::btn(words).small().on(Msg::Files(msg)).el(t);
            let buttons = row![button("Use what I wrote", FilesMsg::Mine(id)), button("Use the file", FilesMsg::Theirs(id))].spacing(6);
            strips.push(row![container(words).width(Length::Fill), buttons].spacing(12).align_y(Alignment::Center).wrap().vertical_spacing(6).into());
        }
        let bare = strips.is_empty();
        let strip = |strip: El<'a>| {
            // `bg-warning-surface border-warning/20`
            let strip = container(strip).padding([6, 12]).width(Length::Fill).style(move |_| surface(fade(t.warning, if t.dark { 0.1 } else { 0.08 }), Color::TRANSPARENT, 0.0));
            column![strip, ui::rule_of(fade(t.warning, 0.2))].into()
        };
        // (All of them are one block: a strip that comes while something is typed below must not
        // take the focus from it.)
        let strips = container(Column::with_children(strips.into_iter().map(strip)));
        let page = column![crate::panel::bar(t, self.file_bar(t, file, p)), strips];
        // How high the file has it, where it stands alone and is not scrolled as a whole.
        let high = if fits || !bare { 0.0 } else { self.window.height - 2.0 - t.s(BAR) - t.s(36.0) - 1.0 };
        let body = self.file_body(t, file, look, (whole - beside.unwrap_or(0.0), high), fits);
        let Some(width) = beside else { return page.push(body).into() };
        let line = container(space().width(1)).height(Length::Fill).style(move |_| surface(fade(t.border, 0.6), Color::TRANSPARENT, 0.0));
        page.push(row![container(body).width(Length::Fill), line, container(self.files_view(t, p, false)).width(width - 1.0)].height(Length::Fill)).into()
    }

    fn file_bar<'a>(&'a self, t: Tokens, file: &'a OpenFile, p: &'a Project) -> Row<'a, Msg> {
        let look = self.settings().file;
        let button = |name: &str, active: bool, msg: FilesMsg, hint: &'static str| IconBtn::new(name).small().active(active).on(Msg::Files(msg)).el(t, hint, None, Position::Bottom);
        let mut line = row![self.path_line(t, &p.name, file), self.open_with(t, file)].spacing(4).align_y(Alignment::Center);
        let way = file.way(look);
        // What it shows is what the button leads to.
        let flip = match (file.other_way(), way) {
            (Some(Way::Markdown), Way::Source) => Some(("eye", "Show rendered markdown")),
            (Some(Way::Markdown), _) => Some(("code-xml", "Show markdown source")),
            (Some(Way::Table), Way::Source) => Some(("table-2", "Show table")),
            (Some(Way::Table), _) => Some(("code-xml", "Show source")),
            _ => None,
        };
        if let Some((name, hint)) = flip {
            line = line.push(button(name, way != Way::Source, FilesMsg::Flip(file.id), hint));
        }
        if way == Way::Source && matches!(file.shown, Some(Ok(Shown::Text { .. }))) {
            line = line.push(button("text-wrap", !look.straight, FilesMsg::Wrap, if look.straight { "Enable word wrap" } else { "Disable word wrap" }));
        }
        if file.inside() && !self.panel.stacked() {
            line = line.push(button("folder-tree", !look.alone, FilesMsg::Explorer, if look.alone { "Show file explorer" } else { "Hide file explorer" }));
        }
        line
    }

    /// The editor it opens in, and beside it the list of the others (`OpenInPicker`, compact).
    fn open_with<'a>(&'a self, t: Tokens, file: &'a OpenFile) -> El<'a> {
        let editor = self.preferred_editor();
        let height = t.s(24.0) - 2.0;
        let half = move |face: El<'a>, side: f32, msg: Msg, corners: iced::border::Radius| {
            button(container(face).center_y(height).padding([0.0, side])).padding(0).on_press(msg).style(move |_, status| button::Style {
                background: matches!(status, button::Status::Hovered | button::Status::Pressed).then_some(Background::Color(t.accent)),
                border: Border { radius: corners, ..Border::default() },
                ..button::Style::default()
            })
        };
        let round = ui::RADIUS - 1.0;
        let open = half(icons::editor_logo(editor, t.s(14.0), t), 7.0, Msg::Files(FilesMsg::Edit(file.path.clone(), editor)), iced::border::left(round));
        let kind = PopupKind::FileEditors(file.id);
        let list = half(icon("chevron-down", t.s(14.0), fade(t.foreground, 0.8)).into(), 4.0, Msg::OpenPopup(kind), iced::border::right(round));
        let list = crate::anim::probe(list, move |r| Msg::PillAt(kind, r));
        let seam = container(space().width(1).height(height)).style(move |_| surface(t.input, Color::TRANSPARENT, 0.0));
        let tip = |face: El<'a>, hint: String| ui::tip(t, face, hint, None, Position::Bottom);
        let both = row![tip(open.into(), format!("Open in {}", crate::open_in::name(editor))), seam, tip(list, "Choose editor".into())];
        container(both).padding(1).style(move |_| surface(if t.dark { Color { a: 0.035, ..Color::WHITE } } else { t.card }, t.input, ui::RADIUS)).into()
    }

    /// The editors a file can be opened in.
    pub(crate) fn file_editors_popup<'a>(&'a self, t: Tokens, id: u32) -> El<'a> {
        let Some(file) = self.files.get(id) else { return space().into() };
        let (offered, last) = (self.open_in.offered(), self.preferred_editor());
        let item = |id: &'static str| {
            let item = ui::item(if id == polaris_core::editors::FILE_MANAGER { reveal_label() } else { crate::open_in::name(id).to_owned() });
            item.lead(crate::open_in::logo(t, id)).selected(id == last).on(Msg::Files(FilesMsg::Edit(file.path.clone(), id))).el(t)
        };
        Column::with_children(offered.iter().copied().map(item)).into()
    }

    fn file_body<'a>(&'a self, t: Tokens, file: &'a OpenFile, look: FileLook, (room, tall): (f32, f32), fits: bool) -> El<'a> {
        let list = |way: Way| key_of(&("file", file.id, way as u8));
        let thumb = Color { a: 0.5, ..t.muted_foreground };
        let height = if fits { Length::Shrink } else { Length::Fill };
        let id = file.id;
        let lines = match &file.shown {
            None if file.slow() => return middle(vec![icons::spinner("loader-circle", t.s(20.0), t.muted_foreground, true)], fits),
            None => return space().width(Length::Fill).height(height).into(),
            Some(Err(unread)) => {
                let words = text(why(unread)).size(t.s(12.0)).line_height(1.625).color(t.error_text).align_x(Alignment::Center).wrapping(Wrapping::WordOrGlyph).into();
                let again = ui::btn("Try again").small().on(Msg::Files(FilesMsg::Again(file.id))).el(t);
                return middle(vec![words, again], fits);
            }
            Some(Ok(Shown::Other(bytes))) => {
                let title = text("No preview for this file").size(t.s(14.0)).font(uifont::medium()).color(t.foreground).into();
                let size = text(size_words(*bytes)).size(t.s(12.0)).color(t.muted_foreground).into();
                let label = if launches_something(&file.path) { reveal_label() } else { "Open in its own program".into() };
                let open = ui::btn(label).small().on(Msg::Files(FilesMsg::Launch(file.path.clone()))).el(t);
                return middle(vec![title, size, open], fits);
            }
            Some(Ok(Shown::Picture(picture))) => {
                // Its own size at the most, and all of it in sight.
                let high = self.window.height - 2.0 - t.s(BAR) - t.s(36.0) - 1.0;
                let least = |a: f32, b: f32| if a < b { a } else { b };
                let k = least(least(1.0, (room - 32.0) / picture.size.width), if fits { 1.0 } else { (high - 32.0) / picture.size.height }).max(0.0);
                let (width, tall) = ((picture.size.width * k).max(1.0), (picture.size.height * k).max(1.0));
                let shown = iced::widget::image(picture.at(width * crate::bot::scale())).width(width).height(tall).content_fit(ContentFit::Fill);
                return container(shown).center_x(Length::Fill).center_y(height).padding(16).into();
            }
            Some(Ok(Shown::Text { lines, table, .. })) => match (file.way(look), table, &file.reply) {
                (Way::Table, Some(table), _) => {
                    let view = table_view(t, &table.rows, (list(Way::Table), file.version));
                    return smooth_scroll_show(view, list(Way::Table), thumb, None, fits);
                }
                (Way::Markdown, _, Some(reply)) => {
                    let width = room.min(t.s(READING)) - 48.0;
                    let ticks = file.writing.is_some().then_some(move |n| Msg::Files(FilesMsg::Tick(id, n)));
                    let viewer = CopyViewer::new(t, self.copied.as_deref()).card(&self.blocks, reply, width).within(file.path.parent().map(Path::to_owned)).ticks(ticks);
                    let words = markdown::view_with(reply.content.items(), md_settings(t), &viewer);
                    let page = container(container(words).padding([20, 24]).max_width(t.s(READING))).center_x(Length::Fill);
                    return smooth_scroll_show(page, list(Way::Markdown), thumb, None, fits);
                }
                // It is being read for that.
                (Way::Markdown, ..) => return space().width(Length::Fill).height(height).into(),
                _ => lines,
            },
        };
        let field = Field { thread: self.active_thread.clone().unwrap_or_default(), section: format!("file:{}", file.known_as()) };
        let notes = self.remark_notes(t, &field, lines, &[true], |_| Some(0));
        // What was asked for last: a comment, which comes after the file and the marked line, or that line.
        let show = match (file.note, file.line) {
            (Some((n, at, to)), line) if line.is_none_or(|(before, _)| before < n) => notes.at(0, at).map(|i| Show { n, at: 1 + usize::from(line.is_some()) + i, within: None, to, at_once: false }),
            (_, line) => line.map(|(n, _)| Show { n, at: 1, within: None, to: To::Middle, at_once: true }),
        };
        let view = file_view(t, lines, (list(Way::Source), file.version), file.line.map(|(_, line)| line), move |act| Msg::Files(FilesMsg::Act(id, act)));
        let view = view.wrap(!look.straight).notes(notes.notes).picked(notes.picked).remarks(notes.free);
        // `--code-background`
        let code = Color { a: 0.9 * t.card.a, ..t.card };
        let page = match &file.writing {
            Some(writing) => {
                let tell = move |tell: Tell| match tell {
                    Tell::Act(act) => Msg::Files(FilesMsg::Write(id, act)),
                    Tell::Save => Msg::Files(FilesMsg::Save(id)),
                    // (These are asked for in documents only.)
                    Tell::Choose(_) | Tell::Pick | Tell::Above | Tell::Open(_) => Msg::Nothing,
                };
                // The caret stays in sight, once there is one.
                let n = writing.sheet.moves();
                let seek = (n > 0).then(|| Seek { n, names: vec![CARET], ring: None, still: true });
                smooth_scroll_written(view.writes(&writing.sheet, tell).least(tall), list(Way::Source), thumb, show, fits, seek)
            }
            None => smooth_scroll_show(view, list(Way::Source), thumb, show, fits),
        };
        container(page).height(height).style(move |_| surface(code, Color::TRANSPARENT, 0.0)).into()
    }
}

/// Something to know about the file, over it.
fn warning<'a>(t: Tokens, words: String) -> El<'a> {
    text(words).size(t.s(11.0)).color(t.warning_text).wrapping(Wrapping::WordOrGlyph).into()
}

/// Something in the middle of the page.
fn middle<'a>(rows: Vec<El<'a>>, fits: bool) -> El<'a> {
    let rows = Column::with_children(rows).spacing(12).align_x(Alignment::Center);
    let body = container(rows).center_x(Length::Fill).padding(24);
    if fits { body.into() } else { body.center_y(Length::Fill).into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_numbers_can_be_read() {
        assert_eq!([0, 999, 1_000, 1_048_577, 12_345_678_901].map(separated), ["0", "999", "1,000", "1,048,577", "12,345,678,901"]);
    }
}
