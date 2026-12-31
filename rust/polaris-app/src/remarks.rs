//! Comments on lines (`AnnotatableCodeView.tsx`, `DiffCommentAnnotation.tsx` and the half of
//! `FilePreviewPanel.tsx` that is about them in the Electron app). Lines that were picked in the
//! Diff tab or in an open file get a field under them. What is said there waits among the
//! composer's quotes for the next message: as a chip there, and as a note under its lines. How an
//! agent reads it is `polaris_core::remark`'s business.

use crate::anim::To;
use crate::app::{App, Msg};
use crate::diff_view::{Lines, Note};
use crate::fit::fit;
use crate::icons::icon;
use crate::notes::Tone;
use crate::theme::Tokens;
use crate::ui::{self, IconBtn, Position, fade};
use crate::uifont::{self, Wrapping, text};
use crate::view::{El, surface};
use iced::widget::{Column, column, container, row, space, stack, text_editor};
use iced::{Alignment, Color, Length, Padding, Task};
use polaris_core::context::Quote;
use polaris_core::diff::{FileDiff, Side};
use polaris_core::remark::{self, Shift, Spot};
use std::collections::HashSet;
use std::path::Path;

/// How much of the code the details of a comment show, and those of an excerpt (`max-h-80`).
const CODE_LINES: usize = 12;
const EXCERPT_LINES: usize = 15;
pub(crate) const DETAILS_W: f32 = 380.0;

/// Where a comment is written: for the agent of this thread, about lines of this section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub thread: String,
    pub section: String,
}

/// A comment that is being written. One at a time in each list of lines.
pub struct Form {
    field: Field,
    /// What it is about, with nothing said yet: the lines as they were when they were picked.
    about: Quote,
    ends: (Spot, Spot),
    words: text_editor::Content,
}

#[derive(Debug, Clone)]
pub enum RemarkMsg {
    Edit(Field, text_editor::Action),
    Save(Field),
    Cancel(Field),
    /// The Escape key in it.
    Escape(Field),
    /// Takes back the one with this number, of those that wait in the thread's composer.
    Drop(String, usize),
    /// To the lines of the composer's quote with this number.
    Show(usize),
    /// To a file that was commented on in a message, and a line of it.
    Open(String, Option<usize>),
}

/// What there is between the lines of a list, and whether lines can be picked in it.
pub struct Notes<'a> {
    pub notes: Vec<Note<'a, Msg>>,
    pub picked: Option<Lines>,
    pub free: bool,
}

impl Notes<'_> {
    /// Which of them stands under this line.
    pub fn at(&self, file: usize, line: Spot) -> Option<usize> {
        self.notes.iter().position(|note| (note.file, note.at) == (file, line))
    }
}

impl Form {
    fn at(&self) -> Option<&remark::Lines> {
        self.about.lines.as_ref()
    }

    pub fn is_of(&self, thread: &str) -> bool {
        self.field.thread == thread
    }

    fn blank(&self) -> bool {
        self.words.text().trim().is_empty()
    }
}

fn field_id(field: &Field) -> iced::widget::Id {
    iced::widget::Id::from(format!("remark:{}:{}", field.thread, field.section))
}

/// The comments of a section among `quotes`, by the file and the line each stands under.
fn saved<'a>(quotes: &'a [Quote], section: &str, place: impl Fn(&str) -> Option<usize>) -> Vec<(usize, Spot, Vec<(usize, &'a Quote)>)> {
    let mut all: Vec<(usize, Spot, Vec<(usize, &Quote)>)> = vec![];
    for (i, quote) in quotes.iter().enumerate() {
        let Some(lines) = quote.lines.as_ref().filter(|lines| lines.section == section) else { continue };
        let (Some(file), Some((_, last))) = (place(&lines.path), lines.ends(&quote.text)) else { continue };
        match all.iter_mut().find(|(f, at, _)| (*f, *at) == (file, last)) {
            Some((.., here)) => here.push((i, quote)),
            None => all.push((file, last, vec![(i, quote)])),
        }
    }
    all
}

/// The line of a file to go to for a comment that was made there.
pub fn line_of(quote: &Quote) -> Option<usize> {
    let (first, last) = quote.lines.as_ref()?.ends(&quote.text)?;
    [first, last].into_iter().find(|(side, _)| *side == Side::New).map(|(_, line)| line)
}

impl App {
    fn remark_form(&self, field: &Field) -> Option<&Form> {
        self.remarks.iter().find(|f| f.field == *field)
    }

    fn remark_close(&mut self, field: &Field) -> Option<Form> {
        let at = self.remarks.iter().position(|f| f.field == *field)?;
        Some(self.remarks.remove(at))
    }

    /// What waits in a thread's composer to go with its next message.
    pub(crate) fn quotes_in(&self, thread: &str) -> &[Quote] {
        if self.active_thread.as_deref() == Some(thread) { &self.quotes } else { self.quotes_of.get(thread).map_or(&[], Vec::as_slice) }
    }

    pub(crate) fn quotes_in_mut(&mut self, thread: &str) -> &mut Vec<Quote> {
        if self.active_thread.as_deref() == Some(thread) { &mut self.quotes } else { self.quotes_of.entry(thread.to_owned()).or_default() }
    }

    /// Lines were picked: a field opens under them. `about`: those lines, with nothing said yet. A
    /// comment with words in it that is somewhere out of sight comes first.
    pub(crate) fn remark_begin(&mut self, thread: &str, about: Quote, ends: (Spot, Spot)) -> Task<Msg> {
        let Some(section) = about.lines.as_ref().map(|lines| lines.section.clone()) else { return Task::none() };
        let field = Field { thread: thread.to_owned(), section };
        if self.remark_form(&field).is_none_or(Form::blank) {
            self.remark_close(&field);
            self.remarks.push(Form { field: field.clone(), about, ends, words: text_editor::Content::new() });
        }
        let Some(form) = self.remark_form(&field) else { return Task::none() };
        let (path, last) = (form.at().map(|lines| lines.path.clone()).unwrap_or_default(), form.ends.1);
        Task::batch([self.remark_sight(&field, &path, last, To::Sight), iced::widget::operation::focus(field_id(&field))])
    }

    /// Brings what stands under a line into sight, in the list it is in.
    fn remark_sight(&mut self, field: &Field, path: &str, at: Spot, to: To) -> Task<Msg> {
        match field.section.as_str() {
            _ if self.page == crate::app::Page::Combined => {
                self.combined_note(&field.thread, path, at, to);
                Task::none()
            }
            section if section.starts_with("file:") => self.file_note(path, at, to),
            section => self.diff_note(section, path, at, to),
        }
    }

    pub(crate) fn remark_update(&mut self, msg: RemarkMsg) -> Task<Msg> {
        match msg {
            RemarkMsg::Edit(field, action) => {
                if let Some(form) = self.remarks.iter_mut().find(|f| f.field == field) {
                    form.words.perform(action);
                }
            }
            RemarkMsg::Save(field) => {
                if self.remark_form(&field).is_none_or(Form::blank) {
                    return Task::none();
                }
                if let Some(form) = self.remark_close(&field) {
                    let mut quote = form.about;
                    quote.say(&form.words.text());
                    let waiting = self.quotes_in_mut(&field.thread);
                    if !waiting.contains(&quote) {
                        waiting.push(quote);
                    }
                }
            }
            RemarkMsg::Cancel(field) => drop(self.remark_close(&field)),
            // It closes what is over the window first, as everywhere.
            RemarkMsg::Escape(field) if !self.covered() => drop(self.remark_close(&field)),
            RemarkMsg::Escape(_) => {}
            RemarkMsg::Drop(thread, i) => {
                let waiting = self.quotes_in_mut(&thread);
                if i < waiting.len() {
                    waiting.remove(i);
                }
            }
            RemarkMsg::Show(i) => {
                let (Some(quote), Some(thread)) = (self.quotes.get(i), self.active_thread.clone()) else { return Task::none() };
                let Some((lines, (_, last))) = quote.lines.as_ref().and_then(|lines| Some((lines, lines.ends(&quote.text)?))) else { return Task::none() };
                let (field, path) = (Field { thread, section: lines.section.clone() }, lines.path.clone());
                return self.remark_sight(&field, &path, last, To::Middle);
            }
            RemarkMsg::Open(path, line) => {
                let Some(file) = self.active_thread.as_deref().and_then(|id| self.thread_dir(id)).map(|dir| dir.join(&path)) else { return Task::none() };
                if !file.is_file() {
                    self.say(Tone::Info, "This file is not there any more", path);
                    return Task::none();
                }
                return self.open_file(file, line, true);
            }
        }
        Task::none()
    }

    /// A file was edited: the comments on it go along with their lines, and say what is in those
    /// now. `dir`: the folder it was opened from, `path`: its path there.
    pub(crate) fn remarks_follow(&mut self, dir: &Path, path: &str, file: &FileDiff, shift: Shift) {
        let section = format!("file:{path}");
        let of = |quote: &Quote| quote.lines.as_ref().filter(|lines| lines.section == section).map(|lines| (shift.moved(lines.from) + 1, shift.moved(lines.to) + 1));
        let follow = |quote: &mut Quote| {
            if let Some((first, last)) = of(quote) {
                *quote = remark::on_file(path, file, first, last, &quote.comment.clone());
            }
        };
        // (Another project can have a file of that name.)
        let threads: HashSet<String> = self.store.state.threads.iter().filter(|t| self.workplace(t) == Some(dir)).map(|t| t.id.clone()).collect();
        if self.active_thread.as_ref().is_some_and(|id| threads.contains(id)) {
            self.quotes.iter_mut().for_each(follow);
        }
        self.quotes_of.iter_mut().filter(|(id, _)| threads.contains(*id)).for_each(|(_, quotes)| quotes.iter_mut().for_each(follow));
        for form in self.remarks.iter_mut().filter(|form| threads.contains(&form.field.thread)) {
            if let Some((first, last)) = of(&form.about) {
                (form.ends.0.1, form.ends.1.1) = (first, last);
                follow(&mut form.about);
            }
        }
    }

    /// What stands between the lines of `files`: the field of the comment being written there, then
    /// those that wait in the thread's composer. `place`: where a path is among the files.
    pub(crate) fn remark_notes<'a>(&'a self, t: Tokens, field: &Field, files: &[FileDiff], open: &[bool], place: impl Fn(&str) -> Option<usize>) -> Notes<'a> {
        let mut all = Notes { notes: vec![], picked: None, free: true };
        if let Some(form) = self.remark_form(field)
            && let Some(file) = form.at().and_then(|lines| place(&lines.path))
            && let Some(at) = files.get(file).and_then(|f| remark::nearest(f, form.ends.1))
        {
            all.notes.push(Note { file, at, face: form_face(t, form) });
            all.picked = Some((file, form.ends.0, form.ends.1));
            // With words in it and in sight it is finished first.
            all.free = form.blank() || open.get(file) != Some(&true);
        }
        for (file, at, here) in saved(self.quotes_in(&field.thread), &field.section, place) {
            all.notes.push(Note { file, at, face: saved_face(t, &field.thread, here) });
        }
        all
    }
}

/// The comments under a line, which wait in the composer.
fn saved_face<'a>(t: Tokens, thread: &str, here: Vec<(usize, &'a Quote)>) -> El<'a> {
    let rule = || ui::rule_of(fade(t.border, 0.3));
    let mut list = Column::new().push(rule());
    for (i, quote) in here {
        let words = text(quote.comment.as_str()).size(t.s(14.0)).line_height(20.0 / 14.0).color(t.foreground).wrapping(Wrapping::WordOrGlyph).width(Length::Fill);
        let mark = container(icon("message-circle", t.s(14.0), fade(t.primary_text, 0.7))).padding(Padding { top: t.s(3.0), ..Padding::ZERO });
        let ground = fade(t.primary, 0.045);
        let face = container(row![mark, words].spacing(t.s(10.0))).padding(Padding { top: 10.0, right: t.s(36.0), bottom: 10.0, left: 12.0 }).width(Length::Fill).style(move |_| surface(ground, Color::TRANSPARENT, 0.0));
        let drop = IconBtn::new("trash-2").small().on(Msg::Remark(RemarkMsg::Drop(thread.to_owned(), i))).el(t, "Delete comment", None, Position::Top);
        let drop = container(drop).width(Length::Fill).align_x(Alignment::End).padding(Padding { top: 6.0, right: 8.0, ..Padding::ZERO });
        let line = container(space().width(2)).height(Length::Fill).style(move |_| surface(fade(t.primary, 0.55), Color::TRANSPARENT, 0.0));
        list = list.push(stack![iced::widget::hover(face, drop), line]).push(rule());
    }
    list.width(Length::Fill).into()
}

/// The field for a comment, and its buttons.
fn form_face<'a>(t: Tokens, form: &'a Form) -> El<'a> {
    let on = |msg: fn(Field) -> RemarkMsg| Msg::Remark(msg(form.field.clone()));
    let act = || {
        let field = form.field.clone();
        move |a| Msg::Remark(RemarkMsg::Edit(field.clone(), a))
    };
    let (save, escape) = (on(RemarkMsg::Save), on(RemarkMsg::Escape));
    let field = text_editor(&form.words)
        .id(field_id(&form.field))
        .font(uifont::current())
        .placeholder("Add a comment…")
        .on_action(act())
        .height(Length::Shrink)
        .min_height(t.s(66.0))
        .max_height(t.s(256.0))
        .size(t.s(14.0))
        .line_height(20.0 / 14.0)
        .padding([4, 9])
        .key_binding(move |kp| {
            use iced::keyboard::{Key, key::Named};
            if matches!(kp.status, text_editor::Status::Focused { .. }) {
                match kp.key {
                    Key::Named(Named::Enter) if kp.modifiers.command() && !kp.modifiers.shift() => return Some(text_editor::Binding::Custom(save.clone())),
                    Key::Named(Named::Escape) => return Some(text_editor::Binding::Custom(escape.clone())),
                    _ => {}
                }
            }
            text_editor::Binding::from_key_press(kp)
        })
        .style(move |_, status| ui::editor_style(t, status));
    let field = crate::fields::editor(field, &format!("{:?}:{:?}", form.field, form.ends), &form.words, act());
    let hint = if cfg!(target_os = "macos") { "⌘ Enter to add" } else { "Ctrl Enter to add" };
    let foot = row![
        // It gives way to the buttons where the column is narrow.
        fit(hint, t.s(10.0)).color(fade(t.muted_foreground, 0.7)).width(Length::Fill),
        ui::btn("Cancel").small().ghost().ink(t.muted_foreground).on(on(RemarkMsg::Cancel)).el(t),
        ui::btn("Comment").small().primary().on_maybe((!form.blank()).then(|| on(RemarkMsg::Save))).el(t),
    ];
    container(column![field, foot.spacing(4).align_y(Alignment::Center)].spacing(6)).padding(12).width(Length::Fill).into()
}

/// What the chip of a comment has to say: where the lines are, what is said about them, and how
/// they begin (`ComposerReviewCommentDetails`).
pub(crate) fn details<'a>(t: Tokens, quote: &Quote, lines: &remark::Lines) -> El<'a> {
    if lines.in_terminal() {
        return excerpt(t, quote, lines);
    }
    let head = column![
        fit(lines.path.clone(), t.s(12.0)).font(uifont::medium()).color(t.foreground).keep_end(),
        text([&*lines.title, &*lines.range].into_iter().filter(|words| !words.is_empty()).collect::<Vec<_>>().join(" · ")).size(t.s(11.0)).color(t.muted_foreground),
    ];
    let mut all = column![head.spacing(2)].spacing(8);
    if !quote.comment.is_empty() {
        all = all.push(text(crate::chat::clip_chars(&quote.comment, 600)).size(t.s(13.0)).line_height(1.45).color(t.foreground).wrapping(Wrapping::WordOrGlyph));
    }
    if quote.text.is_empty() {
        return container(all).padding([4, 2]).width(t.s(DETAILS_W - 20.0)).into();
    }
    let changes = lines.fence == "diff";
    let shown = quote.text.lines().filter(|line| !(changes && line.starts_with("@@"))).take(CODE_LINES);
    let code = shown.map(|line| {
        let ink = match line.as_bytes().first() {
            Some(b'+') if changes => t.success_text,
            Some(b'-') if changes => t.error_text,
            _ => fade(t.foreground, 0.85),
        };
        fit(line.replace('\t', "    "), t.s(12.0)).font(uifont::code_font()).color(ink).line(t.s(18.0)).into()
    });
    let code = container(Column::with_children(code)).padding([6, 8]).width(Length::Fill);
    all = all.push(code.style(move |_| surface(fade(t.foreground, 0.04), crate::theme::edge(t.popover, fade(t.border, 0.7)), 6.0)));
    container(all).padding([4, 2]).width(t.s(DETAILS_W - 20.0)).into()
}

/// The same of lines of a terminal (`TerminalContextInlineChip.tsx`).
fn excerpt<'a>(t: Tokens, quote: &Quote, lines: &remark::Lines) -> El<'a> {
    let edge = crate::theme::edge(t.popover, fade(t.border, 0.7));
    let range = lines.range.replacen('l', "L", 1).replace('-', "\u{2013}");
    let head = row![
        icon("terminal", t.s(16.0), t.success_text),
        fit(lines.path.clone(), t.s(14.0)).font(uifont::medium()).color(t.foreground).width(Length::Fill),
        text(range).size(t.s(12.0)).color(t.muted_foreground),
    ];
    let shown = quote.text.lines().take(EXCERPT_LINES);
    let code = shown.map(|line| fit(line.replace('\t', "    "), t.s(12.0)).font(uifont::code_font()).color(t.foreground).line(t.s(19.5)).into());
    let code = container(Column::with_children(code)).padding(12).width(Length::Fill).style(move |_| container::Style { background: Some(t.muted.into()), ..Default::default() });
    let all = column![container(head.spacing(8).align_y(Alignment::Center)).padding([8, 12]), ui::rule_of(edge), code];
    let around = container(all).padding(1).width(t.s(DETAILS_W - 20.0)).style(move |_| surface(Color::TRANSPARENT, edge, 6.0));
    container(around).padding([4, 0]).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: &str = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -4,3 +4,3 @@\n four\n-five\n+5\n six\n";

    #[test]
    fn comments_stand_together_under_the_line_they_end_at() {
        let file = polaris_core::diff::parse(PATCH).remove(0);
        let on = |section: &str, a: Spot, b: Spot, words: &str| remark::on_diff(section, "Changes", &file, a, b, words).unwrap();
        let (old, new) = (|n| (Side::Old, n), |n| (Side::New, n));
        let quotes = ["a reply".into(), on("branch", new(4), new(5), "one"), on("branch", old(5), old(5), "two"), on("branch", new(5), new(5), "three"), on("unstaged", new(5), new(5), "elsewhere")];
        let found = |section: &str, place: fn(&str) -> Option<usize>| saved(&quotes, section, place).into_iter().map(|(file, at, here)| (file, at, here.into_iter().map(|(i, q)| (i, q.comment.clone())).collect::<Vec<_>>())).collect::<Vec<_>>();
        let is_a: fn(&str) -> Option<usize> = |path| (path == "src/a.rs").then_some(2);
        assert_eq!(found("branch", is_a), [(2, new(5), vec![(1, "one".into()), (3, "three".into())]), (2, old(5), vec![(2, "two".into())])]);
        assert_eq!(found("unstaged", is_a), [(2, new(5), vec![(4, "elsewhere".into())])]);
        assert_eq!(found("branch", |_| None), [], "that file is not in the list");
        assert_eq!(found("turn:1", is_a), []);
        // Where a message leads that was sent with them: to what is still there.
        assert_eq!(quotes.each_ref().map(line_of), [None, Some(4), None, Some(5), Some(5)]);
    }
}
