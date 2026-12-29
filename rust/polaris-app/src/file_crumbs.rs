//! The path over an open file, and the menus of its folders (`FileBreadcrumbs.tsx` in the Electron
//! app). A folder's menu lists what is in it: a folder in there opens in the same menu, a file in
//! its tab.

use crate::app::{App, Msg, PopupKind};
use crate::chat::quiet;
use crate::file_icons::file_icon;
use crate::file_tab::{FilesMsg, OpenFile};
use crate::fit::fit;
use crate::icons::{self, icon};
use crate::theme::Tokens;
use crate::ui::{self, Position, fade};
use crate::uifont;
use crate::view::{El, key_of, smooth_fit};
use iced::widget::{Column, Row, container, keyed_column, scrollable, space};
use iced::{Alignment, Length, Task};
use polaris_core::files::{Entry, list_dir};
use polaris_core::model::Thread;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

/// A part of the path is no wider than this, and a folder's menu is this wide.
const PART: f32 = 160.0;
pub(crate) const MENU: f32 = 240.0;
/// More of a folder than this is not listed.
const MOST: usize = 300;
/// A folder that is read sooner than this is shown without a word about it.
const SOON: Duration = Duration::from_millis(150);

/// A part of a file's path.
#[derive(Debug, PartialEq)]
struct Crumb {
    label: String,
    /// The path up to here.
    path: String,
    /// A folder of the project, which has a menu.
    folder: Option<PathBuf>,
}

/// The menu of a folder in the path of an open file.
#[derive(Debug)]
pub struct Browse {
    kind: PopupKind,
    /// It was on show, and comes back only when its folder is clicked again.
    shown: bool,
    /// The folder it belongs to. It does not lead out of that one.
    root: PathBuf,
    /// The folder that it shows, and what is in there. `None`: it is not there any more.
    at: PathBuf,
    entries: Option<Vec<Entry>>,
    /// The folder that is being read, for the request with this number, and whether that takes long.
    next: Option<(u64, PathBuf)>,
    slow: bool,
}

#[derive(Clone, Debug)]
pub enum CrumbMsg {
    /// The menu of this folder, a part of the path of the file with this number.
    Open(u32, usize, PathBuf),
    /// Another folder, in the same menu.
    Into(PathBuf),
    /// The folder that this one is in.
    Back,
    /// What is in the folder that was asked for with this number.
    Listed(u64, Option<Vec<Entry>>),
    /// It should have been here by now.
    Late(u64),
    /// A file of the folder.
    File(PathBuf),
}

fn on(msg: CrumbMsg) -> Msg {
    Msg::Files(FilesMsg::Crumb(msg))
}

/// The parts of a file's path: from the project on, or from the root for a file elsewhere.
fn crumbs(project: &str, file: &OpenFile) -> Vec<Crumb> {
    let Ok(inside) = file.path.strip_prefix(&file.dir) else {
        let names = file.path.components().filter(|c| matches!(c, Component::Normal(_)));
        let mut at = file.path.ancestors().collect::<Vec<_>>().into_iter().rev().skip_while(|a| a.file_name().is_none());
        return names.map(|name| Crumb { label: name.as_os_str().to_string_lossy().into_owned(), path: at.next().unwrap_or(&file.path).display().to_string(), folder: None }).collect();
    };
    let mut out = vec![Crumb { label: project.to_owned(), path: project.to_owned(), folder: Some(file.dir.clone()) }];
    let mut at = PathBuf::new();
    for name in inside.components() {
        at.push(name);
        out.push(Crumb { label: name.as_os_str().to_string_lossy().into_owned(), path: at.display().to_string(), folder: (at != inside).then(|| file.dir.join(&at)) });
    }
    out
}

impl Browse {
    fn new(kind: PopupKind, root: PathBuf) -> Self {
        Self { kind, shown: false, at: root.clone(), root, entries: None, next: None, slow: false }
    }

    /// The folder that the one on show is in, if the menu goes there.
    fn up(&self) -> Option<&Path> {
        self.at.parent().filter(|_| self.at != self.root)
    }

    /// Takes the answer to the request with this number, if that is still the last one.
    fn take(&mut self, n: u64, entries: Option<Vec<Entry>>) -> bool {
        let Some((_, at)) = self.next.take_if(|(asked, _)| *asked == n) else { return false };
        (self.at, self.entries, self.slow) = (at, entries, false);
        true
    }

    fn late(&mut self, n: u64) -> bool {
        self.slow |= self.next.as_ref().is_some_and(|(asked, _)| *asked == n);
        self.slow
    }
}

impl App {
    fn crumb_read(&mut self, dir: PathBuf) -> Task<Msg> {
        let n = self.files.next();
        let Some(browse) = &mut self.files.browse else { return Task::none() };
        browse.next = Some((n, dir.clone()));
        let read = async move { tokio::task::spawn_blocking(move || dir.is_dir().then(|| list_dir(&dir))).await.ok().flatten() };
        let late = async { tokio::time::sleep(SOON).await };
        Task::batch([Task::perform(read, move |entries| on(CrumbMsg::Listed(n, entries))), Task::perform(late, move |()| on(CrumbMsg::Late(n)))])
    }

    pub(crate) fn crumb_update(&mut self, msg: CrumbMsg) -> Task<Msg> {
        let there = match msg {
            CrumbMsg::Open(file, part, folder) => {
                self.files.browse = Some(Browse::new(PopupKind::Crumb(file, part), folder.clone()));
                return self.crumb_read(folder);
            }
            CrumbMsg::Into(folder) => return self.crumb_read(folder),
            CrumbMsg::Back => {
                let up = self.files.browse.as_ref().and_then(Browse::up).map(Path::to_owned);
                return up.map_or_else(Task::none, |up| self.crumb_read(up));
            }
            CrumbMsg::File(path) => return self.open_file(path, None, true),
            CrumbMsg::Listed(n, entries) => self.files.browse.as_mut().is_some_and(|browse| browse.take(n, entries)),
            CrumbMsg::Late(n) => self.files.browse.as_mut().is_some_and(|browse| browse.late(n)),
        };
        // The menu opens with something in it.
        match self.files.browse.as_mut().filter(|browse| there && !browse.shown) {
            Some(browse) => {
                browse.shown = true;
                Task::done(Msg::OpenPopup(browse.kind))
            }
            None => Task::none(),
        }
    }

    /// Where a file is. Where that is too long, its end is in sight, and the rest is to the side.
    pub(crate) fn path_line<'a>(&'a self, t: Tokens, project: &str, file: &OpenFile) -> El<'a> {
        let crumbs = crumbs(project, file);
        let last = crumbs.len().saturating_sub(1);
        let mut line = Row::new().align_y(Alignment::Center);
        for (i, crumb) in crumbs.into_iter().enumerate() {
            if i > 0 {
                line = line.push(container(icon("chevron-right", t.s(14.0), fade(t.muted_foreground, 0.6))).padding([0, 4]));
            }
            let kind = PopupKind::Crumb(file.id, i);
            let open = self.popup.as_ref().is_some_and(|popup| popup.kind == kind);
            let (ink, font) = match i == last {
                true => (t.foreground, uifont::medium()),
                false => (if open { t.foreground } else { t.muted_foreground }, uifont::current()),
            };
            let words = container(container(fit(crumb.label, t.s(12.0)).color(ink).font(font)).max_width(t.s(PART))).padding([2, 2]);
            let face: El<'a> = match crumb.folder {
                Some(folder) => {
                    let face = quiet(words, on(CrumbMsg::Open(file.id, i, folder)), t.accent, 4.0).selected(open, t.accent, None);
                    crate::anim::probe_in_list(face, move |r| Msg::PillAt(kind, r))
                }
                None => words.into(),
            };
            line = line.push(ui::tip(t, face, crumb.path, None, Position::Top));
        }
        let hidden = scrollable::Scrollbar::new().width(0).scroller_width(0);
        scrollable(line).direction(scrollable::Direction::Horizontal(hidden)).anchor_right().width(Length::Fill).into()
    }

    /// What is in a folder of an open file's path.
    pub(crate) fn crumb_popup<'a>(&'a self, t: Tokens, thread: &'a Thread) -> El<'a> {
        let Some(browse) = &self.files.browse else { return space().into() };
        let dir = self.thread_dir(&thread.id).unwrap_or_default();
        let mut menu = Column::new();
        if let Some(up) = browse.up() {
            let name = if up == dir { self.project(&thread.project_id).map(|p| p.name.clone()) } else { up.file_name().map(|name| name.to_string_lossy().into_owned()) };
            let back = ui::item(format!("Back to {}", name.unwrap_or_default())).icon("arrow-left").on(on(CrumbMsg::Back));
            menu = menu.push(back.el(t)).push(ui::menu_rule(t));
        }
        let entries = match &browse.entries {
            _ if browse.slow => return menu.push(ui::item("Loading folder…").lead(icons::spinner("loader-circle", t.s(16.0), t.muted_foreground, true)).el(t)).into(),
            None => return menu.push(ui::item("This folder is no longer available.").el(t)).into(),
            Some(entries) if entries.is_empty() => return menu.push(ui::item("This folder is empty.").el(t)).into(),
            Some(entries) => entries,
        };
        let here = match browse.kind {
            PopupKind::Crumb(file, _) => self.files.get(file).map(|file| file.path.as_path()),
            _ => None,
        };
        let quiet = fade(t.muted_foreground, 0.8);
        let rows = entries.iter().take(MOST).map(|entry| {
            let item = match entry.is_dir {
                true => ui::item(entry.name.as_str()).lead(icon("folder", t.s(16.0), quiet)).trail(icon("chevron-right", t.s(16.0), quiet)).on(on(CrumbMsg::Into(entry.path.clone()))),
                false => ui::item(entry.name.as_str()).lead(file_icon(t, &entry.name, t.s(16.0))).selected(here == Some(&entry.path)).on(on(CrumbMsg::File(entry.path.clone()))),
            };
            let path = entry.path.strip_prefix(&dir).unwrap_or(&entry.path).display().to_string();
            // At the left there is always room for it.
            (key_of(&entry.path), ui::tip(t, item.el(t), path, None, Position::Left))
        });
        let mut rows = keyed_column(rows);
        if entries.len() > MOST {
            rows = rows.push(0, ui::item(format!("{} more not shown", entries.len() - MOST)).el(t));
        }
        // As far down as the window goes.
        let top = self.pill_at.get(&browse.kind).map_or(0.0, |r| r.y + r.height);
        let above = if browse.up().is_some() { t.s(ui::CONTROL) + 9.0 } else { 0.0 };
        let room = self.window.height - top - above - 2.0 * ui::MENU_PAD - 16.0;
        menu.push(container(smooth_fit(t, rows, key_of(&browse.at))).max_height(room.max(t.s(3.0 * ui::CONTROL)))).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_leads_from_the_project_to_the_file() {
        let parts = |dir: &str, path: &str| {
            let file = OpenFile::new(1, dir.into(), path.into());
            crumbs("harbor", &file).into_iter().map(|c| (c.label, c.path.replace('\\', "/"), c.folder.map(|f| f.display().to_string().replace('\\', "/")))).collect::<Vec<_>>()
        };
        let part = |label: &str, path: &str, folder: Option<&str>| (label.to_owned(), path.to_owned(), folder.map(str::to_owned));
        assert_eq!(parts("/w/p", "/w/p/src/ui/a.rs"), [part("harbor", "harbor", Some("/w/p")), part("src", "src", Some("/w/p/src")), part("ui", "src/ui", Some("/w/p/src/ui")), part("a.rs", "src/ui/a.rs", None)]);
        // Elsewhere there is no project to begin with, and its folders are not among the project's files.
        assert_eq!(parts("/w/p", "/tmp/out/report.md"), [part("tmp", "/tmp", None), part("out", "/tmp/out", None), part("report.md", "/tmp/out/report.md", None)]);
    }

    #[test]
    fn a_folders_menu_goes_into_folders_and_back_to_where_it_began() {
        let entry = |path: &str, is_dir: bool| Entry { name: path.rsplit('/').next().unwrap().into(), path: path.into(), is_dir };
        let mut menu = Browse::new(PopupKind::Crumb(1, 1), "/w/p/src".into());
        assert_eq!(menu.up(), None, "not out of the folder it belongs to");
        menu.next = Some((7, "/w/p/src/ui".into()));
        assert!(!menu.take(6, None) && menu.at == Path::new("/w/p/src"), "an answer that nobody waits for any more");
        assert!(menu.take(7, Some(vec![entry("/w/p/src/ui/a.rs", false)])));
        assert_eq!((menu.at.as_path(), menu.up()), (Path::new("/w/p/src/ui"), Some(Path::new("/w/p/src"))));
        // Only what is not here yet is late.
        assert!(!menu.late(7));
        menu.next = Some((8, "/w/p/src".into()));
        assert!(!menu.late(7) && menu.late(8));
        assert!(menu.take(8, None) && !menu.slow && menu.entries.is_none(), "it is gone");
    }
}
