//! A project's actions (`polaris_core::scripts`): the row on the thread details card
//! (`ProjectScriptsControl.tsx`, which shows a menu where this lists them inside the card, as
//! the branches are), the dialog that adds or edits one (`projectScriptEditor.tsx`), and what
//! the setup action of a new worktree is doing, over the composer (`WorktreeSetupCard.tsx`).
//!
//! An action runs in a terminal under the chat (`terminals.rs`), or in a terminal window of its own
//! where no thread is open. The setup action runs out of sight with its last lines shown.

use crate::app::*;
use crate::details::{LINE, label, line, more, press};
use crate::fit::fit;
use crate::icons::icon;
use crate::keys::COMMAND;
use crate::theme::Tokens;
use crate::ui::{self, IconBtn, Position, fade};
use crate::uifont::{self, Wrapping, text};
use crate::view::*;
use iced::widget::{Column, Row, button, column, container, row, space, stack, text_editor};
use iced::{Alignment, Background, Border, Color, Length, Padding, Task};
use polaris_core::keywords::Combo;
use polaris_core::model::*;
use polaris_core::scripts::{self as rules, Icon, Place, Script};
use polaris_core::worktree;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

/// So many lines of a setup action's output show (`OUTPUT_TAIL_LINES`).
const TAIL: usize = 4;
/// How long the page of an action is waited for.
const PAGE_WAIT: Duration = Duration::from_secs(90);
const NAME_ID: &str = "script-name";

#[derive(Clone, Debug)]
pub enum ScriptMsg {
    /// What a project's `t3.json` offers was read.
    Offered(String, Vec<Script>),
    /// Opens or closes the list on the card.
    Toggle,
    /// Runs an action of a project, by its id.
    Run(String, String),
    /// Takes an action of the project's `t3.json` into the project, by its place in the file.
    Import(String, usize),
    /// Opens the dialog: for a new action, or for the one with this id.
    Edit(String, Option<String>),
    Close,
    Name(String),
    Command(text_editor::Action),
    Url(String),
    /// Shows the pictures to choose from, or puts them away.
    Icons,
    Icon(Icon),
    Setup(bool),
    Wait(bool),
    OpenUrl(bool),
    /// The keys pressed next become the shortcut.
    Listen(bool),
    Pressed(Combo),
    ClearKeys,
    Save,
    /// "Delete action?", or never mind.
    Doubt(bool),
    Delete,
    /// Something answers at the page of an action that was run in this thread, or nothing did.
    Page(Option<String>, String, bool),
    /// The setup action of a thread's worktree printed a line, or came to its end.
    Line(String, String),
    Done(String, Result<(), String>),
    /// The worktree of a thread that goes on is there again, or the one that it was to get (which is
    /// this), or it could not be made.
    Back(String, Result<Made, String>),
    Cancel(String),
    Again(String),
    Dismiss(String),
}

/// What the dialog holds.
pub struct Editing {
    project: String,
    /// The action that is edited; `None`: a new one.
    id: Option<String>,
    name: String,
    command: text_editor::Content,
    icon: Icon,
    icons: bool,
    setup: bool,
    wait: bool,
    url: String,
    open_url: bool,
    shortcut: Option<Combo>,
    listening: bool,
    trouble: Option<String>,
    doubt: bool,
}

/// What came of making a worktree.
#[derive(Clone, Debug, Default)]
pub struct Made {
    /// The one that the thread was to get.
    new: Option<WorktreeRef>,
    /// Why there is nothing in its submodules.
    lacks: Option<String>,
}

/// What the folder of a thread waits for.
#[derive(Clone, Copy, PartialEq)]
enum Step {
    /// The project's setup action.
    Script,
    /// A worktree of its own.
    New,
    /// Its worktree, which was gone.
    Again,
    /// The files of a checkpoint.
    Files,
}

/// The setup action of a thread's worktree, or what comes before it, while it runs and after it
/// failed.
pub struct SettingUp {
    name: String,
    step: Step,
    /// The thread's messages wait for its end.
    wait: bool,
    lines: VecDeque<String>,
    since: u64,
    /// When it came to its end, and why it failed.
    failed: Option<(u64, String)>,
    /// Dropped, it stops the command.
    _work: iced::task::Handle,
}

/// What the app keeps of the actions while it runs. The actions themselves are with their project.
#[derive(Default)]
pub struct Scripts {
    /// The list on the card is open.
    pub open: bool,
    /// By project: the actions its `t3.json` offers.
    offered: HashMap<String, Vec<Script>>,
    pub editing: Option<Editing>,
    /// By thread.
    setting_up: HashMap<String, SettingUp>,
}

impl Scripts {
    pub fn listening(&self) -> bool {
        self.editing.as_ref().is_some_and(|e| e.listening)
    }

    /// Whether a setup action runs: its clock ticks.
    pub fn at_work(&self) -> bool {
        self.setting_up.values().any(|s| s.failed.is_none())
    }

    /// A thread's messages wait while the files in its folder go back to a checkpoint. Dropped, the
    /// handle ends the wait, but not what git does.
    pub fn wait_for_files(&mut self, thread_id: &str, work: iced::task::Handle) {
        let it = SettingUp { name: String::new(), step: Step::Files, wait: true, lines: VecDeque::new(), since: now_secs(), failed: None, _work: work.abort_on_drop() };
        self.setting_up.insert(thread_id.to_owned(), it);
    }

    pub fn files_are_back(&mut self, thread_id: &str) {
        self.setting_up.remove(thread_id);
    }

    /// Whether a thread's messages wait for its worktree to be set up.
    pub fn holds(&self, thread_id: &str) -> bool {
        self.setting_up.get(thread_id).is_some_and(|s| s.wait && s.failed.is_none())
    }

    /// Whether the thread's worktree is being set up.
    pub fn sets_up(&self, thread_id: &str) -> bool {
        self.setting_up.contains_key(thread_id)
    }

    /// Stops what runs (the window closes).
    pub fn stop(&mut self) {
        self.setting_up.clear();
    }

    /// Forgets, and stops, what belongs to threads that are gone.
    pub fn keep(&mut self, there: impl Fn(&str) -> bool) {
        self.setting_up.retain(|id, _| there(id));
    }
}

/// The dialog's first field takes the keys (`App::dialog_focus`, once the dialog is in sight).
pub fn focus_name() -> Task<Msg> {
    iced::widget::operation::focus(NAME_ID).chain(iced::widget::operation::move_cursor_to_end(NAME_ID))
}

/// Reads what a folder's `t3.json` offers, off the window's own thread.
pub fn look(project: String, dir: std::path::PathBuf) -> Task<Msg> {
    Task::perform(async move { tokio::task::spawn_blocking(move || rules::read_file(&dir)).await.unwrap_or_default() }, move |found| Msg::Script(ScriptMsg::Offered(project.clone(), found)))
}

/// The action of these projects' that has a shortcut already, other than the one at `except`.
pub fn holder<'a>(scripts: &'a [Script], combo: &Combo, except: Option<&str>) -> Option<&'a Script> {
    scripts.iter().find(|s| Some(s.id.as_str()) != except && s.shortcut.as_ref() == Some(combo))
}

/// Puts a checked action into a project's list: in place of the one with its id, else at the end.
/// Only one sets worktrees up: a new one takes that over.
fn put(scripts: &mut Vec<Script>, id: Option<&str>, mut script: Script) {
    if script.setup {
        scripts.iter_mut().for_each(|s| (s.setup, s.wait) = (false, false));
    }
    match scripts.iter_mut().find(|s| Some(s.id.as_str()) == id) {
        Some(old) => {
            script.id = old.id.clone();
            *old = script;
        }
        None => {
            script.id = rules::next_id(&script.name, scripts);
            scripts.push(script);
        }
    }
}

impl App {
    /// Where a project's actions run now: in the open thread's worktree, if it has one.
    pub(crate) fn script_place(&self, p: &Project) -> Place {
        let dir = self.checkout_path(p);
        Place { root: p.path.clone(), worktree: (*dir != p.path).then(|| dir.clone()) }
    }

    /// The action of the open project that these keys run.
    pub fn script_for(&self, combo: &Combo) -> Option<Msg> {
        let project = self.active_project_id()?;
        let script = holder(&self.project(&project).filter(|p| p.remote.is_none())?.scripts, combo, None)?;
        Some(Msg::Script(ScriptMsg::Run(project, script.id.clone())))
    }

    pub fn script_update(&mut self, msg: ScriptMsg) -> Task<Msg> {
        match msg {
            ScriptMsg::Offered(project, found) => {
                self.scripts.offered.insert(project, found);
            }
            ScriptMsg::Toggle => self.scripts.open = !self.scripts.open,
            ScriptMsg::Run(project, id) => return self.script_run(&project, &id),
            ScriptMsg::Import(project, at) => {
                let Some(script) = self.scripts.offered.get(&project).and_then(|found| found.get(at)).cloned() else { return Task::none() };
                if let Some(p) = self.store.state.projects.iter_mut().find(|p| p.id == project) {
                    put(&mut p.scripts, None, script);
                    self.persist();
                }
            }
            ScriptMsg::Edit(project, id) => {
                let Some(p) = self.project(&project) else { return Task::none() };
                let s = id.as_deref().and_then(|id| p.scripts.iter().find(|s| s.id == id)).cloned();
                let id = s.as_ref().map(|s| s.id.clone());
                let s = s.unwrap_or_default();
                self.scripts.open = false;
                self.scripts.editing = Some(Editing {
                    project,
                    id,
                    name: s.name,
                    command: text_editor::Content::with_text(&s.command),
                    icon: s.icon,
                    icons: false,
                    setup: s.setup,
                    wait: s.wait,
                    url: s.url.unwrap_or_default(),
                    open_url: s.open_url,
                    shortcut: s.shortcut,
                    listening: false,
                    trouble: None,
                    doubt: false,
                });
            }
            ScriptMsg::Close => {
                self.scripts.editing = None;
                return iced::widget::operation::focus(COMPOSER_ID);
            }
            ScriptMsg::Save => return self.script_save(),
            ScriptMsg::Delete => {
                let Some(e) = self.scripts.editing.take() else { return Task::none() };
                if let Some(p) = self.store.state.projects.iter_mut().find(|p| p.id == e.project) {
                    p.scripts.retain(|s| Some(&s.id) != e.id.as_ref());
                    self.persist();
                }
            }
            ScriptMsg::Pressed(combo) => {
                let Some((project, id)) = self.scripts.editing.as_ref().filter(|e| e.listening).map(|e| (e.project.clone(), e.id.clone())) else { return Task::none() };
                let other = self.project(&project).and_then(|p| holder(&p.scripts, &combo, id.as_deref())).map(|s| format!("{} already runs “{}”.", combo.label(COMMAND), s.name));
                let clash = crate::keys::clash(&combo, crate::keys::Asks::Script, &self.settings().keywords).map(|clash| clash.why).or(other);
                if let Some(e) = &mut self.scripts.editing {
                    // Taken keys leave it listening: the next may be free.
                    e.listening = clash.is_some();
                    if clash.is_none() {
                        e.shortcut = Some(combo);
                    }
                    e.trouble = clash;
                }
            }
            // Beside the chat it was run from, as the Electron app does it, if that is still in sight.
            ScriptMsg::Page(thread, url, true) if thread.as_deref() == self.term_thread() && thread.is_some() && self.web_works() => return self.web_open(url),
            ScriptMsg::Page(_, url, true) => polaris_core::platform::open_url(&url),
            ScriptMsg::Page(_, url, false) => self.say(crate::notes::Tone::Warn, "The page was not opened", format!("Nothing answers at {url} yet.")),
            ScriptMsg::Line(thread, line) => {
                if let Some(s) = self.scripts.setting_up.get_mut(&thread).filter(|s| s.failed.is_none()) {
                    s.lines.push_back(line);
                    while s.lines.len() > TAIL {
                        s.lines.pop_front();
                    }
                }
            }
            ScriptMsg::Done(thread, end) => {
                match end {
                    // Done well, it leaves nothing behind.
                    Ok(()) => {
                        self.scripts.setting_up.remove(&thread);
                    }
                    Err(why) => {
                        if let Some(s) = self.scripts.setting_up.get_mut(&thread) {
                            s.failed = Some((now_secs(), why));
                        }
                    }
                }
                // What was sent meanwhile goes now, also when it failed, as in the Electron app.
                return self.queue_next(&thread);
            }
            ScriptMsg::Back(thread, end) => {
                let waited = self.scripts.setting_up.remove(&thread);
                match end {
                    // One that is there again is as good as new: it is set up as one, and then what
                    // was sent goes.
                    Ok(made) if waited.is_some() => {
                        if let Some(w) = made.new {
                            self.say(crate::notes::Tone::Good, "Worktree created", format!("The thread works on {} now.", w.branch));
                            if let Some(t) = self.store.thread_mut(&thread) {
                                t.worktree = Some(w);
                            }
                            self.persist();
                        }
                        if let Some(why) = made.lacks {
                            self.say(crate::notes::Tone::Warn, "The worktree lacks its submodules", why);
                        }
                        return Task::batch([self.set_up_worktree(&thread), self.refresh_git(), self.queue_next(&thread)]);
                    }
                    Err(why) if waited.is_some() => {
                        self.task_stopped(&thread, &why);
                        self.scripts.setting_up.extend(waited.map(|s| (thread.clone(), SettingUp { failed: Some((now_secs(), why)), ..s })));
                        self.hold_queue(&thread);
                    }
                    // It was cancelled.
                    _ => {}
                }
            }
            ScriptMsg::Cancel(thread) => {
                self.scripts.setting_up.remove(&thread);
                // What waits for it is not sent into a folder that is half set up.
                self.task_stopped(&thread, "Its worktree was not set up.");
                self.hold_queue(&thread);
            }
            ScriptMsg::Again(thread) => {
                return match self.scripts.setting_up.remove(&thread).map(|s| s.step) {
                    Some(Step::New) => self.new_worktree(&thread),
                    Some(Step::Again) => self.bring_back(&thread),
                    _ => self.set_up_worktree(&thread),
                };
            }
            ScriptMsg::Dismiss(thread) => {
                self.scripts.setting_up.remove(&thread);
            }
            other => {
                let Some(e) = &mut self.scripts.editing else { return Task::none() };
                // Anything else ends the wait for a shortcut, and what was wrong may be right now.
                e.listening = false;
                e.trouble = None;
                match other {
                    ScriptMsg::Name(name) => e.name = name,
                    ScriptMsg::Command(action) => e.command.perform(action),
                    ScriptMsg::Url(url) => e.url = url,
                    ScriptMsg::Icons => e.icons = !e.icons,
                    ScriptMsg::Icon(icon) => (e.icon, e.icons) = (icon, false),
                    ScriptMsg::Setup(on) => e.setup = on,
                    ScriptMsg::Wait(on) => e.wait = on,
                    ScriptMsg::OpenUrl(on) => e.open_url = on,
                    ScriptMsg::Listen(on) => e.listening = on,
                    ScriptMsg::ClearKeys => e.shortcut = None,
                    ScriptMsg::Doubt(on) => e.doubt = on && e.id.is_some(),
                    _ => {}
                }
            }
        }
        Task::none()
    }

    fn script_save(&mut self) -> Task<Msg> {
        let Some(e) = &mut self.scripts.editing else { return Task::none() };
        let typed = Script {
            id: String::new(),
            name: e.name.clone(),
            command: e.command.text(),
            icon: e.icon,
            setup: e.setup,
            wait: e.wait,
            url: Some(e.url.clone()),
            open_url: e.open_url,
            shortcut: e.shortcut.clone(),
        };
        match typed.checked() {
            Err(why) => {
                e.trouble = Some(why.to_owned());
                if e.name.trim().is_empty() { focus_name() } else { Task::none() }
            }
            Ok(script) => {
                let (project, id) = (e.project.clone(), e.id.clone());
                self.scripts.editing = None;
                if let Some(p) = self.store.state.projects.iter_mut().find(|p| p.id == project) {
                    put(&mut p.scripts, id.as_deref(), script);
                    self.persist();
                }
                iced::widget::operation::focus(COMPOSER_ID)
            }
        }
    }

    fn script_run(&mut self, project: &str, id: &str) -> Task<Msg> {
        self.scripts.open = false;
        let Some(p) = self.project(project).filter(|p| p.remote.is_none()) else { return Task::none() };
        let Some(script) = p.scripts.iter().find(|s| s.id == id).cloned() else { return Task::none() };
        let place = self.script_place(p);
        let here = if self.active_project_id().as_deref() == Some(project) { self.term_run(&script.command, Some(&script.name)) } else { None };
        let run = match here {
            Some(run) => run,
            None => {
                if let Err(e) = rules::open(&place, &script.command) {
                    self.failed(format!("Could not run “{}”", script.name), e);
                    return Task::none();
                }
                Task::none()
            }
        };
        if let Some(p) = self.store.state.projects.iter_mut().find(|p| p.id == project)
            && p.last_script.as_deref() != Some(id)
        {
            p.last_script = Some(id.to_owned());
            self.persist();
        }
        match script.url.filter(|_| script.open_url) {
            // The server it starts takes a moment to be there.
            Some(url) => {
                let (at, thread) = (url.clone(), self.term_thread().map(str::to_owned));
                let page = Task::perform(async move { tokio::task::spawn_blocking(move || rules::answers(&at, PAGE_WAIT)).await.unwrap_or(false) }, move |up| Msg::Script(ScriptMsg::Page(thread.clone(), url.clone(), up)));
                Task::batch([run, page])
            }
            None => run,
        }
    }

    /// What waits to be sent in a thread waits until the user lets it go.
    fn hold_queue(&mut self, thread_id: &str) {
        if let Some(t) = self.store.thread_mut(thread_id).filter(|t| !t.queued.is_empty()) {
            t.queue_held = true;
            self.persist();
        }
    }

    /// A thread goes on whose worktree was removed: it is made again. What is sent meanwhile waits.
    pub(crate) fn bring_back(&mut self, thread_id: &str) -> Task<Msg> {
        let Some(t) = self.thread(thread_id) else { return Task::none() };
        let Some((p, w)) = self.project(&t.project_id).zip(t.worktree.clone()) else { return Task::none() };
        let (name, work) = (w.branch.clone(), self.worktree_again(p.path.clone(), w));
        self.wait_for_worktree(thread_id, Step::Again, name, async move { work.await.map(|lacks| Made { new: None, lacks }) })
    }

    /// Gives a thread that has not begun a worktree of its own.
    pub(crate) fn new_worktree(&mut self, thread_id: &str) -> Task<Msg> {
        let Some(t) = self.thread(thread_id).filter(|_| self.movable(thread_id)) else { return Task::none() };
        let Some(p) = self.project(&t.project_id).filter(|p| p.remote.is_none()) else { return Task::none() };
        let (repo, name) = (p.path.clone(), t.title.clone());
        let st = self.settings();
        let prefix = polaris_core::source_control::prefix_of(&st.source_control.prefix);
        let (from_remote, modules) = (st.worktree_from_remote, st.worktree_submodules);
        let here = Arc::new(());
        let waits = Arc::downgrade(&here);
        self.wait_for_worktree(thread_id, Step::New, String::new(), async move {
            let _here = here;
            let from = if from_remote { polaris_core::ship::newest(&repo).await } else { None };
            let make = move || {
                let base = worktree::current_branch(&repo);
                let made = worktree::create(&repo, &polaris_core::store::home_dir().join("worktrees"), &prefix, &name, from.as_deref()).map_err(|e| format!("{e:#}"))?;
                let lacks = worktree::fill(&repo, &made.path, modules).err().map(|e| format!("{e:#}"));
                // It was cancelled meanwhile, or the thread is gone.
                if waits.strong_count() == 0 {
                    let _ = worktree::undo(&repo, &made);
                }
                Ok(Made { new: Some(WorktreeRef { path: made.path, branch: made.branch, base }), lacks })
            };
            tokio::task::spawn_blocking(make).await.unwrap_or_else(|e| Err(e.to_string()))
        })
    }

    /// The thread's messages wait until its worktree is there.
    fn wait_for_worktree(&mut self, thread_id: &str, step: Step, name: String, work: impl Future<Output = Result<Made, String>> + Send + 'static) -> Task<Msg> {
        let id = thread_id.to_owned();
        let (task, work) = Task::perform(work, move |end| Msg::Script(ScriptMsg::Back(id.clone(), end))).abortable();
        // They wait for this now, not for the one that failed before.
        if let Some(t) = self.store.thread_mut(thread_id) {
            t.queue_held = false;
        }
        self.scripts.setting_up.insert(thread_id.to_owned(), SettingUp { name, step, wait: true, lines: VecDeque::new(), since: now_secs(), failed: None, _work: work.abort_on_drop() });
        self.persist();
        task
    }

    /// Whether a thread is so new that it can still go to another project, or into a worktree.
    pub(crate) fn movable(&self, thread_id: &str) -> bool {
        self.store.state.movable_draft(thread_id) && !self.running.contains_key(thread_id) && !self.scripts.holds(thread_id)
    }

    /// Runs the project's setup action, if it has one, in the worktree a thread just got.
    pub fn set_up_worktree(&mut self, thread_id: &str) -> Task<Msg> {
        let Some(t) = self.thread(thread_id) else { return Task::none() };
        let Some((p, w)) = self.project(&t.project_id).filter(|p| p.remote.is_none()).zip(t.worktree.as_ref()) else { return Task::none() };
        let Some(script) = rules::setup(&p.scripts) else { return Task::none() };
        let place = Place { root: p.path.clone(), worktree: Some(w.path.clone()) };
        let (name, command, wait) = (script.name.clone(), script.command.clone(), script.wait);
        let id = thread_id.to_owned();
        let stream = iced::stream::channel(64, async move |mut out: iced::futures::channel::mpsc::Sender<Msg>| {
            use iced::futures::{SinkExt, future};
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let (mut lines, of) = (out.clone(), id.clone());
            let forward = async move {
                while let Some(line) = rx.recv().await {
                    let _ = lines.send(Msg::Script(ScriptMsg::Line(of.clone(), line))).await;
                }
            };
            let (end, ()) = future::join(rules::run(&place, &command, tx), forward).await;
            let _ = out.send(Msg::Script(ScriptMsg::Done(id, end))).await;
        });
        let (task, work) = Task::run(stream, |m| m).abortable();
        self.scripts.setting_up.insert(thread_id.to_owned(), SettingUp { name, step: Step::Script, wait, lines: VecDeque::new(), since: now_secs(), failed: None, _work: work.abort_on_drop() });
        task
    }

    /// The card's row for the actions (`displayMode="panel"`): the one a click runs, with the
    /// others under it while the list is open; without any, the way to add one.
    pub(crate) fn script_rows<'a>(&'a self, t: Tokens, p: &'a Project) -> El<'a> {
        let glyph = |name: &str| -> El<'a> { container(icon(name, t.s(16.0), t.muted_foreground)).center_x(t.s(16.0)).into() };
        let offered = self.scripts.offered.get(&p.id).map(Vec::as_slice).unwrap_or_default();
        let new = rules::importable(offered, &p.scripts);
        let add = Msg::Script(ScriptMsg::Edit(p.id.clone(), None));
        let open = self.scripts.open;
        let chevron = if open { "chevron-up" } else { "chevron-down" };
        let head: El<'a> = match rules::primary(&p.scripts, p.last_script.as_deref()) {
            Some(s) => {
                let run = press(t, row![glyph(s.icon.glyph()), label(t, s.name.as_str(), 1.0)], Some(Msg::Script(ScriptMsg::Run(p.id.clone(), s.id.clone()))));
                row![ui::tip(t, run, format!("Run {}", s.name), None, Position::Left), more(t, chevron, "Script actions", Msg::Script(ScriptMsg::Toggle))].align_y(Alignment::Center).into()
            }
            None if !new.is_empty() => {
                row![press(t, row![glyph("wrench"), label(t, "Actions", 1.0)], Some(Msg::Script(ScriptMsg::Toggle))), more(t, chevron, "Choose project action", Msg::Script(ScriptMsg::Toggle))].align_y(Alignment::Center).into()
            }
            None => return press(t, row![glyph("plus"), label(t, "Add project script", 1.0)], Some(add)),
        };
        if !open {
            return head;
        }
        let small = |name: &str| -> El<'a> { container(icon(name, t.s(14.0), t.muted_foreground)).center_x(t.s(16.0)).into() };
        let words = |s: String| fit(s, t.s(12.0)).color(fade(t.foreground, 0.8)).width(Length::Fill);
        let line = |parts: Row<'a, Msg>, msg: Msg| line(t, parts, Some(msg));
        let mut list = Column::new();
        for s in &p.scripts {
            let mut parts = row![small(s.icon.glyph()), words(s.title())];
            if let Some(keys) = &s.shortcut {
                parts = parts.push(ui::kbd(t, keys.label(COMMAND)));
            }
            let run = line(parts, Msg::Script(ScriptMsg::Run(p.id.clone(), s.id.clone())));
            let edit = IconBtn::new("settings").small().on(Msg::Script(ScriptMsg::Edit(p.id.clone(), Some(s.id.clone())))).el(t, format!("Edit {}", s.name), None, Position::Left);
            list = list.push(row![run, edit].spacing(2).align_y(Alignment::Center));
        }
        if !new.is_empty() {
            let title = text(format!("From {}", rules::FILE)).size(t.s(11.0)).font(uifont::medium()).color(t.muted_foreground);
            list = list.push(container(title).padding(Padding { top: 6.0, bottom: 4.0, left: 10.0, right: 10.0 }));
        }
        for s in new {
            let Some(at) = offered.iter().position(|o| o == s) else { continue };
            let take = line(row![small(s.icon.glyph()), words(s.title()), small("download")], Msg::Script(ScriptMsg::Import(p.id.clone(), at)));
            // What it would run comes from the repository: it is told before it is taken.
            list = list.push(ui::tip(t, take, format!("Adds this action, without running it: {}", crate::chat::clip_chars(&s.command, 300)), None, Position::Left));
        }
        list = list.push(line(row![small("plus"), words("Add project script".into())], add));
        let bar = iced::widget::scrollable::Scrollbar::new().width(4).scroller_width(4);
        let list = iced::widget::scrollable(list).direction(iced::widget::scrollable::Direction::Vertical(bar)).height(Length::Shrink);
        column![head, container(list).max_height(t.s(LINE * 8.0))].into()
    }

    /// What the setup action of the thread's worktree is doing, on the composer's top edge.
    pub(crate) fn setup_banner<'a>(&'a self, t: Tokens, thread: &'a Thread) -> Option<El<'a>> {
        let (muted, size) = (t.muted_foreground, t.s(12.0));
        let Some(s) = self.scripts.setting_up.get(&thread.id) else {
            let words = fit("The worktree of this thread was removed. Your next message makes it again.", size).color(muted).width(Length::Fill);
            let clear = space().width(if self.pet_perches() { t.s(58.0) } else { 10.0 });
            let strip = row![container(icon("git-branch", size, muted)).center_x(t.s(28.0)), words, clear].spacing(6).align_y(Alignment::Center);
            return self.worktree_away(thread).then(|| crate::chat::banner_strip(t, strip.into()));
        };
        let id = || thread.id.clone();
        // What it is at, and what it was at when that failed. Files that could not be put back are
        // told of by a toast.
        let (glyph, does, failed) = match s.step {
            Step::Script => ("terminal", "Setting up worktree…", "Worktree ready, setup script failed"),
            Step::New => ("git-branch", "Making the worktree…", "The worktree could not be made"),
            Step::Again => ("git-branch", "Making the worktree again…", "The worktree could not be made again"),
            Step::Files => ("history", "Putting the files back…", ""),
        };
        let (glyph, ink, says, until, name) = match &s.failed {
            None => (glyph, muted, does, now_secs(), s.name.clone()),
            Some((at, why)) => ("circle-alert", t.warning_text, failed, *at, if s.step == Step::Script { format!("{}: {why}", s.name) } else { why.clone() }),
        };
        let mut head = row![
            container(icon(glyph, size, ink)).center_x(t.s(28.0)),
            text(says).size(size).font(uifont::medium()).color(ink).wrapping(Wrapping::None),
            fit(name, size).color(muted).width(Length::Fill),
            text(crate::chat::duration(until.saturating_sub(s.since))).size(size).color(muted).wrapping(Wrapping::None),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        head = match s.failed {
            // Half of them would be back.
            None if s.step == Step::Files => head,
            None => head.push(ui::btn("Cancel").ghost().small().on(Msg::Script(ScriptMsg::Cancel(id()))).el(t)),
            Some(_) => head
                .push(ui::btn(if s.step == Step::Script { "Run again" } else { "Try again" }).ghost().small().on(Msg::Script(ScriptMsg::Again(id()))).el(t))
                .push(IconBtn::new("x").small().on(Msg::Script(ScriptMsg::Dismiss(id()))).el(t, "Dismiss", None, Position::Top)),
        };
        // The pet stands on this edge, at its right end: the buttons keep clear of its feet.
        head = head.push(space().width(if self.pet_perches() { t.s(58.0) } else { 0.0 }));
        let mut all = column![container(head).center_y(t.s(24.0))].spacing(4);
        if !s.lines.is_empty() {
            // As high from its first line on: what is printed does not push the chat around.
            let lines = (0..TAIL).map(|i| s.lines.get(i).map_or("", String::as_str));
            let lines = lines.map(|l| -> El<'a> { fit(l, t.s(11.0)).font(uifont::code_font()).color(muted).width(Length::Fill).into() });
            let sheet = container(Column::with_children(lines).spacing(2)).padding([6, 10]).width(Length::Fill).height(t.s(80.0)).clip(true).style(move |_| surface(fade(t.foreground, 0.04), t.border, 6.0));
            all = all.push(container(sheet).padding(Padding { left: 6.0, right: 6.0, bottom: 4.0, ..Padding::ZERO }));
        }
        Some(crate::chat::banner_sheet(t, all.into()))
    }

    /// The rows of Settings → Project: every project's actions (`ProjectActionsList.tsx`).
    pub(crate) fn script_settings<'a>(&'a self, t: Tokens) -> Vec<El<'a>> {
        let mut rows = vec![];
        for p in self.store.state.projects.iter().filter(|p| !p.hidden && p.remote.is_none()) {
            for s in &p.scripts {
                let mut ctl: Row<'a, Msg> = row![].spacing(8).align_y(Alignment::Center);
                if let Some(keys) = &s.shortcut {
                    ctl = ctl.push(ui::kbd(t, keys.label(COMMAND)));
                }
                ctl = ctl.push(IconBtn::new("settings").small().on(Msg::Script(ScriptMsg::Edit(p.id.clone(), Some(s.id.clone())))).el(t, format!("Edit {}", s.name), None, Position::Top));
                let command = crate::chat::clip_chars(&s.command.split_whitespace().collect::<Vec<_>>().join(" "), 80);
                rows.push(ui::setting(t, s.title(), format!("{} · {command}", p.name), ctl));
            }
        }
        if rows.is_empty() {
            rows.push(ui::setting(t, "No actions configured", "Add one from the thread details card: a command that runs in the project's folder.", space()));
        }
        rows
    }

    /// The dialog that adds or edits an action.
    pub fn script_overlay<'a>(&'a self, t: Tokens, e: &'a Editing) -> El<'a> {
        let on = |m: ScriptMsg| Msg::Script(m);
        let close = || on(ScriptMsg::Close);
        let backdrop = ui::behind(close());
        if e.doubt {
            let buttons = vec![ui::btn("Cancel").on(on(ScriptMsg::Doubt(false))).el(t), ui::btn("Delete action").danger().on(on(ScriptMsg::Delete)).el(t)];
            let ask = ui::dialog(t, 420.0, format!("Delete action “{}”?", e.name.trim()), "This action cannot be undone.", None, buttons);
            return stack![backdrop, container(ask).center(Length::Fill)].into();
        }

        let title = |words: &'static str| text(words).size(t.s(14.0)).font(uifont::medium()).color(t.foreground);
        let note = |words: &'static str| text(words).size(t.s(12.0)).line_height(1.4).color(t.muted_foreground);
        let field = |hint: &'static str, value: &'a str, msg: fn(String) -> ScriptMsg, id: Option<&'static str>| {
            crate::fields::input(hint, value, move |v| Msg::Script(msg(v)), move |i| {
                let i = i.font(uifont::current()).size(t.s(14.0)).padding([7, 10]).width(Length::Fill).on_submit(Msg::Script(ScriptMsg::Save)).style(move |_, s| ui::field_style(t, s));
                if let Some(id) = id { i.id(id) } else { i }
            })
        };

        // The name, with the picture before it; a click on that lists the pictures.
        let picture = ui::btn("").icon(e.icon.glyph()).large().on(on(ScriptMsg::Icons)).el(t);
        let picture = ui::tip(t, picture, "Choose icon", None, Position::Top);
        let mut name = column![title("Name"), row![picture, field("Test", &e.name, ScriptMsg::Name, Some(NAME_ID))].spacing(8).align_y(Alignment::Center)].spacing(6);
        if e.icons {
            let tile = |i: Icon| -> El<'a> {
                let picked = i == e.icon;
                let ink = if picked { t.foreground } else { t.muted_foreground };
                let face = column![icon(i.glyph(), t.s(16.0), ink), text(i.label()).size(t.s(12.0)).color(t.foreground)].spacing(6).align_x(Alignment::Center);
                let b = button(container(face).center_x(Length::Fill).padding([8, 4])).padding(0).width(Length::Fill).on_press(on(ScriptMsg::Icon(i))).style(|_, _| button::Style::default());
                let (bg, edge) = if picked { (fade(t.primary, 0.12), fade(t.primary, 0.7)) } else { (fade(t.foreground, 0.03), t.border) };
                crate::anim::hover(b, t.accent, 8.0).base(bg, Some(edge), iced::Shadow::default()).into()
            };
            for three in Icon::ALL.chunks(3) {
                name = name.push(Row::with_children(three.iter().map(|i| tile(*i))).spacing(8));
            }
        }

        // The shortcut: a field that takes keys instead of text.
        let (says, ink) = match (&e.shortcut, e.listening) {
            (_, true) => ("Press shortcut…".to_owned(), t.foreground),
            (Some(keys), _) => (keys.label(COMMAND), t.foreground),
            (None, _) => ("Press shortcut".to_owned(), fade(t.muted_foreground, 0.8)),
        };
        let lit = e.listening;
        let keys = button(container(text(says).size(t.s(14.0)).color(ink)).center_y(t.s(32.0)).padding([0, 10]).width(Length::Fill)).padding(0).width(Length::Fill).on_press(on(ScriptMsg::Listen(!lit))).style(move |_, _| {
            let bg = if t.dark { Color { a: 0.035, ..Color::WHITE } } else { t.card };
            let edge = crate::theme::edge(bg, if lit { fade(t.primary_text, 0.75) } else { t.input });
            button::Style { background: Some(Background::Color(bg)), border: Border { color: edge, width: 1.0, radius: ui::RADIUS.into() }, ..Default::default() }
        });
        let mut keys = row![keys].spacing(8).align_y(Alignment::Center);
        if e.shortcut.is_some() {
            keys = keys.push(IconBtn::new("x").on(on(ScriptMsg::ClearKeys)).el(t, "Remove the shortcut", None, Position::Top));
        }
        let keys = column![title("Keybinding"), keys, note("Click, then press the keys. The shortcut works while this project is open.")].spacing(6);

        let act = |a| Msg::Script(ScriptMsg::Command(a));
        let command = text_editor(&e.command)
            .font(uifont::code_font())
            .placeholder("bun test")
            .on_action(act)
            .height(Length::Shrink)
            .min_height(t.s(60.0))
            .max_height(t.s(140.0))
            .size(t.s(13.0))
            .padding([8, 10])
            .style(move |_, status| ui::editor_style(t, status));
        let command = column![title("Command"), crate::fields::editor(command, "script-command", &e.command, act)].spacing(6);
        let url = column![title("Preview URL (optional)"), field("http://localhost:5173", &e.url, ScriptMsg::Url, None), note("Opens in your browser once it answers, when this action runs.")].spacing(6);

        let choice = |words: &'static str, value: bool, free: bool, msg: fn(bool) -> ScriptMsg| -> El<'a> {
            let k = if free { 1.0 } else { 0.5 };
            let switch = ui::toggle(t, value && free, move |v| if free { Msg::Script(msg(v)) } else { Msg::Nothing });
            let line = row![text(words).size(t.s(14.0)).color(fade(t.foreground, k)).width(Length::Fill), switch].spacing(12).align_y(Alignment::Center);
            container(line).padding([8, 12]).width(Length::Fill).style(move |_| surface(if t.dark { Color { a: 0.035, ..Color::WHITE } } else { Color::TRANSPARENT }, if t.dark { Color::TRANSPARENT } else { t.border }, 8.0)).into()
        };
        let mut fields = column![
            name,
            keys,
            command,
            url,
            choice("Run automatically on worktree creation", e.setup, true, ScriptMsg::Setup),
            choice("Wait for it to finish before the agent starts", e.wait, e.setup, ScriptMsg::Wait),
            choice("Open preview automatically when this action runs", e.open_url, !e.url.trim().is_empty(), ScriptMsg::OpenUrl),
        ]
        .spacing(16)
        .width(Length::Fill);
        if let Some(why) = &e.trouble {
            fields = fields.push(text(why.as_str()).size(t.s(13.0)).color(t.error));
        }

        let editing = e.id.is_some();
        let head = column![
            text(if editing { "Edit Action" } else { "Add Action" }).size(t.s(17.0)).font(uifont::semibold()).color(t.foreground),
            text("Actions are commands of this project that you can run from the thread details card or with a shortcut.").size(t.s(13.0)).line_height(1.45).color(t.muted_foreground),
        ]
        .spacing(6);
        let mut foot = row![].spacing(8).align_y(Alignment::Center).width(Length::Fill);
        if editing {
            foot = foot.push(ui::btn("Delete").ink(t.error).on(on(ScriptMsg::Doubt(true))).el(t));
        }
        let foot = foot
            .push(space::horizontal())
            .push(ui::btn("Cancel").on(close()).el(t))
            .push(ui::btn(if editing { "Save changes" } else { "Save action" }).primary().on(on(ScriptMsg::Save)).el(t));

        let middle = crate::view::smooth_fit(t, container(fields).padding(Padding { right: 10.0, left: 1.0, top: 1.0, bottom: 1.0 }), 72);
        let height = (self.window.height - 40.0).max(240.0);
        let body = column![head, container(middle).max_height(height - t.s(170.0)), foot].spacing(18);
        let width = t.s(512.0).min(self.window.width - 32.0).max(300.0);
        let card = container(body).padding(20).width(width).max_height(height).style(ui::dialog_style(t));
        let card = crate::winter::frost(card, ui::DIALOG_RADIUS);
        stack![backdrop, container(crate::anim::reveal(solid(card), t.card, ui::DIALOG_RADIUS).pop()).center(Length::Fill)].into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(id: &str, name: &str) -> Script {
        Script { id: id.into(), name: name.into(), command: "x".into(), ..Default::default() }
    }

    #[test]
    fn a_saved_action_keeps_its_id_and_place() {
        let mut all = vec![script("dev", "Dev"), script("test", "Test")];
        put(&mut all, Some("dev"), script("", "Serve"));
        put(&mut all, None, script("", "Test"));
        // One that was deleted while its dialog was open comes back as a new one.
        put(&mut all, Some("gone"), script("", "Build"));
        assert_eq!(all.iter().map(|s| (s.id.as_str(), s.name.as_str())).collect::<Vec<_>>(), [("dev", "Serve"), ("test", "Test"), ("test-2", "Test"), ("build", "Build")]);
    }

    #[test]
    fn one_action_sets_worktrees_up() {
        let setup = |id: &str| Script { setup: true, wait: true, ..script(id, id) };
        let mut all = vec![setup("install"), script("dev", "Dev")];
        put(&mut all, Some("dev"), setup(""));
        assert_eq!(all.iter().map(|s| (s.id.as_str(), s.setup, s.wait)).collect::<Vec<_>>(), [("install", false, false), ("dev", true, true)]);
        put(&mut all, Some("install"), script("", "Install"));
        assert!(all[1].setup, "another one that is not for it leaves it be");
    }

    #[test]
    fn a_shortcut_belongs_to_one_action() {
        let keys = Combo::of("t", true, true, false);
        let mut all = vec![script("dev", "Dev"), script("test", "Test")];
        all[1].shortcut = Some(keys.clone());
        assert_eq!(holder(&all, &keys, None).map(|s| s.id.as_str()), Some("test"));
        assert_eq!(holder(&all, &keys, Some("test")), None, "its own is no clash");
        assert_eq!(holder(&all, &Combo::of("t", true, false, false), None), None);
    }
}
