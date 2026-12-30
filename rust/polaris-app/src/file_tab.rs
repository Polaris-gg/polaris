//! Files that are open in the right panel, each in a tab of its own (`rightPanelStore.ts` and the
//! upper half of `FilePreviewPanel.tsx` in the Electron app).
//!
//! Here: which files are open, and when they are read (off the window's thread). A tab belongs to
//! the folder a thread works in: with a thread of another folder on screen it is put away until one
//! of its own is back. `file_page.rs` draws a tab.

use crate::anim::To;
use crate::app::*;
use crate::chat::Reply;
use crate::diff_tab::SOON;
use crate::diff_view::Act;
use crate::file_crumbs::{Browse, CrumbMsg};
use crate::file_picture::{self, Picture};
use crate::panel::{Panel, Surface};
use iced::Task;
use polaris_core::diff::FileDiff;
use polaris_core::files::{self, Unread};
use polaris_core::model::{FileLook, PanelFile};
use polaris_core::remark::{self, Spot};
use polaris_core::table::{self, Table};
use polaris_core::editors;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Between two reads that nobody asked for: this long, or three times what the last one took.
const REST: Duration = Duration::from_secs(1);
/// The largest file that is read for a picture.
const PICTURE: usize = 32 << 20;
/// Markdown longer than this is only shown as it is written: every heading and every paragraph of
/// it is a widget of its own.
const READABLE: u64 = 256 << 10;

#[derive(Clone, Debug)]
pub enum FilesMsg {
    /// What was read of a file, for the request with this number.
    Read(u32, u64, Parcel),
    /// Read it once more, now.
    Again(u32),
    /// As it reads, or as it is written.
    Flip(u32),
    Wrap,
    /// The project's files beside it.
    Explorer,
    /// Something in the menus of the folders it is in.
    Crumb(CrumbMsg),
    /// Open it in this editor, which is the preferred one from then on.
    Edit(PathBuf, &'static str),
    /// Open it in the system's program for it.
    Launch(PathBuf),
    /// Time has passed: look whether there is something to do.
    Look(u32),
    /// Something was done among its lines.
    Act(u32, Act),
}

/// What was read, for whoever takes it first.
pub type Parcel = Arc<Mutex<Option<Answer>>>;

/// What there is to show of a file.
#[derive(Debug)]
pub enum Shown {
    Text {
        /// All its lines, for the widget that also shows changes.
        lines: [FileDiff; 1],
        /// How large the file is, and whether that is more than is shown.
        bytes: u64,
        cut: bool,
        table: Option<Table>,
    },
    Picture(Picture),
    /// Neither. How large it is.
    Other(u64),
}

#[derive(Debug, Default)]
pub struct Answer {
    /// Tells what is in the file from what was in it before.
    seal: Option<u64>,
    /// `None`: it is still what is on show.
    shown: Option<Result<Shown, Unread>>,
    /// The Markdown in it, if that was asked for.
    reply: Option<Reply>,
}

/// The ways to show a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Source,
    Markdown,
    Table,
}

pub struct OpenFile {
    pub id: u32,
    /// The folder it was opened from.
    pub dir: PathBuf,
    pub path: PathBuf,
    /// `None` until it was read.
    pub shown: Option<Result<Shown, Unread>>,
    seal: Option<u64>,
    /// Its Markdown, once it was to be shown as it reads.
    pub reply: Option<Reply>,
    /// Another number for another content.
    pub version: u64,
    /// The line that was asked for, with another number for each time.
    pub line: Option<(u64, usize)>,
    /// The comment that was asked for, in the same way: the line it stands under, and where it goes.
    pub note: Option<(u64, Spot, To)>,
    /// It is shown as it is written because of one of them, whatever is usual.
    raw: bool,
    reading: Option<(u64, Instant)>,
    /// It may have changed since it was read.
    stale: bool,
    /// Nobody asked for another read before then, so there is none.
    rest: Option<Instant>,
    /// There is a [`FilesMsg::Look`] on its way for that.
    waiting: bool,
}

/// The tabs of a folder's files, or of a thread's terminals, while they are put away, with their
/// places among the others.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Away {
    tabs: Vec<(usize, Surface)>,
    stack: Vec<(usize, Surface)>,
    /// The one that was in view.
    active: Option<Surface>,
}

#[derive(Default)]
pub struct Files {
    open: Vec<OpenFile>,
    /// Numbers the files, the requests and the lines that are asked for.
    count: u64,
    /// The folder whose files have their tabs in the panel, and those of the others.
    dir: Option<PathBuf>,
    away: HashMap<PathBuf, Away>,
    /// The menu of a folder in a file's path.
    pub(crate) browse: Option<Browse>,
}

fn is_file(s: &Surface) -> bool {
    matches!(s, Surface::File(_))
}

fn markdown(path: &Path) -> bool {
    path.extension().is_some_and(|e| ["md", "mdx", "markdown"].iter().any(|m| e.eq_ignore_ascii_case(m)))
}

fn seal(of: impl Hash) -> Option<u64> {
    let mut hasher = DefaultHasher::new();
    of.hash(&mut hasher);
    Some(hasher.finish())
}

/// Reads a picture. `None`: there is none, or none that could be shown.
fn picture(path: &Path, dir: &Path, old: Option<u64>) -> Option<Answer> {
    let (bytes, _) = files::bytes(path, dir, PICTURE + 1).ok().filter(|(bytes, _)| bytes.len() <= PICTURE)?;
    let seal = seal(&bytes);
    let shown = if seal == old { None } else { Some(Ok(Shown::Picture(Picture::of(path, &bytes)?))) };
    Some(Answer { seal, shown, reply: None })
}

/// Reads a file. `old`: the seal of what is on show. `render`: its Markdown is wanted, and whether
/// that of what is on show is here already.
fn read(path: &Path, dir: &Path, old: Option<u64>, render: bool, rendered: bool) -> Answer {
    // What only has the name of a picture may still be a text.
    if let Some(answer) = file_picture::known(path).then(|| picture(path, dir, old)).flatten() {
        return answer;
    }
    let content = match files::read(path, dir) {
        Ok(content) => content,
        Err(Unread::Binary(size)) => {
            let seal = seal(("other", size));
            return Answer { seal, shown: (seal != old).then_some(Ok(Shown::Other(size))), reply: None };
        }
        Err(why) => return Answer { seal: None, shown: Some(Err(why)), reply: None },
    };
    let seal = seal((&content.text, content.bytes));
    let new = seal != old;
    let reply = (render && content.bytes <= READABLE && (new || !rendered)).then(|| Reply::parse(&content.text));
    let shown = new.then(|| {
        let name = path.to_string_lossy();
        let table = table::separator(&name).map(|separator| table::parse(&content.text, separator));
        Ok(Shown::Text { lines: [FileDiff::whole(name.into_owned(), &content.text)], bytes: content.bytes, cut: content.cut, table })
    });
    Answer { seal, shown, reply }
}

impl OpenFile {
    pub fn new(id: u32, dir: PathBuf, path: PathBuf) -> OpenFile {
        OpenFile { id, dir, path, shown: None, seal: None, reply: None, version: 0, line: None, note: None, raw: false, reading: None, stale: false, rest: None, waiting: false }
    }

    pub fn name(&self) -> String {
        self.path.file_name().unwrap_or(self.path.as_os_str()).to_string_lossy().into_owned()
    }

    /// Where it is: in its folder, or on this computer.
    pub fn place(&self) -> String {
        self.path.strip_prefix(&self.dir).unwrap_or(&self.path).display().to_string()
    }

    /// What an agent knows it by: the path from its folder on, or where it is on this computer.
    pub fn known_as(&self) -> String {
        match self.path.strip_prefix(&self.dir) {
            Ok(inside) => inside.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"),
            Err(_) => self.path.display().to_string(),
        }
    }

    /// How it can be shown other than as it is written.
    pub fn other_way(&self) -> Option<Way> {
        match &self.shown {
            Some(Ok(Shown::Text { bytes, .. })) if markdown(&self.path) && *bytes <= READABLE => Some(Way::Markdown),
            Some(Ok(Shown::Text { table: Some(_), .. })) => Some(Way::Table),
            _ => None,
        }
    }

    pub fn way(&self, look: FileLook) -> Way {
        let usual = |way: &Way| if *way == Way::Markdown { look.rendered } else { !look.raw_tables };
        self.other_way().filter(usual).filter(|_| !self.raw).unwrap_or(Way::Source)
    }

    /// Reading it for the first time takes long enough to say so.
    pub fn slow(&self) -> bool {
        self.shown.is_none() && self.reading.is_some_and(|(_, began)| began.elapsed() >= SOON)
    }

    /// Lets go of what was read. It is read again when it is back in sight.
    fn rest_away(&mut self) {
        (self.shown, self.seal, self.reply, self.reading, self.waiting) = (None, None, None, None, false);
    }

    fn take(&mut self, answer: Answer) {
        if let Some(shown) = answer.shown {
            (self.shown, self.seal, self.reply) = (Some(shown), answer.seal, None);
            self.version += 1;
        }
        if answer.reply.is_some() {
            self.reply = answer.reply;
        }
    }

    /// Reads it if there is a reason to. `n`: a number no request had yet.
    fn sync(&mut self, look: FileLook, n: u64) -> Task<Msg> {
        let render = markdown(&self.path) && look.rendered && !self.raw;
        let unrendered = self.way(look) == Way::Markdown && self.reply.is_none();
        let first = self.shown.is_none();
        if self.reading.is_some() || !(first || unrendered || self.stale) {
            return Task::none();
        }
        let left = self.rest.and_then(|rest| rest.checked_duration_since(Instant::now()));
        if let Some(left) = left.filter(|left| !(left.is_zero() || first || unrendered)) {
            return if std::mem::replace(&mut self.waiting, true) { Task::none() } else { later(left, self.id) };
        }
        (self.reading, self.stale) = (Some((n, Instant::now())), false);
        let (id, path, dir, old, rendered) = (self.id, self.path.clone(), self.dir.clone(), self.seal, self.reply.is_some());
        let work = async move {
            let done = tokio::task::spawn_blocking(move || read(&path, &dir, old, render, rendered)).await;
            done.unwrap_or_else(|e| Answer { shown: Some(Err(Unread::Failed(e.to_string()))), ..Answer::default() })
        };
        let read = Task::perform(work, move |answer| Msg::Files(FilesMsg::Read(id, n, Arc::new(Mutex::new(Some(answer))))));
        // Nothing of it is on show yet: it is said that it loads if that takes a while.
        if first { Task::batch([read, later(SOON, id)]) } else { read }
    }
}

fn later(wait: Duration, id: u32) -> Task<Msg> {
    Task::perform(async move { tokio::time::sleep(wait).await }, move |()| Msg::Files(FilesMsg::Look(id)))
}

impl Away {
    /// Takes the tabs of this kind out of the panel. `active`: the one that was in view.
    pub(crate) fn take(panel: &mut Panel, kind: fn(&Surface) -> bool, active: Option<Surface>) -> Away {
        let places = |list: &[Surface]| list.iter().copied().enumerate().filter(|(_, s)| kind(s)).collect::<Vec<_>>();
        let away = Away { tabs: places(&panel.tabs), stack: places(&panel.stack), active: active.filter(kind) };
        for (_, s) in &away.tabs {
            panel.close(*s);
        }
        away
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub(crate) fn has(&self, tab: Surface) -> bool {
        self.tabs.iter().any(|(_, s)| *s == tab)
    }

    /// One more, next to this one.
    pub(crate) fn add_beside(&mut self, from: Surface, new: Surface) {
        let Some(i) = self.tabs.iter().position(|(_, s)| *s == from) else { return };
        let (_, after) = self.tabs.split_at_mut(i + 1);
        after.iter_mut().for_each(|(at, _)| *at = at.saturating_add(1));
        self.tabs.insert(i + 1, (self.tabs[i].0.saturating_add(1), new));
    }

    /// This one is gone, and those after it move up.
    pub(crate) fn forget(&mut self, gone: Surface) {
        for list in [&mut self.tabs, &mut self.stack] {
            if let Some(i) = list.iter().position(|(_, s)| *s == gone) {
                list.remove(i);
                list[i..].iter_mut().for_each(|(at, _)| *at = at.saturating_sub(1));
            }
        }
        self.active = self.active.filter(|s| *s != gone);
    }

    pub(crate) fn put_back(self, panel: &mut Panel) {
        for (list, back) in [(&mut panel.tabs, self.tabs), (&mut panel.stack, self.stack)] {
            for (at, s) in back {
                list.insert(at.min(list.len()), s);
            }
        }
        panel.active = self.active.or(panel.active).or(panel.tabs.first().copied());
    }
}

impl Files {
    pub fn get(&self, id: u32) -> Option<&OpenFile> {
        self.open.iter().find(|f| f.id == id)
    }

    fn get_mut(&mut self, id: u32) -> Option<&mut OpenFile> {
        self.open.iter_mut().find(|f| f.id == id)
    }

    pub(crate) fn next(&mut self) -> u64 {
        self.count += 1;
        self.count
    }

    fn add(&mut self, dir: PathBuf, path: PathBuf) -> u32 {
        let id = self.next() as u32;
        self.open.push(OpenFile::new(id, dir, path));
        id
    }

    /// The number of a file, which is opened unless it is. `line`: where to go in it.
    fn open(&mut self, dir: PathBuf, path: PathBuf, line: Option<usize>) -> u32 {
        let id = match self.open.iter().find(|f| f.path == path && f.dir == dir) {
            Some(file) => file.id,
            None => self.add(dir, path),
        };
        let n = self.next();
        if let Some(file) = self.get_mut(id) {
            (file.line, file.raw) = (line.map(|line| (n, line)), line.is_some());
        }
        id
    }

    /// Its tab was closed.
    pub fn close(&mut self, id: u32) {
        self.open.retain(|f| f.id != id);
    }

    /// Something may have changed any of them.
    pub fn stale(&mut self) {
        self.open.iter_mut().for_each(|f| f.stale = true);
    }

    /// The tabs are to be those of the files in `dir`: the others are put away. Says whether that
    /// is another folder. `active`: the tab that was in view.
    fn leave(&mut self, dir: Option<PathBuf>, panel: &mut Panel, active: Option<Surface>) -> bool {
        if self.dir == dir {
            return false;
        }
        let put_away = Away::take(panel, is_file, active);
        if let Some(before) = std::mem::replace(&mut self.dir, dir).filter(|_| !put_away.is_empty()) {
            self.open.iter_mut().filter(|f| f.dir == before).for_each(OpenFile::rest_away);
            self.away.insert(before, put_away);
        }
        true
    }

    /// Puts back what was put away of the folder it is now.
    fn arrive(&mut self, panel: &mut Panel) {
        if let Some(back) = self.dir.as_ref().and_then(|dir| self.away.remove(dir)) {
            back.put_back(panel);
        }
    }

    /// Both of these.
    fn follow(&mut self, dir: Option<PathBuf>, panel: &mut Panel) -> bool {
        let other = self.leave(dir, panel, panel.active);
        if other {
            self.arrive(panel);
        }
        other
    }

    /// The files that are open, for the state file, which has no room for names that are no text.
    pub fn saved(&self) -> Vec<(u32, PanelFile)> {
        let text = |f: &&OpenFile| f.dir.to_str().is_some() && f.path.to_str().is_some();
        self.open.iter().filter(text).map(|f| (f.id, PanelFile { dir: f.dir.clone(), path: f.path.clone() })).collect()
    }

    /// Opens the files of the last time. Gives the number each has now, unless it is gone.
    pub fn restore(&mut self, saved: &[PanelFile]) -> Vec<Option<u32>> {
        saved.iter().map(|f| f.path.is_file().then(|| self.add(f.dir.clone(), f.path.clone()))).collect()
    }

    /// The panel has its `tabs` back. A file without one belongs to a folder that is not on screen.
    pub fn restored(&mut self, tabs: &[Surface]) {
        let (shown, hidden): (Vec<&OpenFile>, Vec<&OpenFile>) = self.open.iter().partition(|f| tabs.contains(&Surface::File(f.id)));
        self.dir = shown.first().map(|f| f.dir.clone());
        for file in hidden {
            self.away.entry(file.dir.clone()).or_default().tabs.push((usize::MAX, Surface::File(file.id)));
        }
    }
}

impl App {
    /// The file in view, if a file is.
    pub fn file_in_view(&self) -> Option<&OpenFile> {
        let Some(Surface::File(id)) = self.panel.active else { return None };
        self.files.get(id)
    }

    /// Runs after every message: the tabs are those of the folder on screen, and the files in sight
    /// are read when they have to be.
    pub(crate) fn files_sync(&mut self) -> Task<Msg> {
        let Some(thread) = self.active_thread.as_deref() else { return Task::none() };
        let (dir, lead, active) = (self.thread_dir(thread), self.store.state.lead_of(thread), self.panel.active);
        // Put back the other way round than they were put away, all tabs have their places again.
        let files = self.files.leave(dir, &mut self.panel, active);
        let terminals = self.terms.leave(Some(lead), &mut self.panel, active);
        if terminals {
            self.terms.arrive(&mut self.panel);
        }
        if files {
            self.files.arrive(&mut self.panel);
        }
        if files || terminals {
            (self.panel.tab_menu, self.panel.tab_hover) = (None, None);
        }
        if self.files.open.is_empty() || self.page != Page::Chat || !self.settings().show_right_panel {
            return Task::none();
        }
        let look = self.settings().file;
        let mut tasks = vec![];
        for s in self.panel.shown() {
            let n = self.files.next();
            if let Surface::File(id) = s
                && let Some(file) = self.files.get_mut(id)
            {
                tasks.push(file.sync(look, n));
            }
        }
        Task::batch(tasks)
    }

    /// Shows a file in the panel, in its tab if it has one. `line`: where to go in it. `find`: it
    /// is not in sight in the tree of the project's files, and should be. A folder is shown there.
    pub(crate) fn open_file(&mut self, path: PathBuf, line: Option<usize>, find: bool) -> Task<Msg> {
        let Some(dir) = self.active_thread.as_deref().and_then(|id| self.thread_dir(id)) else { return Task::none() };
        if path.is_dir() {
            self.show_surface(Surface::Files);
            return self.show_in_tree(&path);
        }
        self.files.follow(Some(dir.clone()), &mut self.panel);
        let id = self.files.open(dir, path.clone(), line);
        // The project's files go on beside it.
        if !self.panel.stacked() && !self.settings().file.alone {
            self.panel.tabs.retain(|s| *s != Surface::Files);
        }
        self.show_surface(Surface::File(id));
        if find { self.show_in_tree(&path) } else { Task::none() }
    }

    /// Brings a comment into sight that stands under a line of a file, as that is written.
    pub(crate) fn file_note(&mut self, path: &str, at: Spot, to: To) -> Task<Msg> {
        let Some(dir) = self.active_thread.as_deref().and_then(|id| self.thread_dir(id)) else { return Task::none() };
        let path = dir.join(path);
        let shown = self.page == Page::Chat && self.settings().show_right_panel && self.panel.shown().iter().any(|s| matches!(s, Surface::File(id) if self.files.get(*id).is_some_and(|f| f.path == path)));
        let task = if shown { Task::none() } else { self.open_file(path.clone(), None, true) };
        let n = self.files.next();
        if let Some(file) = self.files.open.iter_mut().find(|f| f.path == path && f.dir == dir) {
            (file.note, file.raw) = (Some((n, at, to)), true);
        }
        task
    }

    pub(crate) fn files_update(&mut self, msg: FilesMsg) -> Task<Msg> {
        match msg {
            FilesMsg::Read(id, n, parcel) => {
                let Some(file) = self.files.get_mut(id) else { return Task::none() };
                let Some((_, began)) = file.reading.take_if(|(asked, _)| *asked == n) else { return Task::none() };
                file.rest = Some(Instant::now() + REST.max(began.elapsed() * 3));
                if let Some(answer) = parcel.lock().ok().and_then(|mut parcel| parcel.take()) {
                    file.take(answer);
                }
            }
            FilesMsg::Again(id) => {
                if let Some(file) = self.files.get_mut(id) {
                    (file.stale, file.rest) = (true, None);
                }
            }
            FilesMsg::Flip(id) => {
                let mut look = self.settings().file;
                let Some(file) = self.files.get_mut(id) else { return Task::none() };
                let source = file.way(look) == Way::Source;
                match file.other_way() {
                    Some(Way::Markdown) => look.rendered = source,
                    Some(Way::Table) => look.raw_tables = !source,
                    _ => return Task::none(),
                }
                file.raw = false;
                self.file_look(look);
            }
            FilesMsg::Wrap => self.file_look(FileLook { straight: !self.settings().file.straight, ..self.settings().file }),
            FilesMsg::Explorer => self.file_look(FileLook { alone: !self.settings().file.alone, ..self.settings().file }),
            FilesMsg::Crumb(msg) => return self.crumb_update(msg),
            FilesMsg::Edit(path, id) => {
                self.popup = None;
                if self.settings().last_editor.as_deref() != Some(id) {
                    self.store.state.settings.last_editor = Some(id.to_owned());
                    self.save_soon = true;
                }
                return if id == editors::FILE_MANAGER { self.reveal_file(path) } else { self.open_file_with(path, id, None) };
            }
            // What would start a program is shown in its folder instead.
            FilesMsg::Launch(path) => return if files::launches_something(&path) { self.reveal_file(path) } else { self.open_file_outside(path) },
            FilesMsg::Look(id) => {
                if let Some(file) = self.files.get_mut(id) {
                    file.waiting = false;
                }
            }
            FilesMsg::Act(id, Act::Remark((_, first, last))) => {
                let Some(file) = self.files.get(id) else { return Task::none() };
                let Some(Ok(Shown::Text { lines, .. })) = &file.shown else { return Task::none() };
                let about = remark::on_file(&file.known_as(), &lines[0], first.1, last.1, "");
                let thread = self.active_thread.clone().unwrap_or_default();
                return self.remark_begin(&thread, about, (first, last));
            }
            // It has no head, and nothing is left out of it.
            FilesMsg::Act(..) => {}
        }
        Task::none()
    }

    fn file_look(&mut self, look: FileLook) {
        if self.settings().file != look {
            self.store.state.settings.file = look;
            self.save_soon = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(text: &str) -> Answer {
        let content = files::Content { text: text.into(), bytes: text.len() as u64, cut: false };
        Answer { seal: seal(text), shown: Some(Ok(Shown::Text { lines: [FileDiff::whole("a".into(), &content.text)], bytes: content.bytes, cut: false, table: None })), reply: None }
    }

    #[test]
    fn an_agent_knows_a_file_by_its_place_in_the_project() {
        let known = |path: &str| OpenFile::new(1, "/w/p".into(), Path::new("/w").join(path)).known_as().replace('\\', "/");
        assert_eq!([known("p/src/a.rs"), known("elsewhere/b.md")], ["src/a.rs", "/w/elsewhere/b.md"]);
    }

    #[test]
    fn a_file_has_one_tab_and_goes_to_the_line_that_was_asked_for() {
        let mut files = Files::default();
        let a = files.open("/p".into(), "/p/a.md".into(), None);
        let b = files.open("/p".into(), "/p/b.rs".into(), Some(12));
        assert!(a != b && files.get(a).unwrap().line.is_none());
        let first = files.get(b).unwrap().line.unwrap();
        assert_eq!(first.1, 12);
        // The same line once more is another request.
        assert_eq!(files.open("/p".into(), "/p/b.rs".into(), Some(12)), b);
        assert!(files.get(b).unwrap().line.unwrap().0 > first.0);
        assert_eq!(files.open("/p".into(), "/p/b.rs".into(), None), b);
        assert!(files.get(b).unwrap().line.is_none());
        // Another worktree has a file of its own.
        assert_ne!(files.open("/q".into(), "/p/b.rs".into(), None), b);
        files.close(b);
        assert!(files.get(b).is_none() && files.get(a).is_some());
    }

    #[test]
    fn markdown_reads_as_a_page_when_it_is_wanted_but_not_at_a_line() {
        let look = FileLook { rendered: true, ..FileLook::default() };
        let mut file = OpenFile::new(1, "/p".into(), "/p/a.MD".into());
        assert_eq!((file.other_way(), file.way(look)), (None, Way::Source), "nothing is known of it");
        file.take(shown("# A"));
        assert_eq!((file.other_way(), file.way(look), file.way(FileLook::default())), (Some(Way::Markdown), Way::Markdown, Way::Source));
        file.raw = true;
        assert_eq!(file.way(look), Way::Source);
        // A table is one unless that is turned off.
        let mut file = OpenFile::new(2, "/p".into(), "/p/a.csv".into());
        file.take(Answer { shown: Some(Ok(Shown::Text { lines: [FileDiff::whole("a".into(), "a,b")], bytes: 3, cut: false, table: Some(table::parse("a,b", ',')) })), ..Answer::default() });
        assert_eq!((file.way(FileLook::default()), file.way(FileLook { raw_tables: true, ..look })), (Way::Table, Way::Source));
        // One that is too long to be laid out.
        let mut file = OpenFile::new(3, "/p".into(), "/p/long.md".into());
        file.take(shown(&"words ".repeat(50_000)));
        assert_eq!(file.other_way(), None);
    }

    #[test]
    fn only_what_is_new_takes_the_place_of_what_is_on_show() {
        let mut file = OpenFile::new(1, "/p".into(), "/p/a".into());
        file.take(shown("one"));
        assert_eq!((file.version, file.seal), (1, seal("one")));
        file.take(Answer { seal: seal("one"), ..Answer::default() });
        assert_eq!(file.version, 1);
        file.take(Answer { shown: Some(Err(Unread::Gone)), ..Answer::default() });
        assert!(matches!((&file.shown, file.seal, file.version), (Some(Err(Unread::Gone)), None, 2)));
    }

    #[test]
    fn a_file_is_read_again_when_it_may_have_changed_but_not_all_the_time() {
        let look = FileLook::default();
        let mut file = OpenFile::new(1, "/p".into(), "/p/a".into());
        let _ = file.sync(look, 1);
        assert!(file.reading.is_some(), "it was never read");
        file.reading = None;
        file.take(shown("one"));
        let _ = file.sync(look, 2);
        assert!(file.reading.is_none(), "nothing happened");
        (file.stale, file.rest) = (true, Some(Instant::now() + Duration::from_secs(60)));
        let _ = file.sync(look, 3);
        assert!(file.reading.is_none() && file.waiting && file.stale, "it was read a moment ago");
        file.rest = Some(Instant::now());
        let _ = file.sync(look, 4);
        assert!(file.reading.is_some_and(|(n, _)| n == 4) && !file.stale);
    }

    #[test]
    fn a_file_is_read_as_what_is_in_it() {
        let dir = std::env::temp_dir().join(format!("polaris-file-tab-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, bytes: &[u8]| { std::fs::write(dir.join(name), bytes).unwrap(); dir.join(name) };
        let md = write("a.md", b"# Title");
        let first = read(&md, &dir, None, false, false);
        assert!(matches!(&first, Answer { seal: Some(_), shown: Some(Ok(Shown::Text { bytes: 7, cut: false, table: None, .. })), reply: None }));
        assert!(matches!(read(&md, &dir, first.seal, false, false), Answer { seal, shown: None, reply: None } if seal == first.seal), "the same as before");
        assert!(matches!(read(&md, &dir, first.seal, true, false), Answer { shown: None, reply: Some(_), .. }), "only its Markdown is missing");
        assert!(matches!(read(&md, &dir, first.seal, true, true), Answer { shown: None, reply: None, .. }));
        std::fs::write(&md, "# Other").unwrap();
        assert!(matches!(read(&md, &dir, first.seal, true, true), Answer { shown: Some(Ok(_)), reply: Some(_), .. }));
        assert!(matches!(read(&write("a.csv", b"a,b\n1,2"), &dir, None, false, false).shown, Some(Ok(Shown::Text { table: Some(_), .. }))));
        // A picture only by its name is what it is.
        assert!(matches!(read(&write("a.png", b"no picture"), &dir, None, false, false).shown, Some(Ok(Shown::Text { .. }))));
        assert!(matches!(read(&write("b.png", b"\x89PNG\0"), &dir, None, false, false).shown, Some(Ok(Shown::Other(5)))));
        let svg = write("a.svg", br#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"/>"#);
        let picture = read(&svg, &dir, None, false, false);
        assert!(matches!(picture.shown, Some(Ok(Shown::Picture(_)))));
        assert!(read(&svg, &dir, picture.seal, false, false).shown.is_none());
        assert!(matches!(read(&dir.join("none"), &dir, Some(1), false, false), Answer { seal: None, shown: Some(Err(Unread::Gone)), .. }));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_tabs_of_a_folder_are_put_away_with_it() {
        use Surface::{Diff, File, Git};
        let (p, q) = (Some(PathBuf::from("/p")), Some(PathBuf::from("/q")));
        let (mut files, mut panel) = (Files::default(), Panel::default());
        assert!(files.follow(p.clone(), &mut panel));
        let (a, b) = (files.open("/p".into(), "/p/a".into(), None), files.open("/p".into(), "/p/b".into(), None));
        files.get_mut(a).unwrap().take(shown("one"));
        panel.tabs = vec![File(a), Diff, File(b)];
        panel.active = Some(File(b));
        assert!(!files.follow(p.clone(), &mut panel));
        assert!(files.follow(q.clone(), &mut panel));
        assert_eq!((panel.tabs.clone(), panel.active), (vec![Diff], Some(Diff)));
        assert!(files.get(a).unwrap().shown.is_none(), "it is read again when it is back");
        panel.tabs.push(Git);
        assert!(files.follow(p.clone(), &mut panel));
        assert_eq!((panel.tabs.clone(), panel.active), (vec![File(a), Diff, File(b), Git], Some(File(b))));
        // Under each other they are again, too.
        panel.stack = panel.tabs.clone();
        files.follow(None, &mut panel);
        assert_eq!(panel.shown(), [Diff, Git]);
        files.follow(p, &mut panel);
        assert_eq!(panel.shown(), [File(a), Diff, File(b), Git]);
        // Another folder without files leaves the tab in view as it is.
        panel.stack.clear();
        panel.active = Some(Git);
        files.follow(q, &mut panel);
        assert_eq!(panel.active, Some(Git));
    }

    #[test]
    fn files_terminals_and_pages_keep_their_places_among_each_other() {
        use Surface::{Browser, Diff, File, Terminal};
        let (mut files, mut terms, mut panel) = (Files::default(), crate::terminals::Terms::default(), Panel::default());
        // As `files_sync` does it when another thread comes on screen.
        let mut go = |panel: &mut Panel, dir: &str, thread: &str| {
            let active = panel.active;
            let other = (files.leave(Some(dir.into()), panel, active), terms.leave(Some(thread), panel, active));
            if other.1 {
                terms.arrive(panel);
            }
            if other.0 {
                files.arrive(panel);
            }
        };
        go(&mut panel, "/p", "a");
        (panel.tabs, panel.active) = (vec![File(1), Terminal(4), Diff, File(2), Terminal(5)], Some(Terminal(4)));
        go(&mut panel, "/q", "b");
        assert_eq!((panel.tabs.clone(), panel.active), (vec![Diff], Some(Diff)));
        go(&mut panel, "/p", "a");
        assert_eq!((panel.tabs.clone(), panel.active), (vec![File(1), Terminal(4), Diff, File(2), Terminal(5)], Some(Terminal(4))));
        // Another thread in the same folder has the same files.
        panel.active = Some(File(2));
        go(&mut panel, "/p", "b");
        assert_eq!((panel.tabs, panel.active), (vec![File(1), Diff, File(2)], Some(File(2))));
        // A page that is out of sight opens another one, and one of the two ends.
        let mut panel = Panel { tabs: vec![Browser(6), Diff, Terminal(7)], active: Some(Browser(6)), ..Panel::default() };
        let mut away = Away::take(&mut panel, |s| matches!(s, Browser(_) | Terminal(_)), Some(Browser(6)));
        assert!(away.has(Browser(6)) && !away.has(Diff));
        away.add_beside(Browser(6), Browser(8));
        away.add_beside(Browser(5), Browser(9));
        away.put_back(&mut panel);
        assert_eq!((panel.tabs.clone(), panel.active), (vec![Browser(6), Browser(8), Diff, Terminal(7)], Some(Browser(6))));
        let mut away = Away::take(&mut panel, |s| matches!(s, Browser(_)), Some(Browser(6)));
        away.forget(Browser(6));
        away.put_back(&mut panel);
        assert_eq!((panel.tabs, panel.active), (vec![Browser(8), Diff, Terminal(7)], Some(Diff)));
    }

    #[test]
    fn the_files_of_the_last_time_are_opened_unless_they_are_gone() {
        let dir = std::env::temp_dir().join(format!("polaris-file-back-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a", "b"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let of = |folder: &str, name: &str| PanelFile { dir: folder.into(), path: dir.join(name) };
        let mut files = Files::default();
        let ids = files.restore(&[of("/p", "a"), of("/p", "gone"), of("/q", "b")]);
        let (Some(a), None, Some(b)) = (ids[0], ids[1], ids[2]) else { panic!("{ids:?}") };
        let mut panel = Panel { tabs: vec![Surface::File(a)], active: Some(Surface::File(a)), ..Panel::default() };
        files.restored(&panel.tabs);
        assert_eq!(files.saved(), [(a, of("/p", "a")), (b, of("/q", "b"))]);
        assert!(!files.follow(Some("/p".into()), &mut panel));
        files.follow(Some("/q".into()), &mut panel);
        assert_eq!((panel.tabs, panel.active), (vec![Surface::File(b)], Some(Surface::File(b))));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
