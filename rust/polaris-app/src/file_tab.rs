//! Files that are open in the right panel, each in a tab of its own (`rightPanelStore.ts` and the
//! upper half of `FilePreviewPanel.tsx` in the Electron app).
//!
//! Here: which files are open, and when they are read and written (off the window's thread). What
//! is typed into one goes into its file by itself, a moment after the last key. A tab belongs to
//! the folder a thread works in: with a thread of another folder on screen it is put away until one
//! of its own is back. `file_page.rs` draws a tab.

use crate::anim::To;
use crate::app::*;
use crate::chat::{Reply, boxes, drawn_boxes};
use crate::diff_tab::SOON;
use crate::diff_view::Act;
use crate::file_crumbs::{Browse, CrumbMsg};
use crate::file_picture::{self, Picture};
use crate::panel::{Panel, Surface};
use iced::Task;
use polaris_core::diff::FileDiff;
use polaris_core::docs::{self, Sheet};
use polaris_core::files::{self, Saved, Unread};
use polaris_core::model::{FileLook, PanelFile};
use polaris_core::remark::{self, Shift, Spot};
use polaris_core::table::{self, Table};
use polaris_core::editors;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Between two reads that nobody asked for: this long, or three times what the last one took.
const REST: Duration = Duration::from_secs(1);
/// So long after the last key a file is saved (`FILE_SAVE_DEBOUNCE_MS`).
const PAUSE: Duration = Duration::from_millis(500);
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
    /// Something was done in its text.
    Write(u32, docs::Act),
    /// The box at this place among those of its Markdown is ticked, or no longer is.
    Tick(u32, usize),
    /// A moment has passed since its text became another one for the time with this number.
    Pause(u32, u64),
    /// It is saved now.
    Save(u32),
    /// What became of that, and the text it was.
    Saved(u32, Arc<str>, Saved),
    /// Something else is in the file by now: what was written here takes its place.
    Mine(u32),
    /// Or it is shown, and what was written here is gone.
    Theirs(u32),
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
    /// The text in it, if another one can take its place, or else why not.
    writing: Option<Writing>,
    fixed: Option<&'static str>,
}

/// A text that is written in: what is typed goes into the file by itself.
#[derive(Debug)]
pub struct Writing {
    pub sheet: Sheet,
    /// What is in the file, as far as it is known.
    before: Arc<str>,
    /// Something was typed that is not in the file yet, the last of it then.
    edited: Option<Instant>,
    /// What is on its way into the file.
    saving: Option<Arc<str>>,
    /// Something else is in the file by now, or it cannot be written to. That was said.
    pub clash: bool,
    failed: bool,
}

impl Writing {
    fn new(content: &files::Content) -> Result<Writing, &'static str> {
        let start = content.start.ok_or(if content.cut { "" } else { "This file has letters that are not written as UTF-8, so it can only be read here." })?;
        let sheet = Sheet::plain(&content.text);
        if sheet.text() != content.text {
            return Err("Some lines of this file end as Windows ends them and some do not, so it can only be read here.");
        }
        Ok(Writing { sheet, before: format!("{start}{}", content.text).into(), edited: None, saving: None, clash: false, failed: false })
    }

    /// The text as it goes into the file.
    fn text(&self) -> Arc<str> {
        let start = if self.before.starts_with(files::MARK) { files::MARK } else { "" };
        format!("{start}{}", self.sheet.text()).into()
    }

    /// This is what the file says now. What was there before stays if it says the same, with all
    /// that can be taken back; else only the caret does.
    fn after(mut self, old: Option<Writing>) -> Writing {
        match old {
            Some(old) if old.edited.is_none() && old.before == self.before => old,
            Some(old) => {
                self.sheet.stand_as(&old.sheet);
                self
            }
            None => self,
        }
    }

    /// It is in the file, and whether that is all of it.
    fn arrived(&mut self, text: Arc<str>) -> bool {
        (self.before, self.saving, self.clash, self.failed) = (text, None, false, false);
        if self.edited.is_some() && self.text() == self.before {
            self.edited = None;
        }
        self.edited.is_none()
    }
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
    /// Its Markdown, once it was to be shown as it reads. Something was written since, if it is
    /// `outdated`: it stays until that was read, too.
    pub reply: Option<Reply>,
    outdated: bool,
    /// What is written in it. `None`: it can only be read, and why, if there is something to say.
    pub writing: Option<Writing>,
    pub fixed: Option<&'static str>,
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
    /// Those whose tabs were closed before everything in them was saved.
    leaving: Vec<OpenFile>,
    /// It was said that something cannot be saved: the window can close.
    told: bool,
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
    Some(Answer { seal, shown, ..Answer::default() })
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
            return Answer { seal, shown: (seal != old).then_some(Ok(Shown::Other(size))), ..Answer::default() };
        }
        Err(why) => return Answer { shown: Some(Err(why)), ..Answer::default() },
    };
    let seal = seal((&content.text, content.bytes));
    let new = seal != old;
    let reply = (render && content.bytes <= READABLE && (new || !rendered)).then(|| Reply::parse(&content.text));
    // Only what is in the project is written here.
    let writing = if new && path.starts_with(dir) { Writing::new(&content) } else { Err("") };
    let shown = new.then(|| {
        let name = path.to_string_lossy();
        let table = table::separator(&name).map(|separator| table::parse(&content.text, separator));
        let lines = if writing.is_ok() { lines(name.into_owned(), &content.text) } else { FileDiff::whole(name.into_owned(), &content.text) };
        Ok(Shown::Text { lines: [lines], bytes: content.bytes, cut: content.cut, table })
    });
    let fixed = writing.as_ref().err().copied().filter(|why| !why.is_empty());
    Answer { seal, shown, reply, writing: writing.ok(), fixed }
}

/// The lines of a text that is written: also the empty one after its last break, where it goes on.
fn lines(name: String, text: &str) -> FileDiff {
    FileDiff::whole(name, &format!("{text}\n"))
}

impl OpenFile {
    pub fn new(id: u32, dir: PathBuf, path: PathBuf) -> OpenFile {
        OpenFile { id, dir, path, shown: None, seal: None, reply: None, outdated: false, writing: None, fixed: None, version: 0, line: None, note: None, raw: false, reading: None, stale: false, rest: None, waiting: false }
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

    /// Lets go of what was read. It is read again when it is back in sight. What was written stays,
    /// with all that can be taken back.
    fn rest_away(&mut self) {
        (self.shown, self.seal, self.reply, self.reading, self.waiting) = (None, None, None, None, false);
    }

    fn take(&mut self, answer: Answer) {
        if let Some(shown) = answer.shown {
            (self.shown, self.seal, self.reply) = (Some(shown), answer.seal, None);
            self.writing = answer.writing.map(|now| now.after(self.writing.take()));
            self.fixed = answer.fixed;
            self.version += 1;
        }
        if answer.reply.is_some() {
            (self.reply, self.outdated) = (answer.reply, false);
        }
    }

    /// Something was typed that is not in the file yet.
    pub fn unsaved(&self) -> bool {
        self.writing.as_ref().is_some_and(|writing| writing.edited.is_some())
    }

    /// Does something in its text. Gives how its lines moved if it is another one now.
    fn write(&mut self, act: docs::Act) -> Option<Shift> {
        let writing = self.writing.as_mut()?;
        let before = writing.sheet.blocks().to_vec();
        if !writing.sheet.act(act, Instant::now()) {
            return None;
        }
        (writing.edited, writing.failed) = (Some(Instant::now()), false);
        let shift = Shift::between(&before, writing.sheet.blocks());
        if let Some(Ok(Shown::Text { lines: [file], bytes, table, .. })) = &mut self.shown {
            let text = writing.sheet.text();
            *file = lines(std::mem::take(&mut file.path), &text);
            *bytes = text.len() as u64;
            // It is asked for again when it is to be seen.
            *table = table.take().map(|_| Table::default());
        }
        // What is being read is what was there before.
        (self.outdated, self.line, self.note, self.reading) = (true, None, None, None);
        self.version += 1;
        Some(shift)
    }

    /// What ticks the box at this place in its Markdown, or takes the sign out of it.
    fn tick(&self, n: usize) -> Option<[docs::Act; 2]> {
        let text = self.writing.as_ref()?.sheet.text();
        let boxes = boxes(&text);
        // (What is drawn can have others, when HTML in it was read as Markdown.)
        let at = *boxes.get(n).filter(|_| self.reply.as_ref().is_some_and(|reply| drawn_boxes(reply.content.items()) == boxes.len()))?;
        let begin = text[..at].rfind('\n').map_or(0, |end| end + 1);
        let from = docs::At { block: text[..at].matches('\n').count(), byte: at - begin };
        let sign = if text[at..].starts_with(']') || text[at..].starts_with(char::is_whitespace) { "x" } else { " " };
        Some([docs::Act::Mark { from, to: docs::At { byte: from.byte + 1, ..from } }, docs::Act::Type(sign.into())])
    }

    /// What was typed goes into the file, unless something is on its way there: it follows then.
    fn save(&mut self, anyway: bool) -> Task<Msg> {
        let (id, path) = (self.id, self.path.clone());
        let Some(writing) = self.writing.as_mut().filter(|w| w.edited.is_some() && w.saving.is_none()) else { return Task::none() };
        let (before, text) = (writing.before.clone(), writing.text());
        writing.saving = Some(text.clone());
        let work = async move {
            let saved = {
                let text = text.clone();
                tokio::task::spawn_blocking(move || files::save(&path, &before, &text, anyway)).await
            };
            (text, saved.unwrap_or_else(|e| Saved::Failed(e.to_string())))
        };
        Task::perform(work, move |(text, saved)| Msg::Files(FilesMsg::Saved(id, text, saved)))
    }

    /// Reads it if there is a reason to. `n`: a number no request had yet.
    fn sync(&mut self, look: FileLook, n: u64) -> Task<Msg> {
        let render = markdown(&self.path) && look.rendered && !self.raw;
        let rendered = self.reply.is_some() && !self.outdated;
        let unrendered = self.way(look) == Way::Markdown && !rendered;
        let first = self.shown.is_none();
        if self.reading.is_some() || !(first || unrendered || self.stale) {
            return Task::none();
        }
        // What is in the file is not all yet.
        if self.unsaved() && !first {
            let Some(writing) = self.writing.as_ref().filter(|_| unrendered) else { return Task::none() };
            let (id, text) = (self.id, writing.sheet.text());
            self.reading = Some((n, Instant::now()));
            let work = async move {
                let reply = tokio::task::spawn_blocking(move || Reply::parse(&text)).await;
                Answer { reply: Some(reply.unwrap_or_else(|_| Reply::parse(""))), ..Answer::default() }
            };
            return Task::perform(work, move |answer| Msg::Files(FilesMsg::Read(id, n, Arc::new(Mutex::new(Some(answer))))));
        }
        let left = self.rest.and_then(|rest| rest.checked_duration_since(Instant::now()));
        if let Some(left) = left.filter(|left| !(left.is_zero() || first || unrendered)) {
            return if std::mem::replace(&mut self.waiting, true) { Task::none() } else { later(left, self.id) };
        }
        (self.reading, self.stale) = (Some((n, Instant::now())), false);
        let (id, path, dir, old) = (self.id, self.path.clone(), self.dir.clone(), self.seal);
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
        self.open.iter_mut().chain(&mut self.leaving).find(|f| f.id == id)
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

    /// Its tab was closed. What was typed last still goes into the file, unless it was said that it
    /// cannot.
    pub fn close(&mut self, id: u32) {
        let gone = self.open.extract_if(.., |f| f.id == id).filter(OpenFile::unsaved);
        self.leaving.extend(gone.filter(|f| f.writing.as_ref().is_some_and(|w| !w.clash && !w.failed)));
    }

    /// One that was closed could not be saved: it has its tab again.
    fn come_back(&mut self, id: u32, panel: &mut Panel) {
        for file in self.leaving.extract_if(.., |f| f.id == id) {
            let tab = Surface::File(id);
            if self.dir.as_ref() == Some(&file.dir) {
                panel.tabs.push(tab);
            } else {
                self.away.entry(file.dir.clone()).or_default().tabs.push((usize::MAX, tab));
            }
            self.open.push(file);
        }
    }

    /// Everything that was typed goes into its file, at once. Gives the name of one that something
    /// else changed meanwhile, or that cannot be written to.
    pub fn save_all(&mut self) -> Option<String> {
        let mut left = None;
        for file in self.open.iter_mut().chain(&mut self.leaving) {
            let Some(writing) = file.writing.as_mut().filter(|w| w.edited.is_some()) else { continue };
            let text = writing.text();
            // What is on its way may be there already.
            let known = [Some(writing.before.clone()), writing.saving.clone()];
            if known.into_iter().flatten().any(|before| files::save(&file.path, &before, &text, false) == Saved::Done) {
                writing.arrived(text);
            } else {
                writing.clash = true;
                left = Some(file.name());
            }
        }
        left
    }

    /// Saves everything. The name of a file that keeps the window: what was typed there is in no
    /// file. That is said once.
    pub fn hold(&mut self) -> Option<String> {
        self.save_all().filter(|_| !std::mem::replace(&mut self.told, true))
    }

    /// The window can close whatever is not saved.
    pub fn let_go(&mut self) {
        self.told = true;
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
                if let (Some(writing), Some(Ok(Shown::Text { table: Some(table), .. })), Some(separator)) = (&file.writing, &mut file.shown, table::separator(&file.path.to_string_lossy())) {
                    *table = table::parse(&writing.sheet.text(), separator);
                }
                match file.other_way() {
                    Some(Way::Markdown) => look.rendered = source,
                    Some(Way::Table) => look.raw_tables = !source,
                    _ => return Task::none(),
                }
                file.raw = false;
                let save = file.save(false);
                self.file_look(look);
                return save;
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
            FilesMsg::Write(id, act) => {
                self.files.told = false;
                let Some(file) = self.files.get_mut(id) else { return Task::none() };
                let Some(shift) = file.write(act) else { return Task::none() };
                let edits = file.writing.as_ref().map_or(0, |writing| writing.sheet.edits());
                // The comments go along with their lines.
                let (dir, path, shown) = (file.dir.clone(), file.known_as(), file.shown.take());
                if let Some(Ok(Shown::Text { lines, .. })) = &shown {
                    self.remarks_follow(&dir, &path, &lines[0], shift);
                }
                if let Some(file) = self.files.get_mut(id) {
                    file.shown = shown;
                }
                return Task::perform(tokio::time::sleep(PAUSE), move |()| Msg::Files(FilesMsg::Pause(id, edits)));
            }
            FilesMsg::Tick(id, n) => {
                let Some(acts) = self.files.get(id).and_then(|file| file.tick(n)) else {
                    self.say(crate::notes::Tone::Info, "Tick this box in the source", "The page has HTML in it, so its boxes cannot be told apart here.");
                    return Task::none();
                };
                return Task::batch(acts.map(|act| self.files_update(FilesMsg::Write(id, act))));
            }
            FilesMsg::Pause(id, edits) => {
                let Some(file) = self.files.get_mut(id) else { return Task::none() };
                if file.writing.as_ref().is_some_and(|w| w.sheet.edits() == edits && !w.clash) {
                    return file.save(false);
                }
            }
            FilesMsg::Save(id) => {
                let Some(file) = self.files.get_mut(id) else { return Task::none() };
                if file.writing.as_ref().is_some_and(|w| !w.clash) {
                    return file.save(false);
                }
            }
            FilesMsg::Saved(id, text, saved) => return self.file_saved(id, text, saved),
            FilesMsg::Mine(id) => {
                let Some(file) = self.files.get_mut(id) else { return Task::none() };
                if let Some(writing) = &mut file.writing {
                    writing.clash = false;
                }
                return file.save(true);
            }
            FilesMsg::Theirs(id) => {
                let Some(file) = self.files.get_mut(id) else { return Task::none() };
                if let Some(writing) = &mut file.writing {
                    (writing.clash, writing.edited) = (false, None);
                }
                (file.seal, file.stale, file.rest) = (None, true, None);
            }
        }
        Task::none()
    }

    /// What became of a save.
    fn file_saved(&mut self, id: u32, text: Arc<str>, saved: Saved) -> Task<Msg> {
        let Some(file) = self.files.get_mut(id) else { return Task::none() };
        let name = file.name();
        let Some(writing) = file.writing.as_mut().filter(|w| w.saving.as_ref() == Some(&text)) else { return Task::none() };
        match saved {
            Saved::Done => {
                let all = writing.arrived(text);
                // When it is read again there is nothing new in it.
                let words = writing.before.trim_start_matches(files::MARK);
                file.seal = seal((words, writing.before.len() as u64));
                // What was typed meanwhile follows, now if its moment is over.
                let next = if writing.edited.is_some_and(|at| at.elapsed() >= PAUSE) { file.save(false) } else { Task::none() };
                if all {
                    self.files.leaving.retain(|f| f.id != id);
                }
                // The changes are others now.
                self.diffs.stale = true;
                self.combined.stale_all();
                return Task::batch([next, self.refresh_git()]);
            }
            Saved::Changed => (writing.saving, writing.clash) = (None, true),
            Saved::Failed(why) => {
                (writing.saving, writing.failed) = (None, true);
                self.failed(format!("Could not save {name}"), why);
            }
        }
        self.files.come_back(id, &mut self.panel);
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
        let shown = Shown::Text { lines: [FileDiff::whole("a".into(), text)], bytes: text.len() as u64, cut: false, table: None };
        Answer { seal: seal(text), shown: Some(Ok(shown)), ..Answer::default() }
    }

    /// The whole app: what is typed into a file goes into it, and nothing that somebody wrote is
    /// lost.
    #[test]
    fn files_are_written_in_the_panel() {
        crate::alone::run("file_tab::tests::a_file_from_the_first_letter_on");
    }

    #[ignore = "files_are_written_in_the_panel runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_from_the_first_letter_on() {
        use crate::alone::{Hand, see_through};
        use crate::remarks::RemarkMsg;
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("harbor");
        std::fs::create_dir_all(work.join("src")).unwrap();
        std::fs::write(work.join("src/main.rs"), "fn main() {\r\n    tide();\r\n}\r\n").unwrap();
        let (mut app, _) = App::new();
        app.window = iced::Size::new(1366.0, 768.0);
        let mut hand = Hand::new().await;
        let project = app.store.add_project(&work).unwrap();
        let thread = app.store.add_thread(&project, polaris_core::model::ProviderKind::Claude).unwrap();
        drop(app.update(Msg::SelectThread(thread.clone())));
        let path = app.thread_dir(&thread).unwrap().join("src/main.rs");
        let now = || std::fs::read_to_string(&path).unwrap();
        let open = app.update(Msg::Remark(RemarkMsg::Open("src/main.rs".into(), None)));
        see_through(&mut app, open).await;
        let file = |app: &App| app.file_in_view().map(|file| file.id).unwrap();
        let id = file(&app);
        let text = |app: &App| app.files.get(id).unwrap().writing.as_ref().unwrap().sheet.text();
        let ask = |app: &mut App, msg: FilesMsg| app.update(Msg::Files(msg));

        // A comment on the second line, then a line before it: both go down.
        app.quotes.push(remark::on_file("src/main.rs", &FileDiff::whole("a".into(), &now()), 2, 2, "Why?"));
        hand.look(&mut app);
        let caret = hand.find(&app, &[crate::doc_view::CARET]).expect("a caret").center();
        hand.press(&mut app, caret);
        hand.release(&mut app, caret);
        hand.keys(&mut app, "end");
        hand.types(&mut app, "\nlet a = 1;");
        assert_eq!(text(&app), "fn main() {\r\nlet a = 1;\r\n    tide();\r\n}\r\n", "its lines end as they did");
        let comment = |app: &App| app.quotes[0].lines.as_ref().map(|lines| (lines.range.clone(), app.quotes[0].text.clone())).unwrap();
        assert_eq!(comment(&app), ("L3".into(), "    tide();".into()));
        hand.keys(&mut app, "home");
        hand.keys(&mut app, "tab");
        assert!(text(&app).contains("\n    let a"), "it goes in as the other lines do");

        // It is in the file a moment after the last letter, by itself.
        assert!(app.files.get(id).unwrap().unsaved() && !now().contains("let"));
        let edits = app.files.get(id).unwrap().writing.as_ref().unwrap().sheet.edits();
        let early = ask(&mut app, FilesMsg::Pause(id, edits - 1));
        see_through(&mut app, early).await;
        assert!(!now().contains("let"), "more was typed since");
        let save = ask(&mut app, FilesMsg::Pause(id, edits));
        see_through(&mut app, save).await;
        assert_eq!((now(), app.files.get(id).unwrap().unsaved()), (text(&app), false));
        // Reading it again changes nothing, and all can still be taken back.
        let version = app.files.get(id).unwrap().version;
        let again = ask(&mut app, FilesMsg::Again(id));
        see_through(&mut app, again).await;
        assert_eq!(app.files.get(id).unwrap().version, version);
        hand.keys(&mut app, &format!("{}+z", crate::keys::COMMAND));
        assert!(text(&app).contains("\nlet a"));

        // Somebody else was faster. What was typed is not lost, and nor is what they wrote.
        std::fs::write(&path, "theirs\n").unwrap();
        let save = ask(&mut app, FilesMsg::Save(id));
        see_through(&mut app, save).await;
        let clash = |app: &App| app.files.get(id).unwrap().writing.as_ref().unwrap().clash;
        assert!(clash(&app) && now() == "theirs\n" && text(&app).contains("let a"));
        // A strip says so over the text, in which one can go on writing meanwhile.
        hand.look(&mut app);
        hand.types(&mut app, "zz");
        assert!(text(&app).contains("zz"));
        // The window stays once for that.
        let before = app.notes.latest();
        drop(app.update(Msg::CloseWindow));
        assert!(!app.closing && app.notes.latest() > before && crate::leave::STAYED.get() == 1);
        let theirs = ask(&mut app, FilesMsg::Theirs(id));
        see_through(&mut app, theirs).await;
        assert_eq!((text(&app).as_str(), clash(&app), app.files.get(id).unwrap().unsaved()), ("theirs\n", false, false));
        let to_the_end = format!("{}+end", crate::keys::COMMAND);
        hand.look(&mut app);
        hand.press(&mut app, caret);
        hand.release(&mut app, caret);
        hand.keys(&mut app, &to_the_end);
        hand.types(&mut app, "mine");
        std::fs::write(&path, "theirs again\n").unwrap();
        let save = ask(&mut app, FilesMsg::Save(id));
        see_through(&mut app, save).await;
        let mine = ask(&mut app, FilesMsg::Mine(id));
        see_through(&mut app, mine).await;
        assert_eq!((now().as_str(), clash(&app)), ("theirs\nmine", false));

        // What an agent writes while nobody types is shown, and the caret stays with its line.
        std::fs::write(&path, "first\ntheirs\nmine").unwrap();
        let again = ask(&mut app, FilesMsg::Again(id));
        see_through(&mut app, again).await;
        assert_eq!(app.files.get(id).unwrap().writing.as_ref().unwrap().sheet.caret(), polaris_core::docs::At { block: 2, byte: 4 });

        // Closing the tab, or the window, saves what was typed last.
        hand.look(&mut app);
        hand.types(&mut app, "!");
        app.close_tabs(vec![Surface::File(id)], None);
        assert!(app.files.get(id).is_none() && app.files.leaving.len() == 1);
        let edits = app.files.leaving[0].writing.as_ref().unwrap().sheet.edits();
        let save = ask(&mut app, FilesMsg::Pause(id, edits));
        see_through(&mut app, save).await;
        assert_eq!((now().as_str(), app.files.leaving.len()), ("first\ntheirs\nmine!", 0));
        let open = app.update(Msg::Remark(RemarkMsg::Open("src/main.rs".into(), None)));
        see_through(&mut app, open).await;
        hand.look(&mut app);
        let caret = hand.find(&app, &[crate::doc_view::CARET]).expect("a caret").center();
        hand.press(&mut app, caret);
        hand.types(&mut app, "at ");
        drop(app.update(Msg::CloseWindow));
        assert!(app.closing && now().starts_with("at first") && crate::leave::STAYED.get() == 1);
    }

    /// The whole app: a box that is ticked in a page of Markdown is ticked in the file.
    #[test]
    fn tasks_are_ticked_where_they_are_read() {
        crate::alone::run("file_tab::tests::a_tick_goes_into_the_file");
    }

    #[ignore = "tasks_are_ticked_where_they_are_read runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_tick_goes_into_the_file() {
        use crate::alone::see_through;
        use crate::remarks::RemarkMsg;
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("harbor");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(work.join("todo.md"), "# To do\r\n\r\n- [ ] one\r\n  - [x] two\r\n").unwrap();
        let (mut app, _) = App::new();
        app.window = iced::Size::new(1366.0, 768.0);
        let project = app.store.add_project(&work).unwrap();
        let thread = app.store.add_thread(&project, polaris_core::model::ProviderKind::Claude).unwrap();
        drop(app.update(Msg::SelectThread(thread.clone())));
        let work = app.thread_dir(&thread).unwrap().to_owned();
        let open = app.update(Msg::Remark(RemarkMsg::Open("todo.md".into(), None)));
        see_through(&mut app, open).await;
        let id = app.file_in_view().map(|file| file.id).unwrap();
        let flip = app.update(Msg::Files(FilesMsg::Flip(id)));
        see_through(&mut app, flip).await;
        let file = |app: &App| app.files.get(id).map(|file| (file.way(app.settings().file), file.reply.is_some(), file.outdated, file.unsaved())).unwrap();
        assert_eq!(file(&app), (Way::Markdown, true, false, false));

        let first = app.update(Msg::Files(FilesMsg::Tick(id, 0)));
        // The page stays as it was until it was read once more.
        assert_eq!(file(&app), (Way::Markdown, true, true, true));
        let second = app.update(Msg::Files(FilesMsg::Tick(id, 1)));
        see_through(&mut app, Task::batch([first, second])).await;
        assert_eq!(file(&app), (Way::Markdown, true, false, false));
        assert_eq!(std::fs::read_to_string(work.join("todo.md")).unwrap(), "# To do\r\n\r\n- [x] one\r\n  - [ ] two\r\n");
        let before = app.notes.latest();
        drop(app.update(Msg::Files(FilesMsg::Tick(id, 2))));
        assert!(app.notes.latest() > before, "there is no third one");
    }

    #[test]
    fn only_a_text_that_can_go_back_as_it_was_is_written() {
        let dir = std::env::temp_dir().join(format!("polaris-file-write-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("p")).unwrap();
        let answer = |name: &str, bytes: &[u8]| {
            std::fs::write(dir.join(name), bytes).unwrap();
            read(&dir.join(name), &dir.join("p"), None, false, false)
        };
        let count = |answer: &Answer| if let Some(Ok(Shown::Text { lines, .. })) = &answer.shown { lines[0].lines } else { None };
        // The empty line after the last break is there to be written in.
        let own = answer("p/a.txt", "\u{feff}one\r\ntwo\r\n".as_bytes());
        assert_eq!((count(&own), own.writing.as_ref().map(|w| w.text().to_string()), own.fixed), (Some(3), Some("\u{feff}one\r\ntwo\r\n".into()), None));
        assert_eq!(count(&answer("p/empty", b"")), Some(1));
        let other = answer("elsewhere.txt", b"one\ntwo\n");
        assert!(other.writing.is_none() && other.fixed.is_none() && count(&other) == Some(2));
        for odd in [&b"one\r\ntwo\nthree\r\n"[..], b"caf\xe9"] {
            let odd = answer("p/odd", odd);
            assert!(odd.writing.is_none() && odd.fixed.is_some());
        }
        std::fs::remove_dir_all(&dir).unwrap();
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
        assert!(matches!(&first, Answer { seal: Some(_), shown: Some(Ok(Shown::Text { bytes: 7, cut: false, table: None, .. })), reply: None, .. }));
        assert!(matches!(read(&md, &dir, first.seal, false, false), Answer { seal, shown: None, reply: None, .. } if seal == first.seal), "the same as before");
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
