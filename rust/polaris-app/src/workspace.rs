//! The Workspace: the documents, and one of them on a page of its own (`polaris/workspace/` in
//! the Electron app, without its boards). What is written is kept by itself, in the state, as
//! Markdown.

use crate::app::*;
use crate::doc_view::{self, DocView, Tell};
use crate::icons::icon;
use crate::notes::Tone;
use crate::theme::Tokens;
use crate::uifont::{self, Wrapping, text};
use crate::ui;
use crate::view::*;
use iced::keyboard::{Key, key::Named};
use iced::widget::{Column, Id, Row, column, container, mouse_area, row, space, stack, text_editor};
use iced::{Alignment, Background, Border, Color, Length, Padding, Point, Size, Task};
use polaris_core::docs::{self, Act, At, Sheet};
use polaris_core::model::{Doc, now_secs};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The field with the title of a document, and the one it is renamed in.
const TITLE: Id = Id::new("doc-title");
const NAME: Id = Id::new("doc-name");

/// So long after the last change it is kept (`useAutosave.ts`).
const PAUSE: Duration = Duration::from_millis(500);

/// The width of a page of text (`max-w-3xl`), that of the page of cards (`max-w-5xl`), and what
/// a card has at least.
const PAGE: f32 = 768.0;
const CARDS: f32 = 1024.0;
const CARD: f32 = 240.0;
const GAP: f32 = 12.0;

/// The menu of a document.
const MENU: f32 = 210.0;

/// The rows of the list of blocks.
const LIST: f32 = 256.0;
const LIST_TALL: f32 = 320.0;

#[derive(Clone, Debug)]
pub enum DocMsg {
    /// Something is done to the text.
    Act(Act),
    /// Another row of the list of blocks, so many further on.
    Choose(i32),
    /// That row of it is taken, or the one that is lit.
    Pick(Option<usize>),
    Title(text_editor::Action),
    /// From the title into the text, and back.
    Into,
    Above,
    /// So many changes were made when this was asked for: the last one is kept.
    Keep(u64),
    Search(String),
    /// The menu of a document, at the pointer.
    Menu(String),
    Copy,
    Download,
    Downloaded(Result<Option<String>, String>),
    AskRename(String),
    Rename(String),
    AskDelete(String),
    /// What the dialog asks for is done.
    Done,
    Close,
}

#[derive(Default)]
pub struct Workspace {
    pub open: Option<Open>,
    search: String,
    menu: Option<(String, Point)>,
    dialog: Option<Dialog>,
}

enum Dialog {
    Rename { id: String, title: String },
    Delete { id: String },
}

/// The document on the page.
pub struct Open {
    pub id: String,
    title: text_editor::Content,
    sheet: Sheet,
    /// The row of the list of blocks that is lit, and how many were.
    row: usize,
    lit: u64,
    changes: u64,
    /// The edits of the sheet and the title that the state has.
    kept: (u64, String),
}

impl Open {
    fn new(doc: &Doc) -> Open {
        let sheet = Sheet::new(&doc.text);
        let kept = (sheet.edits(), doc.title.clone());
        Open { id: doc.id.clone(), title: text_editor::Content::with_text(&doc.title), sheet, row: 0, lit: 0, changes: 0, kept }
    }

    fn title(&self) -> String {
        let title = self.title.text();
        title.strip_suffix('\n').unwrap_or(&title).to_owned()
    }

    /// Whether the state has all of it.
    fn is_kept(&self) -> bool {
        self.kept.0 == self.sheet.edits() && self.kept.1 == self.title()
    }

    /// A title is one line, and not without an end, whatever is pasted into it.
    fn tidy_title(&mut self) {
        let title = self.title();
        let tidy: String = title.replace('\n', " ").chars().take(docs::TITLE).collect();
        if tidy != title {
            self.title.perform(text_editor::Action::SelectAll);
            self.title.perform(text_editor::Action::Edit(text_editor::Edit::Paste(Arc::new(tidy))));
        }
    }

    /// The caret stands behind the last letter of the title.
    fn title_ends(&self) -> bool {
        let at = self.title.cursor().position;
        at.line + 1 >= self.title.line_count() && self.title.line(at.line).is_none_or(|line| at.column >= line.text.len())
    }

    /// The blocks that fit what was typed behind a "/".
    fn found(&self) -> Option<Vec<&'static docs::Command>> {
        self.sheet.slash().map(|slash| docs::found(&slash.query))
    }
}

/// What a document is called in lists.
fn shown(title: &str) -> &str {
    if title.trim().is_empty() { "Untitled doc" } else { title }
}

impl Workspace {
    /// Whether something stands over the page: a menu or a dialog.
    pub fn covered(&self) -> bool {
        self.menu.is_some() || self.dialog.is_some()
    }

    pub fn asks(&self) -> bool {
        self.dialog.is_some()
    }

    /// The field of the dialog, if it has one.
    pub fn field(&self) -> Option<Id> {
        matches!(self.dialog, Some(Dialog::Rename { .. })).then_some(NAME)
    }
}

impl App {
    fn doc(&self, id: &str) -> Option<&Doc> {
        self.store.state.docs.iter().find(|doc| doc.id == id)
    }

    /// The document that is on the page, while the page is in sight.
    pub(crate) fn doc_in_sight(&self) -> Option<&str> {
        self.workspace.open.as_ref().filter(|_| self.page == Page::Workspace).map(|open| open.id.as_str())
    }

    /// All documents.
    pub(crate) fn go_workspace(&mut self) {
        if self.keep_doc() {
            self.persist();
        }
        self.workspace = Workspace::default();
        self.page = Page::Workspace;
    }

    pub(crate) fn new_doc(&mut self) -> Task<Msg> {
        self.go_workspace();
        match self.store.add_doc() {
            Ok(id) => {
                self.open_doc(&id);
                iced::widget::operation::focus(TITLE)
            }
            Err(why) => {
                self.failed("Could not create a doc", why);
                Task::none()
            }
        }
    }

    pub(crate) fn open_doc(&mut self, id: &str) {
        self.page = Page::Workspace;
        // The way back to it: as it was left.
        if self.workspace.open.as_ref().is_some_and(|open| open.id == id) {
            return;
        }
        self.go_workspace();
        self.workspace.open = self.doc(id).map(Open::new);
    }

    /// Puts what was written into the state. Whether there was anything.
    pub(crate) fn keep_doc(&mut self) -> bool {
        let Some(open) = self.workspace.open.as_mut().filter(|open| !open.is_kept()) else { return false };
        let Some(doc) = self.store.doc_mut(&open.id) else { return false };
        let kept = (open.sheet.edits(), open.title());
        // The text of a document that was only renamed stays word for word.
        if kept.0 != open.kept.0 {
            doc.text = open.sheet.text();
        }
        doc.title.clone_from(&kept.1);
        doc.updated_at = now_secs();
        open.kept = kept;
        true
    }

    /// A document that is left is kept at once, and what stood over it goes.
    pub(crate) fn doc_rest(&mut self) {
        if self.page != Page::Workspace {
            (self.workspace.menu, self.workspace.dialog) = (None, None);
            if self.keep_doc() {
                self.persist();
            }
        }
    }

    pub(crate) fn doc_update(&mut self, msg: DocMsg) -> Task<Msg> {
        match msg {
            DocMsg::Search(words) => self.workspace.search = words,
            // The one of the document on the page hangs from the bar, under its button.
            DocMsg::Menu(id) => {
                let t = self.tokens();
                let at = if self.workspace.open.is_some() { Point::new(self.cursor.x + t.s(12.0 - MENU), t.s(BAR - 2.0)) } else { self.cursor };
                self.workspace.menu = Some((id, at));
            }
            DocMsg::Close => {
                if self.workspace.dialog.take().is_none() {
                    self.workspace.menu = None;
                }
            }
            DocMsg::AskRename(id) => {
                let title = self.doc(&id).map(|doc| doc.title.clone()).unwrap_or_default();
                (self.workspace.menu, self.workspace.dialog) = (None, Some(Dialog::Rename { id, title }));
            }
            DocMsg::AskDelete(id) => (self.workspace.menu, self.workspace.dialog) = (None, Some(Dialog::Delete { id })),
            DocMsg::Rename(typed) => {
                if let Some(Dialog::Rename { title, .. }) = &mut self.workspace.dialog {
                    *title = typed.chars().take(docs::TITLE).collect();
                }
            }
            DocMsg::Done => match self.workspace.dialog.take() {
                Some(Dialog::Rename { id, title }) => {
                    if let Some(doc) = self.store.doc_mut(&id).filter(|doc| doc.title != title) {
                        (doc.title, doc.updated_at) = (title, now_secs());
                        self.persist();
                    }
                }
                Some(Dialog::Delete { id }) => {
                    let done = self.store.delete_doc(&id);
                    if done.is_ok() && self.workspace.open.as_ref().is_some_and(|open| open.id == id) {
                        self.workspace.open = None;
                    }
                    self.report(done);
                }
                None => {}
            },
            DocMsg::Downloaded(Ok(None)) => {}
            DocMsg::Downloaded(Ok(Some(name))) => self.say(Tone::Good, "Doc saved", name),
            DocMsg::Downloaded(Err(why)) => self.failed("Could not save the doc", why),
            msg => return self.doc_written(msg),
        }
        Task::none()
    }

    /// What is done to the document on the page.
    fn doc_written(&mut self, msg: DocMsg) -> Task<Msg> {
        let Some(open) = &mut self.workspace.open else { return Task::none() };
        let before = open.sheet.edits();
        let mut titled = false;
        let mut task = Task::none();
        match msg {
            DocMsg::Act(act) => {
                open.sheet.act(act, Instant::now());
                open.row = 0;
            }
            DocMsg::Choose(by) => {
                let rows = open.found().map_or(0, |found| found.len()) as i32;
                if rows > 0 {
                    open.row = (open.row as i32 + by).rem_euclid(rows) as usize;
                    open.lit += 1;
                }
                return task;
            }
            DocMsg::Pick(row) => {
                let command = open.found().and_then(|found| found.get(row.unwrap_or(open.row)).copied());
                let Some(index) = docs::COMMANDS.iter().position(|c| command.is_some_and(|picked| std::ptr::eq(c, picked))) else { return task };
                open.sheet.act(Act::Pick(index), Instant::now());
                open.row = 0;
            }
            DocMsg::Title(action) => {
                titled = action.is_edit();
                open.title.perform(action);
                if titled {
                    open.tidy_title();
                }
            }
            DocMsg::Into => {
                open.sheet.act(Act::To { at: At::default(), mark: false }, Instant::now());
                task = iced::widget::operation::focus(doc_view::ID);
            }
            DocMsg::Above => {
                open.title.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
                task = iced::widget::operation::focus(TITLE);
            }
            DocMsg::Keep(changes) => {
                if changes == open.changes {
                    self.persist();
                }
                return task;
            }
            DocMsg::Copy | DocMsg::Download => {
                self.workspace.menu = None;
                let title = open.title();
                let words = docs::export(&title, open.sheet.blocks());
                if matches!(msg, DocMsg::Copy) {
                    self.say(Tone::Good, "Copied as Markdown", "");
                    return iced::clipboard::write(words);
                }
                return Task::perform(download("Save doc", docs::file_name(&title), words), |saved| Msg::Doc(DocMsg::Downloaded(saved)));
            }
            _ => return task,
        }
        if before == open.sheet.edits() && !titled {
            return task;
        }
        open.changes += 1;
        let changes = open.changes;
        let keep = Task::perform(async { tokio::time::sleep(PAUSE).await }, move |()| Msg::Doc(DocMsg::Keep(changes)));
        Task::batch([task, keep])
    }

    // ------------------------------------------------------------------------- the page

    pub(crate) fn workspace_page(&self, t: Tokens) -> El<'_> {
        match &self.workspace.open {
            Some(open) => column![self.doc_bar(t, open), self.doc_page(t, open)].into(),
            None => {
                let new = ui::btn("Doc").icon("plus").small().primary().on(Msg::NewDoc).el(t);
                column![self.bar(t, crumb(t, "Workspace", true), new), self.doc_cards(t)].into()
            }
        }
    }

    /// "Workspace / <title>", how it stands with saving, and what else can be done
    /// (`WorkspaceItemHeader`).
    fn doc_bar<'a>(&self, t: Tokens, open: &Open) -> El<'a> {
        let title = open.title();
        let way = crate::chat::quiet(container(crumb(t, "Workspace", false)).padding([3, 6]), Msg::GoWorkspace, t.accent, 6.0);
        let name = row![icon("pen-line", t.s(14.0), t.muted_foreground), crumb(t, shown(&title), true)].spacing(6).align_y(Alignment::Center);
        let left = row![way, slash(t), name].spacing(6).align_y(Alignment::Center);
        let status = if !open.is_kept() {
            "Editing…"
        } else if self.store.behind() {
            "Not saved. Keep this page open and try again."
        } else {
            "Saved on this device"
        };
        let more = ui::icon_btn_small(t, "ellipsis", "More", Msg::Doc(DocMsg::Menu(open.id.clone())));
        let right = row![space().width(12), text(status).size(t.s(12.0)).color(t.muted_foreground).wrapping(Wrapping::None), more].spacing(10).align_y(Alignment::Center);
        self.bar(t, left.into(), right.into())
    }

    /// The title and the text under it (`DocEditor`).
    fn doc_page<'a>(&self, t: Tokens, open: &'a Open) -> El<'a> {
        let say = |action| Msg::Doc(DocMsg::Title(action));
        let ends = open.title_ends();
        let title = text_editor(&open.title)
            .id(TITLE)
            .font(uifont::semibold())
            .size(t.s(36.0))
            .line_height(1.25)
            .padding(0)
            .height(Length::Shrink)
            .wrapping(Wrapping::WordOrGlyph)
            .placeholder("Untitled")
            .on_action(say)
            .key_binding(move |press| {
                let into = matches!(press.status, text_editor::Status::Focused { .. })
                    && match press.key.as_ref() {
                        Key::Named(Named::Enter) => true,
                        Key::Named(Named::Tab) => press.modifiers.is_empty(),
                        Key::Named(Named::ArrowDown) => press.modifiers.is_empty() && ends,
                        _ => false,
                    };
                if into { Some(text_editor::Binding::Custom(Msg::Doc(DocMsg::Into))) } else { text_editor::Binding::from_key_press(press) }
            })
            .style(move |_, _| text_editor::Style {
                background: Background::Color(Color::TRANSPARENT),
                border: Border::default(),
                placeholder: ui::fade(t.muted_foreground, 0.5),
                value: t.foreground,
                selection: t.primary_subtle,
            });
        let title = crate::fields::editor(title, &format!("doc-title:{}", open.id), &open.title, say);
        let words = DocView::new(t, &open.sheet, |tell| match tell {
            Tell::Act(act) => Msg::Doc(DocMsg::Act(act)),
            Tell::Choose(by) => Msg::Doc(DocMsg::Choose(by)),
            Tell::Pick => Msg::Doc(DocMsg::Pick(None)),
            Tell::Above => Msg::Doc(DocMsg::Above),
            Tell::Open(address) => Msg::LinkClicked(address),
            Tell::Save => Msg::Nothing,
        });
        let side = if self.window.width < 640.0 { 24.0 } else { 48.0 };
        let page = column![title, words.list(block_list(t, open)).below(t.s(256.0))].spacing(8).max_width(t.s(PAGE)).padding(Padding { top: t.s(48.0), right: side, bottom: 0.0, left: side });
        // What is typed stays in sight.
        let seek = crate::anim::Seek { n: open.sheet.moves(), names: vec![doc_view::CARET], ring: None, still: true };
        smooth_seek(t, container(page).center_x(Length::Fill), key_of(&("doc", &open.id)), Some(seek))
    }

    /// All documents, the newest first (`WorkspacePage.tsx`).
    fn doc_cards(&self, t: Tokens) -> El<'_> {
        let mut page = Column::new().spacing(16).width(Length::Fill);
        if self.store.state.docs.is_empty() {
            page = page.push(self.no_docs(t));
        } else {
            let typed = self.workspace.search.trim().to_lowercase();
            let mut found: Vec<&Doc> = self.store.state.docs.iter().filter(|doc| shown(&doc.title).to_lowercase().contains(&typed)).collect();
            found.sort_by_key(|doc| std::cmp::Reverse(doc.updated_at));
            let field = crate::fields::input("Search by title", &self.workspace.search, |words| Msg::Doc(DocMsg::Search(words)), |i| i.font(uifont::current()).size(t.s(14.0)).padding(0).style(move |_, status| ui::bare_style(t, status)));
            let search = container(row![icon("search", t.s(16.0), ui::fade(t.muted_foreground, 0.7)), field].spacing(8).align_y(Alignment::Center));
            let ground = if t.dark { Color { a: 0.035, ..Color::WHITE } } else { t.card };
            let search = search.center_y(t.s(32.0)).padding([0, 10]).style(move |_| surface(ground, crate::theme::edge(ground, t.input), ui::RADIUS));
            page = page.push(search.width(Length::Fill).max_width(t.s(384.0)));
            if found.is_empty() {
                let none = text("Nothing matches.").size(t.s(14.0)).color(t.muted_foreground);
                page = page.push(container(none).center_x(Length::Fill).padding([40, 0]));
            }
            let room = self.window.width - if self.sidebar_hidden() { 0.0 } else { SIDEBAR_WIDTH + 1.0 };
            let across = across(room.min(t.s(CARDS)) - 48.0, t.s(CARD));
            let rows = found.chunks(across).map(|some| {
                let blanks = (some.len()..across).map(|_| space().width(Length::Fill).into());
                Row::with_children(some.iter().map(|doc| card(t, doc)).chain(blanks)).spacing(GAP).into()
            });
            page = page.push(Column::with_children(rows).spacing(GAP));
        }
        let page = container(page.max_width(t.s(CARDS))).padding(Padding { top: 24.0, right: 24.0, bottom: 48.0, left: 24.0 }).center_x(Length::Fill);
        smooth(t, page, key_of(&"workspace"), false)
    }

    /// What stands there before the first document (`EmptyWorkspace`).
    fn no_docs<'a>(&self, t: Tokens) -> El<'a> {
        let head = column![
            text("Your Workspace is empty").size(t.s(18.0)).font(uifont::semibold()).color(t.foreground),
            text("Docs are saved on this device as you work.").size(t.s(14.0)).color(t.muted_foreground),
        ]
        .spacing(4);
        let words = column![
            tile(t, 36.0),
            text("Write a doc").size(t.s(14.0)).font(uifont::medium()).color(t.foreground),
            text("Plans, specs and notes. Headings, lists and to-dos; type “/” for blocks.").size(t.s(14.0)).line_height(1.43).color(t.muted_foreground),
        ]
        .spacing(12);
        let first = face(t, container(words).padding(20).width(Length::Fill), Msg::NewDoc);
        container(column![head, container(first).max_width(t.s(482.0))].spacing(16)).padding(Padding { top: 24.0, ..Padding::ZERO }).into()
    }

    /// The menu of a document. On its own page a document is renamed in its title.
    pub(crate) fn doc_menu<'a>(&self, t: Tokens) -> Option<El<'a>> {
        let (id, at) = self.workspace.menu.as_ref()?;
        let on = |label: &'static str, name: &'static str, msg: DocMsg| ui::item(label).icon(name).on(Msg::Doc(msg));
        let delete = on("Delete…", "trash-2", DocMsg::AskDelete(id.clone())).danger().el(t);
        let (rows, height) = if self.workspace.open.is_some() {
            let copy = on("Copy as Markdown", "clipboard-copy", DocMsg::Copy).el(t);
            (vec![copy, on("Download as Markdown", "download", DocMsg::Download).el(t), ui::menu_rule(t), delete], 3.0 * 28.0 + 17.0)
        } else {
            (vec![on("Rename…", "text-cursor-input", DocMsg::AskRename(id.clone())).el(t), delete], 2.0 * 28.0 + 8.0)
        };
        Some(ui::floating(t, self.window, ui::menu(t, MENU, rows), *at, Size::new(t.s(MENU), t.s(height)), Msg::Doc(DocMsg::Close)))
    }

    pub(crate) fn doc_dialog(&self, t: Tokens) -> Option<El<'_>> {
        let on = |msg: DocMsg| Msg::Doc(msg);
        let cancel = ui::btn("Cancel").on(on(DocMsg::Close)).el(t);
        Some(match self.workspace.dialog.as_ref()? {
            Dialog::Rename { title, .. } => {
                let field = crate::fields::input("Untitled doc", title, |typed| Msg::Doc(DocMsg::Rename(typed)), |i| {
                    i.id(NAME).font(uifont::current()).size(t.s(14.0)).padding([7, 10]).on_submit(Msg::Doc(DocMsg::Done)).style(move |_, status| input_style(t, status))
                });
                ui::over(t, ui::dialog(t, 448.0, "Rename doc", "", Some(field), vec![cancel, ui::btn("Rename").primary().on(on(DocMsg::Done)).el(t)]), on(DocMsg::Close))
            }
            Dialog::Delete { id } => {
                let title = self.doc(id).map_or("", |doc| &doc.title);
                let head = column![
                    text(format!("Delete “{}”?", shown(title))).size(t.s(18.0)).font(uifont::semibold()).color(t.foreground).wrapping(Wrapping::WordOrGlyph),
                    text("It is stored only on this device, so it cannot be brought back.").size(t.s(14.0)).line_height(1.45).color(t.muted_foreground),
                ]
                .spacing(8);
                ui::alert(t, self.window, head, row![cancel, ui::btn("Delete").danger().on(on(DocMsg::Done)).el(t)].spacing(8))
            }
        })
    }
}

/// How many cards of at least `least` stand beside each other.
fn across(room: f32, least: f32) -> usize {
    (((room + GAP) / (least + GAP)).floor() as usize).max(1)
}

/// The sign of a document.
fn tile<'a>(t: Tokens, side: f32) -> El<'a> {
    container(icon("pen-line", t.s(side / 2.0), t.primary_text)).center(t.s(side)).style(move |_| surface(t.primary_subtle, Color::TRANSPARENT, 8.0)).into()
}

/// A card that can be pressed.
fn face<'a>(t: Tokens, content: impl Into<El<'a>>, msg: Msg) -> El<'a> {
    let radius = ui::CARD_RADIUS;
    let line = crate::theme::edge(t.card, ui::fade(t.border, 0.7));
    crate::chat::quiet(content, msg, ui::fade(t.accent, 0.4), radius).base(t.card, Some(line), iced::Shadow::default()).into()
}

fn card<'a>(t: Tokens, doc: &Doc) -> El<'a> {
    let words = column![
        crate::fit::fit(shown(&doc.title).to_owned(), t.s(14.0)).font(uifont::medium()).color(t.foreground).line(t.s(20.0)),
        text(format!("Doc · edited {}", while_ago(doc.updated_at))).size(t.s(12.0)).line_height(1.334).color(t.muted_foreground).wrapping(Wrapping::None),
    ]
    .spacing(2);
    let content = container(column![tile(t, 32.0), words].spacing(12)).padding(Padding { top: 16.0, right: 44.0, bottom: 16.0, left: 16.0 }).width(Length::Fill).clip(true);
    let more = ui::icon_btn_small(t, "ellipsis", "More", Msg::Doc(DocMsg::Menu(doc.id.clone())));
    let card = stack![face(t, content, Msg::OpenDoc(doc.id.clone())), container(more).padding(12).align_right(Length::Fill)].width(Length::Fill);
    mouse_area(card).on_right_press(Msg::Doc(DocMsg::Menu(doc.id.clone()))).into()
}

/// The blocks to pick from for what was typed behind a "/", and how many there are
/// (`SlashCommandMenu.tsx`).
fn block_list<'a>(t: Tokens, open: &Open) -> Option<(El<'a>, usize)> {
    let found = open.found()?;
    let count = found.len();
    let list: El<'a> = if found.is_empty() {
        container(text("No matching block").size(t.s(14.0)).line_height(1.43).color(t.muted_foreground)).padding([6, 8]).into()
    } else {
        let rows = found.into_iter().enumerate().map(|(i, command)| {
            let words = column![
                text(command.label).size(t.s(14.0)).line_height(1.43).color(t.foreground),
                text(command.hint).size(t.s(12.0)).line_height(1.334).color(t.muted_foreground),
            ];
            let line = row![icon(sign(command.label), t.s(16.0), t.muted_foreground), words].spacing(10).align_y(Alignment::Center);
            let ground = if i == open.row { t.accent } else { Color::TRANSPARENT };
            let face = container(line).padding([6, 8]).width(Length::Fill).style(move |_| surface(ground, Color::TRANSPARENT, 6.0));
            mouse_area(face).on_press(Msg::Doc(DocMsg::Pick(Some(i)))).interaction(iced::mouse::Interaction::Pointer).into()
        });
        let show = crate::anim::Show { n: open.lit, at: open.row, within: None, to: crate::anim::To::Sight, at_once: true };
        crate::anim::smooth_scroll_show(Column::with_children(rows), key_of(&"doc-blocks"), ui::fade(t.muted_foreground, 0.5), Some(show), true)
    };
    let list = container(list).padding(4).width(t.s(LIST)).max_height(t.s(LIST_TALL)).style(ui::popover(t, 10.0));
    Some((solid(list), count))
}

/// The icon of a block in the list.
fn sign(label: &str) -> &'static str {
    match label {
        "Heading 1" => "heading-1",
        "Heading 2" => "heading-2",
        "Heading 3" => "heading-3",
        "Bulleted list" => "list",
        "Numbered list" => "list-ordered",
        "To-do list" => "list-todo",
        "Quote" => "quote",
        "Code" => "square-code",
        "Divider" => "minus",
        _ => "pilcrow",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alone::Hand;

    #[test]
    fn as_many_cards_as_there_is_room_for() {
        assert_eq!([976.0, 492.0, 491.0, 240.0, 100.0].map(|room| across(room, 240.0)), [3, 2, 1, 1, 1]);
    }

    #[test]
    fn a_document_is_written_and_kept() {
        crate::alone::run("workspace::tests::a_document_from_its_first_letter_on");
    }

    fn types(hand: &mut Hand, app: &mut App, words: &str) {
        for c in words.chars() {
            let key = match c {
                ' ' => "space".to_owned(),
                '\n' => "enter".to_owned(),
                c if c.is_uppercase() => format!("shift+{}", c.to_lowercase()),
                c => c.to_string(),
            };
            hand.keys(app, &key);
        }
    }

    #[ignore = "a_document_is_written_and_kept runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_document_from_its_first_letter_on() {
        if crate::alone::folder().is_none() {
            return;
        }
        let (mut app, _) = App::new();
        app.window = Size::new(1366.0, 768.0);
        let mut hand = Hand::new().await;
        // With Ctrl held, or ⌘ on a Mac.
        let with = |key: &str| format!("{}+{key}", crate::keys::COMMAND);
        drop(app.update(Msg::NewDoc));
        let id = app.doc_in_sight().expect("the new one").to_owned();
        assert_eq!(app.store.state.docs[0].title, "");

        // The title first. Enter goes on into the text.
        hand.focus(&app, TITLE);
        types(&mut hand, &mut app, "Harbor plan\n");
        assert_eq!(app.workspace.open.as_ref().unwrap().title(), "Harbor plan");
        hand.focus(&app, doc_view::ID);
        types(&mut hand, &mut app, "# Berths\nby ");
        hand.keys(&mut app, &with("b"));
        assert!(!app.sidebar_hidden(), "in a document that is bold");
        types(&mut hand, &mut app, "the");
        hand.keys(&mut app, &with("b"));
        types(&mut hand, &mut app, " hour\n");

        // It is kept a moment after the last change, not after each.
        let changes = app.workspace.open.as_ref().unwrap().changes;
        drop(app.update(Msg::Doc(DocMsg::Keep(changes - 1))));
        assert_eq!(app.store.state.docs[0].text, "");
        drop(app.update(Msg::Doc(DocMsg::Keep(changes))));
        assert_eq!((app.store.state.docs[0].title.as_str(), app.store.state.docs[0].text.trim_end()), ("Harbor plan", "# Berths\n\nby **the** hour"));

        // The list of blocks: the third row, a heading of the second level.
        types(&mut hand, &mut app, "/");
        hand.look(&mut app);
        hand.keys(&mut app, "down");
        hand.keys(&mut app, "down");
        assert_eq!(app.workspace.open.as_ref().map(|open| (open.row, open.found().unwrap().len())), Some((2, 10)));
        types(&mut hand, &mut app, "\nWinter");
        // What is copied keeps its looks here, and is plain words elsewhere.
        hand.keys(&mut app, &with("a"));
        hand.keys(&mut app, &with("c"));
        assert_eq!(hand.board.0.as_deref().map(|words| words.contains("by the hour") && !words.contains('*')), Some(true));
        hand.keys(&mut app, &with("end"));
        hand.keys(&mut app, &with("v"));

        // Leaving it keeps it at once, and the way back leads to it.
        drop(app.update(Msg::GoHome));
        let text = app.store.state.docs[0].text.clone();
        assert!(text.starts_with("# Berths\n\nby **the** hour\n\n## Winter\n\n# Berths\n\nby **the** hour"), "{text}");
        assert_eq!(app.doc_in_sight(), None);
        drop(app.update(Msg::NavBack));
        assert_eq!(app.doc_in_sight(), Some(id.as_str()));

        // A press puts the caret where it is, and a double click takes a word.
        hand.look(&mut app);
        hand.keys(&mut app, &with("home"));
        let first = hand.find(&app, &[doc_view::CARET]).expect("the caret");
        let at = Point::new(first.x + 8.0, first.center_y());
        for _ in 0..2 {
            hand.moves(&mut app, at);
            hand.press(&mut app, at);
            hand.release(&mut app, at);
        }
        let marked = app.workspace.open.as_ref().unwrap().sheet.marked();
        assert_eq!(marked, Some((At { block: 0, byte: 0 }, At { block: 0, byte: 6 })));
        // A press beside the text gives up the focus: Ctrl+B is the sidebar's again.
        hand.press(&mut app, Point::new(1300.0, 20.0));
        hand.keys(&mut app, &with("b"));
        assert!(app.sidebar_hidden());

        // Deleting it asks first, and Escape is a no.
        drop(app.update(Msg::Doc(DocMsg::AskDelete(id.clone()))));
        assert!(app.modal_open());
        hand.keys(&mut app, "escape");
        assert!(!app.modal_open() && app.store.state.docs.len() == 1);
        drop(app.update(Msg::GoWorkspace));
        drop(app.update(Msg::Doc(DocMsg::AskRename(id.clone()))));
        drop(app.update(Msg::Doc(DocMsg::Rename("Berths".into()))));
        drop(app.update(Msg::Doc(DocMsg::Done)));
        assert_eq!((app.store.state.docs[0].title.as_str(), &app.store.state.docs[0].text), ("Berths", &text));
        drop(app.update(Msg::Doc(DocMsg::AskDelete(id))));
        drop(app.update(Msg::Doc(DocMsg::Done)));
        assert!(app.store.state.docs.is_empty() && app.page == Page::Workspace);
        // The way back steps over it.
        drop(app.update(Msg::GoHome));
        drop(app.update(Msg::NavBack));
        assert_eq!((app.page == Page::Workspace, app.doc_in_sight()), (true, None));
    }
}
