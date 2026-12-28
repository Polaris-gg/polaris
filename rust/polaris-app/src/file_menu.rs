//! The menu of a file, by right-click where files are listed (`fileContextMenu.ts` in the
//! Electron app) or named (`MarkdownFileLink`): it opens the file, shows it in its folder, opens it
//! in one of the editors found on this computer, or copies where it is.

use crate::app::*;
use crate::open_in::{logo, name};
use crate::theme::Tokens;
use crate::ui;
use crate::view::*;
use iced::{Point, Size, Task};
use polaris_core::{editors, editors::Place, platform};
use std::path::{Path, PathBuf};

pub struct FileMenu {
    path: PathBuf,
    at: Point,
    origin: Origin,
}

impl FileMenu {
    pub fn new(path: PathBuf, at: Point, origin: Origin) -> FileMenu {
        FileMenu { path, at, origin }
    }
}

/// Where a file was right-clicked, which is what else there is to do with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Origin {
    /// The files that a turn changed, or a diff.
    Changed,
    /// The tree of the project's files.
    Tree,
    /// A text that names it, with the line that it gives.
    Text(Option<Place>),
}

#[derive(Debug, Clone)]
pub enum FileMsg {
    /// Right-click on a file.
    Menu(PathBuf, Origin),
    Close,
    /// Opens it with the system's program for it.
    Open,
    /// Shows it in the system's file manager.
    Reveal,
    /// Opens it in this editor.
    With(&'static str),
    /// Copies its path: all of it, or from the project's folder on.
    CopyPath(bool),
    /// Copies what names it to an agent, or puts that into what is being written.
    Mention(bool),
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
            FileMsg::Menu(path, origin) => self.file_menu = Some(FileMenu::new(path, self.cursor, origin)),
            FileMsg::Close => self.file_menu = None,
            FileMsg::Done(Ok(())) => {}
            FileMsg::Done(Err((what, why))) => self.failed(what, why),
            _ => {
                let Some(FileMenu { path, origin, .. }) = self.file_menu.take() else { return Task::none() };
                let place = if let Origin::Text(place) = origin { place } else { None };
                return match msg {
                    FileMsg::Reveal => self.reveal_file(path),
                    FileMsg::With(id) => self.open_file_with(path, id, place),
                    FileMsg::CopyPath(true) => self.copied("Full path", path.display().to_string()),
                    FileMsg::CopyPath(false) => self.copied("Relative path", self.from_project(&path)),
                    FileMsg::Mention(copy) => {
                        let path = self.from_project(&path);
                        let words = crate::mention::at_file(&path);
                        if copy { self.copied_as("Mention", format!("{words} "), path) } else { self.insert_keyword(&words) }
                    }
                    _ => self.open_file_outside(path),
                };
            }
        }
        Task::none()
    }

    /// A path from the folder on that the thread works in, as an agent writes it. All of it for a
    /// file elsewhere.
    fn from_project(&self, path: &Path) -> String {
        let dir = self.active_thread.as_deref().and_then(|id| self.thread_dir(id));
        match dir.as_deref().and_then(|dir| path.strip_prefix(dir).ok()) {
            Some(inside) => inside.components().map(|part| part.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"),
            None => path.display().to_string(),
        }
    }

    fn copied(&mut self, what: &str, words: String) -> Task<Msg> {
        self.copied_as(what, words.clone(), words)
    }

    /// Copies `words`, and says so about `shown`.
    fn copied_as(&mut self, what: &str, words: String, shown: String) -> Task<Msg> {
        self.say(crate::notes::Tone::Good, format!("{what} copied"), shown);
        iced::clipboard::write(words)
    }

    /// Opens a file in the editor that was used last, at this place. Without an editor it opens in
    /// the system's program for it.
    pub(crate) fn open_file_in_editor(&mut self, path: PathBuf, place: Option<Place>) -> Task<Msg> {
        match self.preferred_editor() {
            editors::FILE_MANAGER if platform::launches(&path) => self.reveal_file(path),
            editors::FILE_MANAGER => self.open_file_outside(path),
            id => self.open_file_with(path, id, place),
        }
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

    /// Opens a file in this editor, at this place.
    pub(crate) fn open_file_with(&mut self, path: PathBuf, id: &'static str, place: Option<Place>) -> Task<Msg> {
        if !self.there(&path) {
            return Task::none();
        }
        let open = async move { tokio::task::spawn_blocking(move || editors::open(id, &path, place).map_err(|e| format!("{e:#}"))).await.unwrap_or_else(|e| Err(e.to_string())) };
        Task::perform(open, done(format!("Could not open in {}", name(id))))
    }

    pub(crate) fn file_menu_overlay<'a>(&'a self, t: Tokens, menu: &'a FileMenu) -> El<'a> {
        let row = |words: String, icon: &'a str, msg: FileMsg| ui::item(words).icon(icon).on(Msg::File(msg)).el(t);
        let editor = Some(self.preferred_editor()).filter(|id| *id != editors::FILE_MANAGER && matches!(menu.origin, Origin::Text(_)));
        let mut rows = vec![
            match editor {
                Some(id) => ui::item(format!("Open in {}", name(id))).lead(logo(t, id)).on(Msg::File(FileMsg::With(id))).el(t),
                None => row("Open".into(), "pencil", FileMsg::Open),
            },
            row(reveal_label(), "folder-tree", FileMsg::Reveal),
        ];
        match menu.origin {
            Origin::Changed => {}
            Origin::Tree => rows.extend([row("Copy mention".into(), "at-sign", FileMsg::Mention(true)), row("Add to chat".into(), "message-square-plus", FileMsg::Mention(false))]),
            Origin::Text(_) => rows.extend([row("Copy relative path".into(), "copy", FileMsg::CopyPath(false)), row("Copy full path".into(), "copy", FileMsg::CopyPath(true))]),
        }
        let mut height = rows.len() as f32 * ui::CONTROL + 10.0;
        let found: Vec<&'static str> = self.open_in.offered().iter().copied().filter(|id| *id != editors::FILE_MANAGER).collect();
        if !found.is_empty() && !matches!(menu.origin, Origin::Text(_)) {
            rows.extend([ui::menu_rule(t), ui::menu_label(t, "Open with")]);
            height += 9.0 + 28.0 + found.len() as f32 * ui::CONTROL;
            rows.extend(found.into_iter().map(|id| ui::item(name(id)).lead(logo(t, id)).on(Msg::File(FileMsg::With(id))).el(t)));
        }
        let width = 220.0;
        ui::floating(t, self.window, ui::menu(t, width, rows), menu.at, Size::new(t.s(width), t.s(height)), Msg::File(FileMsg::Close))
    }
}
