//! The pop-ups of the composer: model, level, access, and a new thread's agent.

use super::*;

impl App {
    /// The pop-ups of the composer and the model picker.
    pub(super) fn picking_msg(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::OpenPopup(kind @ (PopupKind::Usage | PopupKind::Context)) => return self.open_meter(kind, false),
            Msg::OpenPopup(kind) => {
                self.popup = Some(Popup { kind, hover: false });
                self.model_menu = None;
                self.model_query.clear();
                if kind == PopupKind::DiffBase {
                    self.diffs.query.clear();
                    return iced::widget::operation::focus(crate::diff_page::BASE_SEARCH_ID);
                }
                if matches!(kind, PopupKind::FileEditors(_)) {
                    // An editor installed since the last look is in the list.
                    return crate::open_in::look();
                }
                if kind == PopupKind::Model {
                    if let Some(t) = self.active_thread.as_deref().and_then(|id| self.thread(id)) {
                        self.rail = Rail::Of(t.provider);
                    }
                    // So that a new sign-in or a new agent shows up. Every one of them is started
                    // for it, so not each time.
                    let look = if self.agents_asked.elapsed() > ASK_AGAIN { self.look_for_agents() } else { Task::none() };
                    return Task::batch([look, iced::widget::operation::focus(crate::popups::MODEL_SEARCH_ID)]);
                }
            }
            Msg::ClosePopup => {
                self.popup = None;
                self.model_menu = None;
            }
            Msg::ModelQuery(q) => self.model_query = q,
            Msg::SetRail(r) => self.rail = r,
            Msg::PickModel(id) => {
                self.popup = None;
                self.model_menu = None;
                if let (Some(tid), Some(m)) = (self.active_thread.clone(), catalog::find_model(&id)) {
                    if !self.provider_available(m.provider) {
                        return Task::none();
                    }
                    let (to, running) = (Who { provider: m.provider, model: Some(m.id.to_owned()) }, self.running.contains_key(&tid));
                    let other = self.thread(&tid).is_some_and(|t| !Who::of(t).same(&to));
                    if other {
                        // These are the other agent's: what it was allowed, and how it named its model.
                        self.allowed.remove(&tid);
                        self.reported_model.remove(&tid);
                        self.panel.cache_hit.remove(&tid);
                    }
                    if let Some(t) = self.store.thread_mut(&tid) {
                        t.fast &= t.provider == m.provider;
                        takeover::give(t, to, running);
                        // A level the new model lacks becomes the closest one it has.
                        if t.effort.is_some() {
                            t.effort = Some(t.level().to_owned());
                        }
                    }
                    self.persist();
                }
            }
            Msg::PickAccess(a) => {
                self.popup = None;
                if let Some(tid) = self.active_thread.clone() {
                    if let Some(t) = self.store.thread_mut(&tid) {
                        t.access = a;
                    }
                    self.persist();
                }
            }
            Msg::ToggleFavorite(id) => {
                let f = &mut self.store.state.settings.favorites;
                match f.iter().position(|x| *x == id) {
                    Some(i) => {
                        f.remove(i);
                    }
                    None => f.push(id),
                }
                self.persist();
            }
            Msg::OpenModelMenu(model_id) => {
                self.model_menu = Some(ModelMenu { model_id, at: self.cursor, naming: None });
            }
            Msg::CloseModelMenu => {
                self.model_menu = None;
                return iced::widget::operation::focus(crate::popups::MODEL_SEARCH_ID);
            }
            Msg::NicknameEdit => {
                if let Some(menu) = &mut self.model_menu {
                    menu.naming = Some(self.store.state.settings.nickname(&menu.model_id).unwrap_or_default().to_owned());
                    return iced::widget::operation::focus(crate::popups::NICKNAME_ID).chain(iced::widget::operation::select_all(crate::popups::NICKNAME_ID));
                }
            }
            Msg::NicknameInput(typed) => {
                if let Some(ModelMenu { naming: Some(name), .. }) = &mut self.model_menu {
                    *name = typed.chars().take(NICKNAME_MAX).collect();
                }
            }
            Msg::NicknameSave => {
                // A name with no words in it takes the nickname away, as Reset does.
                if let Some(ModelMenu { model_id, naming: Some(name), .. }) = self.model_menu.take()
                    && self.store.state.settings.set_nickname(&model_id, &name)
                {
                    self.persist();
                }
                return iced::widget::operation::focus(crate::popups::MODEL_SEARCH_ID);
            }
            Msg::NicknameReset => {
                if let Some(menu) = self.model_menu.take() && self.store.state.settings.set_nickname(&menu.model_id, "") {
                    self.persist();
                }
                return iced::widget::operation::focus(crate::popups::MODEL_SEARCH_ID);
            }
            Msg::SetDefaultProvider(p) => {
                self.store.state.settings.default_provider = p;
                self.provider = p;
                self.persist();
            }
            Msg::PickLevel(index) => {
                self.tune_update(&Msg::TuneTier(index));
                self.popup = None;
            }
            Msg::FreshOpen => {
                self.thread_menu = None;
                self.fresh_open = true;
            }
            Msg::PickAgent(id) => {
                let lead = self.store.state.lead_of(&id).to_owned();
                self.crew_tab.insert(lead, id.clone());
                self.panel.note = None;
                self.markdown_for(&id);
                self.active_thread = Some(id);
                self.page = Page::Chat;
            }
            Msg::ToggleAddAgent => {
                self.thread_menu = None;
                self.adding_agent = !self.adding_agent;
            }
            Msg::FreshClose => self.fresh_open = false,
            _ => {}
        }
        Task::none()
    }
}
