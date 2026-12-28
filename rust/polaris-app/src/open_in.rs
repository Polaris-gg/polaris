//! "Open in": the project's folder in an editor that is installed, from the thread's card and
//! with its shortcut (`OpenInPicker.tsx` in the Electron app, which shows a menu where this
//! lists the editors inside the card, as the branches are). Which editors there are and where
//! they are looked for: `polaris_core::editors`.

use crate::app::*;
use crate::details::{label, more, press};
use crate::fit::fit;
use crate::theme::Tokens;
use crate::ui::{self, fade};
use crate::view::*;
use iced::widget::{Column, button, container, row};
use iced::{Alignment, Length, Padding, Task};
use polaris_core::editors;
use polaris_core::model::*;

/// A row of the list is this high, and so many of them show before it scrolls.
const LINE: f32 = 28.0;
const LINES: usize = 6;

/// What the window knows of the editors on this computer.
#[derive(Default)]
pub struct OpenIn {
    /// The editors found, in the list's order. `None` until the first look has come back.
    pub found: Option<Vec<&'static str>>,
    /// The list is open under the card's row.
    pub picking: bool,
}

impl OpenIn {
    /// The editors to offer. Every system shows folders, so the file manager is there before
    /// the look has come back too.
    pub fn offered(&self) -> &[&'static str] {
        self.found.as_deref().unwrap_or(&[editors::FILE_MANAGER])
    }

    /// The editor "Open in" names: the one used last while it is installed, else the first found.
    pub fn preferred(&self, last: Option<&str>) -> &'static str {
        editors::preferred(last, self.offered()).unwrap_or(editors::FILE_MANAGER)
    }
}

#[derive(Debug, Clone)]
pub enum OpenInMsg {
    /// The look through the computer came back.
    Found(Vec<&'static str>),
    /// Opens or closes the list.
    Toggle,
    /// Opens a project's folder in the preferred editor.
    Favorite(String),
    /// Opens a project's folder in this editor, which is the preferred one from then on.
    Pick(String, &'static str),
    /// The editor was started, or why it was not.
    Opened(&'static str, Result<(), String>),
}

/// Looks for the editors, off the window's own thread: it reads folders.
pub fn look() -> Task<Msg> {
    Task::perform(async { tokio::task::spawn_blocking(editors::installed).await.unwrap_or_default() }, |found| Msg::OpenIn(OpenInMsg::Found(found)))
}

/// An editor's name here: the file manager goes by the system's word for it.
pub(crate) fn name(id: &str) -> &'static str {
    editors::by_id(id).map_or("editor", |e| e.label_on(std::env::consts::OS))
}

pub(crate) fn logo<'a>(t: Tokens, id: &str) -> El<'a> {
    container(crate::icons::editor_logo(id, t.s(16.0), t)).center_x(t.s(16.0)).into()
}

impl App {
    pub fn preferred_editor(&self) -> &'static str {
        self.open_in.preferred(self.settings().last_editor.as_deref())
    }

    pub fn open_in_update(&mut self, msg: OpenInMsg) -> Task<Msg> {
        match msg {
            OpenInMsg::Found(found) => self.open_in.found = Some(found),
            OpenInMsg::Toggle => {
                self.open_in.picking = !self.open_in.picking;
                if self.open_in.picking {
                    // An editor installed since the last look is in the list.
                    return look();
                }
            }
            OpenInMsg::Favorite(project) => return self.open_in_update(OpenInMsg::Pick(project, self.preferred_editor())),
            OpenInMsg::Pick(project, id) => {
                self.open_in.picking = false;
                let Some(p) = self.project(&project) else { return Task::none() };
                if p.remote.is_some() {
                    self.notice = Some(format!("This folder is on another machine: {}", self.location(p)));
                    return Task::none();
                }
                let dir = self.checkout_path(p).clone();
                if self.settings().last_editor.as_deref() != Some(id) {
                    self.store.state.settings.last_editor = Some(id.to_owned());
                    self.persist();
                }
                if id == editors::FILE_MANAGER {
                    return self.open_in_system(dir);
                }
                return Task::perform(
                    async move { tokio::task::spawn_blocking(move || editors::open(id, &dir).map_err(|e| format!("{e:#}"))).await.unwrap_or_else(|e| Err(e.to_string())) },
                    move |r| Msg::OpenIn(OpenInMsg::Opened(id, r)),
                );
            }
            OpenInMsg::Opened(id, Err(e)) => {
                self.notice = Some(format!("Could not open {}: {e}", name(id)));
                // It may be gone: the list is made again.
                return look();
            }
            OpenInMsg::Opened(_, Ok(())) => {}
        }
        Task::none()
    }

    /// The card's "Open in" row and, while it is open, the editors under it.
    pub(crate) fn open_in_rows<'a>(&'a self, t: Tokens, p: &'a Project) -> El<'a> {
        let preferred = self.preferred_editor();
        let chevron = if self.open_in.picking { "chevron-up" } else { "chevron-down" };
        let head = row![
            press(t, row![logo(t, preferred), label(t, format!("Open in {}", name(preferred)), 1.0)], Some(Msg::OpenIn(OpenInMsg::Favorite(p.id.clone())))),
            more(t, chevron, "Choose editor", Msg::OpenIn(OpenInMsg::Toggle)),
        ]
        .align_y(Alignment::Center);
        let mut rows = Column::new().push(head);
        if self.open_in.picking {
            let offered = self.open_in.offered();
            // A list that scrolls leaves its bar room beside the rows.
            let bar = if offered.len() > LINES { 10.0 } else { 0.0 };
            let mut list = Column::new().padding(Padding { right: bar, ..Padding::ZERO });
            for id in offered.iter().copied() {
                let mut line = row![logo(t, id), fit(name(id), t.s(12.0)).color(fade(t.foreground, 0.8)).width(Length::Fill)].spacing(10).align_y(Alignment::Center);
                if id == preferred
                    && let Some(keys) = crate::keys::hint(crate::keys::Action::OpenIn)
                {
                    line = line.push(ui::kbd(t, keys));
                }
                let pick = Msg::OpenIn(OpenInMsg::Pick(p.id.clone(), id));
                list = list.push(crate::anim::hover(
                    button(container(line).center_y(t.s(LINE)).padding([0, 10]).width(Length::Fill)).padding(0).width(Length::Fill).on_press(pick).style(|_, _| button::Style::default()),
                    t.accent,
                    8.0,
                ));
            }
            rows = rows.push(container(iced::widget::scrollable(list).height(Length::Shrink)).max_height(t.s(LINE * LINES as f32 + 4.0)));
        }
        rows.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_manager_is_offered_until_the_editors_are_known() {
        let mut known = OpenIn::default();
        assert_eq!(known.offered(), [editors::FILE_MANAGER]);
        assert_eq!(known.preferred(Some("zed")), editors::FILE_MANAGER);
        known.found = Some(vec!["vscode", "zed", editors::FILE_MANAGER]);
        assert_eq!(known.preferred(None), "vscode");
        assert_eq!(known.preferred(Some("zed")), "zed");
        // The one used last was taken off the computer.
        assert_eq!(known.preferred(Some("cursor")), "vscode");
        assert_eq!(known.preferred(Some(editors::FILE_MANAGER)), editors::FILE_MANAGER);
    }

    #[test]
    fn every_editor_has_a_name() {
        for editor in editors::EDITORS {
            assert!(!name(editor.id).is_empty() && name(editor.id) != "editor", "{}", editor.id);
        }
        assert_eq!(name("no such editor"), "editor");
    }
}
