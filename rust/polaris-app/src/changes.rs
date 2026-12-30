//! The files a turn changed, on a card in its answer (`ChangedFilesTree.tsx` in the Electron
//! app): a tree of their folders, which are closed until they are clicked, with the lines added
//! and removed. A click on a file shows its diff, a right-click the file's menu (`file_menu.rs`).

use crate::app::*;
use crate::chat::quiet;
use crate::diff_tab::{DiffMsg, Scope};
use crate::fit::fit;
use crate::icons::icon;
use crate::theme::Tokens;
use crate::ui::{self, IconBtn, Position, fade};
use crate::uifont::{self, Wrapping, text};
use crate::view::*;
use iced::widget::{Column, column, container, mouse_area, row, space};
use iced::{Alignment, Color, Length, Padding, Task};
use polaris_core::changed::{self, count};
use polaris_core::model::*;
use std::collections::HashSet;

/// The key in the set of open rows for a card whose folders are all open: this plus the index
/// of its message.
const ALL: usize = 12_000_000;
/// So many rows are drawn; the diff has the rest.
const ROWS: usize = 400;
/// A card narrower than this has no room for the words of "Open diff" (`@[24rem]`).
const WORDS_FROM: f32 = 384.0;

#[derive(Debug, Clone)]
pub enum ChangesMsg {
    /// Opens or closes every folder on the card of a thread's message.
    All(String, usize),
    /// Opens or closes one of them.
    Folder(String, usize, String),
}

impl App {
    pub(crate) fn changes_update(&mut self, msg: ChangesMsg) -> Task<Msg> {
        match msg {
            ChangesMsg::All(thread, at) => {
                // What was opened or closed one by one goes with it.
                self.changed_folders.remove(&(thread.clone(), at));
                let key = (thread, ALL + at);
                if !self.expanded.remove(&key) {
                    self.expanded.insert(key);
                }
            }
            ChangesMsg::Folder(thread, at, path) => {
                let flipped = self.changed_folders.entry((thread, at)).or_default();
                if !flipped.remove(&path) {
                    flipped.insert(path);
                }
            }
        }
        Task::none()
    }

    /// The card of the thread's message `at`, `width` wide.
    pub(crate) fn changed_files<'a>(&'a self, t: Tokens, thread: &'a Thread, at: usize, width: f32) -> El<'a> {
        let Some(Message::Changes { files }) = thread.messages.get(at) else { return space().into() };
        let all = self.expanded.contains(&(thread.id.clone(), ALL + at));
        // What the turn did, or, of one from before prompts had a time, what is not committed.
        let sent = crate::turn_files::last_sent(&thread.messages[..at]);
        let show = |file: Option<&FileChange>| Msg::Diff(DiffMsg::Show(sent.map_or(Scope::Uncommitted, Scope::Turn), file.map(|f| f.path.clone())));

        let (added, removed) = files.iter().fold((0, 0), |(a, r), f| (a + f.added, r + f.removed));
        let title = text(format!("{} changed file{}", files.len(), if files.len() == 1 { "" } else { "s" })).size(t.s(12.0)).font(uifont::medium()).color(t.foreground).wrapping(Wrapping::None);
        let mut said = row![title].spacing(12).align_y(Alignment::Center);
        if added + removed > 0 {
            said = said.push(stats(t, added, removed));
        }
        let mut buttons = row![].spacing(4).align_y(Alignment::Center);
        if files.iter().any(|f| f.path.contains(['/', '\\'])) {
            let (glyph, hint) = if all { ("chevrons-down-up", "Collapse all folders") } else { ("chevrons-up-down", "Expand all folders") };
            buttons = buttons.push(IconBtn::new(glyph).small().on(Msg::Changes(ChangesMsg::All(thread.id.clone(), at))).el(t, hint, None, Position::Top));
        }
        let mut open = ui::btn(if width >= t.s(WORDS_FROM) { "Open diff" } else { "" }).icon("file-diff").ghost().small().ink(t.muted_foreground);
        open = open.on(show(files.first()));
        buttons = buttons.push(ui::tip(t, open.el(t), "Open the full diff", None, Position::Top));
        let head = container(row![container(said).width(Length::Fill), buttons].spacing(8).align_y(Alignment::Center)).padding(Padding { top: 6.0, bottom: 6.0, left: 12.0, right: 8.0 });

        let none = HashSet::new();
        let flipped = self.changed_folders.get(&(thread.id.clone(), at)).unwrap_or(&none);
        let tree = changed::tree(files);
        let nested = tree.iter().any(|n| n.inside.is_some());
        let rows = changed::rows(&tree, &|path| flipped.contains(path) != all);
        let folder = self.thread_dir(&thread.id);
        let mut list = Column::new();
        for r in rows.iter().take(ROWS) {
            let left = 8.0 + r.depth as f32 * 14.0;
            let small = |glyph: &str, alpha: f32| icon(glyph, t.s(14.0), fade(t.muted_foreground, alpha));
            let face = |line| container(line).padding(Padding { top: 6.0, bottom: 6.0, left, right: 8.0 }).width(Length::Fill);
            let line = row![].spacing(8).align_y(Alignment::Center);
            let line = if r.node.inside.is_some() {
                line.push(small(if r.open { "chevron-down" } else { "chevron-right" }, 0.7))
                    .push(small(if r.open { "folder" } else { "folder-closed" }, 0.75))
                    .push(name(&r.node.name, t.s(11.0), t.s(16.0), fade(t.muted_foreground, 0.9)))
            } else {
                // Its icon stands under those of the folders.
                let line = if nested { line.push(space().width(t.s(14.0))) } else { line };
                line.push(crate::file_icons::file_icon(t, &r.node.name, t.s(14.0))).push(name(&r.node.name, t.s(12.0), t.s(16.0), fade(t.foreground, 0.85)))
            };
            let line = if r.node.inside.is_none() || r.node.added + r.node.removed > 0 {
                line.push(row![cell(t, '+', r.node.added), cell(t, '-', r.node.removed)].spacing(8))
            } else {
                line
            };
            let msg = if r.node.inside.is_some() {
                Msg::Changes(ChangesMsg::Folder(thread.id.clone(), at, r.node.path.clone()))
            } else {
                // The diff takes the name as git gave it.
                show(files.iter().find(|f| f.path == r.node.path || f.path.replace('\\', "/") == r.node.path))
            };
            let item = quiet(face(line), msg, fade(t.accent, 0.6), 6.0);
            list = list.push(match folder.as_ref().filter(|_| r.node.inside.is_none()) {
                Some(dir) => mouse_area(item).on_right_press(Msg::File(crate::file_menu::FileMsg::Menu(dir.join(&r.node.path), crate::file_menu::Origin::Changed))).into(),
                None => El::from(item),
            });
        }
        if rows.len() > ROWS {
            list = list.push(container(text(format!("+{} more", rows.len() - ROWS)).size(t.s(11.0)).color(t.muted_foreground)).padding([4, 8]));
        }
        let bg = if t.dark { fade(t.input, 0.2) } else { t.muted };
        let card = container(column![head, container(list).padding(8)]).width(Length::Fill).style(move |_| surface(bg, Color::TRANSPARENT, 8.0));
        crate::winter::frost(card, 8.0).snow(6.0).key(key_of(&(&thread.id, at))).el()
    }
}

/// A name in the code font that keeps its end when it is too long (`MiddleTruncate`).
fn name<'a>(name: &str, size: f32, line: f32, ink: Color) -> El<'a> {
    container(fit(name.to_owned(), size).font(uifont::code_font()).color(ink).line(line).keep_end()).width(Length::Fill).into()
}

/// Both beside words of 12 px. The letters of the code font stand higher in their line.
pub(crate) fn stats<'a>(t: Tokens, added: usize, removed: usize) -> El<'a> {
    let both = row![stat(t, '+', added, 12.0), stat(t, '-', removed, 12.0)].spacing(4);
    container(both).padding(iced::padding::top(t.s(3.0))).into()
}

fn stat<'a>(t: Tokens, sign: char, lines: usize, size: f32) -> El<'a> {
    text(format!("{sign}{}", count(lines))).size(t.s(size)).font(uifont::code_font()).color(if sign == '+' { t.added() } else { t.removed() }).wrapping(Wrapping::None).into()
}

/// The same in a column of its own, four characters wide.
fn cell<'a>(t: Tokens, sign: char, lines: usize) -> El<'a> {
    let long = count(lines).len() > 3;
    container(stat(t, sign, lines, 10.0)).width(if long { Length::Shrink } else { Length::Fixed(t.s(24.0)) }).align_x(Alignment::End).into()
}
