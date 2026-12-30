//! The Diff tab of the right panel (`DiffPanel.tsx` in the Electron app): what changed in the
//! folder a thread works in, since its branch began, since the last commit, in one turn, or in one
//! commit.
//!
//! Here: what the tab is to show, and when that is read (`review.rs` does it, off the window's
//! thread). `diff_page.rs` draws the tab, `diff_view.rs` the files in it. The combined review
//! (`diff_tab/combined.rs`) has such a list for each thread.

use crate::anim::To;
use crate::app::*;
use crate::diff_page::turns;
use crate::diff_view::Act;
use crate::notes::Tone;
use crate::panel::{PanelMsg, Surface};
use crate::turn_files::{last_sent, turn_of};
use iced::Task;
use polaris_core::changed::{self, Node};
use polaris_core::diff::{FileDiff, Hunk, Part};
use polaris_core::model::*;
use polaris_core::remark::{self, Spot};
use polaris_core::review::{self, Branches, Since};
use polaris_core::{checkpoint, rewind};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub mod combined;

/// How many of the lines that were left out come back with one click, at each end of them.
const MORE: usize = 100;
/// Between two reads that nobody asked for: this long, or three times what the last one took.
const REST: Duration = Duration::from_secs(1);
/// A list that is there sooner than this shows without a word about loading.
pub const SOON: Duration = Duration::from_millis(250);

/// Which changes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Scope {
    /// Since the branch left the one it is based on, with what is not committed yet.
    #[default]
    Changes,
    /// Since the last commit.
    Uncommitted,
    /// What the turn did whose prompt went at this time.
    Turn(u64),
    Commit { hash: String, subject: String },
}

#[derive(Clone, Debug)]
pub enum DiffMsg {
    /// Show these changes, and this file of them. The tab opens for it.
    Show(Scope, Option<String>),
    /// Open the tab, or put it away (Ctrl+D).
    Flip,
    /// Other changes, from the tab's own menu.
    Pick(Scope),
    /// What the branch is compared with; `None`: what it is based on.
    Base(Option<String>),
    /// What is typed to find a branch.
    Query(String),
    /// The answer to a request.
    Read(u64, Arc<Answer>),
    /// The answer to a request for one file.
    One(u64, Option<Arc<FileDiff>>),
    /// The text of a file, for the lines left out at a hunk. The first number is the list's.
    Text(u64, usize, usize, Option<Arc<str>>),
    /// Something was done in the list.
    Act(Act),
    /// Open every file, or close them all.
    All,
    Split(bool),
    /// Whether files start open.
    StartOpen(bool),
    Wrap,
    Space,
    Tree,
    /// Open or close a folder of the tree.
    Folder(String),
    /// All of them.
    Folders,
    /// A file was picked in the tree.
    File(String),
    Refresh,
    /// Time has passed: look whether there is something to do.
    Look,
}

/// One of the lists of changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Of {
    /// The Diff tab's.
    Tab,
    /// That of a feature in the combined review, by its key.
    Feature(String),
}

impl Of {
    /// What goes on in it.
    pub fn msg(&self, msg: DiffMsg) -> Msg {
        match self {
            Of::Tab => Msg::Diff(msg),
            Of::Feature(key) => Msg::Combined(combined::CombinedMsg::In(key.clone(), msg)),
        }
    }
}

/// What was picked in a thread. Lasts as long as the app runs.
#[derive(Clone, Debug, Default)]
struct View {
    scope: Scope,
    base: Option<String>,
    /// By the changes they are of: the files that are open.
    open: HashMap<Scope, Open>,
}

/// Which files are open: all or none, but for these.
#[derive(Clone, Debug, Default)]
struct Open {
    all: bool,
    but: HashSet<String>,
}

impl Open {
    fn has(&self, path: &str) -> bool {
        self.all != self.but.contains(path)
    }

    fn set(&mut self, path: &str, open: bool) {
        if open == self.all {
            self.but.remove(path);
        } else {
            self.but.insert(path.to_owned());
        }
    }
}

/// What the tab is to show. As long as this is the same, only the folder can have changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Want {
    pub thread: String,
    dir: PathBuf,
    pub scope: Scope,
    base: Option<String>,
    /// Changes of nothing but blanks are none.
    hide_space: bool,
    turn: Option<Turn>,
}

/// What is known of a turn that is to show.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Turn {
    /// It runs, or its end is only now being recorded.
    open: bool,
    /// When the one after it began.
    next: Option<u64>,
    /// The files on its card.
    card: Vec<String>,
}

/// Why there is no list of files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// The folder was not recorded when the turn began.
    NoRecord,
    Failed(String),
}

/// What was read.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub files: Result<Vec<FileDiff>, Why>,
    since: Since,
    pub branches: Branches,
    /// The branch they are compared with.
    pub base: Option<String>,
    /// Nothing that happens in the folder changes this any more.
    fixed: bool,
}

/// What is in the tab.
pub struct Shown {
    pub want: Want,
    pub answer: Answer,
    pub tree: Vec<Node>,
    pub added: usize,
    pub removed: usize,
    /// The hunks as they were read, of the files that show more than those.
    more: HashMap<String, Vec<Hunk>>,
    /// Files that were read on their own and may be others by now.
    again: HashSet<String>,
}

/// Something of a file that is to come into sight.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    /// Another number for each time.
    pub n: u64,
    pub path: String,
    /// The comment under this line of it, and where that is to stand; else its head, at the top.
    pub note: Option<(Spot, To)>,
    /// Without a glide.
    pub at_once: bool,
}

struct Reading {
    n: u64,
    want: Want,
    began: Instant,
}

#[derive(Default)]
pub struct DiffTab {
    views: HashMap<String, View>,
    pub shown: Option<Shown>,
    reading: Option<Reading>,
    /// Numbers the requests: an answer to any but the last one is late.
    count: u64,
    /// The folder may have changed since it was read.
    pub stale: bool,
    /// The user asked for the read under way.
    pub asked: bool,
    /// Nobody asked for another read before then, so there is none.
    rest: Option<Instant>,
    /// There is a [`DiffMsg::Look`] on its way for that.
    waiting: bool,
    /// Another number for other files, and for others of them being open.
    pub version: u64,
    /// For each file, whether it is open.
    pub open: Vec<bool>,
    /// The request for one file, and its path.
    one: Option<(u64, String)>,
    /// What was brought into sight last.
    pub seen: Option<Seen>,
    /// The file that is to be brought there as soon as it is in the list, and a comment in it.
    seek: Option<(String, Option<(Spot, To)>)>,
    /// The file picked last in the tree.
    pub picked: Option<String>,
    /// The folders of the tree that are closed.
    pub closed: HashSet<String>,
    /// What is typed to find a branch.
    pub query: String,
}

impl Answer {
    fn new(files: Result<Vec<FileDiff>, Why>) -> Answer {
        Answer { files, since: Since::Head, branches: Branches::default(), base: None, fixed: false }
    }
}

fn read(want: &Want) -> Answer {
    let dir = &want.dir;
    let mut answer = Answer::new(Ok(vec![]));
    match &want.scope {
        Scope::Changes => {
            answer.branches = review::branches(dir);
            // A branch that is gone is compared with no more.
            answer.base = want.base.clone().filter(|b| answer.branches.all.contains(b)).or_else(|| answer.branches.base.clone());
            if answer.base.is_some() {
                answer.since = Since::Base(answer.base.clone());
            }
        }
        Scope::Uncommitted => {}
        Scope::Commit { hash, .. } => (answer.since, answer.fixed) = (Since::Commit(hash.clone()), true),
        Scope::Turn(sent) => {
            let there = |name: String| checkpoint::exists(dir, &name).then_some(name);
            let Some(from) = there(rewind::checkpoint_of(&want.thread, *sent)) else {
                answer.files = Err(Why::NoRecord);
                answer.fixed = true;
                return answer;
            };
            let turn = want.turn.as_ref();
            let end = there(rewind::end_of(&want.thread, *sent)).filter(|_| turn.is_none_or(|t| !t.open));
            let recorded = end.is_some();
            // Turns from before their end was recorded end where the next one begins.
            let to = end.or_else(|| turn.filter(|t| !t.open)?.next.and_then(|next| there(rewind::checkpoint_of(&want.thread, next))));
            answer.fixed = to.is_some();
            answer.since = Since::Checkpoint { from, to };
            answer.files = files(want, &answer.since).map(|all| own(all, turn.map_or(&[][..], |t| &t.card), recorded));
            return answer;
        }
    }
    answer.files = files(want, &answer.since);
    answer
}

fn files(want: &Want, since: &Since) -> Result<Vec<FileDiff>, Why> {
    review::read(&want.dir, since, want.hide_space, None).map_err(|e| Why::Failed(format!("{e:#}")))
}

/// The files that a turn changed, of `all` that changed meanwhile: where agents share a folder, its
/// card has only its own. `recorded`: the turn has ended for certain, so one without a card changed
/// nothing.
fn own(mut all: Vec<FileDiff>, card: &[String], recorded: bool) -> Vec<FileDiff> {
    let on_card = |f: &FileDiff| card.iter().any(|path| *path == f.path || f.before.as_ref() == Some(path));
    if (card.is_empty() && recorded) || all.iter().any(on_card) {
        all.retain(on_card);
    }
    all
}

impl Shown {
    fn new(want: Want, answer: Answer) -> Shown {
        let mut shown = Shown { want, answer, tree: vec![], added: 0, removed: 0, more: HashMap::new(), again: HashSet::new() };
        shown.count();
        shown
    }

    pub fn files(&self) -> &[FileDiff] {
        self.answer.files.as_deref().unwrap_or_default()
    }

    /// Where the file is in the list, by its path now or before.
    pub fn place(&self, path: &str) -> Option<usize> {
        self.files().iter().position(|f| f.path == path).or_else(|| self.files().iter().position(|f| f.before.as_deref() == Some(path)))
    }

    fn count(&mut self) {
        let list: Vec<FileChange> = self.files().iter().map(|f| FileChange { path: f.path.clone(), added: f.added, removed: f.removed }).collect();
        (self.added, self.removed) = list.iter().fold((0, 0), |(a, r), f| (a + f.added, r + f.removed));
        self.tree = changed::tree(&list);
    }

    /// The same changes were read once more. What is on show stays as it is where nothing is
    /// different: lines that were asked for, and files that were read on their own (those are
    /// read again). Says whether anything is different.
    fn renew(&mut self, mut answer: Answer) -> bool {
        let mut same = (&self.answer.since, &self.answer.branches, &self.answer.base) == (&answer.since, &answer.branches, &answer.base);
        match (&mut self.answer.files, &mut answer.files) {
            (Ok(old), Ok(new)) => {
                same &= old.len() == new.len() && old.iter().zip(new.iter()).all(|(a, b)| a.path == b.path);
                let mut before: HashMap<String, FileDiff> = std::mem::take(old).into_iter().map(|f| (f.path.clone(), f)).collect();
                for file in new {
                    let Some(was) = before.remove(&file.path) else { continue };
                    let facts = |f: &FileDiff| (f.before.clone(), f.kind, f.binary, f.mode, f.added, f.removed);
                    let alike = facts(&was) == facts(file);
                    let lines = self.more.get(&file.path).unwrap_or(&was.hunks);
                    let unchanged = alike && file.part == was.part && file.hunks == *lines;
                    if unchanged {
                        *file = was;
                    } else if file.part == Part::None && was.part != Part::None {
                        same &= alike;
                        self.again.insert(file.path.clone());
                        (file.hunks, file.part, file.lines) = (was.hunks, was.part, was.lines);
                    } else {
                        same = false;
                        self.more.remove(&file.path);
                    }
                }
            }
            (old, new) => same &= old == new,
        }
        self.answer = answer;
        if !same {
            let there: HashSet<String> = self.files().iter().map(|f| f.path.clone()).collect();
            self.more.retain(|path, _| there.contains(path));
            self.again.retain(|path| there.contains(path));
            self.count();
        }
        !same
    }

    /// One file was read on its own. `None`: it could not be. Says whether it is another one now.
    fn found(&mut self, path: &str, file: Option<FileDiff>) -> bool {
        self.again.remove(path);
        let shown = self.more.remove(path);
        let Some(old) = self.answer.files.as_mut().ok().and_then(|files| files.iter_mut().find(|f| f.path == path)) else { return false };
        let Some(file) = file else {
            let lost = old.part == Part::None;
            if lost {
                old.part = Part::Lost;
            }
            return lost;
        };
        // Lines that were asked for stay where nothing is different.
        if let Some(lines) = shown.filter(|lines| (lines, old.part) == (&file.hunks, file.part)) {
            self.more.insert(path.to_owned(), lines);
            return false;
        }
        let other = *old != file;
        *old = file;
        if other {
            self.count();
        }
        other
    }

    /// Shows more of the lines left out at a hunk, given the file's text. `false`: this is not the
    /// file that was compared.
    fn reveal(&mut self, file: usize, hunk: usize, text: &str) -> bool {
        let Some(file) = self.answer.files.as_mut().ok().and_then(|files| files.get_mut(file)) else { return false };
        let before = file.hunks.clone();
        if !file.reveal(hunk, MORE, text) {
            return false;
        }
        self.more.entry(file.path.clone()).or_insert(before);
        true
    }
}

impl DiffTab {
    /// The tab was closed: only what was picked in it stays.
    pub fn close(&mut self) {
        *self = DiffTab { views: std::mem::take(&mut self.views), count: self.count, version: self.version, ..DiffTab::default() };
    }

    /// The thread is deleted.
    pub fn forget(&mut self, thread: &str) {
        self.views.remove(thread);
    }

    fn scope(&self, thread: &str) -> Scope {
        self.views.get(thread).map(|v| v.scope.clone()).unwrap_or_default()
    }

    fn view(&mut self, thread: &str) -> &mut View {
        self.views.entry(thread.to_owned()).or_default()
    }

    /// The changes of `want` are being read.
    pub fn reads(&self, want: &Want) -> bool {
        self.reading.as_ref().is_some_and(|r| r.want == *want)
    }

    /// Reading takes long enough to say so.
    pub fn slow(&self) -> bool {
        self.reading.as_ref().is_some_and(|r| r.began.elapsed() >= SOON)
    }

    fn start(&mut self, want: Want) -> Task<Msg> {
        self.count += 1;
        let n = self.count;
        self.stale = false;
        // Nothing of it is on show yet: it is said that it loads if that takes a while.
        let look = if self.shown.as_ref().is_some_and(|s| s.want.scope == want.scope && s.want.thread == want.thread) { Task::none() } else { later(SOON) };
        self.reading = Some(Reading { n, want: want.clone(), began: Instant::now() });
        Task::batch([Task::perform(answer(want), move |answer| Msg::Diff(DiffMsg::Read(n, answer))), look])
    }

    /// What was read, to show it.
    fn hold(&mut self, want: Want, answer: Answer, start_open: bool) {
        let other = match self.shown.as_mut().filter(|s| s.want == want) {
            Some(shown) => shown.renew(answer),
            None => {
                let new = Shown::new(want, answer);
                // The same changes seen in another way, or a list of its own.
                if self.shown.replace(new).is_none_or(|old| self.shown.as_ref().is_some_and(|s| (&old.want.thread, &old.want.scope) != (&s.want.thread, &s.want.scope))) {
                    (self.seen, self.picked) = (None, None);
                    self.closed.clear();
                }
                true
            }
        };
        if other {
            self.version += 1;
            self.one = None;
        }
        self.arrange(start_open);
    }

    /// Reads one open file of which nothing is here yet, or that may be another one now.
    fn start_one(&mut self) -> Option<Task<DiffMsg>> {
        let shown = self.shown.as_ref().filter(|_| self.one.is_none())?;
        let files = shown.files();
        let wanted = |i: &usize| self.open.get(*i) == Some(&true) && files.get(*i).is_some_and(|f| f.part == Part::None || shown.again.contains(&f.path));
        // The one that was asked for goes first.
        let asked = self.seen.as_ref().and_then(|seen| shown.place(&seen.path)).filter(wanted);
        let at = asked.or_else(|| (0..files.len()).find(wanted))?;
        let (file, dir, since, hide) = (files[at].clone(), shown.want.dir.clone(), shown.answer.since.clone(), shown.want.hide_space);
        self.count += 1;
        let n = self.count;
        self.one = Some((n, file.path.clone()));
        let work = async move {
            let find = move || review::read(&dir, &since, hide, Some(&file)).ok()?.into_iter().find(|f| f.path == file.path);
            tokio::task::spawn_blocking(find).await.ok().flatten().map(Arc::new)
        };
        Some(Task::perform(work, move |file| DiffMsg::One(n, file)))
    }

    /// Works out which files are open, and brings the one in sight that waits for that.
    fn arrange(&mut self, start_open: bool) {
        let Some(shown) = &self.shown else { return };
        let view = self.views.get(&shown.want.thread).and_then(|v| v.open.get(&shown.want.scope));
        let open: Vec<bool> = shown.files().iter().map(|f| view.map_or(start_open, |o| o.has(&f.path))).collect();
        if open != self.open {
            self.open = open;
            self.version += 1;
        }
        if let Some((path, note)) = self.seek.take_if(|(path, _)| shown.place(path).is_some()) {
            self.show(path, note, false);
        }
    }

    fn show(&mut self, path: String, note: Option<(Spot, To)>, at_once: bool) {
        self.count += 1;
        self.seen = Some(Seen { n: self.count, path, note, at_once });
    }

    /// Opens every file of the list, or closes them all.
    fn open_all(&mut self, open: bool, start_open: bool) {
        let Some((thread, scope)) = self.shown.as_ref().map(|s| (s.want.thread.clone(), s.want.scope.clone())) else { return };
        self.view(&thread).open.insert(scope, Open { all: open, ..Open::default() });
        self.arrange(start_open);
    }

    /// Opens or closes a file of the list.
    fn set_open(&mut self, path: &str, open: bool, start_open: bool) {
        let Some((thread, scope)) = self.shown.as_ref().map(|s| (s.want.thread.clone(), s.want.scope.clone())) else { return };
        self.view(&thread).open.entry(scope).or_insert_with(|| Open { all: start_open, ..Open::default() }).set(path, open);
        self.arrange(start_open);
    }
}

/// Reads what is wanted, off the window's thread.
async fn answer(want: Want) -> Arc<Answer> {
    let read = tokio::task::spawn_blocking(move || read(&want)).await;
    Arc::new(read.unwrap_or_else(|e| Answer::new(Err(Why::Failed(e.to_string())))))
}

fn later(wait: Duration) -> Task<Msg> {
    Task::perform(tokio::time::sleep(wait), |()| Msg::Diff(DiffMsg::Look))
}

/// What comments on lines of these changes are kept under, and what an agent reads about where
/// they were made (`sectionId`, `sectionTitle`). A turn is told by its number.
pub fn section_of(scope: &Scope, messages: &[Message]) -> (String, String) {
    match scope {
        Scope::Changes => ("branch".into(), "Changes".into()),
        Scope::Uncommitted => ("unstaged".into(), "Uncommitted".into()),
        Scope::Commit { hash, .. } => (format!("commit:{hash}"), format!("Commit {}", hash.get(..7).unwrap_or(hash))),
        Scope::Turn(sent) => {
            let n = turns(messages).iter().find(|(_, at)| at == sent).map_or(0, |(n, _)| *n);
            (format!("turn:{n}"), format!("Turn {n}"))
        }
    }
}

/// The changes that a section is of. `None`: that turn is not in the talk any more.
fn scope_of(section: &str, messages: &[Message]) -> Option<Scope> {
    if let Some(n) = section.strip_prefix("turn:") {
        return turns(messages).into_iter().find(|(turn, _)| turn.to_string() == n).map(|(_, sent)| Scope::Turn(sent));
    }
    match section {
        "branch" => Some(Scope::Changes),
        "unstaged" => Some(Scope::Uncommitted),
        _ => section.strip_prefix("commit:").map(|hash| Scope::Commit { hash: hash.to_owned(), subject: String::new() }),
    }
}

impl App {
    /// What the tab shows in a thread. A turn that has left the talk makes room for the last one.
    pub fn diff_scope(&self, thread: &Thread) -> Scope {
        match self.diffs.scope(&thread.id) {
            Scope::Turn(sent) if turn_of(&thread.messages, sent).is_none() => last_sent(&thread.messages).map_or(Scope::Changes, Scope::Turn),
            scope => scope,
        }
    }

    /// What the tab is to show for the thread on screen. `None`: it is out of sight, or there is no
    /// repository on this computer.
    pub fn diff_want(&self) -> Option<Want> {
        if self.page != Page::Chat || !self.settings().show_right_panel || !self.panel.shown().contains(&Surface::Diff) {
            return None;
        }
        let thread = self.thread(self.active_thread.as_deref()?)?;
        let dir = self.thread_dir(&thread.id).filter(|_| self.git.contains_key(&thread.project_id))?;
        let scope = self.diff_scope(thread);
        let turn = if let Scope::Turn(sent) = scope { turn_of(&thread.messages, sent).map(|range| (sent, range)) } else { None };
        let turn = turn.map(|(sent, range)| Turn {
            open: (range.end == thread.messages.len() && self.running.contains_key(&thread.id)) || self.ending.contains(&(thread.id.clone(), sent)),
            next: thread.messages.get(range.end).and_then(Message::began),
            card: thread.messages[range].iter().find_map(|m| if let Message::Changes { files } = m { Some(files.iter().map(|f| f.path.clone()).collect()) } else { None }).unwrap_or_default(),
        });
        let base = self.diffs.views.get(&thread.id).and_then(|v| v.base.clone()).filter(|_| scope == Scope::Changes);
        Some(Want { thread: thread.id.clone(), dir, scope, base, hide_space: !self.settings().diff.blanks, turn })
    }

    /// Runs after every message: reads what the tab is to show and does not, or shows but may have
    /// changed.
    pub(crate) fn diff_sync(&mut self) -> Task<Msg> {
        let Some(want) = self.diff_want() else { return Task::none() };
        let tab = &mut self.diffs;
        if tab.reads(&want) {
            return Task::none();
        }
        let one = |tab: &mut DiffTab| tab.start_one().map_or_else(Task::none, |one| one.map(Msg::Diff));
        let Some(shown) = tab.shown.as_ref().filter(|s| s.want == want) else { return tab.start(want) };
        // Something else was picked and taken back before it was there.
        tab.reading = None;
        if !tab.stale || shown.answer.fixed {
            return one(tab);
        }
        let left = tab.rest.and_then(|rest| rest.checked_duration_since(Instant::now()));
        match left.filter(|left| !left.is_zero()) {
            None => tab.start(want),
            Some(_) if tab.waiting => one(tab),
            Some(left) => {
                tab.waiting = true;
                Task::batch([later(left), one(tab)])
            }
        }
    }

    pub fn changes(&self, of: &Of) -> Option<&DiffTab> {
        match of {
            Of::Tab => Some(&self.diffs),
            Of::Feature(key) => self.combined.features.iter().find(|f| f.key == *key).map(|f| &f.list),
        }
    }

    fn changes_mut(&mut self, of: &Of) -> Option<&mut DiffTab> {
        match of {
            Of::Tab => Some(&mut self.diffs),
            Of::Feature(key) => self.combined.features.iter_mut().find(|f| f.key == *key).map(|f| &mut f.list),
        }
    }

    /// Something may have changed the files of a project.
    pub(crate) fn diff_stale(&mut self, project_id: &str) {
        self.combined.stale(project_id);
        let shown = self.diffs.shown.as_ref().map(|s| s.want.thread.as_str());
        if shown.and_then(|id| self.thread(id)).is_some_and(|t| t.project_id == project_id) {
            self.diffs.stale = true;
        }
    }

    pub(crate) fn diff_update(&mut self, msg: DiffMsg) -> Task<Msg> {
        match msg {
            DiffMsg::Show(scope, file) => return self.show_diff(scope, file.map(|path| (path, None))),
            DiffMsg::Flip => {
                if self.page != Page::Chat || !self.settings().show_right_panel || !self.panel.shown().contains(&Surface::Diff) {
                    return self.show_diff(Scope::Changes, None);
                }
                // Beside others in sight only the tab goes, else the panel with it.
                let stacked = self.panel.stacked();
                return self.update_inner(if stacked { Msg::Panel(PanelMsg::Hide(Surface::Diff)) } else { Msg::Toggle(Flag::RightPanel) });
            }
            DiffMsg::Pick(scope) => {
                self.popup = None;
                if let Some(id) = self.active_thread.clone() {
                    self.pick_diff(&id, scope);
                }
            }
            DiffMsg::Base(base) => {
                self.popup = None;
                if let Some(id) = self.active_thread.clone() {
                    self.diffs.view(&id).base = base;
                }
            }
            DiffMsg::Query(q) => self.diffs.query = q,
            DiffMsg::Read(n, answer) => {
                let (start_open, tab) = (self.settings().diff.open, &mut self.diffs);
                let Some(reading) = tab.reading.take_if(|r| r.n == n) else { return Task::none() };
                tab.rest = Some(Instant::now() + REST.max(reading.began.elapsed() * 3));
                tab.asked = false;
                tab.hold(reading.want, Arc::unwrap_or_clone(answer), start_open);
            }
            DiffMsg::Split(split) => self.diff_look(|look| look.split = split),
            DiffMsg::StartOpen(open) => self.diff_look(|look| look.open = open),
            DiffMsg::Wrap => self.diff_look(|look| look.straight = !look.straight),
            DiffMsg::Space => self.diff_look(|look| look.blanks = !look.blanks),
            DiffMsg::Tree => self.diff_look(|look| look.tree = !look.tree),
            DiffMsg::Refresh => (self.diffs.stale, self.diffs.asked, self.diffs.rest) = (true, true, None),
            DiffMsg::Look => self.diffs.waiting = false,
            // What goes on in the list itself.
            msg => return self.list_update(&Of::Tab, msg),
        }
        Task::none()
    }

    /// Something goes on in one of the lists.
    fn list_update(&mut self, of: &Of, msg: DiffMsg) -> Task<Msg> {
        let start_open = self.settings().diff.open;
        if let DiffMsg::Act(act) = msg {
            return self.list_act(of, act);
        }
        let Some(tab) = self.changes_mut(of) else { return Task::none() };
        match msg {
            DiffMsg::One(n, file) => {
                let Some((_, path)) = tab.one.take_if(|(one, _)| *one == n) else { return Task::none() };
                if tab.shown.as_mut().is_some_and(|s| s.found(&path, file.map(Arc::unwrap_or_clone))) {
                    tab.version += 1;
                }
            }
            DiffMsg::Text(version, file, hunk, text) => {
                if version != tab.version {
                    return Task::none();
                }
                let done = text.as_ref().is_some_and(|text| tab.shown.as_mut().is_some_and(|s| s.reveal(file, hunk, text)));
                if done {
                    tab.version += 1;
                } else if tab.shown.as_ref().is_some_and(|s| s.answer.fixed) {
                    self.say(Tone::Info, "The lines in between could not be read", "");
                } else {
                    // Somebody has changed the file meanwhile.
                    (tab.stale, tab.rest) = (true, None);
                    self.combined.again(of);
                }
            }
            DiffMsg::All => {
                let open = !tab.open.contains(&true);
                tab.open_all(open, start_open);
            }
            DiffMsg::Folder(path) => {
                if !tab.closed.remove(&path) {
                    tab.closed.insert(path);
                }
            }
            DiffMsg::Folders => {
                let all = tab.shown.as_ref().map(|s| folders(&s.tree)).unwrap_or_default();
                tab.closed = if tab.closed.is_empty() { all } else { HashSet::new() };
            }
            DiffMsg::File(path) => {
                tab.picked = Some(path.clone());
                tab.seek = Some((path.clone(), None));
                tab.set_open(&path, true, start_open);
            }
            _ => {}
        }
        Task::none()
    }

    /// Brings a comment into sight that stands under a line of a file, in the changes of a section.
    pub(crate) fn diff_note(&mut self, section: &str, path: &str, at: Spot, to: To) -> Task<Msg> {
        let Some(thread) = self.active_thread.as_deref().and_then(|id| self.thread(id)) else { return Task::none() };
        // Those on show are known by more than the section says.
        let now = Some(self.diff_scope(thread)).filter(|now| section_of(now, &thread.messages).0 == section);
        match now.or_else(|| scope_of(section, &thread.messages)) {
            Some(scope) => self.show_diff(scope, Some((path.to_owned(), Some((at, to))))),
            None => {
                self.say(Tone::Info, "These changes are not there any more", "The turn they were made in was taken back.");
                Task::none()
            }
        }
    }

    /// Opens the tab with these changes, at this file, or at a comment in it.
    fn show_diff(&mut self, scope: Scope, file: Option<(String, Option<(Spot, To)>)>) -> Task<Msg> {
        let Some(id) = self.active_thread.clone() else { return Task::none() };
        self.pick_diff(&id, scope.clone());
        self.show_surface(Surface::Diff);
        if let Some((path, note)) = file {
            let all = self.settings().diff.open;
            self.diffs.view(&id).open.entry(scope).or_insert_with(|| Open { all, ..Open::default() }).set(&path, true);
            self.diffs.picked = Some(path.clone());
            self.diffs.seek = Some((path, note));
            // It may be on show already.
            if self.diff_want().is_some_and(|want| self.diffs.shown.as_ref().is_some_and(|s| s.want == want)) {
                self.diffs.arrange(all);
            }
        }
        Task::none()
    }

    /// The tab was opened with nothing said about what to show in it.
    pub(crate) fn diff_opened(&mut self) {
        if let Some(id) = self.active_thread.clone() {
            self.pick_diff(&id, Scope::Changes);
        }
    }

    /// What the user has chosen to compare the branch on screen with.
    pub fn diff_base(&self) -> Option<&String> {
        self.diffs.views.get(self.active_thread.as_deref()?)?.base.as_ref()
    }

    fn pick_diff(&mut self, thread: &str, scope: Scope) {
        self.diffs.view(thread).scope = scope;
        (self.diffs.seek, self.diffs.picked) = (None, None);
    }

    fn diff_look(&mut self, change: impl FnOnce(&mut DiffLook)) {
        change(&mut self.store.state.settings.diff);
        self.save_soon = true;
    }

    fn list_act(&mut self, of: &Of, act: Act) -> Task<Msg> {
        let start_open = self.settings().diff.open;
        let Some((tab, shown)) = self.changes(of).and_then(|tab| Some((tab, tab.shown.as_ref()?))) else { return Task::none() };
        let path = |file: usize| shown.files().get(file).map(|f| f.path.clone());
        // A file by its name, unless it is gone.
        if let Act::Name(file) = act
            && let Some(path) = path(file).map(|path| shown.want.dir.join(path)).filter(|path| path.is_file())
        {
            return match of {
                Of::Tab => self.open_file(path, None, true),
                Of::Feature(key) => self.feature_file(&key.clone(), path),
            };
        }
        match act {
            Act::Toggle { file, .. } | Act::Name(file) => {
                let (Some(path), open) = (path(file), tab.open.get(file) == Some(&true)) else { return Task::none() };
                let Some(tab) = self.changes_mut(of) else { return Task::none() };
                tab.set_open(&path, !open, start_open);
                // Its lines were under its head at the top of the list: the head stays there.
                if matches!(act, Act::Toggle { stuck: true, .. }) {
                    tab.show(path, None, true);
                }
            }
            Act::Menu(file) => {
                let Some(path) = path(file) else { return Task::none() };
                let file = shown.want.dir.join(path);
                return self.update_inner(Msg::File(crate::file_menu::FileMsg::Menu(file, crate::file_menu::Origin::Changed)));
            }
            Act::Reveal { file, hunk } => {
                let Some(path) = path(file) else { return Task::none() };
                let (dir, since, version) = (shown.want.dir.clone(), shown.answer.since.clone(), tab.version);
                let text = async move { tokio::task::spawn_blocking(move || review::text(&dir, &since, &path)).await.ok().flatten().map(Arc::from) };
                let of = of.clone();
                return Task::perform(text, move |text| of.msg(DiffMsg::Text(version, file, hunk, text)));
            }
            Act::Remark((file, first, last)) => {
                // Whom it is for: the thread on screen, or the one at work on the feature.
                let agent = match of {
                    Of::Tab => Some(shown.want.thread.clone()),
                    Of::Feature(key) => self.combined.agent(key),
                };
                let Some(thread) = agent.and_then(|id| self.thread(&id)) else { return Task::none() };
                let (section, title) = section_of(&shown.want.scope, &thread.messages);
                let (thread, about) = (thread.id.clone(), shown.files().get(file).and_then(|f| remark::on_diff(&section, &title, f, first, last, "")));
                return about.map_or_else(Task::none, |about| self.remark_begin(&thread, about, (first, last)));
            }
        }
        Task::none()
    }
}

/// The paths of all folders.
fn folders(tree: &[Node]) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut left: Vec<&Node> = tree.iter().collect();
    while let Some(node) = left.pop() {
        if let Some(inside) = &node.inside {
            out.insert(node.path.clone());
            left.extend(inside);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use polaris_core::diff::{Kind, Line, Side};

    fn hunk(at: usize, text: &str) -> Hunk {
        Hunk { old: at, new: at, place: String::new(), lines: vec![Line { side: Side::New, old: 0, new: at, text: text.into(), last: false }] }
    }

    fn file(path: &str, hunks: Vec<Hunk>) -> FileDiff {
        FileDiff { added: hunks.len(), hunks, ..FileDiff::new(path.into()) }
    }

    fn answer(files: Vec<FileDiff>) -> Answer {
        Answer::new(Ok(files))
    }

    fn want() -> Want {
        Want { thread: "t".into(), dir: ".".into(), scope: Scope::Uncommitted, base: None, hide_space: true, turn: None }
    }

    fn paths(files: &[FileDiff]) -> Vec<&str> {
        files.iter().map(|f| f.path.as_str()).collect()
    }

    #[test]
    fn a_turn_shows_only_its_own_files_where_agents_share_a_folder() {
        let renamed = FileDiff { before: Some("old.rs".into()), kind: Kind::Renamed, ..FileDiff::new("new.rs".into()) };
        let all = || vec![file("a.rs", vec![]), file("theirs.rs", vec![]), renamed.clone()];
        assert_eq!(paths(&own(all(), &["a.rs".into(), "old.rs".into()], true)), ["a.rs", "new.rs"]);
        // It ended with nothing on a card: it changed nothing.
        assert!(own(all(), &[], true).is_empty());
        // Its end is not on record, or the card is of files that changed back since: all there is.
        assert_eq!(own(all(), &[], false).len(), 3);
        assert_eq!(own(all(), &["gone.rs".into()], true).len(), 3);
    }

    #[test]
    fn what_is_on_show_stays_while_nothing_is_different() {
        let list = || vec![file("a.rs", vec![hunk(3, "x")]), file("b.rs", vec![hunk(1, "y")])];
        let mut shown = Shown::new(want(), answer(list()));
        assert_eq!((shown.added, shown.removed, shown.tree.len()), (2, 0, 2));
        assert!(!shown.renew(answer(list())));
        // Lines that were asked for stay with it.
        assert!(shown.reveal(0, 0, "one\ntwo\nx\nfour\n"));
        assert_eq!(shown.files()[0].hunks[0].lines.len(), 3);
        assert!(!shown.renew(answer(list())));
        assert_eq!(shown.files()[0].hunks[0].lines.len(), 3);
        // Another file is news, and so is another line. That file starts over.
        let mut more = list();
        more.push(file("c.rs", vec![]));
        assert!(shown.renew(answer(more.clone())));
        assert_eq!((shown.files().len(), shown.files()[0].hunks[0].lines.len()), (3, 3));
        more[0].hunks[0].lines[0].text = "z".into();
        assert!(shown.renew(answer(more)));
        assert_eq!(shown.files()[0].hunks[0].lines.len(), 1);
        // A text that is too short for the hunks is not the one that was compared.
        assert!(!shown.reveal(0, 0, "one\n"));
    }

    #[test]
    fn a_file_that_was_read_alone_stays_and_is_looked_at_again() {
        let bare = |added: usize| vec![FileDiff { added, part: Part::None, ..FileDiff::new("big.rs".into()) }];
        let whole = |text: &str| FileDiff { added: 9, ..file("big.rs", vec![hunk(1, text)]) };
        let mut shown = Shown::new(want(), answer(bare(9)));
        assert!(shown.found("big.rs", Some(whole("x"))));
        // The next look at the folder lists it without its lines again.
        assert!(!shown.renew(answer(bare(9))));
        assert_eq!((shown.files()[0].hunks.len(), shown.again.contains("big.rs")), (1, true));
        assert!(!shown.found("big.rs", Some(whole("x"))));
        assert!(shown.again.is_empty());
        assert!(shown.found("big.rs", Some(whole("y"))));
        // One that cannot be read says so, once.
        let mut shown = Shown::new(want(), answer(bare(9)));
        assert!(shown.found("big.rs", None));
        assert_eq!(shown.files()[0].part, Part::Lost);
        assert!(!shown.found("gone.rs", None));
    }

    #[test]
    fn a_comment_leads_back_to_the_changes_it_was_made_in() {
        let prompt = |at: u64| Message::User { text: "go".into(), attachments: vec![], at: Some(at), steer: false };
        let talk = [prompt(20), prompt(30)];
        let there = |scope: Scope| section_of(&scope, &talk);
        assert_eq!(there(Scope::Turn(30)), ("turn:2".into(), "Turn 2".into()));
        for scope in [Scope::Changes, Scope::Uncommitted, Scope::Turn(20), Scope::Turn(30), Scope::Commit { hash: "0123456789".into(), subject: String::new() }] {
            assert_eq!(scope_of(&there(scope.clone()).0, &talk), Some(scope));
        }
        assert_eq!(there(Scope::Commit { hash: "0123456789".into(), subject: "Fix it".into() }).1, "Commit 0123456");
        assert_eq!((scope_of("turn:2", &talk[..1]), scope_of("file:a.rs", &talk)), (None, None));
    }

    #[test]
    fn files_are_open_all_or_none_but_for_some() {
        let mut open = Open::default();
        open.set("a", true);
        assert_eq!((open.has("a"), open.has("b")), (true, false));
        open.set("a", false);
        assert!(!open.has("a") && open.but.is_empty());
        let mut open = Open { all: true, ..Open::default() };
        open.set("a", false);
        assert_eq!((open.has("a"), open.has("b")), (false, true));
    }

    #[test]
    fn the_tab_brings_the_file_that_was_asked_for() {
        let mut tab = DiffTab { shown: Some(Shown::new(want(), answer(vec![file("src/a.rs", vec![]), file("src/b.rs", vec![])]))), ..DiffTab::default() };
        tab.arrange(false);
        assert_eq!((tab.open.as_slice(), tab.version, &tab.seen), (&[false, false][..], 1, &None));
        let seen = |n: u64, note: Option<(Spot, To)>| Some(Seen { n, path: "src/b.rs".into(), note, at_once: false });
        tab.seek = Some(("src/b.rs".into(), None));
        tab.set_open("src/b.rs", true, false);
        assert_eq!((tab.open.as_slice(), tab.version, &tab.seen), (&[false, true][..], 2, &seen(1, None)));
        // Asked for once more, it comes once more, or a comment in it.
        let note = Some(((Side::New, 4), To::Middle));
        tab.seek = Some(("src/b.rs".into(), note));
        tab.arrange(false);
        assert_eq!((tab.version, &tab.seen), (2, &seen(2, note)));
        assert_eq!(folders(&tab.shown.as_ref().unwrap().tree), HashSet::from(["src".to_owned()]));
    }
}
