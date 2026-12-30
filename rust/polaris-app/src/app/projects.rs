//! Projects in the sidebar and what can be done with them.

use super::*;

/// Native folder dialog.
pub(super) async fn pick_folder() -> Option<PathBuf> {
    polaris_core::platform::pick(Pick::Folder, "Choose a folder", &[]).await.into_iter().next()
}

impl App {
    /// Projects: adding, renaming, copying and removing them.
    pub(super) fn projects_msg(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::OpenAdd => {
                self.menu = None;
                self.popup = None;
                self.filter_open = false;
                self.add = Some(AddProject::new(self.projects_root()));
            }
            Msg::CloseAdd => self.add = None,
            Msg::AddPick(src) => {
                if let Some(a) = &mut self.add {
                    a.source = src;
                    a.input.clear();
                    if a.cloning.take().is_some() {
                        a.busy = false;
                    }
                    a.error = None;
                }
                // That for several repositories has another one before it.
                if src.is_some_and(|src| src != AddSource::Many) {
                    return iced::widget::operation::focus(crate::add_project::FIELD);
                }
            }
            Msg::AddInput(s) => {
                if let Some(a) = &mut self.add {
                    a.input = s;
                    a.error = None;
                }
            }
            Msg::AddDest(s) => {
                if let Some(a) = &mut self.add {
                    a.dest = s;
                }
            }
            Msg::AddBrowse => return Task::perform(pick_folder(), Msg::AddBrowsed),
            Msg::AddBrowsed(Some(p)) => {
                if let Some(a) = &mut self.add {
                    if a.source == Some(AddSource::Folder) {
                        a.input = p.to_string_lossy().into_owned();
                    } else {
                        a.dest = p;
                    }
                }
            }
            Msg::AddBrowsed(None) => {}
            Msg::AddSubmit => {
                let Some(a) = &mut self.add else { return Task::none() };
                let Some(src) = a.source else { return Task::none() };
                if a.busy {
                    return Task::none();
                }
                let input = a.input.clone();
                let parent = a.dest.clone();
                a.error = None;
                match src {
                    AddSource::Folder => {
                        let p = polaris_core::clone::expand_home(&input);
                        if !p.is_dir() {
                            a.error = Some("That folder does not exist".into());
                            return Task::none();
                        }
                        return Task::done(Msg::AddFinished(Ok(p)));
                    }
                    AddSource::New | AddSource::Roblox => {
                        return Task::done(Msg::AddFinished(polaris_core::clone::create_folder(&parent, &input, true).map_err(|e| format!("{e:#}"))));
                    }
                    AddSource::Many => return self.clone_many(),
                    AddSource::Clone(host) => {
                        a.busy = true;
                        return Task::perform(
                            async move { polaris_core::clone::clone_repo(host, &input, &parent).await.map_err(|e| format!("{e:#}")) },
                            Msg::AddFinished,
                        );
                    }
                }
            }
            Msg::AddFinished(Err(e)) => {
                if let Some(a) = &mut self.add {
                    a.busy = false;
                    a.error = Some(e);
                }
            }
            Msg::AddFinished(Ok(path)) => {
                // A clone that worked is offered again next time.
                let added = self.add.take();
                let roblox = added.as_ref().is_some_and(|a| a.source == Some(AddSource::Roblox));
                if let Some(AddProject { source: Some(AddSource::Clone(host)), input, .. }) = added
                    && let Ok(url) = polaris_core::clone::clone_url(host, &input)
                {
                    self.store.state.note_clone(&url);
                }
                match self.store.add_project(&path) {
                    Ok(id) => {
                        self.page = Page::Chat;
                        self.active_thread = self.latest_thread_of(&id).or_else(|| self.fresh_thread(&id, None).ok());
                        if roblox {
                            if let Some(p) = self.store.project_mut(&id) {
                                p.roblox = true;
                            }
                            self.persist();
                            let guide = self.roblox_update(crate::roblox_view::RobloxMsg::Open(id));
                            return Task::batch([self.refresh_git(), guide]);
                        }
                        return self.refresh_git();
                    }
                    Err(e) => self.failed("Failed to add project", e),
                }
            }
            Msg::TogglePathInput => {
                self.popup = None;
                self.path_open = !self.path_open;
            }
            Msg::OpenPath(p) => {
                // A path starting with "-" must not be read as an option.
                let p = if p.to_string_lossy().starts_with('-') { PathBuf::from(".").join(p) } else { p };
                polaris_core::platform::open_path(&p);
            }
            Msg::NewComputerThread => {
                self.menu = None;
                self.page = Page::Chat;
                match self.store.computer_project().and_then(|p| self.fresh_thread(&p, None)) {
                    Ok(id) => self.active_thread = Some(id),
                    Err(e) => self.failed("Could not create thread", e),
                }
            }
            Msg::DraftProject(target) => {
                self.popup = None;
                let Some(id) = self.active_thread.clone() else { return Task::none() };
                if self.movable(&id) && self.project(&target).is_some_and(|p| !p.hidden && !p.computer) {
                    self.store.thread_mut(&id).unwrap().project_id = target;
                    self.computer_from.remove(&id);
                    self.persist();
                    return self.refresh_git();
                }
            }
            Msg::ComputerThread(on) => {
                self.popup = None;
                let Some(id) = self.active_thread.clone() else { return Task::none() };
                if !self.movable(&id) {
                    return Task::none();
                }
                let target = if on {
                    match self.store.computer_project() {
                        Ok(p) => Some(p),
                        Err(e) => {
                            self.failed("Could not leave the project", e);
                            None
                        }
                    }
                } else {
                    self.computer_from.remove(&id)
                };
                if let Some(target) = target {
                    let from = self.store.thread_mut(&id).map(|t| std::mem::replace(&mut t.project_id, target));
                    if let (true, Some(from)) = (on, from) {
                        self.computer_from.insert(id, from);
                    }
                    self.persist();
                    return self.refresh_git();
                }
            }
            Msg::PathInput(s) => self.path_input = s,
            Msg::AddProject => {
                let raw = self.path_input.trim().to_owned();
                let path = match raw.strip_prefix("~/") {
                    Some(rest) => polaris_core::platform::home().join(rest),
                    None => PathBuf::from(&raw),
                };
                match self.store.add_project(&path) {
                    Ok(id) => {
                        self.path_input.clear();
                        match self.fresh_thread(&id, None) {
                            Ok(t) => self.active_thread = Some(t),
                            Err(e) => self.failed("Could not create thread", e),
                        }
                    }
                    Err(e) => self.failed("Failed to add project", e),
                }
            }
            Msg::ToggleHiddenSection => self.show_hidden = !self.show_hidden,
            Msg::OpenMenu(project_id) => {
                self.menu = Some(ProjectMenu { project_id, at: self.cursor, mode: Menu::Main });
            }
            Msg::MenuMode(mode) => {
                if let Some(m) = &mut self.menu {
                    m.mode = mode;
                }
            }
            Msg::RenameInput(s) => {
                if let Some(ProjectMenu { mode: Menu::Rename(v), .. }) = &mut self.menu {
                    *v = s;
                }
            }
            Msg::RenameSubmit => {
                if let Some(ProjectMenu { project_id, mode: Menu::Rename(name), .. }) = self.menu.take() && !name.trim().is_empty() {
                    let r = self.store.rename_project(&project_id, name.trim().to_owned()); self.report(r);
                }
            }
            Msg::SetHidden(id, hidden) => {
                self.menu = None;
                let r = self.store.set_hidden(&id, hidden); self.report(r);
                if hidden && let Some(t) = self.active_thread.clone() && self.thread(&t).is_some_and(|t| t.project_id == id) {
                    self.active_thread = None;
                }
            }
            Msg::DeleteProject(id) => {
                self.menu = None;
                let doomed: Vec<String> = self
                    .store
                    .state
                    .threads
                    .iter()
                    .filter(|t| t.project_id == id)
                    .map(|t| t.id.clone())
                    .collect();
                self.forget_checkpoints(&doomed);
                for t in &doomed {
                    if let Some(h) = self.running.remove(t) {
                        h.abort();
                    }
                    self.end_rest(t);
                    self.md.remove(t);
                    self.streams.forget(t);
                    self.plan_md.remove(t);
                    self.todos.remove(t);
                }
                if self.active_thread.as_ref().is_some_and(|a| doomed.contains(a)) {
                    self.active_thread = None;
                }
                let r = self.store.delete_project(&id); self.report(r);
            }
            Msg::CopyPath(id) => {
                self.menu = None;
                if let Some(p) = self.project(&id) {
                    let path = if p.remote.is_some() { self.location(p) } else { self.checkout_path(p).display().to_string() };
                    self.say(Tone::Good, "Path copied", path.clone());
                    return iced::clipboard::write(path);
                }
            }
            Msg::DuplicateProject(id) => {
                self.menu = None;
                match self.project(&id) {
                    Some(p) if p.remote.is_some() || p.computer => self.say(Tone::Warn, "This project cannot be duplicated", "Only a project folder on this computer can be."),
                    Some(p) => {
                        let (src, name, root) = (p.path.clone(), p.name.clone(), self.projects_root());
                        self.say_on("duplicate", Tone::Busy, format!("Copying {name}…"), "");
                        return Task::perform(async move { polaris_core::clone::duplicate(src, root, name).await.map_err(|e| format!("{e:#}")) }, move |r| Msg::Duplicated(id.clone(), r));
                    }
                    None => {}
                }
            }
            Msg::Duplicated(from, Err(e)) => {
                let name = self.project(&from).map(|p| p.name.clone()).unwrap_or_default();
                self.say_on("duplicate", Tone::Error, format!("Could not duplicate {name}"), e);
            }
            Msg::Duplicated(from, Ok(path)) => {
                let (isolated, roblox) = self.project(&from).map_or((false, false), |p| (p.isolated, p.roblox));
                let scripts = self.project(&from).map(|p| p.scripts.clone()).unwrap_or_default();
                match self.store.add_project(&path) {
                    Ok(id) => {
                        // The copy keeps the original's isolation, whatever new projects get.
                        if let Some(p) = self.store.state.projects.iter_mut().find(|p| p.id == id) {
                            (p.isolated, p.roblox, p.scripts) = (isolated, roblox, scripts);
                        }
                        self.page = Page::Chat;
                        self.active_thread = self.fresh_thread(&id, None).ok();
                        self.hush("duplicate");
                        self.persist();
                        return self.refresh_git();
                    }
                    Err(e) => self.say_on("duplicate", Tone::Error, "Could not add the copy", format!("{e:#}")),
                }
            }
            Msg::OpenFolder(id) => {
                self.menu = None;
                match self.project(&id) {
                    Some(p) if p.remote.is_some() => self.elsewhere(self.location(p)),
                    Some(p) => return self.open_in_system(self.checkout_path(p).clone()),
                    None => {}
                }
            }
            Msg::OpenTerminal(id) => {
                self.menu = None;
                match self.project(&id) {
                    Some(p) if p.remote.is_some() => self.elsewhere(self.location(p)),
                    Some(p) => {
                        if let Err(e) = polaris_core::platform::open_terminal(self.checkout_path(p)) {
                            self.failed("Could not open a terminal", e);
                        }
                    }
                    None => {}
                }
            }
            Msg::ProjectMenuFromThread(project_id) => {
                let at = self.thread_menu.take().map(|m| m.at).unwrap_or(self.cursor);
                self.menu = Some(ProjectMenu { project_id, at, mode: Menu::Main });
            }
            Msg::FilterMenu(open) => {
                (self.menu, self.thread_menu, self.popup) = (None, None, None);
                self.filter_open = open;
            }
            Msg::FilterProject(id) => {
                self.chosen.clear(None);
                self.project_filter = id;
                self.filter_open = false;
            }
            Msg::Isolate(project_id, on) => {
                if on && self.project(&project_id).is_some_and(|p| p.remote.is_some()) {
                    self.menu = None;
                    self.say(Tone::Warn, "This project cannot be isolated", "Isolation only covers agents that run on this computer.");
                    return Task::none();
                }
                if on && !self.bwrap {
                    let (title, about) = if cfg!(target_os = "linux") { ("Isolation needs bubblewrap", "Install it (bwrap), then try again.") } else { ("This project cannot be isolated", "Isolation is only available on Linux.") };
                    self.say(Tone::Warn, title, about);
                } else {
                    let r = self.store.set_sandbox(&project_id, on);
                    self.report(r);
                    self.menu = None;
                }
            }
            _ => {}
        }
        Task::none()
    }

    pub(super) fn import_task(&mut self, sources: Vec<polaris_core::import::Source>) -> Task<Msg> {
        self.importing = true;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || polaris_core::import::gather(&sources).map_err(|e| format!("{e:#}")))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()))
            },
            Msg::Imported,
        )
    }

    /// The latest thread of the project in a folder. Both are made when they are not there yet.
    pub(super) fn thread_in(&mut self, dir: &Path) -> Option<String> {
        let id = self.store.add_project(dir).ok()?;
        self.latest_thread_of(&id).or_else(|| self.fresh_thread(&id, None).ok())
    }

    pub fn latest_thread_of(&self, project_id: &str) -> Option<String> {
        self.store
            .state
            .threads
            .iter()
            .filter(|t| t.project_id == project_id && self.in_a_list(t) && !self.unsent(t))
            .max_by_key(|t| t.updated_at)
            .map(|t| t.id.clone())
    }

    /// Polaris's projects folder, where new projects go.
    pub fn projects_root(&self) -> PathBuf {
        polaris_core::clone::projects_root(&self.settings().projects_in)
    }

    /// The projects _Import active projects_ moves: on this computer, shown, with a thread
    /// that is not settled, and not in the projects folder yet. One inside another that
    /// moves goes along with it, so it is not listed itself.
    pub fn import_candidates(&self) -> Vec<&Project> {
        let root = self.projects_root();
        let root = polaris_core::platform::real_path(&root).unwrap_or(root);
        let now = now_secs();
        let active = |p: &Project| self.store.state.threads.iter().any(|t| t.project_id == p.id && self.place(t, now) != polaris_core::settle::Place::Settled);
        let picked: Vec<&Project> = self
            .store
            .state
            .projects
            .iter()
            .filter(|p| !p.computer && p.remote.is_none() && !p.hidden && !p.path.starts_with(&root) && !root.starts_with(&p.path) && p.path.is_dir() && active(p))
            .collect();
        picked.iter().filter(|p| !picked.iter().any(|q| q.id != p.id && p.path.starts_with(&q.path) && p.path != q.path)).copied().collect()
    }
}
