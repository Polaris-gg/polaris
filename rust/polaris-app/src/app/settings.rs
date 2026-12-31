//! Changes of settings that need more than a new value.

use super::*;

/// The family the interface wears: an uploaded font, else a picked system family.
pub fn ui_family(st: &Settings) -> Option<String> {
    st.custom_font.as_ref().map(|f| f.family.clone()).or_else(|| st.font_family.clone())
}

/// The picker's entry for "no custom font".
pub const DEFAULT_FONT_LABEL: &str = "Default (Inter)";
/// Shown in the list of fonts for code when the user has not picked one.
pub const DEFAULT_CODE_FONT_LABEL: &str = "System monospace";

/// Native file dialog for a font, through whatever the desktop provides.
pub(super) async fn pick_font() -> Option<PathBuf> {
    polaris_core::platform::pick(Pick::File, "Choose a font", &["ttf", "otf"]).await.into_iter().next()
}

impl App {
    /// One of the settings is changed.
    pub(super) fn settings_msg(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::NextScheme => {
                let (next, name) = match self.scheme() {
                    Scheme::System => (Scheme::Light, "Light"),
                    Scheme::Light => (Scheme::Dark, "Dark"),
                    Scheme::Dark => (Scheme::System, "System"),
                };
                self.say_on("appearance", crate::notes::Tone::Info, format!("Appearance: {name}"), "");
                return self.update_inner(Msg::SetScheme(next));
            }
            Msg::Scale(delta) => {
                let s = &mut self.store.state.settings;
                s.text_scale = ((s.text_scale + delta) * 100.0).round().clamp(80.0, 140.0) / 100.0;
                self.persist();
            }
            Msg::Toggle(flag) => {
                // Without room beside the chat, the details open over it from their button.
                if matches!(flag, Flag::Details) && !self.details_fit() {
                    self.popup = match self.popup.take() {
                        Some(p) if p.kind == PopupKind::Details => None,
                        _ => Some(Popup { kind: PopupKind::Details, hover: false }),
                    };
                    return Task::none();
                }
                if matches!(flag, Flag::RightPanel) {
                    (self.panel.maximized, self.panel.dragging) = (false, false);
                }
                let s = &mut self.store.state.settings;
                match flag {
                    Flag::ConfirmDelete => s.confirm_delete = !s.confirm_delete,
                    Flag::ConfirmDeleteThread => s.confirm_delete_thread = !s.confirm_delete_thread,
                    Flag::WriteTitles => s.write_titles = !s.write_titles,
                    Flag::SettleMerged => s.settle_merged = !s.settle_merged,
                    Flag::ConfirmUnpin => s.confirm_unpin = !s.confirm_unpin,
                    Flag::ConfirmArchive => s.confirm_archive = !s.confirm_archive,
                    Flag::ProactivePanels => s.proactive_panels = !s.proactive_panels,
                    Flag::WorktreeFromRemote => s.worktree_from_remote = !s.worktree_from_remote,
                    Flag::WordWrap => {
                        s.set_wraps(!s.wraps());
                        // Blocks that were switched one by one go by it again.
                        (self.blocks.straight, self.blocks.turned) = (s.code_straight, Default::default());
                    }
                    Flag::AutoResume => s.auto_resume = !s.auto_resume,
                    Flag::SnoozeLimited => s.snooze_limited = !s.snooze_limited,
                    Flag::LookForUpdates => s.look_for_updates = !s.look_for_updates,
                    Flag::ContinueAfterRestart => s.continue_after_restart = !s.continue_after_restart,
                    Flag::RightPanel => s.show_right_panel = !s.show_right_panel,
                    Flag::Details => s.show_details = !s.show_details,
                    Flag::Calm => s.calm = !s.calm,
                    Flag::FontSmoothing => s.font_smoothing = !s.font_smoothing,
                    Flag::ComposerBeam => s.composer_beam = !s.composer_beam,
                    Flag::IdleBeam => s.idle_beam = !s.idle_beam,
                    Flag::FoldComposer => s.fold_composer = !s.fold_composer,
                    Flag::LiquidMenu => s.liquid_menu = !s.liquid_menu,
                    Flag::Snow => s.snow = !s.snow,
                    Flag::Ice => s.ice = !s.ice,
                    Flag::UsageAlways => s.usage_always_show = !s.usage_always_show,
                    Flag::UsageMeter => s.usage_meter = !s.usage_meter,
                    Flag::ContextMeter => s.context_meter = !s.context_meter,
                    Flag::IsolateNew => s.isolate_new_projects = !s.isolate_new_projects,
                    Flag::SidebarArtwork => s.sidebar_artwork = !s.sidebar_artwork,
                    Flag::Discord => s.discord = !s.discord,
                    Flag::TeamBriefing => s.team_briefing = !s.team_briefing,
                    Flag::DiscordProject => s.discord_show_project = !s.discord_show_project,
                    Flag::DiscordNames => s.discord_show_names = !s.discord_show_names,
                    Flag::PlanMode => s.plan_mode = !s.plan_mode,
                    Flag::Keywords => s.keywords_on = !s.keywords_on,
                    Flag::KeywordOffers => s.keyword_offers = !s.keyword_offers,
                    Flag::InAppNotifications => s.in_app_notifications = !s.in_app_notifications,
                    Flag::SlashSkills => s.slash_skills = !s.slash_skills,
                }
                if matches!(flag, Flag::Keywords | Flag::KeywordOffers) {
                    self.keywords.adding = None;
                    self.refresh_keyword_offers();
                }
                self.persist();
                self.sync_presence();
            }
            Msg::SetTheme(id) => {
                self.store.state.settings.theme = id;
                let r = self.store.save();
                self.report(r);
            }
            Msg::SetScheme(scheme) => {
                let s = &mut self.store.state.settings;
                s.follow_system = scheme == Scheme::System;
                if !s.follow_system {
                    s.dark = scheme == Scheme::Dark;
                    self.dark = s.dark;
                }
                let r = self.store.save();
                self.report(r);
                return iced::system::theme().map(Msg::SystemTheme);
            }
            Msg::SystemTheme(mode) => match mode {
                iced::theme::Mode::Light => self.system_dark = false,
                iced::theme::Mode::Dark => self.system_dark = true,
                iced::theme::Mode::None => {}
            },
            Msg::SetOrb(state, variant) => {
                if state == "reset" {
                    self.store.state.settings.orb_looks.clear();
                    self.persist();
                } else {
                    self.set_orb(&state, &variant);
                }
            }
            Msg::FrogPreview(s) => self.frog_preview = s,
            Msg::SetMascot(m) => {
                self.store.state.settings.mascot = m;
                self.persist();
            }
            Msg::SetNotificationMode(mode) => {
                self.store.state.settings.notification_mode = mode;
                if !mode.alerts() {
                    drop(self.outside.clear());
                }
                self.persist();
            }
            Msg::Set(set) => {
                let s = &mut self.store.state.settings;
                match set {
                    Set::StartPage(page) => {
                        s.start_page = page;
                        // The thread behind the dashboard, which has no switch of its own any more.
                        s.open_last_thread |= page == StartPage::LastThread;
                    }
                    Set::UsageLow(left) => s.usage_low = left,
                    Set::DiffColors(colors) => s.diff_colors = colors,
                    Set::Contrast(percent) => s.contrast = percent,
                    Set::PanelMotion(ms) => s.panel_motion = ms,
                    Set::Submodules(which) => s.worktree_submodules = which,
                    Set::TerminalFont(family) => s.terminal_font_family = family,
                    Set::TerminalSize(size) => s.terminal_font_size = size,
                    Set::PromptFont(family) => s.prompt_font_family = family,
                    Set::PromptSize(size) => s.prompt_font_size = size,
                }
                crate::uifont::set_own(&self.store.state.settings);
                self.persist();
            }
            Msg::SetFollowUp(how) => {
                self.store.state.settings.follow_up = how;
                let r = self.store.save();
                self.report(r);
            }
            Msg::SetSendKey(key) => {
                self.store.state.settings.send_key = key;
                self.persist();
            }
            Msg::SetChatWidth(width) => {
                self.store.state.settings.chat_width = width;
                self.persist();
            }
            Msg::SetHours(hours) => {
                self.store.state.settings.hours = hours;
                hours.set();
                self.persist();
            }
            Msg::SetResponseStreaming(mode) => {
                self.store.state.settings.response_streaming = mode;
                let r = self.store.save();
                self.report(r);
                // A reply that is being written goes by the new choice from here.
                self.streams_look();
            }
            Msg::SetAutoSettle(days) => {
                self.store.state.settings.auto_settle_days = days;
                let r = self.store.save();
                self.report(r);
            }
            Msg::SetTextModel(id) => {
                self.store.state.settings.text_model = Some(id).filter(|id| !id.is_empty());
                let r = self.store.save();
                self.report(r);
            }
            Msg::SetProjectsIn(place) => {
                self.store.state.settings.projects_in = place;
                self.import_armed = false;
                let r = self.store.save();
                self.report(r);
            }
            Msg::WipeKeep(keep) => (self.wipe_keep, self.wipe_armed) = (keep, false),
            Msg::WipeArm(on) => self.wipe_armed = on,
            Msg::Wipe => {
                self.wipe_armed = false;
                if !self.running.is_empty() {
                    self.say(Tone::Warn, "An agent is still working", "Wipe when it has finished.");
                    return Task::none();
                }
                // Paired devices are wiped too: none may be let in, or noted, after that.
                self.link.stop();
                // What agents still have going goes with their threads.
                for thread in self.resting.keys().cloned().collect::<Vec<_>>() {
                    self.end_rest(&thread);
                }
                // So are the sign-ins of web pages, which are in files that the browser holds on to.
                self.web.end(true);
                if let Err(e) = self.store.wipe(self.wipe_keep) {
                    self.failed("Could not wipe the data", e);
                    return Task::none();
                }
                // Start over in a fresh window: nothing loaded from the old data stays in memory.
                return match std::env::current_exe().map_err(anyhow::Error::from).and_then(|exe| crate::driver::restart(&exe)) {
                    Ok(()) => {
                        crate::leave::for_certain(std::time::Duration::ZERO);
                        iced::exit()
                    }
                    Err(e) => {
                        self.warn_for_good("Wiped. Restart Polaris to finish", format!("{e:#}"));
                        Task::none()
                    }
                };
            }
            Msg::PickFont => return Task::perform(pick_font(), Msg::FontPicked),
            Msg::FontPicked(None) => {}
            Msg::FontPicked(Some(path)) => match polaris_core::font::install(&path) {
                Ok(f) => {
                    let load = polaris_core::font::load(&f).map(|b| iced::font::load(b).map(|r| Msg::FontLoaded(r.map_err(|e| format!("{e:?}")))));
                    crate::uifont::set(Some(&f.family));
                    self.store.state.settings.custom_font = Some(f);
                    self.store.state.settings.font_family = None;
                    self.persist();
                    return load.unwrap_or_else(Task::none);
                }
                Err(e) => self.failed("Could not add the font", e),
            },
            Msg::SetFont(family) => {
                // A system family replaces an uploaded font.
                polaris_core::font::remove();
                let st = &mut self.store.state.settings;
                st.custom_font = None;
                st.font_family = (family != DEFAULT_FONT_LABEL).then_some(family);
                crate::uifont::set(st.font_family.as_deref());
                self.persist();
            }
            Msg::SetCodeFont(family) => {
                let st = &mut self.store.state.settings;
                st.code_font_family = (family != DEFAULT_CODE_FONT_LABEL).then_some(family);
                crate::uifont::set_own(st);
                self.persist();
            }
            Msg::ResetFont => {
                polaris_core::font::remove();
                let st = &mut self.store.state.settings;
                st.custom_font = None;
                st.font_family = None;
                crate::uifont::set(None);
                self.persist();
            }
            Msg::FontLoaded(Err(e)) => self.failed("Could not load the font", e),
            Msg::FontLoaded(Ok(())) => crate::uifont::refresh(),
            Msg::FamiliesLoaded(f) => self.font_families = f,
            _ => {}
        }
        Task::none()
    }
}
