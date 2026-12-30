//! Committing, pushing and pulling from the thread details card (`GitActionsControl.tsx`), and the
//! row of the pull request that the branch belongs to (`ThreadDetailsPrRow.tsx`). What git and the
//! servers do for it is in `polaris_core::ship` and `polaris_core::own_pull`.

use crate::app::*;
use crate::details::{face, glyph, label, line, more, new_pull, press, tail};
use crate::fit::fit;
use crate::icons::{icon, spinner};
use crate::new_pull::{NewPullMsg, plural, writing_turn};
use crate::notes::Tone;
use crate::pulls_view::{PrMsg, check_icon, state_face, state_icon};
use crate::tasks::Choice;
use crate::theme::Tokens;
use crate::ui::{self, Position, fade};
use crate::uifont::{self, Wrapping, text};
use crate::view::*;
use iced::futures::channel::mpsc::Sender;
use iced::futures::SinkExt;
use iced::widget::{Column, button, column, container, row, space, stack, text_editor};
use iced::{Alignment, Border, Color, Length, Padding, Task};
use polaris_core::catalog;
use polaris_core::git::GitInfo;
use polaris_core::model::{FileChange, Project, ProviderKind, Thread, now_secs};
use polaris_core::own_pull::{self, Next, OwnPull};
use polaris_core::provider::{TurnRequest, once};
use polaris_core::pulls::{Action, Checks, Method};
use polaris_core::ship::{self, Offer, Plan, Sheet, Standing, Step};
use polaris_core::writing::{self, What, Writing};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

mod publish;
pub use publish::{PublishMsg, focus as focus_repository};

/// So long the row tells how a step ended.
const TOLD: Duration = Duration::from_secs(10);
/// How often a branch's pull request is asked for: at most, while something about it is not settled,
/// and otherwise.
const PULL_AGAIN: Duration = Duration::from_secs(60);
const PULL_WAITS: Duration = Duration::from_secs(30);
const PULL_RESTS: Duration = Duration::from_secs(600);
/// So long after its last change a pull request can still get checks (seconds).
const NEW_CHECKS: u64 = 300;
/// So long an agent may take for the message of a commit.
const WRITING: Duration = Duration::from_secs(180);
/// Files listed in the dialog. The others are committed too, unless none is picked.
const FILES: usize = 300;
/// Checks listed in a tip, and repositories.
const CHECKS: usize = 14;
/// The dialog's field for the message.
pub const MESSAGE: &str = "commit-message";

const AT_WORK: &str = "An agent is working in this folder. Wait for it to finish.";

/// What the app keeps of it while it runs.
#[derive(Default)]
pub struct Shipping {
    /// The list of steps under the row is open.
    pub open: bool,
    pub dialog: Option<Dialog>,
    /// By folder: the step that is being taken there, and how the last one ended.
    works: HashMap<PathBuf, Work>,
    told: HashMap<PathBuf, Told>,
    /// By folder: a commit that is not made yet. After a failure it is offered again as it was.
    drafts: HashMap<PathBuf, Draft>,
    /// By folder: the repository that was to be made for it.
    wishes: HashMap<PathBuf, publish::Wish>,
    /// By folder: the pull request of the branch there.
    pulls: HashMap<PathBuf, Found>,
    count: u64,
}

struct Work {
    words: &'static str,
    since: u64,
}

struct Told {
    id: u64,
    title: String,
    note: String,
}

struct Draft {
    message: String,
    /// The files that were not picked.
    left: HashSet<String>,
    /// Why it was not made.
    why: Option<String>,
}

struct Found {
    /// The branch, by its name on the server.
    branch: String,
    /// When it was asked for. Nothing: it has to be, now.
    asked: Option<Instant>,
    asking: bool,
    own: Option<OwnPull>,
    /// What is being done with it.
    acting: Option<&'static str>,
}

pub enum Dialog {
    Commit(Committing),
    /// "Push to default branch?", or where a push of an isolated project goes.
    Push(Pushing),
    /// "Publish repository"
    Publish(publish::Publishing),
    /// "Merge pull request?"
    Merge { project_id: String, own: Box<OwnPull>, method: Method },
}

/// "Commit changes".
pub struct Committing {
    project_id: String,
    dir: PathBuf,
    /// It is pushed right after.
    push: bool,
    /// `None` while the folder is read.
    sheet: Option<Result<Sheet, String>>,
    message: text_editor::Content,
    /// The files can be picked.
    editing: bool,
    left: HashSet<String>,
    /// The model that writes the message when there is none.
    writer: Option<String>,
    /// Name and address when git has none; filled from GitHub.
    name: String,
    email: String,
    keep: bool,
    /// Whether GitHub said what your private address is, once it was asked.
    private: Option<bool>,
    error: Option<String>,
}

pub struct Pushing {
    project_id: String,
    dir: PathBuf,
    branch: String,
    default: bool,
    /// The repository to agree to.
    to: Option<String>,
}

/// A step that did not work out: a headline, the reason, and the message of a commit that was not
/// made.
#[derive(Clone, Debug, PartialEq)]
pub struct Trouble {
    title: &'static str,
    why: String,
    message: Option<String>,
}

/// A step under way.
enum Job {
    Commit { sheet: Box<Sheet>, plan: Plan, writer: Option<Box<(TurnRequest, Writing)>>, push: bool, to: Option<String> },
    /// `off`: from a new branch.
    Push { to: Option<String>, off: bool },
    Pull { branch: String },
    Publish { place: polaris_core::publish::Place, repo: String, private: bool },
}

#[derive(Clone, Debug)]
pub enum ShipMsg {
    /// Open or close the list of steps.
    Toggle,
    /// Take a step with a project.
    Take(String, Step),
    /// Make its folder a repository.
    Init(String),
    /// How far a step is, and its end.
    Stage(PathBuf, &'static str),
    Ended(String, PathBuf, Result<(String, String), Trouble>),
    Hide(PathBuf, u64),

    Close,
    /// The commit's dialog.
    Read(PathBuf, Result<Sheet, String>),
    Edit,
    Pick(String),
    PickAll,
    Message(text_editor::Action),
    Writer(Choice),
    Name(String),
    Email(String),
    Keep(bool),
    Known(Result<(String, String), String>),
    /// On a new branch, or on the one that is checked out.
    Commit(bool),
    Push(bool),
    Publish(PublishMsg),

    /// The branch's pull request was looked up.
    Found(PathBuf, String, Result<Option<OwnPull>, String>),
    /// Do what its merge waits for.
    Act(String, Next),
    Merge,
    Acted(PathBuf, &'static str, Result<(), String>),
}

fn on(m: ShipMsg) -> Msg {
    Msg::Ship(m)
}

impl Shipping {
    /// Whether a step is being taken: its clock ticks.
    pub fn at_work(&self) -> bool {
        !self.works.is_empty()
    }

    /// The pull request in a folder has to be looked up again, whenever that was last done.
    pub(crate) fn stale(&mut self, dir: &Path) {
        if let Some(f) = self.pulls.get_mut(dir) {
            f.asked = None;
        }
    }
}

impl Found {
    /// It can change by itself: its checks run, or the server has yet to start them.
    fn waits(&self, now: u64) -> bool {
        self.own.as_ref().is_some_and(|own| own.is_open() && (own.next.is_none() || now.saturating_sub(own.pull.updated_at) < NEW_CHECKS))
    }
}

/// Tells the row how far a step is.
struct Teller {
    dir: PathBuf,
    out: Sender<Msg>,
}

impl Teller {
    async fn say(&mut self, words: &'static str) {
        let _ = self.out.send(on(ShipMsg::Stage(self.dir.clone(), words))).await;
    }
}

/// Takes a step. Its stages are told as they begin; at the end a title and more about it.
async fn carry_out(dir: &Path, job: Job, row: &mut Teller) -> Result<(String, String), Trouble> {
    let failed = |title: &'static str| move |e: anyhow::Error| Trouble { title, why: format!("{e:#}"), message: None };
    match job {
        Job::Commit { sheet, mut plan, writer, push, to } => {
            if let Some((turn, style)) = writer.map(|w| *w) {
                row.say("Generating commit message...").await;
                plan.message = written(dir, &sheet, &plan, turn, style).await.map_err(|why| Trouble { title: "Could not write a message", why, message: Some(String::new()) })?;
            }
            row.say("Committing...").await;
            let made = ship::commit(dir, &sheet, &plan).await;
            let hash = made.map_err(|e| Trouble { message: Some(plan.message.clone()), ..failed("Commit failed")(e) })?;
            let words = ship::subject(&plan.message).to_owned();
            if !push {
                return Ok((format!("Committed {hash}"), words));
            }
            row.say("Pushing...").await;
            let at = ship::push(dir, to.as_deref()).await.map_err(|e| failed("Push failed")(e.context(format!("{hash} is committed, but not pushed"))))?;
            Ok((format!("Pushed {hash} to {at}"), words))
        }
        Job::Push { to, off } => {
            let (hash, words) = ship::last(dir).unwrap_or_default();
            if off {
                row.say("Preparing feature branch...").await;
                ship::branch_off(dir, &words).await.map_err(failed("Push failed"))?;
            }
            row.say("Pushing...").await;
            let at = ship::push(dir, to.as_deref()).await.map_err(failed("Push failed"))?;
            Ok((format!("Pushed {hash} to {at}"), words))
        }
        Job::Publish { place, repo, private } => publish::carry_out(dir, &place, repo, private, row).await,
        Job::Pull { branch } => {
            row.say("Pulling latest changes...").await;
            let (from, new) = ship::pull(dir).await.map_err(failed("Pull failed"))?;
            Ok(if new > 0 { ("Pulled".to_owned(), format!("Updated {branch} from {from}")) } else { ("Already up to date".to_owned(), format!("{branch} is already synchronized.")) })
        }
    }
}

/// Asks an agent for the message of a commit.
async fn written(dir: &Path, sheet: &Sheet, plan: &Plan, turn: TurnRequest, style: Writing) -> Result<String, String> {
    let (folder, files, claude) = (dir.to_owned(), plan.files.clone(), turn.provider == ProviderKind::Claude);
    let read = move || (ship::changes_text(&folder, &files), writing::notes(&folder, &style, What::Message, claude));
    let (diff, notes) = tokio::task::spawn_blocking(read).await.unwrap_or_default();
    let turn = TurnRequest { prompt: ship::message_prompt(sheet.standing.branch.as_deref(), &plan.files, &diff, &notes), ..turn };
    let Some(said) = once::answer(turn, WRITING).await else { return Err("The agent took too long. Write one yourself, or try again.".into()) };
    match ship::clean_message(&said?) {
        words if words.is_empty() => Err("The agent wrote nothing. Write one yourself, or try again.".into()),
        words => Ok(words),
    }
}

impl App {
    /// How the branch stands in the folder that a project's open thread works in, once that was read.
    pub(crate) fn standing(&self, p: &Project) -> Option<&Standing> {
        self.panel.git.get(&p.id).filter(|f| f.dir == *self.checkout_path(p)).map(|f| &f.standing)
    }

    /// A commit, push or pull goes on in this folder.
    pub(crate) fn shipping(&self, dir: &Path) -> bool {
        self.ship.works.contains_key(dir)
    }

    /// An agent works in this folder.
    fn folder_busy(&self, dir: &Path) -> bool {
        self.at_work().any(|id| self.thread_dir(id).is_some_and(|d| d == dir))
    }

    /// The pull request of the branch in that folder, as far as it is known.
    fn found_pull(&self, p: &Project) -> Option<&Found> {
        let branch = self.standing(p)?.there()?.1;
        self.ship.pulls.get(self.checkout_path(p)).filter(|f| f.branch == branch)
    }

    /// The number of the pull request in sight: the one that is open on the page of them, or that of
    /// the branch in the folder of the thread on screen.
    pub(crate) fn pull_in_sight(&self) -> Option<u64> {
        match self.page {
            Page::PullRequests => self.picked_pull().map(|p| p.number),
            Page::Chat => self.found_pull(self.project(&self.active_project_id()?)?)?.own.as_ref().map(|own| own.pull.number),
            _ => None,
        }
    }

    /// What names a thread on screen elsewhere (`thread.copyReference`): the address of its pull
    /// request, else the session that its agent keeps. What copying it is called, the words, and
    /// what is said then.
    pub(crate) fn reference(&self, thread: &Thread) -> Option<(&'static str, String, &'static str)> {
        let pull = self.project(&thread.project_id).and_then(|p| self.found_pull(p)?.own.as_ref());
        let session = || Some(("Copy session ID", thread.session_id.clone()?, "Session ID copied"));
        pull.map(|own| ("Copy PR link", own.pull.url.clone(), "PR link copied")).or_else(session)
    }

    /// Looks up the pull request of the branch in a project's folder, unless that was done less than
    /// `rest` ago.
    pub(crate) fn seek_pull(&mut self, project_id: &str, rest: Duration) -> Task<Msg> {
        let Some(p) = self.project(project_id).filter(|p| p.remote.is_none()) else { return Task::none() };
        let Some(((forge, repo), branch)) = self.standing(p).and_then(|s| s.there()) else { return Task::none() };
        let (id, dir, repo, branch) = (p.id.clone(), self.checkout_path(p).clone(), (forge.clone(), repo.clone()), branch.to_owned());
        let known = self.ship.pulls.remove(&dir).filter(|f| f.branch == branch);
        let mut found = known.unwrap_or_else(|| Found { branch: branch.clone(), asked: None, asking: false, own: None, acting: None });
        let due = !found.asking && found.asked.is_none_or(|at| at.elapsed() >= rest);
        if due {
            (found.asked, found.asking) = (Some(Instant::now()), true);
        }
        self.ship.pulls.insert(dir.clone(), found);
        if !due {
            return Task::none();
        }
        let (of, prefer) = ((dir.clone(), branch.clone()), self.settings().source_control.merge);
        Task::perform(async move { own_pull::of_branch(&dir, &id, &branch, &repo, prefer).await.map_err(|e| format!("{e:#}")) }, move |r| on(ShipMsg::Found(of.0.clone(), of.1.clone(), r)))
    }

    /// The same for the open thread, as facts of its folder came in.
    pub(crate) fn pull_facts(&mut self, project_id: &str) -> Task<Msg> {
        if self.active_project_id().as_deref() == Some(project_id) { self.seek_pull(project_id, PULL_AGAIN) } else { Task::none() }
    }

    /// Every few seconds: an open pull request changes without anything happening here.
    pub(crate) fn pull_beat(&mut self) -> Task<Msg> {
        let Some(id) = self.active_project_id().filter(|_| self.focused && self.page == Page::Chat && self.active_thread.is_some()) else { return Task::none() };
        let Some(found) = self.project(&id).and_then(|p| self.found_pull(p)).filter(|f| f.own.as_ref().is_some_and(OwnPull::is_open)) else { return Task::none() };
        let rest = if found.waits(now_secs()) { PULL_WAITS } else { PULL_RESTS };
        self.seek_pull(&id, rest)
    }

    /// The model that writes the messages of commits: the one from the settings, else a small one of
    /// the open thread's agent.
    fn message_writer(&self) -> Option<String> {
        let choices = self.writer_choices();
        let there = |id: &str| choices.iter().any(|c| c.0 == id);
        let set = self.settings().text_model.clone().filter(|id| there(id));
        let agent = self.active_thread.as_deref().and_then(|id| self.thread(id)).map_or(self.settings().default_provider, |t| t.provider);
        set.or_else(|| catalog::small_model(agent).map(|m| m.id.to_owned()).filter(|id| there(id))).or_else(|| self.default_writer())
    }

    /// Starts a step in the background. The row tells how far it is.
    fn set_off(&mut self, project_id: String, dir: PathBuf, job: Job) -> Task<Msg> {
        self.ship.open = false;
        self.ship.told.remove(&dir);
        self.ship.works.insert(dir.clone(), Work { words: "Preparing...", since: now_secs() });
        let steps = iced::stream::channel(16, async move |out: Sender<Msg>| {
            let mut row = Teller { dir: dir.clone(), out };
            let end = carry_out(&dir, job, &mut row).await;
            let _ = row.out.send(on(ShipMsg::Ended(project_id, dir, end))).await;
        });
        Task::run(steps, |m| m)
    }

    pub fn ship_update(&mut self, msg: ShipMsg) -> Task<Msg> {
        match msg {
            ShipMsg::Toggle => {
                self.ship.open = !self.ship.open;
                // What it offers is looked at anew.
                if let Some(id) = self.active_project_id().filter(|_| self.ship.open) {
                    return self.panel_refresh(&id);
                }
            }
            ShipMsg::Take(id, step) => return self.take_step(id, step),
            ShipMsg::Init(id) => {
                let Some(dir) = self.project(&id).filter(|p| p.remote.is_none()).map(|p| self.checkout_path(p).clone()) else { return Task::none() };
                self.ship.works.insert(dir.clone(), Work { words: "Initializing...", since: now_secs() });
                let folder = dir.clone();
                return Task::perform(async move { ship::init(&dir).await }, move |r| {
                    let end = r.map(|()| Default::default()).map_err(|e| Trouble { title: "Git initialization failed", why: format!("{e:#}"), message: None });
                    on(ShipMsg::Ended(id.clone(), folder.clone(), end))
                });
            }
            ShipMsg::Stage(dir, words) => {
                if let Some(w) = self.ship.works.get_mut(&dir) {
                    w.words = words;
                }
            }
            ShipMsg::Ended(project_id, dir, end) => return self.step_ended(&project_id, dir, end),
            ShipMsg::Hide(dir, id) => {
                if self.ship.told.get(&dir).is_some_and(|t| t.id == id) {
                    self.ship.told.remove(&dir);
                }
            }

            ShipMsg::Close => {
                if let Some(Dialog::Commit(c)) = self.ship.dialog.take() {
                    self.ship.drafts.remove(&c.dir);
                }
            }
            ShipMsg::Push(off) => {
                let Some(Dialog::Push(p)) = self.ship.dialog.take() else { return Task::none() };
                return self.set_off(p.project_id, p.dir, Job::Push { to: p.to, off });
            }
            ShipMsg::Commit(off) => return self.commit(off),
            ShipMsg::Publish(msg) => return self.publish_update(msg),

            ShipMsg::Found(dir, branch, r) => {
                if let Some(f) = self.ship.pulls.get_mut(&dir).filter(|f| f.branch == branch) {
                    f.asking = false;
                    // Without an answer it is as it was: offline, or `gh` is not signed in.
                    if let Ok(own) = r {
                        f.own = own;
                    }
                }
            }
            ShipMsg::Act(project_id, next) => return self.pull_act(project_id, next),
            ShipMsg::Merge => {
                let Some(Dialog::Merge { project_id, own, method }) = self.ship.dialog.take() else { return Task::none() };
                return self.pull_do(&project_id, *own, Action::Merge(method));
            }
            ShipMsg::Acted(dir, said, r) => {
                let id = self.ship.pulls.get_mut(&dir).and_then(|f| {
                    (f.acting, f.asked) = (None, None);
                    f.own.as_ref()
                });
                let name = id.map(|own| (own.pull.project_id.clone(), pull_name(own)));
                match (&name, r) {
                    (_, Err(why)) => self.failed(if said.is_empty() { "Could not mark it as ready" } else { "Could not merge the pull request" }, why),
                    (Some((_, name)), Ok(())) if !said.is_empty() => self.say(Tone::Good, said, name.clone()),
                    _ => {}
                }
                if let Some((id, _)) = name {
                    self.row_pulls.stale(&id);
                    return self.panel_refresh(&id);
                }
            }
            msg => return self.look_over(msg),
        }
        Task::none()
    }

    fn take_step(&mut self, id: String, step: Step) -> Task<Msg> {
        self.ship.open = false;
        let Some(p) = self.project(&id).filter(|p| p.remote.is_none()) else { return Task::none() };
        let (dir, isolated) = (self.checkout_path(p).clone(), p.isolated);
        let Some(standing) = self.standing(p).cloned().filter(|_| !self.ship.works.contains_key(&dir)) else { return Task::none() };
        if self.folder_busy(&dir) && !matches!(step, Step::Push | Step::Propose | Step::Publish) {
            self.say(Tone::Info, "An agent is working here", "Wait for it to finish before committing or pulling.");
            return Task::none();
        }
        let branch = standing.branch.clone().unwrap_or_default();
        match step {
            Step::Propose => self.new_pull_update(NewPullMsg::Open(Some(id))),
            Step::Pull => self.set_off(id, dir, Job::Pull { branch }),
            Step::Push if standing.default || isolated => {
                let to = standing.repo.map(|(_, repo)| repo).filter(|_| isolated);
                self.ship.dialog = Some(Dialog::Push(Pushing { project_id: id, dir, branch, default: standing.default, to }));
                Task::none()
            }
            Step::Push => self.set_off(id, dir, Job::Push { to: None, off: false }),
            Step::Publish => self.begin_publish(id, dir),
            Step::Commit | Step::Send => {
                let draft = self.ship.drafts.get(&dir);
                self.ship.dialog = Some(Dialog::Commit(Committing {
                    project_id: id,
                    dir: dir.clone(),
                    push: step == Step::Send,
                    sheet: None,
                    message: text_editor::Content::with_text(draft.map_or("", |d| &d.message)),
                    editing: false,
                    left: draft.map(|d| d.left.clone()).unwrap_or_default(),
                    writer: self.message_writer(),
                    name: String::new(),
                    email: String::new(),
                    keep: true,
                    private: None,
                    error: draft.and_then(|d| d.why.clone()),
                }));
                let of = dir.clone();
                let read = async move { tokio::task::spawn_blocking(move || ship::sheet(&dir).map_err(|e| format!("{e:#}"))).await.unwrap_or_else(|e| Err(e.to_string())) };
                Task::perform(read, move |r| on(ShipMsg::Read(of.clone(), r)))
            }
        }
    }

    /// What is done in the commit's dialog, before it goes.
    fn look_over(&mut self, msg: ShipMsg) -> Task<Msg> {
        let Some(Dialog::Commit(c)) = &mut self.ship.dialog else { return Task::none() };
        match msg {
            ShipMsg::Read(dir, r) if c.dir == dir => {
                if let Ok(sheet) = &r {
                    c.left.retain(|path| sheet.files.iter().any(|f| f.path == *path));
                    if sheet.github() && (sheet.needs_identity || sheet.exposed.is_some()) {
                        c.sheet = Some(r);
                        return Task::perform(async move { polaris_core::pulls::github_identity(dir).await.map_err(|e| e.to_string()) }, |r| on(ShipMsg::Known(r)));
                    }
                }
                c.sheet = Some(r);
            }
            ShipMsg::Edit => c.editing = !c.editing,
            ShipMsg::Pick(path) => {
                if !c.left.remove(&path) {
                    c.left.insert(path);
                }
            }
            ShipMsg::PickAll => {
                let Some(Ok(sheet)) = &c.sheet else { return Task::none() };
                c.left = if c.left.is_empty() { sheet.files.iter().map(|f| f.path.clone()).collect() } else { HashSet::new() };
            }
            ShipMsg::Message(a) => {
                if a.is_edit() {
                    c.error = None;
                }
                c.message.perform(a);
            }
            ShipMsg::Writer(model) => c.writer = Some(model.0),
            ShipMsg::Name(v) => c.name = v,
            ShipMsg::Email(v) => c.email = v.trim().to_owned(),
            ShipMsg::Keep(keep) => c.keep = keep,
            ShipMsg::Known(r) => {
                c.private = Some(r.is_ok());
                let (name, email) = r.unwrap_or_default();
                // Only fills what is still empty: typing wins.
                for (field, found) in [(&mut c.name, name), (&mut c.email, email)] {
                    if field.is_empty() {
                        *field = found;
                    }
                }
            }
            _ => {}
        }
        Task::none()
    }

    /// The dialog's main buttons. `off`: on a new branch.
    fn commit(&mut self, off: bool) -> Task<Msg> {
        let busy = matches!(&self.ship.dialog, Some(Dialog::Commit(c)) if self.folder_busy(&c.dir));
        let Some(Dialog::Commit(c)) = &mut self.ship.dialog else { return Task::none() };
        let Some(Ok(sheet)) = &c.sheet else { return Task::none() };
        let plan = Plan {
            files: picked(&sheet.files, &c.left),
            message: c.message.text().trim().to_owned(),
            on_new_branch: off,
            identity: sheet.needs_identity.then(|| (c.name.trim().to_owned(), c.email.clone())),
            keep_identity: c.keep,
            may_expose: c.private == Some(false),
        };
        // All else is looked at before an agent is asked for the words.
        let blank = plan.message.is_empty();
        let model = c.writer.as_deref().and_then(catalog::find_model).filter(|_| blank);
        let wrong = if busy { Err(AT_WORK.to_owned()) } else { ship::check(sheet, &Plan { message: if model.is_some() { "x".into() } else { plan.message.clone() }, ..plan.clone() }) };
        if let Err(why) = wrong {
            c.error = Some(why);
            return Task::none();
        }
        let Some(Dialog::Commit(c)) = self.ship.dialog.take() else { return Task::none() };
        let Some(Ok(sheet)) = c.sheet else { return Task::none() };
        let isolated = self.project(&c.project_id).is_some_and(|p| p.isolated);
        let writer = model.map(|m| Box::new((writing_turn(m, c.dir.clone(), isolated), self.settings().source_control.writing.clone())));
        self.ship.drafts.insert(c.dir.clone(), Draft { message: plan.message.clone(), left: c.left, why: None });
        let to = sheet.standing.repo.as_ref().map(|(_, repo)| repo.clone());
        self.set_off(c.project_id, c.dir, Job::Commit { sheet: Box::new(sheet), plan, writer, push: c.push, to })
    }

    fn step_ended(&mut self, project_id: &str, dir: PathBuf, end: Result<(String, String), Trouble>) -> Task<Msg> {
        self.ship.works.remove(&dir);
        self.row_pulls.stale(project_id);
        let mut then = Task::none();
        match end {
            Ok((title, note)) => {
                self.ship.drafts.remove(&dir);
                // A push starts its checks anew.
                self.ship.stale(&dir);
                if !title.is_empty() {
                    self.ship.count += 1;
                    let id = self.ship.count;
                    self.ship.told.insert(dir.clone(), Told { id, title, note });
                    then = Task::perform(async { tokio::time::sleep(TOLD).await }, move |()| on(ShipMsg::Hide(dir.clone(), id)));
                }
            }
            Err(trouble) => {
                match (trouble.message, self.ship.drafts.get_mut(&dir)) {
                    (Some(message), Some(draft)) => (draft.message, draft.why) = (message, Some(trouble.why.clone())),
                    _ => drop(self.ship.drafts.remove(&dir)),
                }
                if let Some(wish) = self.ship.wishes.get_mut(&dir).filter(|_| trouble.title == publish::FAILED) {
                    wish.why = Some(trouble.why.clone());
                }
                self.failed(trouble.title, trouble.why);
            }
        }
        Task::batch([then, self.panel_refresh(project_id)])
    }

    /// What the merge of the branch's pull request waits for.
    fn pull_act(&mut self, project_id: String, next: Next) -> Task<Msg> {
        let own = self.project(&project_id).and_then(|p| self.found_pull(p)).filter(|f| f.acting.is_none()).and_then(|f| f.own.clone());
        let Some(own) = own else { return Task::none() };
        let words = match next {
            Next::Ready => return self.pull_do(&project_id, own, Action::Ready),
            Next::Merge(method) => {
                self.ship.dialog = Some(Dialog::Merge { project_id, own: Box::new(own), method });
                return Task::none();
            }
            Next::Resolve => own_pull::resolve_prompt(&own.pull),
            Next::Fix => own_pull::fix_prompt(&own),
        };
        // A new thread with the same agent in the same folder. What it is asked waits in its composer.
        let src = self.active_thread.as_deref().and_then(|id| self.thread(id)).filter(|t| t.project_id == project_id).cloned();
        let id = match self.store.add_thread(&project_id, src.as_ref().map_or(self.settings().default_provider, |t| t.provider)) {
            Ok(id) => id,
            Err(e) => {
                self.failed("Could not create thread", e);
                return Task::none();
            }
        };
        if let (Some(src), Some(t)) = (src, self.store.thread_mut(&id)) {
            (t.model, t.effort, t.fast, t.worktree) = (src.model, src.effort, src.fast, src.worktree);
        }
        let task = self.update_inner(Msg::SelectThread(id));
        self.editor = text_editor::Content::with_text(&words);
        self.editor.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
        task
    }

    fn pull_do(&mut self, project_id: &str, own: OwnPull, action: Action) -> Task<Msg> {
        let Some(dir) = self.project(project_id).map(|p| self.checkout_path(p).clone()) else { return Task::none() };
        let (words, said) = if action == Action::Ready { ("Marking...", "") } else { ("Merging...", "Pull request merged") };
        if let Some(f) = self.ship.pulls.get_mut(&dir) {
            f.acting = Some(words);
        }
        let of = dir.clone();
        Task::perform(async move { polaris_core::pulls::act(dir, own.pull.url, action).await.map_err(|e| format!("{e:#}")) }, move |r| on(ShipMsg::Acted(of.clone(), said, r)))
    }
}

/// The files of a commit.
fn picked(files: &[FileChange], left: &HashSet<String>) -> Vec<FileChange> {
    files.iter().filter(|f| !left.contains(&f.path)).cloned().collect()
}

fn pull_name(own: &OwnPull) -> String {
    let title = own.pull.title.trim();
    if title.is_empty() { format!("#{}", own.pull.number) } else { format!("#{}: {title}", own.pull.number) }
}

/// Whether there is nothing left to propose: the branch's pull request is open, or it is merged and nothing came after it.
fn settled(own: Option<&OwnPull>, s: &Standing, changes: bool) -> bool {
    own.is_some_and(|own| own.is_open() || (own.pull.state == "merged" && s.ahead == 0 && !changes))
}

// ------------------------------------------------------------------------ the rows

fn step_icon(o: &Offer) -> &'static str {
    match o.step {
        // It only tells that nothing here can bring the two together.
        Step::Pull if o.label != "Pull" => "info",
        Step::Commit => "git-commit-horizontal",
        Step::Send | Step::Push | Step::Publish => "cloud-upload",
        Step::Pull => "cloud-download",
        Step::Propose => "git-pull-request",
    }
}

/// "3 repositories", and which.
fn held(inside: &[String]) -> (String, String) {
    let mut names = inside.iter().take(CHECKS).map(String::as_str).collect::<Vec<_>>().join("\n");
    if inside.len() > CHECKS {
        names.push_str(&format!("\nand {} more", inside.len() - CHECKS));
    }
    (format!("{} {}", inside.len(), if inside.len() == 1 { "repository" } else { "repositories" }), names)
}

/// How strong what is off is drawn (`disabled:opacity-64`).
const OFF: f32 = 0.64;

impl App {
    /// The step that comes next for the branch, with all of them under it while the list is open.
    /// `true`: it is the pull request.
    pub(crate) fn step_rows<'a>(&'a self, t: Tokens, p: &'a Project, g: &'a GitInfo) -> (El<'a>, bool) {
        let dir = self.checkout_path(p);
        if let Some(work) = self.ship.works.get(dir) {
            return (working(t, work), false);
        }
        // Until the branch was read, the row keeps its place.
        let Some(s) = self.standing(p) else {
            return (face(t, row![glyph(t, "git-commit-horizontal", fade(t.muted_foreground, OFF)), label(t, "Commit", OFF)]).into(), false);
        };
        let own = self.found_pull(p).and_then(|f| f.own.as_ref());
        let (changes, busy) = (g.files > 0, self.folder_busy(dir));
        let hold = |o: Offer| match o.step {
            _ if o.no.is_some() => o,
            Step::Publish if p.isolated => Offer { no: Some("This project is isolated. Publish it in a terminal."), ..o },
            Step::Push | Step::Propose | Step::Publish => o,
            _ if busy => Offer { no: Some(AT_WORK), ..o },
            _ => o,
        };
        let take = |step| on(ShipMsg::Take(p.id.clone(), step));

        let offer = hold(ship::next(s, changes, settled(own, s, changes)));
        let chevron = if self.ship.open { "chevron-up" } else { "chevron-down" };
        let arrow = more(t, chevron, "Git actions", on(ShipMsg::Toggle));
        let head: El<'a> = match self.ship.told.get(dir) {
            // Names of branches are longer than the card is wide.
            Some(told) => row![ui::tip(t, good(t, told), told.title.as_str(), None, Position::Bottom), arrow].into(),
            None => {
                let k = if offer.no.is_some() { OFF } else { 1.0 };
                let words = row![glyph(t, step_icon(&offer), fade(t.muted_foreground, k)), label(t, offer.label, k)];
                let step = press(t, words, offer.no.is_none().then(|| take(offer.step)));
                row![ui::tip(t, step, offer.no.unwrap_or_default(), None, Position::Bottom), arrow].align_y(Alignment::Center).into()
            }
        };
        let proposes = offer.step == Step::Propose;
        if !self.ship.open {
            return (head, proposes);
        }

        let mut list = Column::new();
        for o in ship::steps(s, changes, own.is_some_and(OwnPull::is_open)).into_iter().map(hold) {
            let k = if o.no.is_some() { OFF } else { 1.0 };
            let words = fit(o.label, t.s(12.0)).color(fade(t.foreground, 0.8 * k)).width(Length::Fill);
            let face = line(t, row![container(icon(step_icon(&o), t.s(14.0), fade(t.muted_foreground, k))).center_x(t.s(16.0)), words], o.no.is_none().then(|| take(o.step)));
            list = list.push(ui::tip(t, face, o.no.unwrap_or_default(), None, Position::Left));
        }
        let warning = match &s.branch {
            None => "Detached HEAD: create and check out a branch to enable push and pull request actions.",
            Some(_) if !changes && s.behind > 0 && s.ahead == 0 => "Behind upstream. Pull/rebase first.",
            Some(_) => "",
        };
        if !warning.is_empty() {
            list = list.push(container(text(warning).size(t.s(12.0)).line_height(1.35).color(t.warning_text)).padding([6, 10]));
        }
        (column![head, list].into(), proposes)
    }

    /// For a folder that is no repository: how many it holds, with the way to a pull request from one
    /// of them, or "Initialize Git". Your home folder (Computer) and what stands in for a place in
    /// Roblox Studio are no folders to make one of.
    pub(crate) fn bare_rows<'a>(&'a self, t: Tokens, p: &'a Project) -> Option<Column<'a, Msg>> {
        let dir = self.checkout_path(p);
        if let Some(work) = self.ship.works.get(dir) {
            return Some(column![working(t, work)]);
        }
        // A worktree that was removed has no folder to make one in.
        let facts = self.panel.git.get(&p.id).filter(|f| f.dir == *dir && !f.repo && !p.computer && !p.roblox && dir.exists())?;
        if facts.inside.is_empty() {
            return Some(column![press(t, row![glyph(t, "git-branch-plus", t.muted_foreground), label(t, "Initialize Git", 1.0)], Some(on(ShipMsg::Init(p.id.clone()))))]);
        }
        let (count, names) = held(&facts.inside);
        Some(column![ui::tip(t, face(t, row![glyph(t, "folder-git-2", t.muted_foreground), label(t, count, 1.0)]), names, None, Position::Left), new_pull(t, p)])
    }

    /// The branch's pull request: what it is, how its checks stand, and the one thing that its merge
    /// waits for. `true`: it is open.
    pub(crate) fn own_pull_row<'a>(&'a self, t: Tokens, p: &'a Project) -> Option<(El<'a>, bool)> {
        let found = self.found_pull(p)?;
        let own = found.own.as_ref()?;
        let open = || Msg::Pr(PrMsg::Show(Box::new(own.pull.clone())));
        let name = press(t, row![container(state_icon(t, &own.pull, 16.0)).center_x(t.s(16.0)), label(t, pull_name(own), 1.0)], Some(open()));
        let mut all = row![ui::tip_of(t, name, pull_tip(t, own), 320.0, Position::Bottom)].align_y(Alignment::Center);
        if own.is_open() && !own.pull.draft && !own.conflicts && let Some(mark) = check_icon(t, own.verdict(), 14.0) {
            let mut face = row![mark].spacing(6).align_y(Alignment::Center);
            let waiting = own.checks.iter().filter(|(_, c)| *c == Checks::Pending).count();
            if waiting > 0 {
                face = face.push(text(format!("{waiting}/{}", own.checks.len())).size(t.s(13.0)).font(uifont::medium()).color(fade(t.foreground, 0.8)).wrapping(Wrapping::None));
            }
            all = all.push(ui::tip_of(t, tail(t, container(face).center_y(t.s(crate::details::ROW)).padding([0, 10]), Some(open())), checks_tip(t, own), 320.0, Position::Bottom));
        }
        if let Some(next) = own.next {
            let (word, hint) = match next {
                Next::Resolve => ("Resolve", "Check the branch out and resolve the conflicts in a new thread".to_owned()),
                Next::Fix => ("Fix", "Fix the failing checks in a new thread".to_owned()),
                Next::Ready => ("Ready", "Mark this pull request as ready for review".to_owned()),
                Next::Merge(method) => ("Merge", format!("Merge this pull request with {}", way(method))),
            };
            let bad = matches!(next, Next::Resolve | Next::Fix);
            let ink = fade(if bad { t.error_text } else { t.primary_text }, if found.acting.is_some() { OFF } else { 1.0 });
            let mut face = row![text(found.acting.unwrap_or(word)).size(t.s(13.0)).font(uifont::medium()).color(ink).wrapping(Wrapping::None)].spacing(4).align_y(Alignment::Center);
            if bad {
                face = face.push(icon("arrow-up-right", t.s(12.0), ink));
            }
            let act = tail(t, container(face).center_y(t.s(crate::details::ROW)).padding([0, 10]), found.acting.is_none().then(|| on(ShipMsg::Act(p.id.clone(), next))));
            all = all.push(ui::tip(t, act, hint, None, Position::Bottom));
        }
        Some((all.into(), own.is_open()))
    }
}

/// A step that is being taken: what it does now, and for how long already.
fn working<'a>(t: Tokens, work: &'a Work) -> El<'a> {
    let turns = container(spinner("loader-circle", t.s(16.0), t.muted_foreground, true)).center_x(t.s(16.0));
    let clock = text(crate::chat::duration(now_secs().saturating_sub(work.since))).size(t.s(11.0)).color(t.muted_foreground).wrapping(Wrapping::None);
    let tint = if t.dark { Color { a: 0.055, ..Color::WHITE } } else { Color { a: 0.035, ..Color::BLACK } };
    face(t, row![turns, label(t, work.words, 1.0), clock]).style(move |_| surface(tint, Color::TRANSPARENT, 10.0)).into()
}

/// How it ended: a line, and more about it in a quieter one.
fn good<'a>(t: Tokens, told: &'a Told) -> El<'a> {
    let mark = container(icon("check", t.s(14.0), t.success)).center_x(t.s(16.0)).center_y(t.s(28.0));
    let mut words = column![container(label(t, told.title.as_str(), 1.0)).center_y(t.s(28.0))].width(Length::Fill);
    if !told.note.is_empty() {
        words = words.push(container(fit(told.note.as_str(), t.s(11.0)).color(t.muted_foreground).width(Length::Fill)).padding(Padding { bottom: 5.0, ..Padding::ZERO }));
    }
    container(row![mark, words].spacing(10)).padding([2, 10]).width(Length::Fill).into()
}

/// Everything the server told, for whoever rests the pointer on the row.
fn pull_tip<'a>(t: Tokens, own: &'a OwnPull) -> El<'a> {
    let (pull, size, ink) = (&own.pull, t.s(12.0), fade(t.foreground, 0.75));
    let words = |s: String, ink: Color| -> El<'a> { text(s).size(size).color(ink).into() };
    let entry = |lead: El<'a>, about: El<'a>| row![container(lead).center_x(t.s(14.0)), about].spacing(8).align_y(Alignment::Center);
    let title = text(pull.title.as_str()).size(size).font(uifont::medium()).color(t.foreground);
    let (_, _, state) = state_face(t, pull);
    let mut all = column![
        row![title, text(format!("#{}", pull.number)).size(size).color(t.muted_foreground)].spacing(6),
        entry(state_icon(t, pull, 12.0), words(state.into(), ink)),
        entry(icon("git-branch", t.s(12.0), t.muted_foreground).into(), words(format!("{} ← {}", pull.base, pull.head), ink)),
    ]
    .spacing(6)
    .padding([4, 2]);
    if let Some(mark) = check_icon(t, own.verdict(), 12.0).filter(|_| own.is_open()) {
        all = all.push(entry(mark, words(own.checks_words(), ink)));
    }
    if own.conflicts && own.is_open() {
        all = all.push(entry(icon("triangle-alert", t.s(12.0), t.error_text).into(), words(format!("Merge conflicts with {}", pull.base), t.error_text)));
    }
    let files = own.files.map(|n| format!("{n} file{} ", plural(n as usize))).unwrap_or_default();
    let stat = |sign: char, n: u64, ink: Color| text(format!("{sign}{n}")).size(t.s(11.0)).font(uifont::code_font()).color(ink);
    all.push(entry(icon("file-diff", t.s(12.0), t.muted_foreground).into(), row![words(files, ink), stat('+', pull.additions, t.added()), stat('-', pull.deletions, t.removed())].spacing(4).align_y(Alignment::Center).into())).into()
}

/// The checks by name, those that need somebody first.
fn checks_tip<'a>(t: Tokens, own: &'a OwnPull) -> El<'a> {
    let mut all = column![text(own.checks_words()).size(t.s(12.0)).font(uifont::medium()).color(t.foreground)].spacing(5).padding([4, 2]);
    let ranked = [Checks::Failing, Checks::Pending, Checks::Passing, Checks::None].into_iter().flat_map(|s| own.checks.iter().filter(move |(_, c)| *c == s));
    for (name, state) in ranked.take(CHECKS) {
        let mark = check_icon(t, *state, 12.0).unwrap_or_else(|| icon("minus", t.s(12.0), t.muted_foreground).into());
        all = all.push(row![mark, text(name.as_str()).size(t.s(12.0)).color(fade(t.foreground, 0.75))].spacing(8).align_y(Alignment::Center));
    }
    if own.checks.len() > CHECKS {
        all = all.push(text(format!("{} more", own.checks.len() - CHECKS)).size(t.s(12.0)).color(t.muted_foreground));
    }
    all.into()
}

// ------------------------------------------------------------------------ the dialogs

impl App {
    pub fn ship_overlay<'a>(&'a self, t: Tokens, d: &'a Dialog) -> El<'a> {
        match d {
            Dialog::Commit(c) => self.commit_dialog(t, c),
            Dialog::Push(p) => push_dialog(t, p),
            Dialog::Publish(p) => publish::dialog(t, p),
            Dialog::Merge { own, method, .. } => {
                let title = text("Merge pull request?").size(t.s(20.0)).line_height(1.0).font(uifont::semibold()).color(t.foreground);
                let note = text(format!("This merges #{} into {} with {}.", own.pull.number, own.pull.base, way(*method))).size(t.s(14.0)).line_height(20.0 / 14.0).color(t.muted_foreground);
                let buttons = row![ui::btn("Cancel").large().on(on(ShipMsg::Close)).el(t), ui::btn("Merge").primary().large().on(on(ShipMsg::Merge)).el(t)].spacing(8);
                ui::alert(t, self.window, column![title, note].spacing(8), buttons)
            }
        }
    }

    fn commit_dialog<'a>(&'a self, t: Tokens, c: &'a Committing) -> El<'a> {
        let muted = t.muted_foreground;
        let agents = self.writer_choices();
        let head = column![
            text(if c.push { "Commit & push changes" } else { "Commit changes" }).size(t.s(17.0)).font(uifont::semibold()).color(t.foreground),
            text(if agents.is_empty() { "Review and confirm your commit." } else { "Review and confirm your commit. Leave the message blank to auto-generate one." }).size(t.s(13.0)).line_height(1.45).color(muted),
        ]
        .spacing(6);

        // Until the folder was read again: what was last known of it.
        let facts = self.panel.git.get(&c.project_id).filter(|f| f.dir == c.dir);
        let (files, standing) = match &c.sheet {
            Some(Ok(sheet)) => (sheet.files.as_slice(), Some(&sheet.standing)),
            _ => (facts.map_or(&[][..], |f| f.changes.as_slice()), facts.map(|f| &f.standing)),
        };
        let isolated = self.project(&c.project_id).is_some_and(|p| p.isolated);
        let mut middle = column![commit_sheet(t, c, files, standing, isolated)].spacing(16);

        let title = |words: &'static str| text(words).size(t.s(14.0)).font(uifont::medium()).color(t.foreground);
        let mut above = row![title(if agents.is_empty() { "Commit message" } else { "Commit message (optional)" }), space::horizontal()].spacing(8).align_y(Alignment::Center);
        let empty = if agents.is_empty() { "What changes, and why" } else { "Leave empty to auto-generate" };
        if !agents.is_empty() {
            let writer = agents.iter().find(|a| Some(&a.0) == c.writer.as_ref()).cloned();
            let pick = ghost_pick(t, agents, writer, |m: Choice| on(ShipMsg::Writer(m))).text_size(t.s(12.0)).padding([3, 8]).width(t.s(190.0));
            above = above.push(ui::tip(t, pick, "Writes the message when you leave it empty", None, Position::Top));
        }
        let act = |a| on(ShipMsg::Message(a));
        let field = text_editor(&c.message)
            .id(MESSAGE)
            .font(uifont::current())
            .placeholder(empty)
            .on_action(act)
            .height(Length::Shrink)
            .min_height(t.s(62.0))
            .max_height(t.s(150.0))
            .size(t.s(14.0))
            .padding([8, 10])
            .style(move |_, status| ui::editor_style(t, status));
        middle = middle.push(column![above, crate::fields::editor(field, MESSAGE, &c.message, act)].spacing(6));

        if matches!(&c.sheet, Some(Ok(s)) if s.needs_identity) {
            let on_github = matches!(&c.sheet, Some(Ok(s)) if s.github());
            let field = |hint: &'static str, v: &'a str, msg: fn(String) -> ShipMsg| -> El<'a> {
                crate::fields::input(hint, v, move |s| on(msg(s)), move |i| i.font(uifont::current()).size(t.s(14.0)).padding([7, 10]).style(move |_, s| ui::field_style(t, s)))
            };
            let why = if on_github {
                "Every commit is signed with a name and email. Filled in from your GitHub account; the email is GitHub's private one."
            } else {
                "Every commit is signed with a name and email. Use the ones you want to appear in the repository's history."
            };
            let keep = row![text("Use for every repository").size(t.s(13.0)).color(t.foreground).width(Length::Fill), ui::toggle(t, c.keep, |v| on(ShipMsg::Keep(v)))].spacing(10).align_y(Alignment::Center);
            middle = middle.push(column![title("Git doesn't know who you are yet"), text(why).size(t.s(12.0)).line_height(1.4).color(muted), row![field("Name", &c.name, ShipMsg::Name), field("Email", &c.email, ShipMsg::Email)].spacing(8), keep].spacing(6));
        }
        let error = c.error.as_deref().or(match &c.sheet {
            Some(Err(why)) => Some(why.as_str()),
            _ => None,
        });
        if let Some(why) = error {
            middle = middle.push(text(crate::chat::clip_chars(why, 900)).size(t.s(13.0)).line_height(1.4).color(t.error_text).width(Length::Fill).wrapping(Wrapping::WordOrGlyph));
        }

        let ready = matches!(&c.sheet, Some(Ok(s)) if s.files.iter().any(|f| !c.left.contains(&f.path)));
        let go = |off: bool| ready.then(|| on(ShipMsg::Commit(off)));
        let (here, off) = names(c.push, standing);
        let mut foot = row![ui::btn("Cancel").on(on(ShipMsg::Close)).el(t)].spacing(8).align_y(Alignment::Center);
        foot = foot.push(ui::btn(off).on_maybe(go(true)).el(t)).push(ui::btn(here).primary().on_maybe(go(false)).el(t));

        let height = (self.window.height - 40.0).max(240.0);
        // The scrollbar gets a place beside the content, which ends where the buttons do.
        let bar = 8.0;
        let middle = smooth_fit(t, container(middle).padding(Padding { right: bar, left: 1.0, top: 1.0, bottom: 1.0 }), key_of(&"commit"));
        let foot = container(foot).align_right(Length::Fill).padding(Padding { right: bar, ..Padding::ZERO });
        let body = column![head, container(middle).max_height(height - t.s(150.0)), foot].spacing(18);
        let width = t.s(512.0).min(self.window.width - 32.0).max(300.0);
        let card = container(body).padding(Padding { right: 20.0 - bar, ..Padding::new(20.0) }).width(width).max_height(height).style(ui::dialog_style(t));
        over(t, crate::winter::frost(card, ui::DIALOG_RADIUS))
    }
}

fn way(by: Method) -> &'static str {
    match by {
        Method::Merge => "a merge commit",
        Method::Squash => "its commits squashed into one",
        Method::Rebase => "its commits rebased",
    }
}

/// The names of a commit's two buttons: on the branch that is checked out, and on a new one.
fn names(push: bool, s: Option<&Standing>) -> (String, &'static str) {
    if !push {
        return ("Commit".into(), "Commit on new branch");
    }
    // Nobody pushes to the default branch without having read its name.
    match s.filter(|s| s.default).and_then(|s| s.branch.as_deref()).filter(|b| b.chars().count() <= 14) {
        Some(main) => (format!("Commit & push to {main}"), "On a new branch"),
        None => ("Commit & push".into(), "Commit & push on new branch"),
    }
}

/// A dialog over the window. A click beside it closes it.
fn over<'a>(t: Tokens, card: impl Into<El<'a>>) -> El<'a> {
    stack![ui::behind(on(ShipMsg::Close)), container(crate::anim::reveal(solid(card), t.card, ui::DIALOG_RADIUS).pop()).center(Length::Fill)].into()
}

/// The branch and the files that go into the commit.
fn commit_sheet<'a>(t: Tokens, c: &'a Committing, files: &'a [FileChange], s: Option<&'a Standing>, isolated: bool) -> El<'a> {
    let (muted, size) = (t.muted_foreground, t.s(14.0));
    let quiet = |words: String| text(words).size(size).color(muted);
    let named = |words: &'a str| fit(words, size).font(uifont::medium()).color(t.foreground).width(Length::Fill);
    let (tint, ring) = if t.dark { (0.035, Color { a: 0.05, ..Color::WHITE }) } else { (0.02, Color { a: 0.05, ..Color::BLACK }) };

    let branch = s.and_then(|s| s.branch.as_deref()).unwrap_or(if s.is_some() { "(detached HEAD)" } else { "" });
    let mut place = row![quiet("Branch".into()), named(branch)].spacing(8).align_y(Alignment::Center);
    if s.is_some_and(|s| s.default) {
        place = place.push(text("Default branch").size(size).color(t.warning_text).wrapping(Wrapping::None));
    }
    let mut all = column![place].spacing(12);
    if c.push && isolated && let Some((forge, repo)) = s.and_then(|s| s.repo.as_ref()) {
        // Its agent can have changed where a push goes.
        all = all.push(row![quiet(format!("Goes to {}", forge.name())), named(repo)].spacing(8).align_y(Alignment::Center));
    }

    let kept = files.iter().filter(|f| !c.left.contains(&f.path)).count();
    let mut head = row![].spacing(8).align_y(Alignment::Center);
    if c.editing && !files.is_empty() {
        head = head.push(button(ui::tick(t, if kept == files.len() { Some(true) } else if kept == 0 { Some(false) } else { None })).padding(0).on_press(on(ShipMsg::PickAll)).style(|_, _| button::Style::default()));
    }
    head = head.push(quiet("Files".into()));
    if kept < files.len() && !c.editing {
        head = head.push(quiet(format!("({kept} of {})", files.len())));
    }
    head = head.push(space::horizontal());
    if !files.is_empty() {
        head = head.push(ui::btn(if c.editing { "Done" } else { "Edit" }).ghost().small().on(on(ShipMsg::Edit)).el(t));
    }
    let mut part = column![container(head).center_y(t.s(24.0))].spacing(6);
    if files.is_empty() {
        let words = if c.sheet.is_none() { "Reading the folder…" } else { "none" };
        part = part.push(text(words).size(size).font(uifont::medium()).color(t.foreground));
    } else {
        let stats = |added: usize, removed: usize| {
            let one = |words: String, ink: Color| text(words).size(t.s(13.0)).font(uifont::code_font()).color(ink).wrapping(Wrapping::None);
            row![one(format!("+{added}"), t.added()), one(" / ".into(), muted), one(format!("-{removed}"), t.removed())]
        };
        let mut list = Column::new().spacing(2).padding(4);
        for f in files.iter().take(FILES) {
            let left = c.left.contains(&f.path);
            let name = fit(f.path.as_str(), t.s(13.0)).keep_end().font(uifont::code_font()).color(if left { muted } else { t.foreground }).width(Length::Fill);
            let end: El<'a> = if left { text("Excluded").size(t.s(13.0)).font(uifont::code_font()).color(muted).wrapping(Wrapping::None).into() } else { stats(f.added, f.removed).into() };
            let mut line = row![].spacing(8).align_y(Alignment::Center);
            if c.editing {
                line = line.push(ui::tick(t, Some(!left)));
            }
            let line = container(line.push(name).push(end)).center_y(t.s(28.0)).padding([0, 8]).width(Length::Fill);
            list = list.push(if c.editing {
                El::from(crate::anim::hover(button(line).padding(0).width(Length::Fill).on_press(on(ShipMsg::Pick(f.path.clone()))).style(|_, _| button::Style::default()), fade(t.accent, 0.5), 6.0))
            } else {
                line.into()
            });
        }
        if files.len() > FILES {
            list = list.push(container(quiet(format!("and {} more", files.len() - FILES))).padding([4, 8]));
        }
        let inner = if t.dark { Color { a: 0.025, ..Color::WHITE } } else { t.card };
        let scrolls = smooth(t, list, key_of(&("commit-files", &c.dir)), false);
        part = part.push(container(scrolls).height(t.s(176.0)).width(Length::Fill).clip(true).style(move |_| surface(inner, crate::theme::edge(inner, ring), 8.0)));
        let (added, removed) = files.iter().filter(|f| !c.left.contains(&f.path)).fold((0, 0), |(a, r), f| (a + f.added, r + f.removed));
        part = part.push(row![space::horizontal(), stats(added, removed)]);
    }
    all = all.push(part);
    if let Some(Ok(sheet)) = &c.sheet && sheet.left_out > 0 {
        let words = format!("Stays uncommitted: {} change{} outside this folder or in repositories inside it.", sheet.left_out, plural(sheet.left_out));
        all = all.push(text(words).size(t.s(12.0)).line_height(1.4).color(muted));
    }
    if let Some(Ok(Sheet { exposed: Some(address), .. })) = &c.sheet && c.private == Some(false) {
        let words = format!("Signed with {address}, which everybody can read on GitHub. Sign in to the GitHub CLI (gh), and Polaris takes your private address there instead.");
        all = all.push(text(words).size(t.s(12.0)).line_height(1.4).color(t.warning_text));
    }
    let back = if t.dark { Color { a: tint, ..Color::WHITE } } else { Color { a: tint, ..Color::BLACK } };
    container(all).padding(12).width(Length::Fill).style(move |_| container::Style { border: Border { color: ring, width: 1.0, radius: 12.0.into() }, ..surface(back, Color::TRANSPARENT, 12.0) }).into()
}

/// "Push to default branch?" (`resolveDefaultBranchActionDialogCopy`), and where an isolated project's
/// work goes.
fn push_dialog<'a>(t: Tokens, p: &'a Pushing) -> El<'a> {
    let go = |off: bool| on(ShipMsg::Push(off));
    let mut note = match &p.to {
        Some(_) if p.default => format!("This project is isolated, so Polaris asks where its work may go. This pushes local commits on \"{}\".", p.branch),
        Some(_) => format!("This project is isolated, so Polaris asks where its work may go. This pushes \"{}\".", p.branch),
        None => format!("This action will push local commits on \"{}\".", p.branch),
    };
    let title = p.to.as_ref().map_or("Push to default branch?".to_owned(), |repo| format!("Push to {repo}?"));
    let mut buttons = row![ui::btn("Abort").on(on(ShipMsg::Close)).el(t), space::horizontal()].spacing(8).align_y(Alignment::Center);
    if p.default {
        note.push_str(" You can continue on this branch or create a feature branch and run the same action there.");
        let here = if p.branch.chars().count() <= 24 { format!("Push to {}", p.branch) } else { "Push".into() };
        buttons = buttons.push(ui::btn(here).on(go(false)).el(t)).push(ui::btn("Check out feature branch & continue").primary().on(go(true)).el(t));
    } else {
        buttons = buttons.push(ui::btn("Push").primary().on(go(false)).el(t));
    }
    over(t, ui::dialog(t, 540.0, title, note, Some(buttons.into()), vec![]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use polaris_core::pulls::Pull;

    fn own(state: &str) -> OwnPull {
        OwnPull { pull: Pull { number: 12, title: " Count the piers ".into(), state: state.into(), ..Default::default() }, checks: vec![], files: None, conflicts: false, next: None }
    }

    #[test]
    fn a_merged_pull_request_leaves_nothing_to_propose() {
        let s = Standing { branch: Some("piers".into()), remote: Some("origin".into()), copy: Some("origin/piers".into()), unmerged: 2, ..Default::default() };
        assert!(settled(Some(&own("open")), &s, true));
        assert!(settled(Some(&own("merged")), &s, false), "the default branch here does not know it yet");
        assert!(!settled(Some(&own("merged")), &s, true) && !settled(Some(&own("merged")), &Standing { ahead: 1, ..s.clone() }, false), "work after it needs another one");
        assert!(!settled(Some(&own("closed")), &s, false) && !settled(None, &s, false));
        assert_eq!(pull_name(&own("open")), "#12: Count the piers");
    }

    #[test]
    fn a_pull_request_is_watched_while_something_can_come() {
        let found = |own: OwnPull| Found { branch: "piers".into(), asked: None, asking: false, own: Some(own), acting: None };
        let at = |state: &str, next: Option<Next>, updated_at: u64| found(OwnPull { next, pull: Pull { updated_at, ..own(state).pull }, ..own(state) });
        assert!(at("open", None, 0).waits(9000), "its checks run");
        assert!(at("open", Some(Next::Merge(Method::Merge)), 8900).waits(9000), "after a push they are not there at once");
        assert!(!at("open", Some(Next::Merge(Method::Merge)), 8000).waits(9000) && !at("open", Some(Next::Fix), 0).waits(9000));
        assert!(!at("merged", None, 8900).waits(9000));
    }

    #[test]
    fn a_button_that_pushes_to_the_default_branch_says_so() {
        let on = |branch: &str, default: bool| Standing { branch: Some(branch.into()), default, ..Default::default() };
        assert_eq!(names(false, Some(&on("main", true))), ("Commit".into(), "Commit on new branch"));
        assert_eq!(names(true, Some(&on("main", true))), ("Commit & push to main".into(), "On a new branch"), "the two have to fit beside each other");
        assert_eq!(names(true, Some(&on("piers", false))), ("Commit & push".into(), "Commit & push on new branch"));
        assert_eq!(names(true, Some(&on("a-very-long-name-for-it", true))).0, "Commit & push", "the sheet above names it");
    }

    #[test]
    fn every_step_has_its_icon() {
        let s = Standing { branch: Some("piers".into()), remote: Some("origin".into()), copy: Some("origin/piers".into()), ahead: 1, behind: 1, ..Default::default() };
        assert_eq!(step_icon(&ship::next(&s, false, false)), "info", "it only says that the branch has diverged");
        for o in ship::steps(&s, true, false).into_iter().chain([ship::next(&s, true, false)]) {
            assert!(crate::icons::known(step_icon(&o)), "{o:?}");
        }
        assert_eq!(step_icon(&Offer { step: Step::Send, label: "Commit & push", no: None }), "cloud-upload");
    }

    #[test]
    fn a_folder_of_repositories_says_which() {
        assert_eq!(held(&["anchor".into()]), ("1 repository".into(), "anchor".into()));
        let many: Vec<String> = (1..=16).map(|n| format!("pier-{n}")).collect();
        let (count, names) = held(&many);
        assert_eq!(count, "16 repositories");
        assert!(names.starts_with("pier-1\npier-2\n") && names.ends_with("\npier-14\nand 2 more"), "{names}");
    }

    #[test]
    fn only_the_picked_files_go_in() {
        let files: Vec<FileChange> = ["a", "b", "c"].map(|p| FileChange { path: p.into(), added: 1, removed: 0 }).to_vec();
        assert_eq!(picked(&files, &HashSet::from(["b".to_owned()])).iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["a", "c"]);
    }
}
