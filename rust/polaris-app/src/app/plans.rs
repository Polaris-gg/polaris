//! Plans an agent made: answering, saving and building them.

use super::*;

/// First line of the prompt, shortened, as the thread title.
/// Asks where a text goes and writes it there: the file's name, or nothing when the dialog was
/// closed. Where the system has no dialog it goes to the downloads folder, under a free name.
pub(crate) async fn download(what: &'static str, name: String, words: String) -> Result<Option<String>, String> {
    use polaris_core::platform::{self, SaveAs};
    let file = match platform::save_as(what, &name).await {
        SaveAs::Picked(file) => file,
        SaveAs::Cancelled => return Ok(None),
        SaveAs::NoDialog => platform::free_name(&platform::downloads(), &name),
    };
    std::fs::write(&file, words).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(Some(file.file_name().map_or_else(|| file.display().to_string(), |n| n.to_string_lossy().into_owned())))
}

/// Writes a plan into the workspace, making the folders on the way. Gives back the path as it
/// was typed.
pub(super) async fn write_plan(file: PathBuf, words: String, relative: String) -> Result<String, String> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&file, words).map_err(|e| e.to_string())?;
    Ok(relative)
}

impl App {
    /// Plan mode can be switched on for a thread (`planModeUiEnabled`): the setting is on and
    /// the thread's agent has such a mode.
    pub fn plan_offered(&self, thread: &Thread) -> bool {
        self.settings().plan_mode && polaris_core::plan::offered(thread.provider)
    }

    /// The plan that waits for the user's word in a thread: its turn is over, and its agent
    /// asks nothing (`shouldShowPlanFollowUpPrompt`).
    pub fn plan_waiting<'a>(&self, thread: &'a Thread) -> Option<&'a polaris_core::model::Plan> {
        if self.running.contains_key(&thread.id) || self.asks.get(&thread.id).is_some_and(|asks| !asks.is_empty()) {
            return None;
        }
        polaris_core::plan::ready(self.settings().plan_mode, thread)
    }

    /// The plan the composer of the thread on show answers: none while something is attached
    /// (that goes as a message of its own) or a queued message is rewritten.
    pub fn plan_follow_up<'a>(&self, thread: &'a Thread) -> Option<&'a polaris_core::model::Plan> {
        if !self.files_of(thread).is_empty() || self.queue_edit.as_ref().is_some_and(|e| e.thread_id == thread.id) {
            return None;
        }
        self.plan_waiting(thread)
    }

    /// What the composer offers in place of its round button while a plan waits.
    pub fn plan_answer(&self, thread: &Thread) -> Option<crate::send::PlanAnswer> {
        self.plan_follow_up(thread)?;
        crate::send::plan_answer(!self.words_of(thread).text().trim().is_empty(), thread.queue_waits())
    }

    /// Answers the plan that waits in a thread (`onSubmitPlanFollowUp`). Words go to the agent,
    /// which plans on. Nothing typed asks for the plan to be carried out: the thread goes back
    /// to building, and the plan waits no longer.
    pub(crate) fn answer_plan(&mut self, thread_id: &str, plan: &polaris_core::model::Plan, message: &Queued) -> (Task<Msg>, Sent) {
        let (text, stays) = polaris_core::plan::follow_up(&message.text, &plan.markdown);
        if !stays && let Some(t) = self.store.thread_mut(thread_id) {
            t.plan_mode = false;
            t.carried_out(&plan.id);
        }
        // The replies quoted with it go ahead of the words.
        let prompt = polaris_core::context::with_quotes(&message.quotes, &text);
        let (task, went) = self.send_now(thread_id, prompt, vec![]);
        if went {
            return (task, Sent::Went);
        }
        if !stays && let Some(t) = self.store.thread_mut(thread_id) {
            // It did not go: the plan waits as before.
            t.plan_mode = true;
            if let Some(waiting) = t.plans.iter_mut().find(|p| p.id == plan.id) {
                waiting.status = polaris_core::model::PlanStatus::Active;
            }
        }
        (task, Sent::Not)
    }

    /// Has a thread plan first, or build. Where plan mode is not offered it builds
    /// (`handleInteractionModeChange`).
    pub(super) fn plan_mode(&mut self, thread_id: &str, plan: bool) {
        let offered = self.thread(thread_id).is_some_and(|t| self.plan_offered(t));
        if let Some(t) = self.store.thread_mut(thread_id).filter(|t| t.plan_mode != plan && (offered || !plan)) {
            t.plan_mode = plan;
            self.persist();
        }
    }

    /// "Implement in a new thread" (`onImplementPlanInNewThread`): a thread in the same project
    /// and checkout, with the same agent and model, is asked to carry the plan out, and opens.
    /// It builds, with the access a new thread has.
    pub(super) fn implement_in_new_thread(&mut self) -> Task<Msg> {
        let Some(src) = self.active_thread.as_deref().and_then(|id| self.thread(id)).cloned() else { return Task::none() };
        let Some(plan) = self.plan_follow_up(&src).cloned() else { return Task::none() };
        let id = match self.store.add_thread(&src.project_id, src.provider) {
            Ok(id) => id,
            Err(e) => {
                self.failed("Could not start implementation thread", e);
                return Task::none();
            }
        };
        if let Some(t) = self.store.thread_mut(&id) {
            t.title = polaris_core::plan::thread_title(&plan.markdown);
            (t.model, t.effort, t.fast, t.worktree) = (src.model.clone(), src.effort.clone(), src.fast, src.worktree.clone());
        }
        let before = self.notes.latest();
        let task = self.start_turn(id.clone(), polaris_core::plan::implementation_prompt(&plan.markdown), vec![]);
        if self.thread(&id).is_none_or(|t| t.messages.is_empty()) {
            // It did not start: no empty thread is left behind, and the plan waits as before.
            let why = self.notes.take_after(before).unwrap_or_else(|| "The agent could not be started.".into());
            let _ = self.store.delete_thread(&id);
            self.failed("Could not start implementation thread", why);
            return Task::none();
        }
        if let Some(t) = self.store.thread_mut(&src.id) {
            t.carried_out(&plan.id);
        }
        self.persist();
        Task::batch([task, self.update_inner(Msg::SelectThread(id))])
    }

    /// A plan's card: its menu, copying, downloading, and saving into the workspace.
    pub(super) fn plan_update(&mut self, msg: PlanMsg) -> Task<Msg> {
        use polaris_core::plan;
        match msg {
            PlanMsg::Menu(thread_id, plan_id) => {
                (self.menu, self.thread_menu, self.popup, self.filter_open) = (None, None, None, false);
                self.plan_menu = Some(PlanMenu { thread_id, plan_id, at: self.cursor });
            }
            PlanMsg::CloseMenu => self.plan_menu = None,
            PlanMsg::Copy => {
                let Some((_, _, markdown)) = self.plan_picked() else { return Task::none() };
                let words = plan::export(&markdown);
                return self.copy(words);
            }
            PlanMsg::Download => {
                let Some((_, _, markdown)) = self.plan_picked() else { return Task::none() };
                return Task::perform(download("Save plan", plan::file_name(&markdown), plan::export(&markdown)), |r| Msg::Plan(PlanMsg::Downloaded(r)));
            }
            PlanMsg::Downloaded(Ok(None)) => {}
            PlanMsg::Downloaded(Ok(Some(name))) => self.say(Tone::Good, "Plan saved", name),
            PlanMsg::Downloaded(Err(e)) => self.failed("Could not save plan", e),
            PlanMsg::SaveOpen => {
                let Some((thread_id, plan_id, markdown)) = self.plan_picked() else { return Task::none() };
                if self.thread_dir(&thread_id).is_none() {
                    self.say(Tone::Error, "Workspace path is unavailable", "This thread does not have a workspace path to save into.");
                    return Task::none();
                }
                // Its field takes the keys once the dialog is in sight (`dialog_focus`).
                self.plan_save = Some(PlanSave { thread_id, plan_id, path: plan::file_name(&markdown), busy: false, error: None });
            }
            PlanMsg::Mode(thread_id, plan) => {
                self.plan_mode(&thread_id, plan);
                return iced::widget::operation::focus(COMPOSER_ID);
            }
            PlanMsg::ToggleMode => {
                let Some(thread) = self.active_thread.as_deref().and_then(|id| self.thread(id)) else { return Task::none() };
                return self.plan_update(PlanMsg::Mode(thread.id.clone(), !thread.plan_mode));
            }
            PlanMsg::ImplementNew => {
                self.popup = None;
                return self.implement_in_new_thread();
            }
            PlanMsg::SavePath(path) => {
                if let Some(save) = self.plan_save.as_mut().filter(|s| !s.busy) {
                    save.path = path;
                    save.error = None;
                }
            }
            PlanMsg::Save => {
                let Some(save) = self.plan_save.as_ref().filter(|s| !s.busy) else { return Task::none() };
                let relative = save.path.trim().to_owned();
                let root = self.thread_dir(&save.thread_id);
                let words = self.thread(&save.thread_id).and_then(|t| t.plan(&save.plan_id)).map(|p| plan::export(&p.markdown));
                let file = match (&root, words) {
                    (Some(root), Some(words)) if !relative.is_empty() => plan::workspace_file(root, &relative).map(|file| (file, words)).ok_or_else(|| format!("Workspace file path must be relative to the project root: {relative}")),
                    (Some(_), Some(_)) => Err("Enter a workspace path".to_owned()),
                    _ => Err("This thread does not have a workspace path to save into.".to_owned()),
                };
                let Some(save) = self.plan_save.as_mut() else { return Task::none() };
                match file {
                    Ok((file, words)) => {
                        (save.busy, save.error) = (true, None);
                        return Task::perform(write_plan(file, words, relative), |r| Msg::Plan(PlanMsg::Saved(r)));
                    }
                    Err(why) => save.error = Some(why),
                }
            }
            PlanMsg::Saved(Ok(path)) => {
                self.plan_save = None;
                self.say(Tone::Good, "Plan saved to workspace", path);
            }
            PlanMsg::Saved(Err(e)) => {
                if let Some(save) = &mut self.plan_save {
                    (save.busy, save.error) = (false, Some(format!("Could not save plan: {e}")));
                }
            }
            PlanMsg::SaveClose => {
                if self.plan_save.as_ref().is_some_and(|s| !s.busy) {
                    self.plan_save = None;
                }
            }
        }
        Task::none()
    }

    /// The plan the open menu is of: its thread, its id and its words. The menu closes.
    pub(super) fn plan_picked(&mut self) -> Option<(String, String, String)> {
        let menu = self.plan_menu.take()?;
        let markdown = self.thread(&menu.thread_id)?.plan(&menu.plan_id)?.markdown.clone();
        Some((menu.thread_id, menu.plan_id, markdown))
    }
}
