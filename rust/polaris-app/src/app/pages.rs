//! The pages beside the chat: import, usage, documents, skills and settings.

use super::*;

/// Reads the agent CLIs' transcripts off the UI thread.
pub(super) fn scan_sessions() -> Task<Msg> {
    Task::perform(async { tokio::task::spawn_blocking(polaris_core::import::scan_sessions).await.unwrap_or_default() }, Msg::SessionsScanned)
}

impl App {
    /// The pages beside the chat, what they load, and the way between threads.
    pub(super) fn pages_msg(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::GoImport => {
                self.page = Page::Import;
                self.sources = polaris_core::import::discover();
                return scan_sessions();
            }
            Msg::Import(sources) => {
                if !self.importing {
                    self.say_on("import", Tone::Busy, "Importing…", "");
                    return self.import_task(sources);
                }
            }
            Msg::ImportPick => return Task::perform(pick_folder(), Msg::ImportPicked),
            Msg::ImportPicked(dir) => {
                let Some(dir) = dir else { return Task::none() };
                let found = polaris_core::import::in_folder(&dir);
                if found.is_empty() {
                    self.say(Tone::Info, "Nothing to import", format!("No projects or threads were found in {}.", dir.display()));
                } else {
                    for s in found {
                        if !self.sources.iter().any(|x| x.path == s.path) {
                            self.sources.insert(0, s);
                        }
                    }
                }
            }
            Msg::GoUsage => {
                self.popup = None;
                self.page = Page::Usage;
                return Task::batch([self.fetch_usage(), self.fetch_quota(false), self.load_history()]);
            }
            Msg::Imported(r) => {
                self.importing = false;
                match r.and_then(|found| polaris_core::import::add(&mut self.store, found).map_err(|e| format!("{e:#}"))) {
                    Ok(n) => {
                        self.say_on("import", Tone::Good, "Import finished", n.to_string());
                        if self.active_thread.is_none() {
                            self.active_thread = self.store.state.threads.iter().max_by_key(|t| t.updated_at).map(|t| t.id.clone());
                        }
                        if let Some(id) = self.active_thread.clone() {
                            self.markdown_for(&id);
                        }
                        return self.refresh_git();
                    }
                    Err(e) => self.say_on("import", Tone::Error, "Import failed", e),
                }
            }
            Msg::GoHome => {
                self.page = Page::Dashboard;
                self.hour = local_hour();
                return Task::batch([self.fetch_quota(false), self.load_history(), self.load_pulls(Default::default(), Default::default())]);
            }
            Msg::GoWorkspace => self.page = Page::Workspace,
            Msg::GoTools => return self.update_inner(Msg::OpenTool(self.last_tool)),
            Msg::OpenTool(page) => {
                self.popup = None;
                let go = match page {
                    Page::Import => Msg::GoImport,
                    Page::Usage => Msg::GoUsage,
                    Page::PullRequests => Msg::GoPulls,
                    Page::Combined => Msg::Combined(CombinedMsg::Open(self.combined.project.clone())),
                    _ => Msg::GoSkills,
                };
                return self.update_inner(go);
            }
            Msg::GoSkills => {
                self.load_skills();
                self.page = Page::Skills;
            }
            Msg::NewDoc => match self.store.add_doc() {
                Ok(id) => {
                    self.doc_editor = text_editor::Content::new();
                    self.active_doc = Some(id);
                    // Ctrl+K has it on every page.
                    self.page = Page::Workspace;
                    return iced::widget::operation::focus(crate::hubs::DOC);
                }
                Err(e) => self.failed("Could not add the document", e),
            },
            Msg::OpenDoc(id) => {
                let text = self.store.state.docs.iter().find(|d| d.id == id).map(|d| d.text.clone()).unwrap_or_default();
                self.doc_editor = text_editor::Content::with_text(&text);
                self.active_doc = Some(id);
            }
            Msg::DocEditor(action) => {
                let edit = action.is_edit();
                self.doc_editor.perform(action);
                if edit && let Some(id) = self.active_doc.clone() {
                    let text = self.doc_editor.text();
                    if let Some(d) = self.store.doc_mut(&id) {
                        d.text = text;
                        d.updated_at = now_secs();
                    }
                    self.persist();
                }
            }
            Msg::DocTitle(title) => {
                if let Some(id) = self.active_doc.clone() {
                    if let Some(d) = self.store.doc_mut(&id) {
                        d.title = title;
                    }
                    self.persist();
                }
            }
            Msg::DeleteDoc(id) => {
                self.active_doc = None;
                let r = self.store.delete_doc(&id);
                self.report(r);
            }
            Msg::SettingsSearch(q) => self.settings_search = q,
            Msg::SettingsFound => {
                if let Some((title, section)) = crate::settings_view::search_settings(&self.settings_search).first().copied() {
                    self.settings_search.clear();
                    return self.update_inner(Msg::GoSetting(title, section));
                }
            }
            Msg::OpenSettings => {
                self.page = Page::Settings(Section::General);
                self.menu = None;
            }
            Msg::CloseSettings => {
                // Back to the main app: the last place that is neither Settings nor a tool's page
                // (`components/sidebar/mainAppLocation.ts`).
                let aside = |page: Page| matches!(page, Page::Settings(_)) || crate::view::TOOLS.iter().any(|x| x.0 == page);
                let place = self.nav.behind().find(|p| !aside(p.0) && self.place_lives(p)).cloned();
                return self.open_place(place.unwrap_or((Page::Dashboard, None)));
            }
            Msg::GoSetting(title, section) => {
                // A setting in a folded part of its page: the part opens.
                if crate::settings_view::LEGACY.contains(&title) {
                    self.legacy_open = true;
                }
                let task = self.update_inner(Msg::GoSection(section));
                self.settings_seek = (self.settings_seek.0 + 1, Some(title));
                return task;
            }
            Msg::ToggleLegacy => self.legacy_open = !self.legacy_open,
            Msg::GoSection(s) => {
                self.popup = None;
                self.settings_search.clear();
                self.settings_seek.1 = None;
                self.page = Page::Settings(s);
                self.draft = None;
                if s == Section::SourceControl {
                    return self.source_update(crate::source_control::SourceMsg::Look);
                }
                if s == Section::Diagnostics {
                    return self.diag_update(crate::diagnostics::DiagMsg::Look);
                }
                if s == Section::Providers {
                    return Task::batch([self.look_for_agents(), self.setup_update(crate::providers_view::SetupMsg::Check)]);
                }
                if s == Section::Appearance && self.font_families.is_empty() {
                    return Task::perform(async { tokio::task::spawn_blocking(polaris_core::font::system_families).await.unwrap_or_default() }, Msg::FamiliesLoaded);
                }
            }
            Msg::HistoryLoaded(history) => {
                self.history = Some(history);
                self.history_loading = false;
            }
            Msg::GoPulls => return self.open_pulls_page(),
            Msg::UsageTab(tab) => self.usage_tab = tab,
            Msg::UsageDays(days) => self.usage_days = days,
            Msg::UsageBreakdown(by_day) => self.usage_by_day = by_day,
            Msg::UsageDetails(open) => self.usage_details = open,
            Msg::ImportTab(tab) => self.import_tab = tab,
            Msg::SessionsScanned(found) => {
                self.picked.retain(|p| found.iter().any(|f| &f.path == p));
                self.folders = Some(found);
            }
            Msg::PickFolder(path) => {
                if !self.picked.remove(&path) {
                    self.picked.insert(path);
                }
            }
            Msg::PickAll(all) => {
                self.picked = if all { self.folders.iter().flatten().map(|f| f.path.clone()).collect() } else { HashSet::new() };
            }
            Msg::ImportFolders => {
                let chosen: Vec<_> = self.folders.iter().flatten().filter(|f| self.picked.contains(&f.path)).cloned().collect();
                match polaris_core::import::import_folders(&mut self.store, chosen) {
                    Ok(report) => {
                        self.say(Tone::Good, "Import finished", report.to_string());
                        self.picked.clear();
                        return self.refresh_git();
                    }
                    Err(e) => self.failed("Import failed", e),
                }
            }
            Msg::SkillOpen(skill) => self.reading = Some(crate::skills_view::Reading::open(skill)),
            Msg::SkillFilter(q) => self.skill_filter = q,
            Msg::SkillSource(source) => self.skill_source = source,
            Msg::ImportArm(on) => self.import_armed = on,
            Msg::ImportActive => {
                self.import_armed = false;
                let root = self.projects_root();
                let ids: Vec<String> = self.import_candidates().iter().map(|p| p.id.clone()).collect();
                let (mut moved, mut failed) = (vec![], vec![]);
                for id in ids {
                    let Some(p) = self.project(&id) else { continue };
                    let (name, path) = (p.name.clone(), p.path.clone());
                    // An agent at work in it (or in a project inside it) keeps its folder, and so
                    // does what one has going there after its turn.
                    let inside = |tid: &String| self.thread(tid).and_then(|t| self.project(&t.project_id)).is_some_and(|q| q.path.starts_with(&path));
                    if self.running.keys().any(inside) {
                        failed.push(format!("{name}: an agent is working in it"));
                        continue;
                    }
                    if self.resting.keys().any(inside) {
                        failed.push(format!("{name}: something that an agent started still runs in it"));
                        continue;
                    }
                    match self.store.move_project_into(&id, &root) {
                        Ok(dest) => moved.push(dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(name)),
                        Err(e) => failed.push(format!("{e:#}")),
                    }
                }
                if !moved.is_empty() {
                    self.say(Tone::Good, format!("Moved into {}", crate::add_project::tilde(&root)), moved.join(", "));
                }
                if !failed.is_empty() {
                    self.say(Tone::Error, "Some projects were not moved", failed.join("; "));
                }
                return self.refresh_git();
            }
            _ => {}
        }
        Task::none()
    }
}
