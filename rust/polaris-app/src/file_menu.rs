//! The menu of a file, by right-click where files are listed (`fileContextMenu.ts` in the
//! Electron app): it opens the file, shows it in its folder, or opens it in one of the editors
//! found on this computer.

use crate::app::*;
use crate::open_in::{logo, name};
use crate::theme::Tokens;
use crate::ui;
use crate::view::*;
use iced::{Point, Size, Task};
use polaris_core::{editors, platform};
use std::path::{Path, PathBuf};

pub struct FileMenu {
    path: PathBuf,
    at: Point,
}

#[derive(Debug, Clone)]
pub enum FileMsg {
    /// Right-click on a file.
    Menu(PathBuf),
    Close,
    /// Opens it with the system's program for it.
    Open,
    /// Shows it in the system's file manager.
    Reveal,
    /// Opens it in this editor.
    With(&'static str),
    /// It was done, or what could not be done and why.
    Done(Result<(), (String, String)>),
}

/// "Reveal in File Explorer", by the system's name for it (`fileExplorerLabel.ts`).
pub(crate) fn reveal_label() -> String {
    format!("Reveal in {}", platform::file_manager(std::env::consts::OS))
}

/// Says how it went; `what`: the title for when it did not.
fn done(what: String) -> impl Fn(Result<(), String>) -> Msg + Send + 'static {
    move |r| Msg::File(FileMsg::Done(r.map_err(|e| (what.clone(), e))))
}

impl App {
    pub(crate) fn file_update(&mut self, msg: FileMsg) -> Task<Msg> {
        match msg {
            FileMsg::Menu(path) => self.file_menu = Some(FileMenu { path, at: self.cursor }),
            FileMsg::Close => self.file_menu = None,
            FileMsg::Done(Ok(())) => {}
            FileMsg::Done(Err((what, why))) => self.failed(what, why),
            FileMsg::Open | FileMsg::Reveal | FileMsg::With(_) => {
                let Some(FileMenu { path, .. }) = self.file_menu.take() else { return Task::none() };
                return match msg {
                    FileMsg::Reveal => self.reveal_file(path),
                    FileMsg::With(id) => self.open_file_with(path, id),
                    _ => self.open_file_outside(path),
                };
            }
        }
        Task::none()
    }

    /// A file that is gone would open some other folder (Explorer), or say nothing.
    fn there(&mut self, path: &Path) -> bool {
        if !path.exists() {
            self.say(crate::notes::Tone::Error, "File not found", format!("{} is not there any more.", path.display()));
        }
        path.exists()
    }

    /// Shows a file in the system's file manager.
    pub(crate) fn reveal_file(&mut self, path: PathBuf) -> Task<Msg> {
        if self.there(&path) { Task::perform(platform::reveal(path), done("Unable to reveal file".to_owned())) } else { Task::none() }
    }

    /// Opens a file with the system's program for it.
    pub(crate) fn open_file_outside(&mut self, path: PathBuf) -> Task<Msg> {
        if self.there(&path) { Task::perform(platform::open_path_checked(path), done("Could not open file".to_owned())) } else { Task::none() }
    }

    /// Opens a file in this editor.
    pub(crate) fn open_file_with(&mut self, path: PathBuf, id: &'static str) -> Task<Msg> {
        if !self.there(&path) {
            return Task::none();
        }
        let open = async move { tokio::task::spawn_blocking(move || editors::open(id, &path).map_err(|e| format!("{e:#}"))).await.unwrap_or_else(|e| Err(e.to_string())) };
        Task::perform(open, done(format!("Could not open in {}", name(id))))
    }

    pub(crate) fn file_menu_overlay<'a>(&'a self, t: Tokens, menu: &'a FileMenu) -> El<'a> {
        let mut rows = vec![
            ui::item("Open").icon("pencil").on(Msg::File(FileMsg::Open)).el(t),
            ui::item(reveal_label()).icon("folder-tree").on(Msg::File(FileMsg::Reveal)).el(t),
        ];
        let mut height = 2.0 * ui::CONTROL + 10.0;
        let found: Vec<&'static str> = self.open_in.offered().iter().copied().filter(|id| *id != editors::FILE_MANAGER).collect();
        if !found.is_empty() {
            rows.extend([ui::menu_rule(t), ui::menu_label(t, "Open with")]);
            height += 9.0 + 28.0 + found.len() as f32 * ui::CONTROL;
            rows.extend(found.into_iter().map(|id| ui::item(name(id)).lead(logo(t, id)).on(Msg::File(FileMsg::With(id))).el(t)));
        }
        let width = 220.0;
        ui::floating(t, self.window, ui::menu(t, width, rows), menu.at, Size::new(t.s(width), t.s(height)), Msg::File(FileMsg::Close))
    }
}
