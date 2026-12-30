//! The combined review: what changed in several threads, in one list, by feature. A feature is a
//! thread, with its title over its files. (This app's own; the Electron app has no such page.)
//!
//! A thread with a worktree has all that changed there. Those that work in the project's folder
//! share its changes: `polaris_core::combined` tells whose a file is, and what none of them changed
//! is listed on its own. Here: which there are, and when their folders are read. Each has a list as
//! the Diff tab has one; `diff_page/combined.rs` draws the page.

use super::*;
use polaris_core::combined::{self, Changed, Touched};
use polaris_core::settle::Place;
use std::collections::VecDeque;

/// So many folders are read at a time. Each takes several runs of git.
const AT_A_TIME: usize = 4;
/// What is before a folder in the key of the changes that no thread made in it.
const NOBODY: &str = "folder:";

#[derive(Clone, Debug)]
pub enum CombinedMsg {
    /// Open the page, for this project or for all of them.
    Open(Option<String>),
    /// A folder was read.
    Read(u64, Arc<Answer>),
    /// Something goes on in the list of a feature.
    In(String, DiffMsg),
    /// Put a feature into the review, or leave it out.
    Tick(String),
    /// Bring a feature into sight.
    Go(String),
    /// Settled threads too, or none.
    Settled,
    /// Open every file, or close them all.
    All,
    /// Send what was said about a feature's lines to its agent.
    Send(String),
    /// Open the feature's thread.
    Thread(String),
    Refresh,
    /// Time has passed: look whether there is something to do.
    Look,
}

/// A thread with what changed in it, or the changes that nobody here made in a folder.
pub struct Feature {
    /// Tells it from the others.
    pub key: String,
    /// The thread, by the agent it began with.
    pub thread: Option<String>,
    /// The agent of it that was at work last: what is said about its lines goes there.
    pub agent: Option<String>,
    pub project: String,
    pub list: DiffTab,
    /// What it changed as well, but another feature after it.
    before: HashSet<String>,
    pub also: Vec<Also>,
}

/// Files that another feature changed, too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Also {
    /// The key of the other one.
    pub with: String,
    pub both: Vec<String>,
    /// These are listed there.
    pub later: Vec<String>,
}

/// A folder with changes of threads.
#[derive(Clone, Debug)]
struct Folder {
    want: Want,
    project: String,
    /// It was made for its thread.
    own: bool,
    workers: Vec<Worker>,
}

/// A thread that works in a folder.
#[derive(Clone, Debug)]
struct Worker {
    thread: String,
    agent: String,
    touched: Touched,
}

#[derive(Default)]
pub struct Combined {
    /// Only what is in this project.
    pub project: Option<String>,
    /// Settled threads are in it, too.
    pub settled: bool,
    /// The projects with threads that changed something.
    pub projects: Vec<String>,
    pub features: Vec<Feature>,
    /// The place of each feature among the others, with its project. The latest first, as they were
    /// when the page opened: they do not change places while they are read.
    order: Vec<(String, String)>,
    /// Those that are in the review though they were not at first, or the other way round.
    flipped: HashSet<String>,
    /// The folders that are to be read, and those that are being read.
    due: VecDeque<Folder>,
    reading: Vec<(u64, Folder)>,
    began: Option<Instant>,
    /// All of them were read once.
    pub read: bool,
    /// Something may have changed since.
    stale: bool,
    /// The user asked for the read under way.
    pub asked: bool,
    /// Nobody asked for another read before then, so there is none.
    rest: Option<Instant>,
    /// There is a [`CombinedMsg::Look`] on its way for that.
    waiting: bool,
    hide_space: bool,
    count: u64,
    /// What was brought into sight last: another number for each time, the feature, and whether it
    /// is its heading. Else its list knows what.
    pub sight: Option<(u64, String, bool)>,
}

impl Feature {
    fn dir(&self) -> Option<&PathBuf> {
        self.list.shown.as_ref().map(|shown| &shown.want.dir)
    }
}

impl Combined {
    /// Whether a feature is in the review. What nobody here changed is not, at first.
    pub fn has(&self, feature: &Feature) -> bool {
        feature.thread.is_some() != self.flipped.contains(&feature.key)
    }

    fn get(&self, key: &str) -> Option<&Feature> {
        self.features.iter().find(|f| f.key == key)
    }

    /// Whom to tell what is said about a feature.
    pub(super) fn agent(&self, key: &str) -> Option<String> {
        self.get(key)?.agent.clone()
    }

    /// Something may have changed the files of a project.
    pub fn stale(&mut self, project: &str) {
        self.stale |= self.project.as_deref().is_none_or(|p| p == project);
    }

    /// So it may have anywhere.
    pub fn stale_all(&mut self) {
        self.stale = true;
    }

    /// A list of its own is not what is in the folder any more.
    pub(super) fn again(&mut self, of: &Of) {
        if matches!(of, Of::Feature(_)) {
            (self.stale, self.rest) = (true, None);
        }
    }

    /// Reading takes long enough to say so.
    pub fn slow(&self) -> bool {
        self.began.is_some_and(|began| began.elapsed() >= SOON)
    }

    fn idle(&self) -> bool {
        self.due.is_empty() && self.reading.is_empty()
    }

    /// Other folders are to be read than those under way.
    fn restart(&mut self) {
        self.due.clear();
        self.reading.clear();
        (self.stale, self.rest, self.began) = (true, None, None);
    }

    fn open(&mut self, project: Option<String>) {
        if self.project != project {
            self.project = project;
            self.features.clear();
            (self.read, self.sight) = (false, None);
        }
        self.order.clear();
        self.restart();
    }

    /// These are to be read now.
    fn begin(&mut self, mut folders: Vec<Folder>) {
        self.projects.clear();
        for folder in &folders {
            if !self.projects.contains(&folder.project) {
                self.projects.push(folder.project.clone());
            }
        }
        folders.retain(|f| self.project.as_ref().is_none_or(|p| *p == f.project));
        for folder in &folders {
            for key in folder.workers.iter().map(|w| w.thread.clone()).chain([nobody(folder)]) {
                if !self.order.iter().any(|(_, known)| *known == key) {
                    self.order.push((folder.project.clone(), key));
                }
            }
        }
        self.features.retain(|f| folders.iter().any(|folder| f.dir() == Some(&folder.want.dir)));
        (self.stale, self.began, self.due) = (false, Some(Instant::now()), folders.into());
        self.ended();
    }

    fn ended(&mut self) {
        if self.idle() {
            let took = self.began.take().map_or(Duration::ZERO, |began| began.elapsed());
            (self.read, self.asked, self.rest) = (true, false, Some(Instant::now() + REST.max(took * 3)));
        }
    }

    /// The next folders, as many as can go on at a time.
    fn next(&mut self) -> Vec<Task<Msg>> {
        let mut out = vec![];
        while self.reading.len() < AT_A_TIME
            && let Some(folder) = self.due.pop_front()
        {
            self.count += 1;
            let (n, want) = (self.count, folder.want.clone());
            self.reading.push((n, folder));
            out.push(Task::perform(answer(want), move |answer| Msg::Combined(CombinedMsg::Read(n, answer))));
        }
        out
    }

    /// A folder was read: its files go to the features they are of.
    fn take(&mut self, folder: Folder, answer: Answer, start_open: bool) {
        let Answer { files, since, branches, base, .. } = answer;
        let branches = Branches { all: vec![], ..branches };
        /// What one feature has of the folder.
        struct Part {
            key: String,
            worker: Option<Worker>,
            files: Result<Vec<FileDiff>, Why>,
            before: HashSet<String>,
        }
        let mut parts = vec![];
        match files {
            // Why there are none is said at the first of the threads.
            Err(why) => parts.extend(folder.workers.first().map(|w| Part { key: w.thread.clone(), worker: Some(w.clone()), files: Err(why), before: HashSet::new() })),
            Ok(files) => {
                let paths = |files: &[FileDiff]| -> HashSet<String> { files.iter().map(|f| f.path.clone()).collect() };
                let all = paths(&files);
                let alone = folder.own && folder.workers.len() == 1;
                let (theirs, others) = if alone { (vec![files], vec![]) } else { combined::share(files, &folder.workers.iter().map(|w| &w.touched).collect::<Vec<_>>()) };
                for (worker, files) in folder.workers.iter().zip(theirs) {
                    let mine = paths(&files);
                    let before: HashSet<String> = worker.touched.keys().filter(|path| all.contains(*path) && !mine.contains(*path)).cloned().collect();
                    if !files.is_empty() || !before.is_empty() {
                        parts.push(Part { key: worker.thread.clone(), worker: Some(worker.clone()), files: Ok(files), before });
                    }
                }
                if !others.is_empty() {
                    parts.push(Part { key: nobody(&folder), worker: None, files: Ok(others), before: HashSet::new() });
                }
            }
        }
        self.features.retain(|f| f.dir() != Some(&folder.want.dir) || parts.iter().any(|part| part.key == f.key));
        for Part { key, worker, files, before } in parts {
            let answer = Answer { files, since: since.clone(), branches: branches.clone(), base: base.clone(), fixed: false };
            let want = Want { thread: key.clone(), ..folder.want.clone() };
            let at = self.features.iter().position(|f| f.key == key).unwrap_or(self.features.len());
            if at == self.features.len() {
                self.features.push(Feature { key, thread: None, agent: None, project: folder.project.clone(), list: DiffTab::default(), before: HashSet::new(), also: vec![] });
            }
            let feature = &mut self.features[at];
            (feature.thread, feature.agent) = worker.map(|w| (w.thread, w.agent)).unzip();
            feature.before = before;
            self.watch(at, |list| list.hold(want, answer, start_open));
        }
        self.sort();
        self.compare();
    }

    /// Does something in the list of a feature. A file that it brings into sight is looked for in
    /// the whole review.
    fn watch<R>(&mut self, at: usize, does: impl FnOnce(&mut DiffTab) -> R) -> R {
        let feature = &mut self.features[at];
        let seen = |list: &DiffTab| list.seen.as_ref().map(|seen| seen.n);
        let before = seen(&feature.list);
        let done = does(&mut feature.list);
        if seen(&feature.list) != before && feature.list.seen.is_some() {
            self.count += 1;
            self.sight = Some((self.count, feature.key.clone(), false));
        }
        done
    }

    /// By project, as the first of its threads stands among all, and what nobody changed last.
    fn sort(&mut self) {
        let order = &self.order;
        let place = |f: &Feature| (order.iter().position(|(project, _)| *project == f.project), f.thread.is_none(), order.iter().position(|(_, key)| *key == f.key));
        self.features.sort_by_key(place);
    }

    /// Finds the files that several features changed.
    fn compare(&mut self) {
        let mut dirs: Vec<Option<&PathBuf>> = vec![];
        let mut changed = vec![];
        for feature in &self.features {
            let folder = dirs.iter().position(|dir| *dir == feature.dir()).unwrap_or(dirs.len());
            if folder == dirs.len() {
                dirs.push(feature.dir());
            }
            let files = feature.list.shown.iter().flat_map(|shown| shown.files()).map(|f| f.path.as_str()).collect();
            changed.push(Changed { project: &feature.project, folder, files, before: feature.before.iter().map(String::as_str).collect() });
        }
        let owned = |paths: Vec<&str>| paths.into_iter().map(str::to_owned).collect();
        let also: Vec<Vec<Also>> = combined::overlaps(&changed).into_iter().map(|all| all.into_iter().map(|o| Also { with: self.features[o.with].key.clone(), both: owned(o.both), later: owned(o.later) }).collect()).collect();
        self.features.iter_mut().zip(also).for_each(|(feature, also)| feature.also = also);
    }
}

fn nobody(folder: &Folder) -> String {
    format!("{NOBODY}{}", folder.want.dir.display())
}

/// Comments on the lines of a feature are kept with those on the same lines in its thread's Diff tab.
pub fn section() -> (String, String) {
    section_of(&Scope::Changes, &[])
}

impl App {
    /// The folders in which threads changed something, the latest thread's first.
    fn folders_of_threads(&self) -> Vec<Folder> {
        let (now, hide_space) = (now_secs(), !self.settings().diff.blanks);
        let mut all: Vec<Folder> = vec![];
        for lead in self.threads_in_sight() {
            if !self.combined.settled && self.place(lead, now) != Place::Active {
                continue;
            }
            let crew = self.store.state.crew(&lead.id);
            let mut touched = Touched::new();
            crew.iter().for_each(|agent| combined::touch(&mut touched, &agent.messages));
            // Nothing is on the cards of one that committed by itself. It has a branch of its own.
            let Some(dir) = self.thread_dir(&lead.id).filter(|_| !touched.is_empty() || lead.worktree.is_some()) else { continue };
            let agent = crew.iter().max_by_key(|agent| agent.updated_at).map_or(&lead.id, |agent| &agent.id).clone();
            let worker = Worker { thread: lead.id.clone(), agent, touched };
            match all.iter_mut().find(|folder| folder.want.dir == dir) {
                Some(folder) => folder.workers.push(worker),
                None => {
                    // What its Diff tab compares its branch with.
                    let base = self.diffs.views.get(&worker.agent).and_then(|view| view.base.clone()).filter(|_| lead.worktree.is_some());
                    let want = Want { thread: String::new(), dir, scope: Scope::Changes, base, hide_space, turn: None };
                    all.push(Folder { want, project: lead.project_id.clone(), own: lead.worktree.is_some(), workers: vec![worker] });
                }
            }
        }
        // A worktree that was removed by hand has nothing to show.
        all.retain(|folder| folder.want.dir.is_dir());
        all
    }

    /// Runs after every message: reads what the page is to show and does not, or shows but may have
    /// changed.
    pub(crate) fn combined_sync(&mut self) -> Task<Msg> {
        if self.page != Page::Combined {
            return Task::none();
        }
        let hide_space = !self.settings().diff.blanks;
        if self.combined.hide_space != hide_space {
            self.combined.hide_space = hide_space;
            self.combined.restart();
        }
        let look = |wait: Duration| Task::perform(tokio::time::sleep(wait), |()| Msg::Combined(CombinedMsg::Look));
        let mut tasks = vec![];
        if self.combined.stale && self.combined.idle() {
            match self.combined.rest.and_then(|rest| rest.checked_duration_since(Instant::now())).filter(|left| !left.is_zero()) {
                None => {
                    let folders = self.folders_of_threads();
                    self.combined.begin(folders);
                    // Nothing is there yet: it is said that it loads if that takes a while.
                    if self.combined.features.is_empty() {
                        tasks.push(look(SOON));
                    }
                }
                Some(left) if !self.combined.waiting => {
                    self.combined.waiting = true;
                    tasks.push(look(left));
                }
                Some(_) => {}
            }
        }
        tasks.extend(self.combined.next());
        for feature in &mut self.combined.features {
            if let Some(one) = feature.list.start_one() {
                let of = Of::Feature(feature.key.clone());
                tasks.push(one.map(move |msg| of.msg(msg)));
            }
        }
        Task::batch(tasks)
    }

    pub(crate) fn combined_update(&mut self, msg: CombinedMsg) -> Task<Msg> {
        let start_open = self.settings().diff.open;
        match msg {
            CombinedMsg::Open(project) => {
                (self.popup, self.page) = (None, Page::Combined);
                let project = project.filter(|id| self.project(id).is_some());
                self.combined.open(project);
            }
            CombinedMsg::Read(n, answer) => {
                // Else other folders are to be read by now.
                if let Some(at) = self.combined.reading.iter().position(|(reading, _)| *reading == n) {
                    let (_, folder) = self.combined.reading.remove(at);
                    self.combined.take(folder, Arc::unwrap_or_clone(answer), start_open);
                    self.combined.ended();
                }
            }
            CombinedMsg::In(key, msg) => {
                let seen = |app: &App| app.combined.get(&key).and_then(|f| f.list.seen.as_ref()).map(|seen| seen.n);
                let before = seen(self);
                let task = self.list_update(&Of::Feature(key.clone()), msg);
                if seen(self) != before {
                    self.combined.count += 1;
                    self.combined.sight = Some((self.combined.count, key, false));
                }
                return task;
            }
            CombinedMsg::Tick(key) => {
                if !self.combined.flipped.remove(&key) {
                    self.combined.flipped.insert(key);
                }
            }
            CombinedMsg::Go(key) => {
                if self.combined.get(&key).is_some_and(|f| !self.combined.has(f)) {
                    return self.combined_update(CombinedMsg::Tick(key.clone())).chain(Task::done(Msg::Combined(CombinedMsg::Go(key))));
                }
                self.combined.count += 1;
                self.combined.sight = Some((self.combined.count, key, true));
            }
            CombinedMsg::Settled => {
                self.combined.settled = !self.combined.settled;
                self.combined.restart();
            }
            CombinedMsg::All => {
                let there: Vec<usize> = (0..self.combined.features.len()).filter(|i| self.combined.has(&self.combined.features[*i])).collect();
                let open = !there.iter().any(|i| self.combined.features[*i].list.open.contains(&true));
                there.into_iter().for_each(|i| self.combined.features[i].list.open_all(open, start_open));
            }
            CombinedMsg::Send(key) => return self.send_remarks(&key),
            CombinedMsg::Thread(key) => return self.feature_thread(&key),
            CombinedMsg::Refresh => {
                self.combined.restart();
                self.combined.asked = true;
            }
            CombinedMsg::Look => self.combined.waiting = false,
        }
        Task::none()
    }

    /// The comments on lines of a feature that wait to be sent.
    pub(crate) fn feature_remarks(&self, feature: &Feature) -> usize {
        let section = section().0;
        feature.agent.as_deref().map_or(0, |agent| self.quotes_in(agent).iter().filter(|quote| quote.lines.as_ref().is_some_and(|lines| lines.section == section)).count())
    }

    /// Sends them to its agent, in one message. What else is in the thread's composer stays there.
    fn send_remarks(&mut self, key: &str) -> Task<Msg> {
        let Some(agent) = self.combined.agent(key) else { return Task::none() };
        let section = section().0;
        let quotes: Vec<_> = self.quotes_in(&agent).iter().filter(|quote| quote.lines.as_ref().is_some_and(|lines| lines.section == section)).cloned().collect();
        if quotes.is_empty() {
            return Task::none();
        }
        let n = quotes.len();
        let message = Queued { quotes: quotes.clone(), ..Queued::default() };
        let (task, sent) = self.send_in(&agent, &message, polaris_core::queue::mode(self.settings().follow_up, false));
        if sent != Sent::Not {
            self.quotes_in_mut(&agent).retain(|quote| !quotes.contains(quote));
            let title = self.thread(self.store.state.lead_of(&agent)).map(|th| th.title.clone()).unwrap_or_default();
            let what = if n == 1 { "Comment".to_owned() } else { format!("{n} comments") };
            let went = if sent == Sent::Waits { "queued" } else { "sent" };
            self.say(Tone::Good, format!("{what} {went}"), title);
        }
        task
    }

    /// Opens the thread of a feature, on the agent that was at work last.
    fn feature_thread(&mut self, key: &str) -> Task<Msg> {
        let Some(agent) = self.combined.agent(key) else { return Task::none() };
        let lead = self.store.state.lead_of(&agent).to_owned();
        self.crew_tab.insert(lead.clone(), agent);
        self.update_inner(Msg::SelectThread(lead))
    }

    /// Opens a file of a feature, beside its thread.
    pub(super) fn feature_file(&mut self, key: &str, path: PathBuf) -> Task<Msg> {
        let open = self.feature_thread(key);
        Task::batch([open, self.open_file(path, None, true)])
    }

    /// Brings what stands under a line into sight, of the feature that this agent works on.
    pub(crate) fn combined_note(&mut self, agent: &str, path: &str, at: Spot, to: To) {
        let start_open = self.settings().diff.open;
        if let Some(i) = self.combined.features.iter().position(|f| f.agent.as_deref() == Some(agent)) {
            self.combined.watch(i, |list| {
                list.seek = Some((path.to_owned(), Some((at, to))));
                list.set_open(path, true, start_open);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::text_editor::{Action, Edit};
    use polaris_core::diff::{Hunk, Line, Side};
    use polaris_core::model::{FileChange, ProviderKind, WorktreeRef};

    /// A file with one new line.
    fn file(path: &str) -> FileDiff {
        let line = Line { side: Side::New, old: 0, new: 1, text: format!("this is {path}").into(), last: false };
        let hunk = Hunk { old: 0, new: 1, place: String::new(), lines: vec![line] };
        FileDiff { added: 1, hunks: vec![hunk], ..FileDiff::new(path.into()) }
    }

    /// The folders that are being read have these files, or none.
    fn read(app: &mut App, there: &[(&PathBuf, &[&str])]) {
        let asked: Vec<(u64, PathBuf)> = app.combined.reading.iter().map(|(n, folder)| (*n, folder.want.dir.clone())).collect();
        for (n, dir) in asked {
            let files = there.iter().find(|(d, _)| **d == dir).map_or(&[][..], |(_, files)| files);
            let answer = Answer::new(Ok(files.iter().map(|path| file(path)).collect()));
            drop(app.update(Msg::Combined(CombinedMsg::Read(n, Arc::new(answer)))));
        }
    }

    /// The features with their files, those that are left out in brackets.
    fn told(app: &App) -> Vec<String> {
        let title = |f: &Feature| f.thread.as_deref().and_then(|id| app.thread(id)).map_or("others".to_owned(), |th| th.title.clone());
        let files = |f: &Feature| f.list.shown.iter().flat_map(|shown| shown.files()).map(|f| f.path.clone()).collect::<Vec<_>>().join(" ");
        let all = app.combined.features.iter().map(|f| (app.combined.has(f), format!("{}: {}", title(f), files(f))));
        all.map(|(there, words)| if there { words } else { format!("({words})") }).collect()
    }

    #[test]
    fn several_threads_are_reviewed_in_one_list() {
        crate::alone::run("diff_tab::combined::tests::of_four_threads");
    }

    #[ignore = "several_threads_are_reviewed_in_one_list runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn of_four_threads() {
        let Some(dir) = crate::alone::folder() else { return };
        let (work, tree) = (dir.join("work"), dir.join("tree"));
        [&work, &tree].into_iter().for_each(|dir| std::fs::create_dir_all(dir).unwrap());
        let (mut app, _) = App::new();
        let project = app.store.add_project(&work).unwrap();
        // Each had one turn that changed these files and ended so long ago.
        let mut thread = |title: &str, ago: u64, files: &[&str], settled: Option<bool>| {
            let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
            let at = now_secs() - ago;
            let th = app.store.state.threads.iter_mut().find(|th| th.id == id).unwrap();
            (th.title, th.updated_at, th.settled) = (title.into(), at, settled);
            *th.messages = vec![
                Message::User { text: "go".into(), attachments: vec![], at: Some(at), steer: false },
                Message::Changes { files: files.iter().map(|path| FileChange { path: (*path).into(), added: 1, removed: 0 }).collect() },
            ];
            id
        };
        let tides = thread("Tides", 300, &["tide.rs", "both.rs"], None);
        let boats = thread("Boats", 200, &["boat.rs", "both.rs"], None);
        let pier = thread("Pier", 100, &[], None);
        thread("Old", 50, &["old.rs"], Some(true));
        thread("Talk", 10, &[], None);
        let work = app.thread_dir(&tides).unwrap();
        // This one works in a folder of its own, where it committed by itself.
        app.store.state.threads.iter_mut().find(|th| th.id == pier).unwrap().worktree = Some(WorktreeRef { path: tree.clone(), branch: "polaris/pier".into(), base: None });
        let there: [(&PathBuf, &[&str]); 2] = [(&work, &["boat.rs", "both.rs", "mine.txt", "old.rs", "tide.rs"]), (&tree, &["both.rs", "pier.rs"])];

        // A thread in a shared folder has what it changed last. What none of them changed is there, too,
        // but not in the review: of the settled thread nothing is known.
        drop(app.update(Msg::Combined(CombinedMsg::Open(None))));
        assert_eq!((app.page, app.combined.reading.len(), app.combined.read), (Page::Combined, 2, false));
        read(&mut app, &there);
        assert!(app.combined.read);
        assert_eq!(told(&app), ["Pier: both.rs pier.rs", "Boats: boat.rs both.rs", "Tides: tide.rs", "(others: mine.txt old.rs)"]);
        let also = |with: &str, both: &[&str], later: &[&str]| Also { with: with.into(), both: both.iter().map(|p| (*p).into()).collect(), later: later.iter().map(|p| (*p).into()).collect() };
        assert_eq!(app.combined.get(&tides).unwrap().also, [also(&pier, &["both.rs"], &[]), also(&boats, &[], &["both.rs"])]);

        // With the settled one, too. It worked last, but the others stay where they are.
        drop(app.update(Msg::Combined(CombinedMsg::Settled)));
        read(&mut app, &there);
        assert_eq!(told(&app), ["Pier: both.rs pier.rs", "Boats: boat.rs both.rs", "Tides: tide.rs", "Old: old.rs", "(others: mine.txt)"]);
        drop(app.update(Msg::Combined(CombinedMsg::Tick(tides.clone()))));
        assert_eq!(told(&app)[2], "(Tides: tide.rs)");
        // Whoever goes there wants to see it.
        drop(app.update(Msg::Combined(CombinedMsg::Tick(tides.clone()))));
        drop(app.update(Msg::Combined(CombinedMsg::Go(tides.clone()))));
        assert_eq!((told(&app)[2].as_str(), app.combined.sight.clone().map(|(_, key, head)| (key, head))), ("Tides: tide.rs", Some((tides.clone(), true))));

        // What is said about a line waits in that thread's composer, and goes to its agent from here.
        let line = (Side::New, 1);
        let on = |msg: DiffMsg| Msg::Combined(CombinedMsg::In(boats.clone(), msg));
        drop(app.update(on(DiffMsg::Act(Act::Remark((1, line, line))))));
        let field = crate::remarks::Field { thread: boats.clone(), section: section().0 };
        assert!(app.remarks.iter().any(|form| form.is_of(&boats)));
        assert_eq!(app.combined.sight.clone().map(|(_, key, head)| (key, head)), Some((boats.clone(), false)));
        use crate::remarks::RemarkMsg;
        drop(app.update(Msg::Remark(RemarkMsg::Edit(field.clone(), Action::Edit(Edit::Paste(Arc::new("Why this one?".into())))))));
        drop(app.update(Msg::Remark(RemarkMsg::Save(field))));
        let count = |app: &App, key: &str| app.feature_remarks(app.combined.get(key).unwrap());
        assert_eq!([&pier, &boats, &tides].map(|key| count(&app, key)), [0, 1, 0]);
        drop(app.update(Msg::Combined(CombinedMsg::Send(boats.clone()))));
        assert_eq!((count(&app, &boats), app.page), (0, Page::Combined));
        let last = app.thread(&boats).unwrap().messages.last().cloned();
        assert!(matches!(&last, Some(Message::User { text, .. }) if text.contains("Why this one?") && text.contains("both.rs")), "{last:?}");

        // A file that changed back is gone, and so is the thread that has none any more.
        app.combined.stale(&project);
        app.combined.rest = None;
        drop(app.combined_sync());
        read(&mut app, &[(&work, &["both.rs"]), (&tree, &["pier.rs"])]);
        assert_eq!(told(&app), ["Pier: pier.rs", "Boats: both.rs", "Tides: "]);
        assert_eq!(app.combined.get(&tides).unwrap().also, [also(&boats, &[], &["both.rs"])]);

        drop(app.update(Msg::Combined(CombinedMsg::Thread(pier.clone()))));
        assert_eq!((app.page, app.active_thread.clone()), (Page::Chat, Some(pier)));
    }

    #[test]
    fn a_folder_that_cannot_be_read_says_so_once() {
        let want = Want { thread: String::new(), dir: "work".into(), scope: Scope::Changes, base: None, hide_space: true, turn: None };
        let worker = |id: &str| Worker { thread: id.into(), agent: id.into(), touched: [("a.rs".to_owned(), 5)].into() };
        let folder = Folder { want, project: "p".into(), own: false, workers: vec![worker("one"), worker("two")] };
        let mut all = Combined::default();
        all.begin(vec![folder.clone()]);
        all.take(folder.clone(), Answer::new(Err(Why::Failed("no git".into()))), true);
        assert_eq!(all.features.iter().map(|f| (f.key.as_str(), f.list.shown.as_ref().unwrap().answer.files.clone())).collect::<Vec<_>>(), [("one", Err(Why::Failed("no git".into())))]);
        // The next time it can: the file is of the first of two that changed it at the same time.
        all.take(folder, Answer::new(Ok(vec![file("a.rs")])), true);
        assert_eq!(all.features.iter().map(|f| (f.key.as_str(), f.list.open.clone(), f.also[0].with.as_str())).collect::<Vec<_>>(), [("one", vec![true], "two"), ("two", vec![], "one")]);
    }
}
