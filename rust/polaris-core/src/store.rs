use crate::left_out::{self, LeftOut};
use crate::lineage::{Handoff, Who};
use crate::model::*;
use crate::saving;
use anyhow::{Context, Result};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Polaris's data folder: `$POLARIS_HOME`, else `~/.polaris`.
pub fn home_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("POLARIS_HOME") {
        // The programs that get paths in it start in another folder.
        return std::path::absolute(&p).unwrap_or_else(|_| p.into());
    }
    crate::platform::home().join(".polaris")
}

/// Creates `dir` (and parents) readable only by the owner. State holds whole
/// conversations, so other local users get no access. An existing folder is
/// left as it is.
pub fn private_dir(dir: &Path) -> std::io::Result<()> {
    #[allow(unused_mut)]
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    // On Windows the user's profile is already closed to other users.
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Deletes a folder. What a program had open until a moment ago can be in the way a little longer.
pub(crate) fn remove_dir(dir: &Path) -> std::io::Result<()> {
    for _ in 0..20 {
        if std::fs::remove_dir_all(dir).is_ok() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    std::fs::remove_dir_all(dir)
}

/// Writes a file readable only by the owner (0600), replacing any old copy.
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let _ = std::fs::remove_file(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut f = options.open(path)?;
    f.write_all(bytes)
}

/// All state lives in one JSON file, written atomically and in the background (`saving.rs`).
pub struct Store {
    path: Place,
    pub state: State,
    left_out: Arc<LeftOut>,
    /// Several changes are made in a row: whether there is something to save after them.
    held: Cell<Option<bool>>,
}

/// The file. Whoever lets go of a store finds the last state in it.
struct Place(PathBuf);

impl Drop for Place {
    fn drop(&mut self) {
        let _ = saving::written(&self.0);
    }
}

impl Store {
    pub fn open_default() -> Result<Self> {
        Self::open(home_dir().join("rust-state.json"))
    }

    pub fn open(path: PathBuf) -> Result<Self> {
        // What this program is still writing there. Whoever saved hears what went wrong.
        saving::idle(&path);
        let (state, left_out) = match std::fs::read_to_string(&path) {
            Ok(text) => left_out::read(&text).with_context(|| format!("{} is not valid state", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let store = Self { path: Place(path), state, left_out: Arc::new(left_out), held: Cell::default() };
        store.note_isolation();
        Ok(store)
    }

    /// What the file holds that this version cannot read, in words. It is not in `state`, and stays
    /// in the file.
    pub fn left_out(&self) -> Option<String> {
        self.left_out.in_words()
    }

    /// Tells [`crate::sandbox`] which folders on this computer agents work isolated in.
    fn note_isolation(&self) {
        let local = || self.state.projects.iter().filter(|p| p.remote.is_none());
        let of: HashMap<&str, bool> = local().map(|p| (p.id.as_str(), p.isolated)).collect();
        let worktrees = self.state.threads.iter().filter_map(|t| Some((t.worktree.as_ref()?.path.as_path(), *of.get(t.project_id.as_str())?)));
        let mut folders: HashMap<&Path, bool> = HashMap::new();
        for (dir, isolated) in local().map(|p| (p.path.as_path(), p.isolated)).chain(worktrees) {
            *folders.entry(dir).or_default() |= isolated;
        }
        for (dir, isolated) in folders {
            // Agents do not run where it is refused.
            crate::sandbox::set_isolated(dir, isolated && crate::sandbox::check_folder(dir).is_ok());
        }
    }

    /// What is changed from here on is saved at once, by [`Store::release`].
    pub fn hold(&self) {
        self.held.set(Some(false));
    }

    pub fn release(&self) -> Result<()> {
        if self.held.take() == Some(true) { self.save() } else { Ok(()) }
    }

    /// What there is now gets written in the background. An error is one of an earlier state that
    /// could not be written, or of its folder.
    pub fn save(&self) -> Result<()> {
        if self.held.get().is_some() {
            self.held.set(Some(true));
            return Ok(());
        }
        let earlier = self.trouble();
        self.hand_over()?;
        earlier
    }

    /// Saves, and comes back once it is on the disk: around what cannot be undone.
    pub fn save_now(&self) -> Result<()> {
        self.hand_over()?;
        saving::written(&self.path.0)
    }

    fn hand_over(&self) -> Result<()> {
        self.note_isolation();
        if let Some(dir) = self.path.0.parent() {
            private_dir(dir)?;
        }
        saving::hand_over(&self.path.0, self.state.clone(), self.left_out.clone());
        Ok(())
    }

    /// What went wrong when the state was written, once.
    pub fn trouble(&self) -> Result<()> {
        saving::trouble(&self.path.0)
    }

    pub fn add_project(&mut self, path: &Path) -> Result<String> {
        let id = self.put_project(path)?;
        self.save()?;
        Ok(id)
    }

    /// `add_project` without saving, for adding several.
    pub(crate) fn put_project(&mut self, path: &Path) -> Result<String> {
        let path = path.canonicalize().with_context(|| format!("{}", path.display()))?;
        if let Some(existing) = self.state.projects.iter_mut().find(|p| p.path == path) {
            existing.hidden = false;
            return Ok(existing.id.clone());
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let id = new_id("project");
        self.state.projects.push(Project {
            id: id.clone(),
            name,
            path,
            hidden: false,
            isolated: self.state.settings.isolate_new_projects,
            remote: None,
            created_at: now_secs(),
            computer: false,
            roblox: false,
            scripts: vec![],
            last_script: None,
            pages: vec![],
        });
        Ok(id)
    }

    /// Moves a project's folder into `root` as `<name>-#<n>` and points Polaris at it there:
    /// the project, any other project inside that folder, and worktrees inside it. A rename,
    /// so nothing is copied and the folder must be on the same drive as `root`. Returns the
    /// new folder.
    pub fn move_project_into(&mut self, id: &str, root: &Path) -> Result<PathBuf> {
        let p = self.state.projects.iter().find(|p| p.id == id).context("no such project")?;
        anyhow::ensure!(p.remote.is_none() && !p.computer, "{} is not a folder on this computer", p.name);
        let old = p.path.clone();
        anyhow::ensure!(old.is_dir(), "{} is gone", old.display());
        std::fs::create_dir_all(root).with_context(|| format!("cannot create {}", root.display()))?;
        let root = root.canonicalize()?;
        let place = real(&old);
        anyhow::ensure!(!place.starts_with(&root), "{} is already in {}", p.name, root.display());
        anyhow::ensure!(!root.starts_with(&place), "{} holds the projects folder", p.name);
        let dest = crate::clone::numbered_dest(&root, &p.name)?;
        std::fs::rename(&old, &dest).map_err(|e| {
            if e.raw_os_error() == Some(18) {
                // EXDEV: another drive or file system.
                anyhow::anyhow!("{} is on another drive than {}: move it by hand", old.display(), root.display())
            } else {
                anyhow::anyhow!("cannot move {}: {e}", old.display())
            }
        })?;
        // A saved path may spell the folder another way than the project does (through a
        // link such as macOS's `/var`, or a short name on Windows), so when the spelling
        // differs the place it names is compared.
        let moved = |path: &mut PathBuf| {
            let rest = match path.strip_prefix(&old) {
                Ok(rest) => Some(rest.to_owned()),
                Err(_) => real(path).strip_prefix(&place).ok().map(Path::to_owned),
            };
            if let Some(rest) = rest {
                *path = if rest.as_os_str().is_empty() { dest.clone() } else { dest.join(rest) };
            }
        };
        for q in &mut self.state.projects {
            moved(&mut q.path);
            if q.id == id {
                q.name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            }
        }
        for t in &mut self.state.threads {
            if let Some(w) = &mut t.worktree {
                moved(&mut w.path);
            }
        }
        self.save_now()?;
        Ok(dest)
    }

    /// Wipes Polaris's data: the state (every setting, project, thread, doc, task and usage
    /// record) and what Polaris keeps beside it in its data folder (attachments, fonts,
    /// backgrounds and banners, SnapShots, the price list, the update checkout, the agents'
    /// worktrees, Orbie's preferences, the paired devices). With `keep_projects` the projects and their threads
    /// stay, with the attachments and worktrees they use. Only those names are removed,
    /// so a data folder shared with other files keeps them; project folders are never
    /// touched, and git forgets the removed worktrees (`git worktree prune`).
    pub fn wipe(&mut self, keep_projects: bool) -> Result<()> {
        let old = std::mem::take(&mut self.state);
        Arc::make_mut(&mut self.left_out).keep_only(if keep_projects { &["projects", "threads"] } else { &[] });
        if keep_projects {
            self.state.projects = old.projects.clone();
            (self.state.threads, self.state.pins) = (old.threads, old.pins);
            // What was looked at goes with what the sites left behind.
            self.state.projects.iter_mut().for_each(|p| p.pages.clear());
        }
        let Some(dir) = self.path.0.parent().map(Path::to_owned) else { return self.save() };
        // The file it is written to first is one of those that go.
        saving::idle(&self.path.0);
        let exe = std::env::current_exe().ok().and_then(|e| e.canonicalize().ok());
        let mut failed = vec![];
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let ours = matches!(name.as_str(), "attachments" | "fonts" | "model-prices.json" | "commands.json" | "source" | "worktrees" | "snapshots" | "star.preferences" | "link" | "browser" | "sounds" | "notifications.png" | "aside")
                || name.starts_with("banner-")
                || name.starts_with("background.")
                || name.ends_with(".json.tmp");
            let kept = keep_projects && matches!(name.as_str(), "attachments" | "worktrees");
            let path = entry.path();
            // Never the folder the running Polaris was started from (a build in `source`).
            let running = exe.as_ref().is_some_and(|e| path.canonicalize().is_ok_and(|p| e.starts_with(p)));
            if !ours || kept || running {
                continue;
            }
            let r = if entry.file_type().is_ok_and(|t| t.is_dir()) { remove_dir(&path) } else { std::fs::remove_file(&path) };
            if let Err(e) = r {
                failed.push(format!("{name}: {e}"));
            }
        }
        if !keep_projects {
            for p in old.projects.iter().filter(|p| p.remote.is_none() && p.path.join(".git").exists()) {
                // Through `git::command`: an isolated project's git runs in its sandbox.
                if let Ok(mut git) = crate::git::command(&p.path) {
                    let _ = git.args(["worktree", "prune"]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
                }
            }
        }
        self.save_now()?;
        anyhow::ensure!(failed.is_empty(), "Some data could not be removed: {}", failed.join("; "));
        Ok(())
    }

    pub fn add_remote_project(&mut self, host_id: &str, dir: &str) -> Result<String> {
        crate::remote::check_dir(dir)?;
        let dir = if dir.len() > 1 { dir.trim_end_matches('/') } else { dir };
        let at = RemoteDir { host_id: host_id.to_owned(), dir: dir.to_owned() };
        if let Some(existing) = self.state.projects.iter_mut().find(|p| p.remote.as_ref() == Some(&at)) {
            existing.hidden = false;
            let id = existing.id.clone();
            self.save()?;
            return Ok(id);
        }
        let name = dir.rsplit('/').next().filter(|n| !n.is_empty() && *n != "~").unwrap_or("remote").to_owned();
        let id = new_id("project");
        self.state.projects.push(Project {
            id: id.clone(),
            name,
            path: Path::new("/nonexistent/polaris-remote").join(&id),
            hidden: false,
            isolated: false,
            created_at: now_secs(),
            remote: Some(at),
            computer: false,
            roblox: false,
            scripts: vec![],
            last_script: None,
            pages: vec![],
        });
        self.save()?;
        Ok(id)
    }

    pub fn project_mut(&mut self, id: &str) -> Option<&mut Project> {
        self.state.projects.iter_mut().find(|p| p.id == id)
    }

    pub fn set_hidden(&mut self, id: &str, hidden: bool) -> Result<()> {
        if let Some(p) = self.project_mut(id) {
            p.hidden = hidden;
        }
        self.save()
    }

    pub fn set_sandbox(&mut self, id: &str, on: bool) -> Result<()> {
        if let Some(p) = self.project_mut(id) {
            if on {
                crate::sandbox::check_folder(&p.path)?;
            }
            p.isolated = on;
        }
        self.save()
    }

    pub fn rename_project(&mut self, id: &str, name: String) -> Result<()> {
        if let Some(p) = self.project_mut(id) {
            p.name = name;
        }
        self.save()
    }

    /// Removes the project and its threads from Polaris. Never touches files on disk.
    pub fn delete_project(&mut self, id: &str) -> Result<()> {
        self.state.projects.retain(|p| p.id != id);
        self.state.threads.retain(|t| t.project_id != id);
        self.state.drop_lost_pins();
        self.save()
    }

    /// The "Computer" project (your home folder), made the first time a computer thread is asked for.
    pub fn computer_project(&mut self) -> Result<String> {
        if let Some(p) = self.state.projects.iter_mut().find(|p| p.computer) {
            p.hidden = false;
            return Ok(p.id.clone());
        }
        let home = crate::platform::home();
        let id = new_id("project");
        self.state.projects.push(Project {
            id: id.clone(),
            name: "Computer".into(),
            path: home.canonicalize().unwrap_or(home),
            hidden: false,
            isolated: self.state.settings.isolate_new_projects,
            remote: None,
            created_at: now_secs(),
            computer: true,
            roblox: false,
            scripts: vec![],
            last_script: None,
            pages: vec![],
        });
        self.save()?;
        Ok(id)
    }

    pub fn add_thread(&mut self, project_id: &str, provider: ProviderKind) -> Result<String> {
        let id = new_id("thread");
        self.state.threads.push(Thread::new(id.clone(), project_id.to_owned(), provider, NEW_THREAD.into(), now_secs()));
        self.save()?;
        Ok(id)
    }

    pub fn thread_mut(&mut self, id: &str) -> Option<&mut Thread> {
        self.state.threads.iter_mut().find(|t| t.id == id)
    }

    /// Adds another agent to a thread (to its lead, when `thread_id` is itself an added one):
    /// a thread of its own in the same project, shown as a tab of the lead.
    pub fn add_agent(&mut self, thread_id: &str, provider: ProviderKind) -> Result<String> {
        let lead_id = self.state.lead_of(thread_id).to_owned();
        let lead = self.state.threads.iter().find(|t| t.id == lead_id).context("That thread no longer exists.")?;
        let mut t = Thread::new(new_id("thread"), lead.project_id.clone(), provider, lead.title.clone(), now_secs());
        t.access = lead.access;
        t.worktree = lead.worktree.clone();
        t.lead = Some(lead_id);
        let id = t.id.clone();
        self.state.threads.push(t);
        self.save()?;
        Ok(id)
    }

    /// "Fork from this response": a new thread that starts as `thread_id` stood at the end of the
    /// turn message `at` is part of. It has the same project, agent, settings and checkout and
    /// the messages up to there. Its agent goes on in a copy of the session that ends there
    /// (`marks.rs`), or starts one of its own and is told them with the first prompt
    /// (`context::carry`).
    pub fn fork_thread(&mut self, thread_id: &str, at: usize) -> Result<String> {
        let src = self.state.threads.iter().find(|t| t.id == thread_id).context("That thread no longer exists.")?;
        let end = crate::context::turn_end(&src.messages, at);
        let mut t = Thread::new(new_id("thread"), src.project_id.clone(), src.provider, format!("{} fork", src.title), now_secs());
        (t.model, t.effort, t.fast, t.access, t.worktree, t.plan_mode) = (src.model.clone(), src.effort.clone(), src.fast, src.access, src.worktree.clone(), src.plan_mode);
        *t.messages = src.messages[..end].to_vec();
        // The plans proposed up to there come along, each at its step. What became of the last
        // one stayed behind: here it waits again.
        t.plans = crate::plan::standing(&t.messages, &src.plans);
        t.answered = crate::questions::kept(&t.messages, &src.answered);
        // So does the summary the source began with: the fork's agent knows as much as its own.
        t.base = src.base.clone();
        t.seed = crate::context::join(t.base.as_deref(), Some(crate::context::carry(&src.title, &t.messages, &t.plans, &t.answered)));
        // And what forks of the source handed back up to there. The fork's agent was told none of
        // it. What another agent said there came along with the messages.
        t.handoffs = src.handoffs.iter().filter(|h| h.at < end).map(|h| Handoff { heard: h.from.is_none(), ..h.clone() }).collect();
        t.fork = Some(Fork { from: src.id.clone(), at: end, detached: false });
        t.marks = src.marks.iter().filter(|m| m.at < end).cloned().collect();
        // Both work with the same files, which the source has gone on with.
        let changed = src.messages[end..].iter().any(|m| matches!(m, Message::Changes { files } if !files.is_empty()));
        t.back = crate::marks::back(&t, changed);
        let id = t.id.clone();
        self.state.threads.push(t);
        self.save()?;
        Ok(id)
    }

    /// Hands what was said in a fork back to the thread it was made of, whose agent is told of
    /// it with the next prompt there. `running`: a turn runs in the fork. Returns that thread.
    pub fn merge_back(&mut self, fork_id: &str, running: bool) -> Result<String> {
        let all = &self.state.threads;
        let fork = all.iter().find(|t| t.id == fork_id).context("That thread no longer exists.")?;
        let source = fork.fork.as_ref().and_then(|f| all.iter().find(|t| t.id == f.from)).context("The conversation it was forked from no longer exists.")?;
        let new = crate::lineage::unmerged(source, fork, running).map_err(anyhow::Error::msg)?;
        let folder = |t: &Thread| match &t.worktree {
            Some(w) => Some(w.path.clone()),
            None => self.state.projects.iter().find(|p| p.id == t.project_id).map(|p| p.path.clone()),
        };
        let elsewhere = folder(fork).filter(|there| folder(source).as_ref() != Some(there));
        let text = crate::context::merged(&fork.title, &fork.messages[new.clone()], &fork.plans, &fork.answered, elsewhere.as_deref());
        let handoff = Handoff { from: Some(fork.id.clone()), at: source.messages.len(), upto: new.end, by: Who::of(fork), to: Who::of(source), text, heard: false };
        let id = source.id.clone();
        let t = self.thread_mut(&id).context("That thread no longer exists.")?;
        // One of this fork that was not told yet: this one holds all of it.
        t.handoffs.retain(|h| h.heard || h.from != handoff.from);
        t.handoffs.push(handoff);
        self.save()?;
        Ok(id)
    }

    /// "Edit from here": `thread_id` goes back to before the prompt at `at`, which began a turn.
    /// That prompt and everything after it leave the conversation, with the plans and subagents
    /// of those turns, and what the composer and the checkpoints need of them is handed back.
    /// The agent goes on in a copy of its session that ends there (`marks.rs`), or starts one of
    /// its own again and is told what was said up to there (`context::rewound`). `files_kept`: the
    /// files stay as they are.
    pub fn rewind_thread(&mut self, thread_id: &str, at: usize, files_kept: bool) -> Result<Rewound> {
        let t = self.thread_mut(thread_id).context("That thread no longer exists.")?;
        if !t.messages.get(at).is_some_and(Message::is_prompt) {
            // The Electron app's words (`waitForRevertedMessage`).
            anyhow::bail!("The message to rewind is no longer available.");
        }
        let gone = t.messages.split_off(at);
        t.plans = crate::plan::standing(&t.messages, &t.plans);
        t.answered = crate::questions::kept(&t.messages, &t.answered);
        let steps: std::collections::HashSet<&str> = t.messages.iter().filter_map(|m| if let Message::Tool { id, .. } = m { Some(id.as_str()) } else { None }).collect();
        t.subagents.retain(|s| steps.contains(s.id.as_str()));
        t.open_questions.retain(|q| steps.contains(q.id.as_str()));
        (t.session_id, t.context) = (None, None);
        t.seed = crate::context::join(t.base.as_deref(), crate::context::rewound(&t.messages, &t.plans, &t.answered, files_kept));
        // What was handed over before that point stays, and the new session is told of it again.
        t.handoffs.retain(|h| h.at <= at);
        t.handoffs.iter_mut().filter(|h| h.from.is_some()).for_each(|h| h.heard = false);
        crate::takeover::cut(t, files_kept);
        t.marks.retain(|m| m.at < at);
        t.back = crate::marks::back(t, files_kept).filter(|_| t.session_id.is_none());
        // What came along from another thread ends where this one now ends, at the latest.
        if let Some(fork) = &mut t.fork {
            fork.at = fork.at.min(at);
        }
        (t.unread, t.updated_at) = (false, now_secs());
        for other in &mut self.state.threads {
            // A fork made from a point that is gone has no place in this thread any more.
            if let Some(fork) = other.fork.as_mut().filter(|f| f.from == thread_id && f.at > at) {
                fork.detached = true;
            }
            // What is said from there on is new to the thread this one was merged into.
            for h in other.handoffs.iter_mut().filter(|h| h.from.as_deref() == Some(thread_id)) {
                h.upto = h.upto.min(at);
            }
        }
        self.save()?;
        let sent = gone.iter().filter_map(Message::began).collect();
        match gone.into_iter().next() {
            Some(Message::User { text, attachments, at, .. }) => Ok(Rewound { text, attachments, at, sent }),
            _ => unreachable!("the message at `at` began a turn"),
        }
    }

    /// Deletes a thread, with the agents added to it.
    pub fn delete_thread(&mut self, id: &str) -> Result<()> {
        self.state.threads.retain(|t| t.id != id && t.lead.as_deref() != Some(id));
        self.state.drop_lost_pins();
        self.save()
    }
}

/// What "Edit from here" took out of a thread (`Store::rewind_thread`).
#[derive(Clone, Debug)]
pub struct Rewound {
    /// The prompt the thread went back to before. Its words and files return to the composer.
    pub text: String,
    pub attachments: Vec<crate::attachment::Attachment>,
    /// When that prompt was sent: the name of the checkpoint taken as its turn began.
    pub at: Option<u64>,
    /// When each prompt that is gone was sent (those that began a turn): their checkpoints
    /// can go.
    pub sent: Vec<u64>,
}

/// `path` as the file system spells it: the deepest part of it that exists is resolved
/// (links followed, and on Windows the long names), and the rest is attached as written.
/// Two spellings of one place then compare equal, also for a path that is gone.
pub(crate) fn real(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        if let Ok(found) = at.canonicalize() {
            return rest.iter().rev().fold(found, |p, part| p.join(part));
        }
        match (at.parent(), at.file_name()) {
            (Some(up), Some(name)) => {
                rest.push(name.to_owned());
                at = up;
            }
            _ => return path.to_owned(),
        }
    }
}

impl Store {
    pub fn add_doc(&mut self) -> Result<String> {
        let id = new_id("doc");
        self.state.docs.push(Doc { id: id.clone(), title: "Untitled".into(), text: String::new(), updated_at: now_secs() });
        self.save()?;
        Ok(id)
    }

    pub fn doc_mut(&mut self, id: &str) -> Option<&mut Doc> {
        self.state.docs.iter_mut().find(|d| d.id == id)
    }

    pub fn delete_doc(&mut self, id: &str) -> Result<()> {
        self.state.docs.retain(|d| d.id != id);
        self.save()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("polaris-test-{name}-{}", new_id("x")));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn hide_delete_and_persist() {
        let dir = tmp("store");
        let proj = tmp("proj");
        let mut s = Store::open(dir.join("s.json")).unwrap();
        let id = s.add_project(&proj).unwrap();
        let t = s.add_thread(&id, ProviderKind::Claude).unwrap();
        assert_eq!(s.add_project(&proj).unwrap(), id, "same path is not duplicated");

        s.set_hidden(&id, true).unwrap();
        let s2 = Store::open(dir.join("s.json")).unwrap();
        assert!(s2.state.projects[0].hidden);
        assert_eq!(s2.state.threads.len(), 1);

        // Adding a hidden project again brings it back.
        s.add_project(&proj).unwrap();
        assert!(!s.state.projects[0].hidden);

        s.delete_project(&id).unwrap();
        assert!(s.state.projects.is_empty() && s.state.threads.is_empty());
        assert!(s.thread_mut(&t).is_none());
        assert!(proj.exists(), "deleting never touches the folder");
    }

    #[test]
    fn a_thread_forks_at_the_end_of_a_turn() {
        let dir = tmp("fork");
        let proj = tmp("fork-proj");
        let mut s = Store::open(dir.join("s.json")).unwrap();
        let p = s.add_project(&proj).unwrap();
        let src = s.add_thread(&p, ProviderKind::Codex).unwrap();
        let user = |text: &str| Message::User { text: text.into(), attachments: vec![], at: None, steer: false };
        let reply = |text: &str| Message::Assistant { text: text.into(), at: None };
        {
            let t = s.thread_mut(&src).unwrap();
            t.title = "Login form".into();
            (t.model, t.effort, t.session_id) = (Some("gpt-5.4".into()), Some("high".into()), Some("sess-1".into()));
            *t.messages = vec![user("fix it"), reply("fixed"), Message::Worked { secs: 3, stopped: false }, user("and the test"), reply("done")];
        }
        let fork = s.fork_thread(&src, 1).unwrap();
        let source = s.state.threads.iter().find(|t| t.id == src).unwrap().clone();
        let t = s.state.threads.iter().find(|t| t.id == fork).unwrap().clone();
        let json = |m: &[Message]| serde_json::to_string(m).unwrap();
        assert_eq!(json(&t.messages), json(&source.messages[..3]), "the first turn, its Worked line included");
        assert_eq!((t.title.as_str(), t.project_id.as_str(), t.provider), ("Login form fork", p.as_str(), ProviderKind::Codex));
        assert_eq!((t.model.as_deref(), t.effort.as_deref()), (Some("gpt-5.4"), Some("high")), "same model and reasoning");
        assert_eq!(t.fork, Some(Fork { from: src.clone(), at: 3, detached: false }));
        assert_eq!(t.session_id, None, "a session of its own");
        assert!(t.seed.as_deref().is_some_and(|c| c.contains("User: fix it") && c.contains("Assistant: fixed") && !c.contains("and the test")), "told what came along, no more");
        assert_eq!(source.messages.len(), 5, "the source is left as it was");
        // Kept across a restart, and a thread that never forked writes nothing about it.
        let again = Store::open(dir.join("s.json")).unwrap();
        assert_eq!(again.state.threads.iter().find(|t| t.id == fork).unwrap().fork, Some(Fork { from: src.clone(), at: 3, detached: false }));
        s.save_now().unwrap();
        let raw = std::fs::read_to_string(dir.join("s.json")).unwrap();
        assert_eq!(raw.matches("\"fork\"").count(), 1, "only the fork has the field");
        assert!(s.fork_thread("thread-gone", 0).is_err());
    }

    #[test]
    fn a_fork_takes_along_the_plans_proposed_up_to_there() {
        let dir = tmp("fork-plans");
        let proj = tmp("fork-plans-proj");
        let mut s = Store::open(dir.join("s.json")).unwrap();
        let p = s.add_project(&proj).unwrap();
        let src = s.add_thread(&p, ProviderKind::Claude).unwrap();
        let user = |text: &str| Message::User { text: text.into(), attachments: vec![], at: None, steer: false };
        let step = |id: &str| Message::Tool { id: id.into(), name: "ExitPlanMode".into(), summary: String::new(), output: Some(String::new()), is_error: false };
        {
            let t = s.thread_mut(&src).unwrap();
            *t.messages = vec![user("plan it"), step("a"), Message::Worked { secs: 2, stopped: false }, user("again"), step("b")];
            t.propose("a", "# First".into());
            t.propose("b", "# Second".into());
        }
        s.save().unwrap();
        let fork = s.fork_thread(&src, 1).unwrap();
        let t = s.state.threads.iter().find(|t| t.id == fork).unwrap();
        // The second plan stayed behind, so the first one waits for an answer again.
        assert_eq!(t.plans, [Plan { id: "a".into(), markdown: "# First".into(), status: PlanStatus::Active, unfinished: false }]);
        // Saved with the thread, and read back.
        let again = Store::open(dir.join("s.json")).unwrap();
        let source = again.state.threads.iter().find(|t| t.id == src).unwrap();
        assert_eq!(source.plans.iter().map(|p| (p.id.as_str(), p.status)).collect::<Vec<_>>(), [("a", PlanStatus::Superseded), ("b", PlanStatus::Active)]);
        assert_eq!(source.open_plan().map(|p| p.markdown.as_str()), Some("# Second"));
    }

    #[test]
    fn a_thread_goes_back_to_before_a_prompt() {
        let dir = tmp("rewind");
        let proj = tmp("rewind-proj");
        let mut s = Store::open(dir.join("s.json")).unwrap();
        let p = s.add_project(&proj).unwrap();
        let id = s.add_thread(&p, ProviderKind::Claude).unwrap();
        let user = |text: &str, at: u64, steer: bool| Message::User { text: text.into(), attachments: vec![], at: Some(at), steer };
        let reply = |text: &str| Message::Assistant { text: text.into(), at: None };
        let step = |id: &str, name: &str| Message::Tool { id: id.into(), name: name.into(), summary: String::new(), output: None, is_error: false };
        let file = crate::attachment::Attachment { path: proj.join("shot.png"), name: "shot.png".into(), mime: "image/png".into(), bytes: 0 };
        let sub = |id: &str| -> Subagent { serde_json::from_value(serde_json::json!({ "id": id, "title": "Look around" })).unwrap() };
        {
            let t = s.thread_mut(&id).unwrap();
            t.session_id = Some("sess-1".into());
            t.unread = true;
            *t.messages = vec![
                user("fix the form", 100, false),
                step("s1", "Task"),
                step("p1", "ExitPlanMode"),
                reply("Here is the plan."),
                Message::Worked { secs: 3, stopped: false },
                Message::User { text: "carry it out".into(), attachments: vec![file.clone()], at: Some(200), steer: false },
                step("s2", "Task"),
                user("and faster", 250, true),
                reply("Done."),
                user("now the tests", 300, false),
                reply("Tests pass."),
            ];
            // Then the agent went on by itself.
            let notice = crate::background::notice(&t.messages, &[], 360);
            t.messages.push(notice);
            t.subagents = vec![sub("s1"), sub("s2")];
            // Two steps left a question open, one in each of the first two turns.
            t.open_questions = ["s1", "s2"].map(|id| crate::questions::Open { id: id.into(), questions: vec![] }).into();
            t.propose("p1", "# Plan".into());
            t.carried_out("p1");
        }
        // Two forks of it: one made after the first turn, one after the second.
        let early = s.fork_thread(&id, 3).unwrap();
        let late = s.fork_thread(&id, 8).unwrap();
        let fork_of = |s: &Store, id: &str| s.state.threads.iter().find(|t| t.id == id).unwrap().fork.clone().unwrap();
        assert_eq!((fork_of(&s, &early).at, fork_of(&s, &late).at), (5, 9));
        assert!(s.state.threads.iter().all(|t| t.id == id || t.open_questions.is_empty()), "a question is answered where it was put");

        // Only a prompt that began a turn can be gone back to.
        for at in [3, 7, 11, 99] {
            assert_eq!(s.rewind_thread(&id, at, true).unwrap_err().to_string(), "The message to rewind is no longer available.");
        }
        assert!(s.rewind_thread("thread-gone", 0, true).is_err());

        let back = s.rewind_thread(&id, 5, true).unwrap();
        assert_eq!((back.text.as_str(), back.attachments.len(), back.at), ("carry it out", 1, Some(200)), "the prompt returns with its files");
        assert_eq!(back.sent, [200, 300, 360], "when the turns began that are gone; the prompt that steered began none");
        let t = s.state.threads.iter().find(|t| t.id == id).unwrap().clone();
        assert_eq!(t.messages.len(), 5);
        assert_eq!((t.session_id.as_deref(), t.unread), (None, false), "a session of its own again");
        let seed = t.seed.clone().unwrap();
        assert!(seed.starts_with("This chat went back to an earlier point:") && seed.contains("The files were left as they are now"), "{seed}");
        assert!(seed.contains("User: fix the form") && seed.contains("Here is the plan.") && !seed.contains("carry it out") && !seed.contains("Tests pass"), "{seed}");
        assert_eq!(t.subagents.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["s1"], "the subagents of the turns that are gone went with them");
        assert_eq!(t.open_questions.iter().map(|q| q.id.as_str()).collect::<Vec<_>>(), ["s1"], "and so did their questions");
        assert_eq!(t.plans.iter().map(|p| p.status).collect::<Vec<_>>(), [PlanStatus::Active], "the plan waits for the user's word again");
        // The fork made before that point keeps its mark here; the later one has none any more.
        assert_eq!((fork_of(&s, &early).detached, fork_of(&s, &late).detached), (false, true));
        // Saved, and a thread that never went back writes nothing new.
        s.save_now().unwrap();
        let raw = std::fs::read_to_string(dir.join("s.json")).unwrap();
        assert_eq!((raw.matches("\"detached\"").count(), raw.matches("\"base\"").count()), (1, 0));

        // With the files put back the agent is not warned of them. A chat that began with a
        // summary is told it again, also when nothing of the chat itself is left.
        s.thread_mut(&id).unwrap().base = Some("Context from an earlier chat.".into());
        s.thread_mut(&id).unwrap().messages.push(user("again", 400, false));
        assert_eq!(s.rewind_thread(&id, 5, false).unwrap().sent, [400]);
        let seed = s.state.threads.iter().find(|t| t.id == id).unwrap().seed.clone().unwrap();
        assert!(seed.starts_with("Context from an earlier chat.\n---\nThis chat went back") && !seed.contains("The files were left"), "{seed}");
        assert_eq!(s.rewind_thread(&id, 0, true).unwrap().text, "fix the form");
        let t = s.state.threads.iter().find(|t| t.id == id).unwrap();
        assert_eq!((t.messages.len(), t.seed.as_deref(), t.plans.len(), t.subagents.len()), (0, Some("Context from an earlier chat."), 0, 0));
        assert!(fork_of(&s, &early).detached, "and the first fork's point is gone now too");

        // A fork that goes back to before the point it was made at begins where it now ends.
        let end = s.state.threads.iter().find(|t| t.id == late).unwrap().messages.len();
        assert_eq!(end, 9);
        s.rewind_thread(&late, 5, true).unwrap();
        assert_eq!(fork_of(&s, &late).at, 5);
    }

    #[test]
    fn a_fork_is_merged_back_into_the_thread_it_came_from() {
        let dir = tmp("merge");
        let proj = tmp("merge-proj");
        let mut s = Store::open(dir.join("s.json")).unwrap();
        let p = s.add_project(&proj).unwrap();
        let src = s.add_thread(&p, ProviderKind::Claude).unwrap();
        let user = |text: &str, at: u64| Message::User { text: text.into(), attachments: vec![], at: Some(at), steer: false };
        let reply = |text: &str| Message::Assistant { text: text.into(), at: None };
        let of = |s: &Store, id: &str| s.state.threads.iter().find(|t| t.id == id).unwrap().clone();
        *s.thread_mut(&src).unwrap().messages = vec![user("fix it", 1), reply("fixed"), user("and the test", 2), reply("done")];
        s.thread_mut(&src).unwrap().model = Some("claude-opus-5-6".into());
        let fork = s.fork_thread(&src, 1).unwrap();
        assert_eq!(s.merge_back(&fork, false).unwrap_err().to_string(), crate::lineage::NO_RUN, "nothing was said in it yet");
        assert!(s.merge_back(&src, false).is_err(), "it is no fork");
        s.thread_mut(&fork).unwrap().messages.extend([user("with dayjs", 3), reply("dayjs is in")]);
        s.thread_mut(&fork).unwrap().model = Some("claude-haiku-5-5".into());
        assert!(s.merge_back(&fork, true).is_err(), "a turn runs in it");

        assert_eq!(s.merge_back(&fork, false).unwrap(), src);
        let t = of(&s, &src);
        assert_eq!((t.messages.len(), t.handoffs.len()), (4, 1), "nothing is added to what was said there");
        let h = &t.handoffs[0];
        assert_eq!((h.from.as_deref(), h.at, h.upto, h.heard), (Some(fork.as_str()), 4, 4, false));
        assert_eq!((h.by.model.as_deref(), h.to.model.as_deref()), (Some("claude-haiku-5-5"), Some("claude-opus-5-6")));
        assert!(h.text.contains("User: with dayjs") && h.text.contains("Assistant: dayjs is in") && !h.text.contains("fix it") && !h.text.contains("another folder"), "{}", h.text);
        assert_eq!(s.merge_back(&fork, false).unwrap_err().to_string(), crate::lineage::ALL_MERGED);

        // More of it before the next prompt: one handoff with both. After it, the new part alone.
        s.thread_mut(&fork).unwrap().messages.extend([user("faster", 4), reply("it is")]);
        s.merge_back(&fork, false).unwrap();
        let t = of(&s, &src);
        assert!(t.handoffs.len() == 1 && t.handoffs[0].text.contains("with dayjs") && t.handoffs[0].text.contains("faster"));
        s.thread_mut(&src).unwrap().messages.extend([user("take that", 5), reply("taken")]);
        crate::lineage::heard(s.thread_mut(&src).unwrap());
        s.thread_mut(&fork).unwrap().messages.extend([user("smaller", 6), reply("that too")]);
        // It has a checkout of its own by now.
        s.thread_mut(&fork).unwrap().worktree = Some(WorktreeRef { path: proj.join("tree"), branch: "dayjs".into(), base: None });
        s.merge_back(&fork, false).unwrap();
        let t = of(&s, &src);
        assert_eq!(t.handoffs.iter().map(|h| (h.at, h.upto, h.heard)).collect::<Vec<_>>(), [(4, 6, true), (6, 8, false)]);
        assert!(t.handoffs[1].text.contains("smaller") && !t.handoffs[1].text.contains("faster") && t.handoffs[1].text.contains("another folder"), "{}", t.handoffs[1].text);

        // A fork made after the merge knows of it. One made before it does not.
        let (late, early) = (s.fork_thread(&src, 5).unwrap(), s.fork_thread(&src, 1).unwrap());
        assert_eq!(of(&s, &late).handoffs.iter().map(|h| (h.at, h.heard)).collect::<Vec<_>>(), [(4, false)]);
        assert!(of(&s, &early).handoffs.is_empty());

        // The fork goes back: what is said in it from there on is new again.
        s.rewind_thread(&fork, 6, true).unwrap();
        assert_eq!(of(&s, &src).handoffs.iter().map(|h| h.upto).collect::<Vec<_>>(), [6, 6]);
        // The thread itself goes back to before the prompt that told of the first merge: that
        // one is told again, the later one is gone with what it stood after.
        s.rewind_thread(&src, 4, true).unwrap();
        assert_eq!(of(&s, &src).handoffs.iter().map(|h| (h.at, h.heard)).collect::<Vec<_>>(), [(4, false)]);
        s.rewind_thread(&src, 2, true).unwrap();
        assert!(of(&s, &src).handoffs.is_empty());
        // Kept across a restart, and a thread without one writes nothing about it.
        s.save_now().unwrap();
        let raw = std::fs::read_to_string(dir.join("s.json")).unwrap();
        assert_eq!(raw.matches("\"handoffs\"").count(), 1, "only the late fork has the field");
        s.merge_back(&fork, false).unwrap();
        assert_eq!(of(&Store::open(dir.join("s.json")).unwrap(), &src).handoffs, of(&s, &src).handoffs);
    }

    #[test]
    fn a_thread_that_changed_hands_forks_and_goes_back() {
        use crate::{lineage::heard, takeover};
        let dir = tmp("hands");
        let proj = tmp("hands-proj");
        let mut s = Store::open(dir.join("s.json")).unwrap();
        let p = s.add_project(&proj).unwrap();
        let id = s.add_thread(&p, ProviderKind::Claude).unwrap();
        let user = |text: &str, at: u64| Message::User { text: text.into(), attachments: vec![], at: Some(at), steer: false };
        let reply = |text: &str| Message::Assistant { text: text.into(), at: None };
        let of = |s: &Store, id: &str| s.state.threads.iter().find(|t| t.id == id).unwrap().clone();
        let t = s.thread_mut(&id).unwrap();
        let claude = Who::of(t);
        (t.messages, t.session_id) = (vec![user("fix it", 1), reply("fixed")].into(), Some("c1".into()));
        takeover::give(t, Who { provider: ProviderKind::Codex, model: None }, false);
        takeover::take_over(t);
        t.messages.push(user("and the test", 2));
        (t.session_id, t.seed) = (Some("x1".into()), None);
        heard(t);
        t.messages.push(reply("done"));

        // A fork is told all of it once, whoever said it, and has no session of either agent.
        let fork = s.fork_thread(&id, 3).unwrap();
        let t = of(&s, &fork);
        assert_eq!((t.provider, t.session_id.as_deref(), t.parts.len(), t.handoffs.len(), takeover::given(&t)), (ProviderKind::Codex, None, 0, 1, false));
        assert!(t.seed.as_deref().is_some_and(|s| s.contains("fix it") && s.contains("and the test")));

        // Back to the prompt that went to Codex: Codex begins anew, Claude would just go on.
        s.rewind_thread(&id, 2, false).unwrap();
        let t = of(&s, &id);
        assert_eq!((t.provider, t.session_id.as_deref(), t.parts.len()), (ProviderKind::Codex, None, 1));
        assert_eq!(t.handoffs.iter().map(|h| (h.at, h.heard)).collect::<Vec<_>>(), [(2, true)]);
        assert!(t.seed.as_deref().is_some_and(|s| s.contains("fix it") && !s.contains("and the test")));
        assert_eq!(t.back, None, "the turn it goes back to was Claude's");
        takeover::give(s.thread_mut(&id).unwrap(), claude, false);
        let t = of(&s, &id);
        assert_eq!((t.session_id.as_deref(), t.seed.as_deref(), t.handoffs.len(), t.parts.len()), (Some("c1"), None, 0, 0));
    }

    #[test]
    fn a_thread_goes_on_in_a_copy_of_its_agents_session() {
        use crate::marks::{Back, Mark, Point, next};
        let dir = tmp("marks");
        let proj = tmp("marks-proj");
        let mut s = Store::open(dir.join("s.json")).unwrap();
        let p = s.add_project(&proj).unwrap();
        let id = s.add_thread(&p, ProviderKind::Claude).unwrap();
        let user = |text: &str, at: u64| Message::User { text: text.into(), attachments: vec![], at: Some(at), steer: false };
        let reply = |text: &str| Message::Assistant { text: text.into(), at: None };
        let changes = |paths: &[&str]| Message::Changes { files: paths.iter().map(|p| FileChange { path: (*p).into(), added: 1, removed: 0 }).collect() };
        let mark = |at: usize, last: &str| Mark { at, provider: ProviderKind::Claude, point: Point { session: "c1".into(), last: last.into() } };
        let of = |s: &Store, id: &str| s.state.threads.iter().find(|t| t.id == id).unwrap().clone();
        let t = s.thread_mut(&id).unwrap();
        t.session_id = Some("c1".into());
        *t.messages = vec![user("look at it", 1), reply("I did"), changes(&[]), user("fix it", 2), reply("fixed"), changes(&["a.rs"]), user("thanks", 3), reply("sure")];
        t.marks = vec![mark(0, "a"), mark(3, "b"), mark(6, "c")];

        // A fork goes on where the turn it was made at ended. It knows the files as they were
        // then, and is told if they changed since.
        let forks = [1, 4, 7].map(|at| s.fork_thread(&id, at).unwrap());
        let [first, second, last] = [0, 1, 2].map(|k| of(&s, &forks[k]));
        assert_eq!(first.back, Some(Back { to: mark(0, "a"), files_kept: true }));
        assert_eq!((second.back.clone(), second.marks.len()), (Some(Back { to: mark(3, "b"), files_kept: false }), 2));
        assert_eq!(last.back, Some(Back { to: mark(6, "c"), files_kept: false }));
        assert!(forks.iter().all(|f| of(&s, f).session_id.is_none()), "the session itself is the other thread's");
        let out = next(&first);
        assert_eq!((out.from, out.untold.as_deref()), (Some(mark(0, "a").point), Some(crate::context::FILES_KEPT)));
        assert!(out.anew.unwrap().contains("look at it"), "should it be gone, the talk is told in words");
        // So does a fork of a fork that said nothing yet.
        let again = s.fork_thread(&forks[1], 1).unwrap();
        assert_eq!(of(&s, &again).back, Some(Back { to: mark(0, "a"), files_kept: true }));

        // Back to an earlier prompt, with the files as they are, and with them put back.
        s.rewind_thread(&id, 6, true).unwrap();
        let t = of(&s, &id);
        assert_eq!((t.session_id.as_ref(), &t.back), (None, &Some(Back { to: mark(3, "b"), files_kept: true })));
        assert_eq!(Store::open(dir.join("s.json")).map(|s| of(&s, &id)).unwrap().back, t.back, "kept across a restart");
        s.rewind_thread(&id, 3, false).unwrap();
        let t = of(&s, &id);
        assert_eq!((&t.back, &t.marks), (&Some(Back { to: mark(0, "a"), files_kept: false }), &vec![mark(0, "a")]));
        // Before the first prompt there is nothing to go on from.
        s.rewind_thread(&id, 0, false).unwrap();
        let t = of(&s, &id);
        assert_eq!((t.back, t.marks.len(), t.seed), (None, 0, None));

        // A turn that nobody marked: the talk is told in words, as an earlier version did it.
        let t = s.thread_mut(&id).unwrap();
        (t.messages, t.session_id) = (vec![user("look at it", 1), reply("I did"), user("fix it", 2)].into(), Some("c1".into()));
        s.rewind_thread(&id, 2, true).unwrap();
        assert!(of(&s, &id).back.is_none() && of(&s, &id).seed.is_some());
        s.save_now().unwrap();
        let raw = std::fs::read_to_string(dir.join("s.json")).unwrap();
        assert_eq!((raw.matches("\"marks\"").count(), raw.matches("\"back\"").count()), (4, 4), "the forks alone write of it");
    }

    #[test]
    fn projects_move_into_the_projects_folder() {
        let dir = tmp("move");
        let work = tmp("move-work");
        let root = tmp("move-root");
        std::fs::create_dir_all(work.join("app/inner")).unwrap();
        std::fs::write(work.join("app/inner/f.txt"), "x").unwrap();
        let mut s = Store::open(dir.join("s.json")).unwrap();
        let app = s.add_project(&work.join("app")).unwrap();
        let inner = s.add_project(&work.join("app/inner")).unwrap();
        let t = s.add_thread(&app, ProviderKind::Claude).unwrap();
        let wt = work.join("app/.wt");
        s.thread_mut(&t).unwrap().worktree = Some(WorktreeRef { path: wt, branch: "b".into(), base: None });
        let dest = s.move_project_into(&app, &root).unwrap();
        let root = root.canonicalize().unwrap();
        assert_eq!(dest, root.join("app-#1"));
        assert!(dest.join("inner/f.txt").exists() && !work.join("app").exists());
        let path = |id: &str| s.state.projects.iter().find(|p| p.id == id).unwrap().path.clone();
        assert_eq!((path(&app), path(&inner)), (dest.clone(), dest.join("inner")));
        assert_eq!(s.state.projects.iter().find(|p| p.id == app).unwrap().name, "app-#1");
        assert_eq!(s.thread_mut(&t).unwrap().worktree.as_ref().unwrap().path, dest.join(".wt"));
        assert!(s.move_project_into(&app, &root).is_err(), "already there");
        assert_eq!(Store::open(dir.join("s.json")).unwrap().state.projects[0].path, dest, "saved");
    }

    #[test]
    fn a_place_is_found_under_another_spelling() {
        let dir = tmp("real");
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        let b = dir.join("a/b").canonicalize().unwrap();
        // The parts that are gone are attached as written.
        assert_eq!(real(&dir.join("a/b/gone/file.txt")), b.join("gone").join("file.txt"));
        assert_eq!(real(&dir.join("a").join("..").join("a").join("b")), b);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("a"), dir.join("link")).unwrap();
            assert_eq!(real(&dir.join("link/b/gone")), b.join("gone"), "through a link");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_move_follows_a_path_saved_through_a_link() {
        let dir = tmp("move-link");
        let root = tmp("move-link-root");
        std::fs::create_dir_all(dir.join("work/app")).unwrap();
        std::os::unix::fs::symlink(dir.join("work"), dir.join("link")).unwrap();
        let mut s = Store::open(dir.join("s.json")).unwrap();
        let app = s.add_project(&dir.join("work/app")).unwrap();
        let t = s.add_thread(&app, ProviderKind::Claude).unwrap();
        s.thread_mut(&t).unwrap().worktree = Some(WorktreeRef { path: dir.join("link/app/.wt"), branch: "b".into(), base: None });
        let dest = s.move_project_into(&app, &root).unwrap();
        assert_eq!(s.thread_mut(&t).unwrap().worktree.as_ref().unwrap().path, dest.join(".wt"));
    }

    #[test]
    fn wiping_keeps_projects_only_when_asked_and_only_touches_polaris_files() {
        let dir = tmp("wipe");
        let proj = tmp("wipe-proj");
        std::fs::write(proj.join("code.rs"), "x").unwrap();
        for d in ["attachments", "fonts", "worktrees", "source", "snapshots", "link", "browser"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        for f in ["model-prices.json", "commands.json", "banner-1.png", "background.jpg", "star.preferences", "notes.txt"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let mut s = Store::open(dir.join("rust-state.json")).unwrap();
        let p = s.add_project(&proj).unwrap();
        s.add_thread(&p, ProviderKind::Claude).unwrap();
        s.state.settings.calm = true;
        crate::browser::remember(&mut s.state.projects[0].pages, "http://localhost:3000/", "Mine", 1);
        s.save().unwrap();

        s.wipe(true).unwrap();
        let after = Store::open(dir.join("rust-state.json")).unwrap();
        assert_eq!((after.state.projects.len(), after.state.threads.len(), after.state.settings.calm), (1, 1, false));
        assert!(after.state.projects[0].pages.is_empty());
        assert!(dir.join("attachments").exists() && dir.join("worktrees").exists());
        for gone in ["fonts", "source", "snapshots", "link", "browser", "model-prices.json", "commands.json", "banner-1.png", "background.jpg", "star.preferences"] {
            assert!(!dir.join(gone).exists(), "{gone} stays");
        }

        s.wipe(false).unwrap();
        let after = Store::open(dir.join("rust-state.json")).unwrap();
        assert!(after.state.projects.is_empty() && after.state.threads.is_empty());
        assert!(!dir.join("attachments").exists() && !dir.join("worktrees").exists());
        assert!(dir.join("notes.txt").exists(), "files that are not Polaris's stay");
        assert!(proj.join("code.rs").exists(), "project folders are never touched");
    }

    #[test]
    fn agents_join_a_thread() {
        let dir = tmp("crew");
        let proj = tmp("crew-proj");
        let mut s = Store::open(dir.join("s.json")).unwrap();
        let p = s.add_project(&proj).unwrap();
        let lead = s.add_thread(&p, ProviderKind::Claude).unwrap();
        let other = s.add_thread(&p, ProviderKind::Claude).unwrap();
        let checkout = crate::model::WorktreeRef { path: proj.join("checkout"), branch: "feature".into(), base: None };
        s.thread_mut(&lead).unwrap().worktree = Some(checkout.clone());
        let a = s.add_agent(&lead, ProviderKind::Codex).unwrap();
        // Adding from an added agent joins the same lead, not a chain.
        let b = s.add_agent(&a, ProviderKind::OpenCode).unwrap();
        assert_eq!(s.thread_mut(&b).unwrap().worktree.as_ref(), Some(&checkout));
        let ids = |s: &Store, id: &str| s.state.crew(id).iter().map(|t| t.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&s, &lead), [lead.clone(), a.clone(), b.clone()]);
        assert_eq!(ids(&s, &b), ids(&s, &lead), "any agent finds the whole crew");
        assert_eq!(s.state.lead_of(&b), lead);
        assert_eq!(ids(&s, &other), vec![other.clone()]);
        let reopened = Store::open(dir.join("s.json")).unwrap();
        assert_eq!(ids(&reopened, &a), ids(&s, &lead), "kept in the state file");

        s.delete_thread(&a).unwrap();
        assert_eq!(ids(&s, &lead), [lead.clone(), b.clone()], "removing one agent keeps the others");
        s.delete_thread(&lead).unwrap();
        assert!(s.thread_mut(&b).is_none(), "deleting the thread deletes its agents");
        assert!(s.thread_mut(&other).is_some());
    }

    #[test]
    fn the_sandbox_knows_which_folders_are_isolated() {
        use crate::sandbox::is_isolated;
        let (dir, proj, tree) = (tmp("iso"), tmp("iso-proj"), tmp("iso-tree"));
        std::fs::create_dir(proj.join("sub")).unwrap();
        let mut s = Store::open(dir.join("s.json")).unwrap();
        let p = s.add_project(&proj).unwrap();
        let t = s.add_thread(&p, ProviderKind::Claude).unwrap();
        s.thread_mut(&t).unwrap().worktree = Some(crate::model::WorktreeRef { path: tree.clone(), branch: "feature".into(), base: None });
        assert!(!is_isolated(&proj));
        s.set_sandbox(&p, true).unwrap();
        assert!(is_isolated(&proj) && is_isolated(&proj.join("sub")) && is_isolated(&tree));
        s.set_sandbox(&p, false).unwrap();
        assert!(!is_isolated(&proj) && !is_isolated(&tree));

        // Isolated, an agent there could still change everything you have.
        let computer = s.computer_project().unwrap();
        assert!(s.set_sandbox(&computer, true).is_err());
        assert!(!s.project_mut(&computer).unwrap().isolated);
    }

    #[test]
    fn one_computer_project() {
        let dir = tmp("computer");
        let mut s = Store::open(dir.join("s.json")).unwrap();
        let a = s.computer_project().unwrap();
        assert_eq!(s.computer_project().unwrap(), a, "made once");
        let p = &s.state.projects[0];
        assert!(p.computer && p.name == "Computer" && p.remote.is_none());
        let s2 = Store::open(dir.join("s.json")).unwrap();
        assert!(s2.state.projects[0].computer, "kept in the state file");
    }
}
