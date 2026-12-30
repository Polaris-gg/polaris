//! Workspace: the documents.

use crate::app::*;
use crate::icons::icon;
use crate::theme::Tokens;
use crate::view::*;
use polaris_core::model::Doc;
use iced::widget::{Column, button, column, container, row, text_editor};
use crate::uifont::{Wrapping, text};
use iced::{Alignment, Background, Border, Color, Length, Padding};

/// The field with a document's text.
pub const DOC: &str = "doc-text";

impl App {
    pub fn workspace_page(&self, t: Tokens) -> El<'_> {
        let mut docs = Column::new().spacing(4);
        let mut sorted: Vec<&Doc> = self.store.state.docs.iter().collect();
        sorted.sort_by_key(|d| std::cmp::Reverse(d.updated_at));
        for d in sorted {
            let active = self.active_doc.as_deref() == Some(d.id.as_str());
            docs = docs.push(
                button(row![text(&d.title).size(t.s(13.0)).width(Length::Fill).wrapping(Wrapping::None), text(ago(d.updated_at)).size(t.s(11.0)).color(t.muted_foreground)])
                    .on_press(Msg::OpenDoc(d.id.clone()))
                    .width(Length::Fill)
                    .padding([7, 10])
                    .flat(active.then_some(t.accent), t.accent, t.foreground, 8.0),
            );
        }
        let new = button(row![icon("square-pen", t.s(13.0), t.primary_foreground), text("New document").size(t.s(12.0)).color(t.primary_foreground)].spacing(6).align_y(Alignment::Center))
            .on_press(Msg::NewDoc)
            .padding([7, 12])
            .style(move |_, status| iced::widget::button::Style {
                background: Some(Background::Color(if matches!(status, iced::widget::button::Status::Hovered) { t.primary_hover } else { t.primary })),
                text_color: t.primary_foreground,
                border: Border { radius: 10.0.into(), ..Default::default() },
                ..Default::default()
            });
        let left = container(column![new, docs].spacing(12)).width(240).padding(12);

        let editor: El<'_> = match self.active_doc.as_deref().and_then(|id| self.store.state.docs.iter().find(|d| d.id == id)) {
            Some(d) => column![
                row![
                    crate::fields::input("Title", &d.title, Msg::DocTitle, |i| i.font(crate::uifont::current()).size(t.s(20.0)).padding(0).style(move |_, _| iced::widget::text_input::Style {
                        background: Background::Color(Color::TRANSPARENT),
                        border: Border::default(),
                        icon: t.muted_foreground,
                        placeholder: t.muted_foreground,
                        value: t.foreground,
                        selection: t.primary_subtle,
                    })),
                    button(icon("trash", t.s(15.0), t.muted_foreground)).on_press(Msg::DeleteDoc(d.id.clone())).padding(6).flat(None, t.error_surface, t.muted_foreground, 6.0),
                ]
                .align_y(Alignment::Center),
                crate::fields::editor(text_editor(&self.doc_editor).id(DOC).font(crate::uifont::current())
                    .placeholder("Write here…")
                    .on_action(Msg::DocEditor)
                    .size(t.s(14.0))
                    .height(Length::Fill)
                    .style(move |_, _| text_editor::Style {
                        background: Background::Color(Color::TRANSPARENT),
                        border: Border::default(),
                        placeholder: t.muted_foreground,
                        value: t.foreground,
                        selection: t.primary_subtle,
                    }), &format!("doc:{}", d.id), &self.doc_editor, Msg::DocEditor),
            ]
            .spacing(12)
            .into(),
            None => container(text("Create a document or pick one.").size(t.s(14.0)).color(t.muted_foreground)).center(Length::Fill).into(),
        };
        let right = container(editor).padding(Padding { top: 28.0, right: 32.0, bottom: 24.0, left: 24.0 }).width(Length::Fill).height(Length::Fill);
        row![
            container(left).height(Length::Fill).style(move |_| iced::widget::container::Style { border: Border { color: t.border, width: 1.0, radius: 0.0.into() }, ..Default::default() }),
            right
        ]
        .into()
    }
}
