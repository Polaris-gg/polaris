//! Settings: a nav sidebar (same sections as the web app) and section cards.

use crate::app::*;
use crate::browser_tab::{DEVICES, WebMsg, ZOOMS};
use crate::diff_tab::DiffMsg;
use crate::icons::icon;
use crate::own_icons::{IconMsg, Of};
use crate::theme::Tokens;
use crate::thread_menu::{MenuMsg, MenuPage};
use crate::view::*;
use iced::widget::{Column, button, column, container, row, space, text_input};
use crate::ui;
use crate::uifont::{self, text};
use iced::{Alignment, Background, Border, Color, Length, Padding};
use polaris_core::browser::Recording;
use polaris_core::clock::Hours;
use polaris_core::model::*;

fn section_icon(s: Section) -> &'static str {
    match s {
        Section::Project => "panels-top-left",
        Section::General => "settings-2",
        Section::Appearance => "palette",
        Section::Keybindings => "keyboard",
        Section::SnapShots => "snap-shot",
        Section::Providers => "bot",
        Section::AcpAgents => "plug",
        Section::Integrations => "blocks",
        Section::ScheduledTasks => "calendar-clock",
        Section::SourceControl => "git-branch",
        Section::Storage => "hard-drive",
        Section::Connections => "link-2",
        Section::Archive => "archive",
        Section::Updates => "download",
        Section::Diagnostics => "activity",
        Section::Licenses => "scroll-text",
    }
}

/// One of the ways a new tab of the browser can begin, by its name in a list.
#[derive(Clone, PartialEq)]
struct Way(String, NewPage);

impl std::fmt::Display for Way {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Quiet days after which a thread settles.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Days(pub u32);

impl std::fmt::Display for Days {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            0 => f.write_str("Never"),
            1 => f.write_str("After 1 day"),
            n => write!(f, "After {n} days"),
        }
    }
}

/// The percent left of a limit from which on its usage counts as low.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Low(u32);

impl std::fmt::Display for Low {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            0 => f.write_str("Off"),
            n => write!(f, "{n} % left"),
        }
    }
}

/// The size of a font.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Px(u32);

impl std::fmt::Display for Px {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} px", self.0)
    }
}

impl App {
    /// The settings sidebar (`SettingsSidebarNav.tsx`): a search over every setting, the sections,
    /// and Back at its foot.
    pub fn settings_sidebar(&self, t: Tokens, current: Section) -> El<'_> {
        let query = self.settings_search.trim();
        let field = crate::fields::input("Search", &self.settings_search, Msg::SettingsSearch, |i| {
            i.id(SEARCH_ID).font(uifont::medium()).size(t.s(14.0)).padding(0).on_submit(Msg::SettingsFound).style(move |_, s| text_input::Style { placeholder: t.sidebar_muted, value: t.sidebar_foreground, ..ui::bare_style(t, s) }).width(Length::Fill)
        });
        let end: El<'_> = if query.is_empty() {
            ui::kbd(t, "/")
        } else {
            let face = button(container(icon("x", t.s(12.0), t.sidebar_muted)).center(t.s(20.0))).padding(0).on_press(Msg::SettingsSearch(String::new())).style(|_, _| button::Style::default());
            crate::anim::hover(face, t.row_hover, 6.0).into()
        };
        let search = container(row![icon("search", t.s(16.0), ui::fade(t.sidebar_muted, 0.8)), field, end].spacing(8).align_y(Alignment::Center)).center_y(t.s(32.0)).padding([0, 8]).width(Length::Fill);

        let mut nav = Column::new().spacing(4);
        if query.is_empty() {
            // What is opened from a page is a part of it.
            let current = if Section::ALL.contains(&current) { current } else { Section::General };
            for s in Section::ALL {
                nav = nav.push(crate::sidebar::side_row(t, section_icon(s), s.label(), s == current, Msg::GoSection(s)));
            }
        } else {
            let found = search_settings(query);
            if found.is_empty() {
                nav = nav.push(container(text("No settings found").size(t.s(12.0)).color(t.sidebar_muted)).center_x(Length::Fill).padding([24, 8]));
            }
            for (i, (title, section)) in found.into_iter().enumerate() {
                let words = column![
                    crate::fit::fit(title, t.s(14.0)).font(uifont::medium()).color(t.sidebar_foreground),
                    crate::fit::fit(section.label(), t.s(11.0)).color(ui::fade(t.sidebar_muted, 0.75)),
                ]
                .width(Length::Fill);
                let line = row![container(icon(section_icon(section), t.s(14.0), ui::fade(t.sidebar_muted, 0.6))).padding(Padding { top: 2.0, ..Padding::ZERO }), words].spacing(8);
                let face = button(container(line).padding(8).width(Length::Fill)).padding(0).width(Length::Fill).on_press(Msg::GoSetting(title, section)).style(|_, _| button::Style::default());
                // Enter opens the first match, so it is the one marked.
                nav = nav.push(crate::anim::hover(face, t.row_hover, 10.0).selected(i == 0, t.row_active, None));
            }
        }
        let list = column![search, nav].spacing(8).padding(8);
        let foot = container(crate::sidebar::back_button(t, Msg::CloseSettings)).padding(8);
        let body = column![container(smooth(t, list, 3, false)).height(Length::Fill), foot];
        crate::sidebar::sidebar_frame(self, t, self.sidebar_head(t), body.into())
    }

    pub fn settings_page(&self, t: Tokens, s: Section) -> El<'_> {
        let body: Column<'_, Msg> = match s {
            Section::Project => self.s_projects(t),
            Section::General => self.s_general(t),
            Section::Appearance => self.s_appearance(t),
            Section::Keybindings => self.keys_page(t),
            Section::Providers => self.s_providers(t),
            Section::AcpAgents => self.s_acp(t),
            Section::SourceControl => self.source_page(t),
            Section::Storage => self.s_storage(t),
            Section::Archive => self.s_archive(t),
            Section::Integrations => self.s_integrations(t),
            Section::ScheduledTasks => self.s_tasks(t),
            Section::SnapShots => self.s_snapshots(t),
            Section::Connections => self.s_connections(t),
            Section::Updates => self.s_updates(t),
            Section::Diagnostics => self.diagnostics_page(t),
            Section::Licenses => self.licenses_page(t),
        };
        let page = container(body.spacing(32)).padding(Padding { top: 24.0, right: 24.0, bottom: 48.0, left: 24.0 });
        let seek = self.settings_seek.1.map(|title| crate::anim::Seek { n: self.settings_seek.0, names: on_page(title), ring: Some(t.primary), still: self.settings().calm });
        smooth_seek(t, container(container(page).max_width(896)).center_x(Length::Fill), key_of(&s.label()), seek)
    }

    // -- sections -----------------------------------------------------------

    fn s_general(&self, t: Tokens) -> Column<'_, Msg> {
        let st = self.settings();
        let providers: Vec<ProviderKind> = ProviderKind::ALL.to_vec();
        let toggle = |label: &'static str, desc: &'static str, on: bool, f: Flag| setting_row(t, label, desc, sw(t, on, move |_| Msg::Toggle(f)));
        let days: Vec<Days> = [0, 1, 3, 7, 14, 30, 90].map(Days).to_vec();
        column![
            card(
                t,
                Some("New threads"),
                vec![
                    setting_row(
                        t,
                        "Agent",
                        "Used for new threads.",
                        row![provider_glyph(t, st.default_provider), ghost_pick(t, providers, Some(st.default_provider), Msg::SetDefaultProvider)].spacing(4).align_y(Alignment::Center).into(),
                    ),
                    toggle("Isolate new projects", "Run agents in a sandbox that can only write to the project folder.", st.isolate_new_projects, Flag::IsolateNew),
                    toggle("Start from origin", "New worktrees begin at the latest commit of your branch on origin, not at the one you have here. A branch with commits that are only here is taken as it is.", st.worktree_from_remote, Flag::WorktreeFromRemote),
                    setting_row(t, "Submodules", "How new worktrees populate git submodules.", ghost_pick(t, Submodules::ALL.to_vec(), Some(st.worktree_submodules), |to| Msg::Set(Set::Submodules(to))).into()),
                ]
            ),
            card(
                t,
                Some("Chat"),
                vec![toggle("Collapse composer on scroll", "Fold the composer of a thread into a single line while you scroll its messages. Click it or start typing to unfold it.", st.fold_composer, Flag::FoldComposer), toggle("Liquid composer menu", "Swap the composer's paperclip for a “+” whose actions (files, commands and skills, file mentions) pop out as liquid chips. In Calm mode the paperclip stays.", st.liquid_menu, Flag::LiquidMenu), setting_row(t, "Send shortcut", "Choose when Enter sends a prompt or inserts a new line.", ghost_pick(t, SendKey::ALL.to_vec(), Some(st.send_key), Msg::SetSendKey).into()), setting_row(
                    t,
                    "Follow-up behavior",
                    // Where Ctrl + Enter is what sends, the button still does the opposite with it.
                    match (st.send_key == SendKey::Enter, cfg!(target_os = "macos")) {
                        (true, true) => "Queue follow-ups while the agent runs or steer the current run. Press ⌘ + Enter to do the opposite for one message.",
                        (true, false) => "Queue follow-ups while the agent runs or steer the current run. Press Ctrl + Enter to do the opposite for one message.",
                        (false, true) => "Queue follow-ups while the agent runs or steer the current run. Click Send with ⌘ held to do the opposite for one message.",
                        (false, false) => "Queue follow-ups while the agent runs or steer the current run. Click Send with Ctrl held to do the opposite for one message.",
                    },
                    ghost_pick(t, polaris_core::model::FollowUp::ALL.to_vec(), Some(st.follow_up), Msg::SetFollowUp).into(),
                )]
                .into_iter()
                // Says what the chosen way does, as in the Electron app.
                .chain([setting_row(t, "Response streaming", st.response_streaming.description(), ghost_pick(t, polaris_core::streaming::Mode::ALL.to_vec(), Some(st.response_streaming), Msg::SetResponseStreaming).into())])
                .chain([toggle("Proactive panels", "Open the changes beside the chat when a turn edits at least 3 files or 50 lines, unless you open something else there meanwhile.", st.proactive_panels, Flag::ProactivePanels)])
                .chain(cfg!(target_os = "linux").then(|| {
                    let pick = ghost_pick(t, TestWindows::ALL.to_vec(), Some(st.test_windows), |to| Msg::Tests(crate::testwin::TestMsg::Set(to)));
                    setting_row(t, "Test windows", "Where the windows go that agents open while they test an app. Inside Polaris they show in the panel's Tests tab. Needs Xwayland; counts from the next message.", pick.into())
                }))
                .collect(),
            ),
            card(
                t,
                Some("Behavior"),
                vec![
                    setting_row(t, "Time format", "System default follows this computer's clock.", ghost_pick(t, Hours::EVERY.to_vec(), Some(st.hours), Msg::SetHours).into()),
                    setting_row(
                        t,
                        "Thread notifications",
                        "System alerts when a thread finishes, fails, or needs input or approval. Applies to this device while Polaris is open.",
                        ghost_pick(t, polaris_core::notify::Mode::ALL.to_vec(), Some(st.notification_mode), Msg::SetNotificationMode).into(),
                    ),
                    toggle("In-app notifications", "Show a toast when another thread finishes, fails, or needs input or approval while this app has focus.", st.in_app_notifications, Flag::InAppNotifications),
                    setting_row(t, "Hide whitespace changes", "Set whether the Diff tab leaves out changes of nothing but blanks.", sw(t, !st.diff.blanks, |_| Msg::Diff(DiffMsg::Space))),
                    setting_row(t, "Default diff file state", "Start with files expanded or collapsed when opening diffs.", one_of(t, ["Collapsed", "Expanded"], st.diff.open, DiffMsg::StartOpen)),
                    setting_row(t, "Diff layout", "Show diffs stacked or side by side. The toggle in the diff toolbar changes this too.", one_of(t, ["Stacked", "Split"], st.diff.split, DiffMsg::Split)),
                    toggle("Show skills in slash menu", "Also include skills in the / command menu. Skills always appear when you type $.", st.slash_skills, Flag::SlashSkills),
                    self.text_model_row(t),
                    toggle("Write thread titles", "A small model finds a title for each new thread. Otherwise the first words of its message are the title.", st.write_titles, Flag::WriteTitles),
                ]
            ),
            self.voice_card(t),
            self.keywords_card(t),
            self.projects_card(t),
            card(
                t,
                Some("Organization"),
                vec![
                    setting_row(
                        t,
                        "Settle quiet threads",
                        "Threads with nothing new move under Settled in the sidebar. You can always settle, un-settle or snooze one by right-clicking it.",
                        ghost_pick(t, days, Some(Days(st.auto_settle_days)), |d: Days| Msg::SetAutoSettle(d.0)).into(),
                    ),
                    toggle("Settle merged threads", "A thread settles once its pull request is merged, unless something still goes on in it. One whose pull request was closed always settles.", st.settle_merged, Flag::SettleMerged),
                    toggle("Auto-resume limited threads", "Threads that stop at a usage limit go on once it is reset. Each one can be kept from it over its composer.", st.auto_resume, Flag::AutoResume),
                    toggle("Snooze limited threads", "Threads that stop at a usage limit are snoozed until it is reset. With auto-resume they go on when they wake.", st.snooze_limited, Flag::SnoozeLimited),
                    toggle("Continue threads after restarts", "Threads that were cut off by an update, a crash or a restart of the computer go on when Polaris starts.", st.continue_after_restart, Flag::ContinueAfterRestart),
                    setting_row(
                        t,
                        "Open Polaris on",
                        "What you see when Polaris opens: the dashboard with your threads and activity, the thread you used last, or a new thread in the project you used last.",
                        ghost_pick(t, StartPage::ALL.to_vec(), Some(st.start_page), |to| Msg::Set(Set::StartPage(to))).into(),
                    ),
                ]
            ),
            card(
                t,
                Some("Confirmations"),
                vec![
                    toggle("Confirm before unpinning a thread", "Ask before the pin is taken off a thread.", st.confirm_unpin, Flag::ConfirmUnpin),
                    toggle("Confirm before archiving a thread", "Ask before a thread goes into the archive.", st.confirm_archive, Flag::ConfirmArchive),
                    toggle("Confirm before deleting a thread", "Ask before a thread and its conversation are deleted for good.", st.confirm_delete_thread, Flag::ConfirmDeleteThread),
                    toggle("Confirm before deleting a project", "Ask before removing a project and its threads.", st.confirm_delete, Flag::ConfirmDelete),
                ]
            ),
            card(t, Some("About"), vec![setting_row(t, "Polaris Rust", concat!("Version ", env!("CARGO_PKG_VERSION")), space().into())]),
            card(
                t,
                Some("Diagnostics"),
                vec![
                    setting_row(t, "Diagnostics", "See what Polaris runs at the moment and what it takes, and copy what a report of a fault should say.", small_button(t, "View diagnostics", Msg::GoSection(Section::Diagnostics), false)),
                    setting_row(t, "Open-source licenses", "Notices for the libraries, pictures and fonts in Polaris.", small_button(t, "View licenses", Msg::GoSection(Section::Licenses), false)),
                ]
            ),
            self.legacy_section(t),
        ]
    }

    /// The model for commit messages and descriptions.
    fn text_model_row(&self, t: Tokens) -> El<'_> {
        let mut models = vec![crate::tasks::Choice(String::new(), "Automatic".into())];
        models.extend(self.writer_choices());
        let set = self.settings().text_model.clone().unwrap_or_default();
        let picked = models.iter().find(|c| c.0 == set).or(models.first()).cloned();
        let pick = ghost_pick(t, models, picked, |c: crate::tasks::Choice| Msg::SetTextModel(c.0)).width(t.s(220.0));
        setting_row(t, "Text generation model", "Writes commit messages, descriptions of pull requests and titles of threads. Automatic takes one of the thread's agent.", pick.into())
    }

    /// "Legacy features" (`LegacyFeaturesSection`), the last part of the page: it stays folded
    /// until it is asked for, and holds what is kept for those who miss it.
    fn legacy_section(&self, t: Tokens) -> El<'_> {
        let open = self.legacy_open;
        // The name and its arrow are one button, and the name lights up under the pointer.
        let name = row![text("Legacy features").size(t.s(14.0)), icon(if open { "chevron-down" } else { "chevron-right" }, t.s(16.0), t.muted_foreground)].spacing(8).align_y(Alignment::Center);
        let head = button(container(name).center_y(t.s(32.0)).padding([0, 16]).width(Length::Fill)).padding(0).width(Length::Fill).on_press(Msg::ToggleLegacy).style(move |_, status| button::Style {
            text_color: if matches!(status, button::Status::Hovered | button::Status::Pressed) { t.foreground } else { ui::fade(t.foreground, 0.7) },
            ..Default::default()
        });
        let mut all = column![head].spacing(10).width(Length::Fill);
        if open {
            // The Electron app's words, and the agents that are told to plan so far.
            let plan = setting_row(t, LEGACY[0], "Restore Build/Plan, /plan, /default, and Shift+Tab. Off uses build mode. Antigravity, Grok and Pi threads have no such switch.", sw(t, self.settings().plan_mode, |_| Msg::Toggle(Flag::PlanMode)));
            let context = setting_row(t, LEGACY[1], "Shows context window usage as a circular indicator in the composer.", sw(t, self.settings().context_meter, |_| Msg::Toggle(Flag::ContextMeter)));
            all = all.push(card(t, None, vec![plan, context]));
        }
        all.into()
    }

    /// Where new projects go, and moving the active ones there.
    fn projects_card(&self, t: Tokens) -> El<'_> {
        use polaris_core::clone::{IN_DOCUMENTS, IN_HOME, projects_root};
        let root = self.projects_root();
        let places: Vec<crate::tasks::Choice> = [IN_DOCUMENTS, IN_HOME].iter().map(|p| crate::tasks::Choice((*p).to_owned(), crate::add_project::tilde(&projects_root(p)))).collect();
        let current = places.iter().find(|c| projects_root(&c.0) == root).cloned();
        let candidates = self.import_candidates();
        let names: Vec<&str> = candidates.iter().map(|p| p.name.as_str()).collect();
        let (desc, control): (String, El<'_>) = if candidates.is_empty() {
            ("Every project with active threads is already there. Settled projects stay where they are.".into(), space().into())
        } else if self.import_armed {
            (
                format!(
                    "Moves {} into {} as name-#n, so nothing is copied. Polaris follows them; tools and terminals open in the old folders do not. Claude threads in them may not resume their old session.",
                    names.join(", "),
                    crate::add_project::tilde(&root)
                ),
                row![
                    button(text("Cancel").size(t.s(12.0))).on_press(Msg::ImportArm(false)).padding([6, 12]).flat(None, t.accent, t.foreground, 8.0),
                    button(text(format!("Move {}", candidates.len())).size(t.s(12.0)).color(t.primary_foreground)).on_press(Msg::ImportActive).padding([6, 12]).flat(Some(t.primary), t.primary_hover, t.primary_foreground, 8.0),
                ]
                .spacing(6)
                .into(),
            )
        } else {
            (
                format!("{} {} active threads and {} outside the projects folder. Settled projects stay where they are.", names.join(", "), if candidates.len() == 1 { "has" } else { "have" }, if candidates.len() == 1 { "is" } else { "are" }),
                button(text("Import…").size(t.s(12.0))).on_press(Msg::ImportArm(true)).padding([6, 12]).flat(Some(t.accent), t.border, t.foreground, 8.0),
            )
        };
        card(
            t,
            Some("Projects"),
            vec![
                setting_row(
                    t,
                    "Projects folder",
                    "Where new and cloned projects go, as name-#1, name-#2, …",
                    ghost_pick(t, places, current, |c: crate::tasks::Choice| Msg::SetProjectsIn(c.0)).into(),
                ),
                setting_row(t, "Import active projects", &desc, control),
            ],
        )
    }

    /// The three color schemes, each drawn as a miniature of the app.
    fn schemes(&self, t: Tokens) -> El<'_> {
        let (st, current) = (self.settings(), self.scheme());
        let look = |dark: bool| if st.calm { Tokens::calm(dark) } else { self.theme_tokens(&st.theme, dark) };
        let mut cards = iced::widget::Row::new().spacing(14);
        for (scheme, label) in [(Scheme::System, "System"), (Scheme::Light, "Light"), (Scheme::Dark, "Dark")] {
            let preview: El<'_> = match scheme {
                Scheme::Light => miniature(look(false)),
                Scheme::Dark => miniature(look(true)),
                Scheme::System => row![miniature(look(false)), miniature(look(true))].into(),
            };
            let on = scheme == current;
            cards = cards.push(
                button(column![preview, container(text(label).size(t.s(12.0)).color(if on { t.foreground } else { t.muted_foreground })).center_x(Length::Fill)].spacing(7))
                    .on_press(Msg::SetScheme(scheme))
                    .width(Length::FillPortion(1))
                    .padding(8)
                    .style(move |_, status| button::Style {
                        background: Some(Background::Color(if matches!(status, button::Status::Hovered) { t.accent } else { t.card })),
                        text_color: t.foreground,
                        border: Border { color: if on { t.primary } else { crate::theme::edge(t.card, t.input) }, width: if on { 1.5 } else { 1.0 }, radius: 14.0.into() },
                        ..Default::default()
                    }),
            );
        }
        titled(t, "Color scheme", cards.into())
    }

    /// The themes there are: each one's id, and what it is called.
    pub(crate) fn theme_names(&self) -> Vec<(&str, &str)> {
        let mut all = vec![("polaris", "Polaris")];
        if self.looks.matugen.is_some() || self.settings().theme == crate::looks::MATUGEN_THEME_ID {
            all.push((crate::looks::MATUGEN_THEME_ID, "Matugen (live)"));
        }
        all.extend(crate::palettes::THEMES.iter().map(|p| (p.0, p.1)));
        all.extend(self.store.state.themes.iter().map(|x| (x.id.as_str(), x.label.as_str())));
        all
    }

    /// The theme library: each card shows its light and dark colors.
    fn themes(&self, t: Tokens) -> El<'_> {
        let (chosen, ids) = (self.settings().theme.clone(), self.theme_names());
        let orb = |look: Tokens| -> El<'_> {
            let fill = iced::Gradient::Linear(iced::gradient::Linear::new(std::f32::consts::PI * 1.15).add_stop(0.05, look.primary_text).add_stop(0.75, look.background).add_stop(1.0, look.sidebar));
            container(space().width(52).height(52))
                .style(move |_| container::Style { background: Some(Background::Gradient(fill)), border: Border { color: Color::from_rgba(0.5, 0.5, 0.5, 0.35), width: 1.0, radius: 26.0.into() }, ..Default::default() })
                .into()
        };
        let mut grid = Column::new().spacing(10);
        for line in ids.chunks(3) {
            let mut r = iced::widget::Row::new().spacing(10);
            for (id, label) in line {
                let on = chosen == *id;
                let mark: El<'_> = if on { icon("circle-check", t.s(15.0), t.primary_text).into() } else { space().width(t.s(15.0)).into() };
                let body = column![
                    container(row![orb(self.theme_tokens(id, false)), orb(self.theme_tokens(id, true))].spacing(18)).center_x(Length::Fill),
                    row![text(*label).size(t.s(13.0)).width(Length::Fill), mark].align_y(Alignment::Center),
                ]
                .spacing(16);
                r = r.push(
                    button(body)
                        .on_press(Msg::SetTheme((*id).to_owned()))
                        .width(Length::FillPortion(1))
                        .padding(Padding { top: 18.0, right: 14.0, bottom: 12.0, left: 14.0 })
                        .style(move |_, status| button::Style {
                            background: Some(Background::Color(if matches!(status, button::Status::Hovered) { t.accent } else { t.card })),
                            text_color: t.foreground,
                            border: Border { color: if on { t.primary } else { crate::theme::edge(t.card, t.input) }, width: if on { 1.5 } else { 1.0 }, radius: 14.0.into() },
                            ..Default::default()
                        }),
                );
            }
            for _ in line.len()..3 {
                r = r.push(space().width(Length::FillPortion(1)));
            }
            grid = grid.push(r);
        }
        let paused = self.calm().then(|| container(text(crate::calm::PAUSED).size(t.s(14.0)).color(t.muted_foreground)).padding([0, 16]));
        titled(t, "Themes", Column::new().push(paused).push(grid).spacing(12).into())
    }

    fn s_appearance(&self, t: Tokens) -> Column<'_, Msg> {
        let st = self.settings();
        let seg = |label: &'static str, _on: bool, msg: Msg| -> El<'_> { small_button(t, label, msg, false) };
        let pct = format!("{}%", (st.text_scale * 100.0).round());
        let stepper = row![seg("−", false, Msg::Scale(-0.05)), container(text(pct).size(t.s(12.0))).center_x(48), seg("+", false, Msg::Scale(0.05))]
            .spacing(6)
            .align_y(Alignment::Center);
        // A click with Ctrl brings it back to 100 percent.
        let contrast = iced::widget::slider(50..=200, st.contrast, |v| Msg::Set(Set::Contrast(v))).step(5u32).default(100u32).width(180);
        let contrast = row![text(format!("{}%", st.contrast)).size(t.s(12.0)).color(t.muted_foreground), contrast].spacing(10).align_y(Alignment::Center);
        let slides = if st.panel_motion == 0 { "Off".into() } else { format!("{} ms", st.panel_motion) };
        let slide = iced::widget::slider(0..=400, st.panel_motion, |ms| Msg::Set(Set::PanelMotion(ms))).step(25u32).default(0u32).width(180);
        let slide = row![text(slides).size(t.s(12.0)).color(t.muted_foreground), slide].spacing(10).align_y(Alignment::Center);
        let slides = if crate::plus::less_motion() { "Your system asks for less motion, so panels open and close at once." } else { "Set how fast panels open and close." };
        let mut winter: Vec<El<'_>> = self.paused_note(t).into_iter().collect();
        winter.push(setting_row(t, "Snow", "Snow falls behind the pages and piles up on the composer, messages and cards. Keeps the window redrawing, so it uses some graphics power.", sw(t, st.snow, |_| Msg::Toggle(Flag::Snow))));
        winter.push(setting_row(t, "Ice", "Frost creeps in from the edges of cards, messages, menus and buttons.", sw(t, st.ice, |_| Msg::Toggle(Flag::Ice))));
        column![
            card(t, Some("Calm"), vec![setting_row(t, "Calm mode", "Softer colors, less text and nothing moving. Your theme and effects come back when you turn it off.", sw(t, st.calm, |_| Msg::Toggle(Flag::Calm)))]),
            card(t, Some("Winter"), winter),
            self.s_mascot(t),
            self.schemes(t),
            self.themes(t),
            self.s_custom_themes(t),
            self.s_transparency(t),
            self.s_background(t),
            self.s_banner(t),
            self.s_orbs(t),
            card(
                t,
                Some("Interface"),
                vec![
                    setting_row(t, "Chat width", "Set how wide messages and the composer can grow on large screens.", ghost_pick(t, ChatWidth::ALL.to_vec(), Some(st.chat_width), Msg::SetChatWidth).into()),
                    setting_row(t, "Word wrap", "Wrap long lines in code blocks, diffs, and file previews by default.", sw(t, st.wraps(), |_| Msg::Toggle(Flag::WordWrap))),
                    setting_row(t, "Contrast", "Adjust the contrast of colors and borders across the interface.", contrast.into()),
                    setting_row(t, "Panel animations", self.unless_paused(slides), slide.into()),
                    setting_row(t, "Diff colors", "Choose colors for additions and deletions, including change counts.", ghost_pick(t, DiffColors::ALL.to_vec(), Some(st.diff_colors), |to| Msg::Set(Set::DiffColors(to))).into()),
                    setting_row(t, "Sidebar artwork", self.unless_paused("The blueprint artwork behind “Polaris” at the top of the sidebar."), sw(t, st.sidebar_artwork, |_| Msg::Toggle(Flag::SidebarArtwork))),
                    setting_row(t, "Composer beam", self.unless_paused("A moving border around the composer while the agent works."), sw(t, st.composer_beam, |_| Msg::Toggle(Flag::ComposerBeam))),
                    setting_row(t, "Idle beam", self.unless_paused("A faint beam even when nothing is running."), sw(t, st.idle_beam, |_| Msg::Toggle(Flag::IdleBeam))),
                    setting_row(t, "Usage meter in the composer", "Show the limits of the thread's agent as small rings beside the send button, with details on hover.", sw(t, st.usage_meter, |_| Msg::Toggle(Flag::UsageMeter))),
                    setting_row(
                        t,
                        "Low quota warning",
                        "Flash the composer outline once when the 5-hour or weekly limit of the thread's agent drops this low. From there on the percent left stands beside the usage meter.",
                        ghost_pick(t, [0, 10, 15, 20, 25, 30].map(Low).to_vec(), Some(Low(st.usage_low)), |to: Low| Msg::Set(Set::UsageLow(to.0))).into(),
                    ),
                    setting_row(t, "Always show usage left", "The percent of usage left stands beside the meter once it is low. On shows it all the time.", sw(t, st.usage_always_show, |_| Msg::Toggle(Flag::UsageAlways))),
                ]
            ),
            card(
                t,
                Some("Typography"),
                vec![
                    setting_row(t, "Text size", "Scales all text in the app.", stepper.into()),
                    self.font_row(t, &seg),
                    setting_row(t, "Font smoothing", "Draws text a little heavier, as macOS and the Electron app do, so it reads crisp instead of thin. Takes effect after a restart.", sw(t, st.font_smoothing, |_| Msg::Toggle(Flag::FontSmoothing))),
                ]
            ),
        ]
    }

    fn font_row(&self, t: Tokens, seg: &dyn Fn(&'static str, bool, Msg) -> El<'_>) -> El<'_> {
        let st = self.settings();
        let uploaded = st.custom_font.as_ref().map(|f| f.family.clone());
        let desc = match (&uploaded, &st.font_family) {
            (Some(f), _) => format!("{f} (uploaded). Changes show right away. Code has its own font below."),
            (None, Some(f)) => format!("{f}. Changes show right away. Code has its own font below."),
            _ => "Pick an installed font, or upload a .ttf or .otf file. Code has its own setting below.".into(),
        };
        let mut options = vec![DEFAULT_FONT_LABEL.to_owned()];
        options.extend(self.font_families.iter().cloned());
        // An uploaded family is not in fontconfig's list; show it as the current entry anyway.
        if let Some(u) = &uploaded {
            options.insert(1, u.clone());
        }
        let selected = uploaded.or_else(|| st.font_family.clone()).unwrap_or_else(|| DEFAULT_FONT_LABEL.to_owned());
        let picker = ghost_pick(t, options, Some(selected), Msg::SetFont).width(190);
        let mut ctl = row![picker, seg("Upload…", false, Msg::PickFont)].spacing(6).align_y(Alignment::Center);
        if st.custom_font.is_some() || st.font_family.is_some() {
            ctl = ctl.push(seg("Reset", false, Msg::ResetFont));
        }
        let preview = text("The quick brown fox jumps over the lazy dog. 0123456789").size(t.s(13.0)).color(t.muted_foreground);
        column![
            setting_row(t, "Interface font", &desc, ctl.into()),
            container(preview).padding(Padding { top: 0.0, right: 16.0, bottom: 12.0, left: 16.0 }),
            self.code_font_row(t),
        ]
        .into()
    }

    fn code_font_row(&self, t: Tokens) -> El<'_> {
        let st = self.settings();
        let desc = match &st.code_font_family {
            Some(f) => format!("{f}. Changes show right away."),
            None => "Code, tool output and changes. Any installed font will do.".into(),
        };
        let mut options = vec![DEFAULT_CODE_FONT_LABEL.to_owned()];
        options.extend(self.font_families.iter().cloned());
        let selected = st.code_font_family.clone().unwrap_or_else(|| DEFAULT_CODE_FONT_LABEL.to_owned());
        let picker = ghost_pick(t, options, Some(selected), Msg::SetCodeFont).width(190);
        let preview = text("The quick brown fox jumps over the lazy dog. 0123456789")
            .size(t.s(13.0))
            .color(t.muted_foreground)
            .font(crate::uifont::code_font());
        column![
            setting_row(t, "Code font", &desc, picker.into()),
            container(preview).padding(Padding { top: 0.0, right: 16.0, bottom: 12.0, left: 16.0 }),
            self.own_font_row(t, "Terminal font", "Terminal output, independent from code blocks and diffs.", "Code font", (&st.terminal_font_family, Set::TerminalFont), (st.terminal_font_size, 8..=20, Set::TerminalSize)),
            self.own_font_row(t, "Prompt font", "Only the box you write prompts in. Mono works well here.", "Interface font", (&st.prompt_font_family, Set::PromptFont), (st.prompt_font_size, 12..=20, Set::PromptSize)),
        ]
        .into()
    }

    /// The font that a part of the window has for itself, and its size.
    fn own_font_row<'a>(&'a self, t: Tokens, title: &'static str, note: &str, none: &'static str, (family, wear): (&Option<String>, fn(Option<String>) -> Set), (size, sizes, grow): (u32, std::ops::RangeInclusive<u32>, fn(u32) -> Set)) -> El<'a> {
        let options = std::iter::once(none.to_owned()).chain(self.font_families.iter().cloned()).collect::<Vec<_>>();
        let family = family.clone().unwrap_or_else(|| none.to_owned());
        let family = ghost_pick(t, options, Some(family), move |name: String| Msg::Set(wear((name != none).then_some(name)))).width(190);
        let size = ghost_pick(t, sizes.map(Px).collect::<Vec<_>>(), Some(Px(size)), move |size: Px| Msg::Set(grow(size.0)));
        setting_row(t, title, note, row![family, size].spacing(6).align_y(Alignment::Center).into())
    }

    /// What new tabs of the browser begin with.
    fn new_pages(&self, t: Tokens) -> [El<'_>; 3] {
        let now = &self.settings().new_page;
        let pick = |ways: Vec<Way>| -> El<'_> {
            let picked = ways.iter().find(|way| way.1 == *now).cloned();
            ghost_pick(t, ways, picked, |way: Way| Msg::Web(WebMsg::Begin(way.1))).into()
        };
        let devices = DEVICES.iter().map(|(name, wide, high)| Way(format!("{name} ({wide} × {high})"), NewPage { device: Some((*name).to_owned()), ..now.clone() }));
        let sizes = std::iter::once(Way("Fill panel".into(), NewPage { device: None, ..now.clone() })).chain(devices);
        let zooms = ZOOMS.map(|zoom| (zoom * 100.0).round() as u16).map(|zoom| Way(format!("{zoom} %"), NewPage { zoom: Some(zoom).filter(|zoom| *zoom != 100), ..now.clone() }));
        let looks = [("System", None), ("Light", Some(false)), ("Dark", Some(true))].map(|(name, dark)| Way(name.into(), NewPage { dark, ..now.clone() }));
        [
            setting_row(t, "Default browser viewport", "The size of new tabs. Fill fits the panel; other sizes show the device toolbar.", pick(sizes.collect())),
            setting_row(t, "Default browser zoom", "Page zoom applied to new browser tabs.", pick(zooms.to_vec())),
            setting_row(t, "Default browser appearance", "The color scheme pages are told to prefer. System follows that of Polaris.", pick(looks.to_vec())),
        ]
    }

    /// How web pages are recorded.
    fn recordings(&self, t: Tokens) -> [El<'_>; 3] {
        let now = self.settings().recording;
        let set = |how: Recording| Msg::Web(WebMsg::Films(how));
        let rates = Recording::RATES.map(|rate| crate::tasks::Choice(rate.to_string(), format!("{rate} fps")));
        let picked = rates.iter().find(|choice| choice.0 == now.rate.to_string()).cloned();
        let rate = ghost_pick(t, rates.to_vec(), picked, move |choice: crate::tasks::Choice| set(Recording { rate: choice.0.parse().unwrap_or(now.rate), ..now }));
        [
            setting_row(t, "Browser recording frame rate", "The most pictures a second. 30 fps saves work and space; 60 fps is smoother.", rate.into()),
            setting_row(t, "Show key presses in recordings", "Write pressed keys and shortcuts into new recordings. Not what is typed into password fields.", sw(t, now.keys, move |keys| set(Recording { keys, ..now }))),
            setting_row(t, "Show mouse presses in recordings", "Draw a ring where the mouse is pressed or held in new recordings.", sw(t, now.presses, move |presses| set(Recording { presses, ..now }))),
        ]
    }

    fn s_integrations(&self, t: Tokens) -> Column<'_, Msg> {
        let st = self.settings();
        let places = [("system", "Your default browser"), ("polaris", "Polaris")].map(|(id, name)| crate::tasks::Choice(id.into(), name.into())).to_vec();
        let picked = places[usize::from(st.links_inside)].clone();
        let links = setting_row(
            t,
            "Open links in",
            &format!("Where links in the chat and in terminals open: in your default browser, or in a tab beside the chat. With {} held, a link in the chat opens in your default browser either way.", crate::keys::COMMAND),
            ghost_pick(t, places, Some(picked), |c: crate::tasks::Choice| Msg::Web(crate::browser_tab::WebMsg::Links(c.0 == "polaris"))).into(),
        );
        let ([size, zoom, look], [rate, keys, presses]) = (self.new_pages(t), self.recordings(t));
        column![card(t, Some("Browser"), vec![links, size, zoom, look, rate, keys, presses]), card(
            t,
            Some("Discord"),
            vec![
                setting_row(
                    t,
                    "Rich Presence",
                    "Shows \"Working with <model>\" and the Polaris star on your Discord profile. Needs the Discord desktop app; it connects by itself whenever Discord is running, and pauses claude-rpc's card while Polaris is open.",
                    sw(t, st.discord, |_| Msg::Toggle(Flag::Discord)),
                ),
                setting_row(
                    t,
                    "Show the project",
                    "The card says \"In <project>\" instead of \"In a project\", with a button to its GitHub repository when it has one. Anyone who can see your Discord profile sees the name.",
                    sw(t, st.discord_show_project, |_| Msg::Toggle(Flag::DiscordProject)),
                ),
                setting_row(
                    t,
                    "Show the thread too",
                    "The card says \"In <project> / <thread>\", with the thread's title.",
                    sw(t, st.discord_show_names, |_| Msg::Toggle(Flag::DiscordNames)),
                ),
            ]
        )]
    }

    fn s_projects(&self, t: Tokens) -> Column<'_, Msg> {
        let mut rows = vec![];
        for p in self.store.state.projects.iter().filter(|p| !p.hidden) {
            let id = p.id.clone();
            let ctl = row![
                text("Isolated").size(t.s(12.0)).color(t.muted_foreground),
                sw(t, p.isolated, move |on| Msg::Isolate(id.clone(), on)),
                project_bot(t, p, t.s(20.0), crate::bot::Mood::Idle, false),
                small_button(t, "Choose icon", Msg::Icon(IconMsg::Open(Of::Project(p.id.clone()))), false),
                small_button(t, "Hide", Msg::SetHidden(p.id.clone(), true), false),
                small_button(t, "Remove", Msg::DeleteProject(p.id.clone()), true),
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            rows.push(setting_row(t, &p.name, &self.location(p), ctl.into()));
        }
        if rows.is_empty() {
            rows.push(setting_row(t, "No projects", "Add one from the sidebar.", space().into()));
        }
        column![card(t, Some("Projects"), rows), card(t, Some("Project actions"), self.script_settings(t))]
    }

    fn s_archive(&self, t: Tokens) -> Column<'_, Msg> {
        let mut rows = vec![];
        let mut threads = vec![];
        for p in &self.store.state.projects {
            let mut away: Vec<_> = self.store.state.threads.iter().filter(|th| th.project_id == p.id && th.lead.is_none()).filter_map(|th| Some((th.archived?, th))).collect();
            away.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
            let row = |(at, th): (u64, &'_ Thread)| {
                let (id, sure) = (th.id.clone(), self.settings().confirm_delete_thread);
                let delete = if sure { Msg::ThreadMenu(MenuMsg::Open(id.clone(), MenuPage::Delete)) } else { Msg::DeleteThread(id.clone()) };
                let ctl = row![small_button(t, "Unarchive", Msg::ThreadMenu(MenuMsg::Archive(id, false)), false), small_button(t, "Delete", delete, true)].spacing(8);
                let begun = th.messages.iter().find_map(|m| if let Message::User { at, .. } = m { *at } else { None });
                let begun = begun.map_or(String::new(), |at| format!(" · Begun {}", while_ago(at)));
                setting_row(t, &th.title, &format!("Archived {}{begun}", while_ago(at)), ctl.into())
            };
            if !away.is_empty() {
                threads.push(card(t, Some(&p.name), away.into_iter().map(row).collect()));
            }
        }
        if threads.is_empty() {
            threads.push(card(t, Some("Archived threads"), vec![setting_row(t, "No archived threads", "Threads you archive from their menu show up here.", space().into())]));
        }
        for p in self.store.state.projects.iter().filter(|p| p.hidden) {
            let ctl = row![
                small_button(t, "Show", Msg::SetHidden(p.id.clone(), false), false),
                small_button(t, "Remove", Msg::DeleteProject(p.id.clone()), true),
            ]
            .spacing(8);
            rows.push(setting_row(t, &p.name, &self.location(p), ctl.into()));
        }
        if rows.is_empty() {
            rows.push(setting_row(t, "Nothing hidden", "Projects you hide from the sidebar show up here.", space().into()));
        }
        Column::with_children(threads).push(card(t, Some("Hidden projects"), rows))
    }

    fn s_storage(&self, t: Tokens) -> Column<'_, Msg> {
        let dir = polaris_core::store::home_dir();
        let file = dir.join("rust-state.json");
        let size = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
        column![card(
            t,
            None,
            vec![setting_row(
                t,
                "Data folder",
                &format!("{}  ·  state {} KB", dir.display(), size / 1024),
                small_button(t, "Open", Msg::OpenPath(dir), false),
            ),
            setting_row(
                t,
                "Import",
                "Bring in projects and threads from other Polaris instances, T3 Code and OpenCode.",
                small_button(t, "Open", Msg::GoImport, false),
            )]
        )]
        .extend(self.storage_cards(t))
        .push(self.wipe_card(t))
    }

    /// Wiping Polaris's data, with or without the projects.
    fn wipe_card(&self, t: Tokens) -> El<'_> {
        let modes: Vec<crate::tasks::Choice> = vec![
            crate::tasks::Choice("keep".into(), "Keep projects".into()),
            crate::tasks::Choice("all".into(), "Everything".into()),
        ];
        let picked = modes[if self.wipe_keep { 0 } else { 1 }].clone();
        let what = if self.wipe_keep {
            "Settings, docs, tasks, usage history, SnapShots and caches go. Projects and threads stay."
        } else {
            "Everything goes: settings, projects, threads, attachments, worktrees, docs and caches."
        };
        let (desc, control): (String, El<'_>) = if self.wipe_armed {
            (
                "This cannot be undone. Polaris restarts afterwards. Project folders on disk are never touched.".into(),
                row![small_button(t, "Cancel", Msg::WipeArm(false), false), small_button(t, "Wipe and restart", Msg::Wipe, true)].spacing(6).into(),
            )
        } else {
            ("Project folders on disk are never touched.".into(), small_button(t, "Wipe…", Msg::WipeArm(true), true))
        };
        card(
            t,
            Some("Wipe Polaris data"),
            vec![
                setting_row(t, "What to wipe", what, ghost_pick(t, modes, Some(picked), |c: crate::tasks::Choice| Msg::WipeKeep(c.0 == "keep")).into()),
                setting_row(t, "Wipe data", &desc, control),
            ],
        )
    }
}

/// The animated switch used by every toggle on these pages.
pub fn sw<'a>(t: Tokens, on: bool, f: impl Fn(bool) -> Msg + 'static) -> El<'a> {
    crate::ui::toggle(t, on, f)
}

/// One key of a shortcut.
pub(crate) fn key_cap<'a>(t: Tokens, key: &str) -> El<'a> {
    container(text(key.to_owned()).size(t.s(12.0)).font(uifont::medium()).color(t.muted_foreground))
        .center_x(Length::Shrink)
        .center_y(t.s(20.0))
        .padding([0, 6])
        .style(move |_| surface(t.muted, Color::TRANSPARENT, 4.0))
        .into()
}

/// The id of the sidebar's search field ("/" puts the caret in it).
pub const SEARCH_ID: &str = "settings-search";

/// What the search knows: each setting's name and the section it is in.
pub const SEARCHABLE: &[(&str, Section)] = &[
    ("Agent for new threads", Section::General),
    ("Isolate new projects", Section::General),
    ("Start from origin", Section::General),
    ("Submodules", Section::General),
    ("Collapse composer on scroll", Section::General),
    ("Liquid composer menu", Section::General),
    ("Send shortcut", Section::General),
    ("Follow-up behavior", Section::General),
    ("Response streaming", Section::General),
    ("Proactive panels", Section::General),
    #[cfg(target_os = "linux")]
    ("Test windows", Section::General),
    ("Voice input", Section::General),
    ("Dictation", Section::General),
    ("Microphone", Section::General),
    ("Keywords", Section::General),
    ("Offer words I type often", Section::General),
    ("Keyword shortcuts", Section::General),
    ("Time format", Section::General),
    ("Thread notifications", Section::General),
    ("In-app notifications", Section::General),
    ("Hide whitespace changes", Section::General),
    ("Default diff file state", Section::General),
    ("Diff layout", Section::General),
    ("Show skills in slash menu", Section::General),
    ("Text generation model", Section::General),
    ("Write thread titles", Section::General),
    ("Settle quiet threads", Section::General),
    ("Settle merged threads", Section::General),
    ("Auto-resume limited threads", Section::General),
    ("Snooze limited threads", Section::General),
    ("Continue threads after restarts", Section::General),
    ("Open Polaris on", Section::General),
    ("Confirm before unpinning a thread", Section::General),
    ("Confirm before archiving a thread", Section::General),
    ("Confirm before deleting a thread", Section::General),
    ("Confirm before deleting a project", Section::General),
    ("Version", Section::General),
    ("Diagnostics", Section::General),
    ("Open-source licenses", Section::General),
    (LEGACY[0], Section::General),
    (LEGACY[1], Section::General),
    ("Calm mode", Section::Appearance),
    ("Snow", Section::Appearance),
    ("Ice", Section::Appearance),
    ("Mascot", Section::Appearance),
    ("Color scheme", Section::Appearance),
    ("Themes", Section::Appearance),
    ("Custom themes", Section::Appearance),
    ("Transparent window", Section::Appearance),
    ("Background picture", Section::Appearance),
    ("Background video", Section::Appearance),
    ("Sidebar banner", Section::Appearance),
    ("Orbs", Section::Appearance),
    ("Chat width", Section::Appearance),
    ("Word wrap", Section::Appearance),
    ("Contrast", Section::Appearance),
    ("Panel animations", Section::Appearance),
    ("Diff colors", Section::Appearance),
    ("Sidebar artwork", Section::Appearance),
    ("Composer beam", Section::Appearance),
    ("Idle beam", Section::Appearance),
    ("Usage meter in the composer", Section::Appearance),
    ("Low quota warning", Section::Appearance),
    ("Always show usage left", Section::Appearance),
    ("Text size", Section::Appearance),
    ("Interface font", Section::Appearance),
    ("Code font", Section::Appearance),
    ("Terminal font", Section::Appearance),
    ("Prompt font", Section::Appearance),
    ("Font smoothing", Section::Appearance),
    ("Projects", Section::Project),
    ("Isolated projects", Section::Project),
    ("Project actions", Section::Project),
    ("Keyboard shortcuts", Section::Keybindings),
    ("SnapShots", Section::SnapShots),
    ("Capture shortcut", Section::SnapShots),
    ("Agents and sign-in", Section::Providers),
    ("Install or update an agent", Section::Providers),
    ("ACP agents", Section::AcpAgents),
    ("Agent registry", Section::AcpAgents),
    ("Open links in", Section::Integrations),
    ("Default browser viewport", Section::Integrations),
    ("Default browser zoom", Section::Integrations),
    ("Default browser appearance", Section::Integrations),
    ("Browser recording frame rate", Section::Integrations),
    ("Show key presses in recordings", Section::Integrations),
    ("Show mouse presses in recordings", Section::Integrations),
    ("Discord Rich Presence", Section::Integrations),
    ("Show the project on Discord", Section::Integrations),
    ("Show the thread on Discord", Section::Integrations),
    ("Scheduled tasks", Section::ScheduledTasks),
    ("Look for new commits", Section::SourceControl),
    ("Branch prefix", Section::SourceControl),
    ("Merge pull requests with", Section::SourceControl),
    ("Project panel", Section::SourceControl),
    ("Writing style", Section::SourceControl),
    ("Follow pull request templates", Section::SourceControl),
    ("Data folder", Section::Storage),
    ("Import projects and threads", Section::Storage),
    ("Delete worktrees with deleted threads", Section::Storage),
    ("Delete inactive worktrees", Section::Storage),
    ("Delete merged worktrees", Section::Storage),
    ("Delete unchanged worktrees", Section::Storage),
    ("Delete old screenshots and recordings", Section::Storage),
    ("Wipe data", Section::Storage),
    ("Your devices", Section::Connections),
    ("Pair a device", Section::Connections),
    ("Relay", Section::Connections),
    ("Notifications on your phone", Section::Connections),
    ("SSH hosts", Section::Connections),
    ("Archived threads", Section::Archive),
    ("Hidden projects", Section::Archive),
    ("Check for updates", Section::Updates),
    ("Updates from", Section::Updates),
    ("Look for updates", Section::Updates),
];

/// What the pages call those that have another name there, and what stands for one that shows only
/// while something else is on.
const PLACES: &[(&str, &[&str])] = &[
    ("Agent for new threads", &["Agent"]),
    ("Dictation", &["Voice input"]),
    ("Microphone", &["Voice input"]),
    ("Offer words I type often", &["Keywords"]),
    ("Keyword shortcuts", &["Keywords"]),
    ("Version", &["Polaris Rust"]),
    ("Custom themes", &["Your themes"]),
    ("Transparent window", &["Transparent mode"]),
    ("Background picture", &["Image or video"]),
    ("Background video", &["Image or video"]),
    ("Sidebar banner", &["Banner"]),
    ("Orbs", &["Activity orb"]),
    ("Isolated projects", &["Projects"]),
    ("Keyboard shortcuts", &["Keybindings"]),
    ("Capture shortcut", &["Shortcut", "SnapShots"]),
    ("ACP agents", &["Your ACP agents"]),
    ("Agent registry", &["Registry"]),
    ("Discord Rich Presence", &["Rich Presence"]),
    ("Show the project on Discord", &["Show the project"]),
    ("Show the thread on Discord", &["Show the thread too"]),
    ("Import projects and threads", &["Import"]),
    ("Pair a device", &["Let paired devices connect"]),
    ("Relay", &["Let paired devices connect"]),
    ("Notifications on your phone", &["Notifications", "Let paired devices connect"]),
    ("Check for updates", &["Updates"]),
    ("Updates from", &["Updates"]),
    ("Look for updates", &["Updates"]),
];

/// The names under which its page can have what the search calls `title`, the best first.
fn on_page(title: &str) -> Vec<iced::widget::Id> {
    let others = PLACES.iter().find(|(name, _)| *name == title).map_or(&[][..], |(_, names)| names);
    std::iter::once(title).chain(others.iter().copied()).flat_map(|name| [ui::row_id(name), ui::group_id(name)]).collect()
}

/// The settings under "Legacy features" on the General page: found by the search, that part
/// of the page folds open.
pub const LEGACY: &[&str] = &["Plan mode (legacy)", "Context window indicator (legacy)"];

/// The settings whose name or section holds every word of `query`, in the order of the sections.
pub fn search_settings(query: &str) -> Vec<(&'static str, Section)> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return vec![];
    }
    let hit = |(title, section): &(&str, Section)| {
        let hay = format!("{} {}", title.to_lowercase(), section.label().to_lowercase());
        words.iter().all(|w| hay.contains(w.as_str()))
    };
    let shortcuts = crate::keys::SHORTCUTS.iter().filter(|s| !s.bare).map(|s| (s.what, Section::Keybindings));
    let mut found: Vec<(&'static str, Section)> = SEARCHABLE.iter().copied().chain(shortcuts).filter(hit).collect();
    found.sort_by_key(|(_, s)| Section::ALL.iter().position(|x| x == s));
    found
}

pub fn small_button<'a>(t: Tokens, label: &str, msg: Msg, danger: bool) -> El<'a> {
    let face = crate::ui::btn(label.to_owned()).small().on(msg);
    if danger { face.ink(t.error_text).el(t) } else { face.el(t) }
}

/// A drop-down for one of two things: `on` hears whether it is the second.
fn one_of<'a>(t: Tokens, names: [&'static str; 2], second: bool, on: fn(bool) -> DiffMsg) -> El<'a> {
    let picked = names[usize::from(second)];
    ghost_pick(t, names, Some(picked), move |name| Msg::Diff(on(name == names[1]))).into()
}

/// A small button that copies `words`, and says so while they are the last thing copied.
pub fn copy_button<'a>(t: Tokens, label: &str, words: String, copied: Option<&str>) -> El<'a> {
    let label = if copied == Some(words.as_str()) { "Copied" } else { label };
    small_button(t, label, Msg::CopyText(words), false)
}

/// A small mock of the app in a theme's colors.
fn miniature<'a>(look: Tokens) -> El<'a> {
    let pill = |w: f32, h: f32, c: Color| -> El<'a> { container(space().width(w).height(h)).style(move |_| surface(c, Color::TRANSPARENT, h / 2.0)).into() };
    let faint = Color { a: 0.14, ..look.foreground };
    let side = container(column![pill(30.0, 7.0, faint), pill(30.0, 7.0, faint), pill(30.0, 7.0, faint)].spacing(6))
        .padding(7)
        .height(Length::Fill)
        .style(move |_| surface(look.sidebar, Color::TRANSPARENT, 0.0));
    let chat = column![
        row![space::horizontal(), pill(44.0, 11.0, faint)],
        pill(70.0, 6.0, faint),
        pill(52.0, 6.0, faint),
        space().height(Length::Fill),
        row![space::horizontal(), pill(12.0, 12.0, look.primary)],
    ]
    .spacing(7)
    .padding(8)
    .width(Length::Fill);
    container(row![side, chat])
        .width(Length::Fill)
        .height(96)
        .clip(true)
        .style(move |_| surface(look.background, Color { a: 0.12, ..look.foreground }, 8.0))
        .padding(1)
        .into()
}

fn titled<'a>(t: Tokens, title: &str, body: El<'a>) -> El<'a> {
    crate::ui::group(t, title.to_owned(), None, body)
}

/// A titled card holding rows separated by thin lines.
pub fn card<'a>(t: Tokens, title: Option<&str>, rows: Vec<El<'a>>) -> El<'a> {
    let boxed = crate::ui::rows(t, rows);
    match title {
        Some(title) => titled(t, title, boxed),
        None => boxed,
    }
}

pub fn setting_row<'a>(t: Tokens, label: &str, desc: &str, control: El<'a>) -> El<'a> {
    crate::ui::setting(t, label.to_owned(), desc.to_owned(), control)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_finds_settings_by_their_words() {
        assert!(search_settings("  ").is_empty(), "nothing typed, nothing listed");
        assert_eq!(search_settings("font").iter().map(|x| x.0).collect::<Vec<_>>(), ["Interface font", "Code font", "Terminal font", "Prompt font", "Font smoothing"]);
        // Every word must be there, in the name or in the section's.
        assert_eq!(search_settings("discord thread"), vec![("Show the thread on Discord", Section::Integrations)]);
        assert_eq!(search_settings("storage import"), vec![("Import projects and threads", Section::Storage)]);
        assert!(search_settings("no such thing").is_empty());
        // What is folded away under "Legacy features" is found too.
        assert_eq!(search_settings("plan"), vec![("Plan mode (legacy)", Section::General)]);
        assert_eq!(search_settings("legacy general"), vec![("Plan mode (legacy)", Section::General), ("Context window indicator (legacy)", Section::General)]);
        assert!(LEGACY.iter().all(|name| SEARCHABLE.iter().any(|(title, _)| title == name)));
    }

    #[test]
    fn the_search_leads_to_the_setting() {
        crate::alone::run("settings_view::tests::in_the_app");
    }

    #[ignore = "the_search_leads_to_the_setting runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        if crate::alone::folder().is_none() {
            return;
        }
        let (mut app, _) = App::new();
        app.window = iced::Size::new(1366.0, 768.0);
        let mut hand = crate::alone::Hand::new().await;
        // These say what their whole page is about.
        let whole = ["Agents and sign-in", "Install or update an agent", "Scheduled tasks"];
        for (title, section) in SEARCHABLE {
            drop(app.update(Msg::GoSetting(title, *section)));
            assert_eq!(hand.find(&app, &on_page(title)).is_some(), !whole.contains(title), "{title}");
        }

        for (title, section) in search_settings("keybindings") {
            drop(app.update(Msg::GoSetting(title, section)));
            assert!(hand.find(&app, &on_page(title)).is_some(), "{title}");
        }

        // The page is shown with the row in the middle, where its switch can be pressed.
        let mut press = async |app: &mut App, title: &'static str| {
            drop(app.update(Msg::GoSetting(title, Section::General)));
            hand.look(app);
            // From another part of the same page the way there is a glide.
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            hand.look(app);
            let row = hand.find(app, &on_page(title)).unwrap();
            let switch = iced::Point::new(row.x + row.width - 30.0, (BAR + app.window.height) / 2.0);
            hand.press(app, switch);
            hand.release(app, switch);
        };
        drop(app.update(Msg::GoHome));
        let before = app.settings().clone();
        press(&mut app, "Confirm before unpinning a thread").await;
        assert_ne!(app.settings().confirm_unpin, before.confirm_unpin);
        press(&mut app, "In-app notifications").await;
        assert_ne!(app.settings().in_app_notifications, before.in_app_notifications);
        // Opened by its name in the sidebar, the page starts at its top.
        drop(app.update(Msg::GoSection(Section::General)));
        assert_eq!(app.settings_seek.1, None);
    }

    #[test]
    fn every_section_can_be_found() {
        for s in Section::ALL {
            assert!(SEARCHABLE.iter().any(|(_, x)| *x == s), "{} has no searchable setting", s.label());
        }
    }
}
