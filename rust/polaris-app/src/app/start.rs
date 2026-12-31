//! The start of the program: its window, and the app with what was saved.

use super::*;
use polaris_core::platform::Room;

/// How long a closing window waits for agents that are told of the end of their turn
/// (`polaris_core::provider::left`): they answer in well under a second, and a tool that has to
/// be stopped first gets five from OpenCode.
pub(super) const LEAVE_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// The size the window opens at: what a screenshot asks for (`POLARIS_SHOT_SIZE=1453x795`),
/// else the size it had last time, unless that is too small to be right.
pub(super) fn opening_size(forced: Option<&str>, saved: Option<(f32, f32)>) -> iced::Size {
    let forced = forced.and_then(|s| {
        let (w, h) = s.split_once('x')?;
        Some((w.trim().parse::<f32>().ok()?, h.trim().parse::<f32>().ok()?))
    });
    let (w, h) = forced.or(saved.filter(|(w, h)| *w >= 480.0 && *h >= 360.0)).unwrap_or((1280.0, 820.0));
    iced::Size::new(w, h)
}

/// [`opening_size`] here and now. Screenshots do not take the remembered size.
pub(super) fn opening_size_now(layout: &Layout) -> iced::Size {
    let saved = if std::env::var_os("POLARIS_SHOT").is_some() { None } else { layout.window };
    opening_size(std::env::var("POLARIS_SHOT_SIZE").ok().as_deref(), saved)
}

/// How far to the right and down Windows may put a new window: each a little further than the last.
const ASIDE: f32 = 240.0;
/// The size the window was made with.
static MADE: std::sync::OnceLock<iced::Size> = std::sync::OnceLock::new();

/// A window that is larger than its screen takes the room there is, or the message box at its foot
/// would be out of sight. It is told its place, too, where it could hang over the screen's edge.
fn within(size: iced::Size, room: Option<Room>) -> (iced::Size, iced::window::Position) {
    use iced::window::Position;
    let Some(Room { size: (wide, high), corner }) = room else { return (size, Position::Default) };
    let size = iced::Size::new(size.width.min(wide), size.height.min(high));
    let (across, down) = (wide - size.width, high - size.height);
    match corner {
        Some((left, top)) if across.min(down) < ASIDE => (size, Position::Specific(iced::Point::new(left + across / 2.0, top + down / 2.0))),
        _ => (size, Position::Default),
    }
}

pub fn run() -> iced::Result {
    let opened = Store::open_default();
    let state = opened.as_ref().ok().map(|store| &store.state);
    // A screenshot has the size it asks for, whatever the screen.
    let room = if std::env::var_os("POLARIS_SHOT_SIZE").is_some() { None } else { polaris_core::platform::room() };
    let (size, position) = within(opening_size_now(&state.map(|s| s.layout.clone()).unwrap_or_default()), room);
    let _ = MADE.set(size);
    // iced sets blur only when it makes the window, so a change needs a restart.
    let blur = state.is_some_and(|s| s.settings.transparent && s.settings.transparent_blur);
    // Reading it takes a while when there is much of it, so the app goes on with this one.
    let opened = std::cell::Cell::new(Some(opened));
    let mut app = iced::application(move || App::with(opened.take().unwrap_or_else(Store::open_default)), App::update, App::window_view).default_font(crate::uifont::current());
    for file in crate::uifont::BUNDLED {
        app = app.font(file);
    }
    let app = app
        .title("Polaris Rust")
        .theme(|app: &App| app.tokens().iced_theme())
        .subscription(App::subscription)
        .window(iced::window::Settings {
            size,
            position,
            decorations: crate::frame::FRAMED,
            transparent: true,
            blur,
            icon: crate::desktop_entry::window_icon(),
            platform_specific: platform_window(),
            // Closing goes through `Msg::CloseWindow`, whoever asks for it.
            exit_on_close_request: false,
            ..Default::default()
        })
        .style(|_, _| iced::theme::Style { background_color: Color::TRANSPARENT, text_color: Color::WHITE })
        .antialiasing(true)
        .scale_factor(|_| crate::shot::scale());
    if crate::headless::wanted() { crate::headless::run(app) } else { app.run() }
}

/// The id Linux desktops use to pair the window with its menu entry.
#[cfg(target_os = "linux")]
pub(super) fn platform_window() -> iced::window::settings::PlatformSpecific {
    iced::window::settings::PlatformSpecific { application_id: crate::desktop_entry::APP_ID.to_string(), ..Default::default() }
}

#[cfg(target_os = "macos")]
pub(super) use crate::frame::made as platform_window;

#[cfg(windows)]
pub(super) fn platform_window() -> iced::window::settings::PlatformSpecific {
    Default::default()
}

/// Listens for Polaris being started again while this window is open.
pub(super) fn started_again() -> Task<Msg> {
    let stream = iced::stream::channel(1, async |mut out: iced::futures::channel::mpsc::Sender<Msg>| {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            if let Some(folder) = polaris_core::instance::asked() {
                let _ = out.send(Msg::Asked(folder)).await;
            }
        }
    });
    Task::run(stream, |m| m)
}

impl App {
    #[cfg(test)]
    pub(crate) fn new() -> (Self, Task<Msg>) {
        Self::with(Store::open_default())
    }

    /// The app with what was saved, or without it when that cannot be read.
    pub(super) fn with(opened: anyhow::Result<Store>) -> (Self, Task<Msg>) {
        let (store, unread) = match opened {
            Ok(s) => (s, None),
            Err(e) => (Store::open(std::env::temp_dir().join("polaris-rust-state.json")).expect("temp state"), Some(e)),
        };
        // A run that was cut off by quitting did not finish.
        let mut store = store;
        for task in store.state.tasks.iter_mut().filter(|t| t.last_status == polaris_core::schedule::RunStatus::Running) {
            task.last_status = polaris_core::schedule::RunStatus::Failed;
            task.last_error = Some("Polaris closed during the run.".into());
        }
        let dark = match std::env::var("POLARIS_THEME").ok().as_deref() {
            Some("light") => false,
            Some("dark") => true,
            _ => store.state.settings.dark,
        };
        let default_provider = store.state.settings.default_provider;
        let window = MADE.get().copied().unwrap_or_else(|| opening_size_now(&store.state.layout));
        let client_id = if store.state.settings.discord_client_id.trim().is_empty() {
            polaris_core::discord::DEFAULT_CLIENT_ID.to_owned()
        } else {
            store.state.settings.discord_client_id.trim().to_owned()
        };
        let mut app = Self {
            companion: Default::default(),
            store,
            dark,
            active_thread: None,
            provider: default_provider,
            path_input: String::new(),
            show_hidden: false,
            editor: text_editor::Content::new(),
            attachments: vec![],
            attachments_of: HashMap::new(),
            opened_drafts: vec![],
            typed_went: false,
            composer_folded: None,
            drops_out: false,
            away: vec![],
            quotes: vec![],
            comment: None,
            remarks: vec![],
            cite: None,
            cite_n: 0,
            queue_open: true,
            queue_edit: None,
            asks: HashMap::new(),
            answer_tx: HashMap::new(),
            steer_tx: HashMap::new(),
            answered: HashSet::new(),
            questions: HashMap::new(),
            questions_aside: HashMap::new(),
            plan_menu: None,
            plan_save: None,
            plan_md: HashMap::new(),
            todos: HashMap::new(),
            tests: HashMap::new(),
            tasks_open: None,
            allowed: HashMap::new(),
            sub_open: None,
            sub_md: Vec::new(),
            quotes_of: HashMap::new(),
            save_soon: false,
            unsaved: false,
            computer_from: HashMap::new(),
            drop_hover: false,
            beside: None,
            dragged: None,
            sweep: None,
            landing: None,
            picked_up: Point::ORIGIN,
            chosen: Default::default(),
            scene: 0,
            menu: None,
            thread_menu: None,
            names: Default::default(),
            undos: Default::default(),
            draft: None,
            prs: Default::default(),
            panel: Default::default(),
            updater: crate::update_view::Updater::new(),
            looks: Default::default(),
            setup: Default::default(),
            conn: Default::default(),
            link: Default::default(),
            acp: Default::default(),
            frog_preview: polaris_frog::State::Idle,
            frog_probed: false,
            palette: None,
            viewer: None,
            history: None,
            history_loading: false,
            usage_tab: crate::pages::UsageTab::Limits,
            usage_days: 30,
            usage_by_day: false,
            usage_details: false,
            blocks: Default::default(),
            mention: None,
            mention_shut: None,
            known_commands: Default::default(),
            untold_turns: HashSet::new(),
            by_itself: Default::default(),
            composer_at: None,
            stash_menu: None,
            stash_pulse: None,
            import_tab: crate::pages::ImportTab::Sessions,
            folders: None,
            picked: HashSet::new(),
            hover_thread: None,
            hover_shelf: false,
            show_settled: false,
            show_snoozed: false,
            nav: Default::default(),
            sidebar_closed: false,
            sliding: Default::default(),
            hide_working: false,
            filter_open: false,
            project_filter: None,
            system_dark: true,
            utc_offset: polaris_core::settle::local_offset(),
            cursor: Point::ORIGIN,
            // Until the window tells of its size: the system need not, if it is what was asked for.
            window,
            page: Page::Dashboard,
            add: None,
            new_pull: None,
            popup: None,
            model_query: String::new(),
            model_menu: None,
            recall: None,
            keywords: Default::default(),
            talk: crate::voice::Talk::new(),
            keys: Default::default(),
            choosing: None,
            bench: Default::default(),
            row_sought: Default::default(),
            leads: Default::default(),
            notes: Default::default(),
            outside: Default::default(),
            rewind: None,
            roblox: None,
            roblox_runs: 0,
            scripts: Default::default(),
            ship: Default::default(),
            open_in: Default::default(),
            focused: true,
            full_screen: false,
            rail: Rail::Of(ProviderKind::Claude),
            copied: None,
            copies: 0,
            frost: Frost::None,
            expanded: HashSet::new(),
            changed_folders: HashMap::new(),
            file_menu: None,
            link_menu: None,
            lineage: Default::default(),
            last_save: Instant::now(),
            limits: HashMap::new(),
            diffs: Default::default(),
            storage: Default::default(),
            source: Default::default(),
            row_pulls: Default::default(),
            diagnostics: Default::default(),
            licenses: Default::default(),
            combined: Default::default(),
            files: Default::default(),
            terms: Default::default(),
            web: Default::default(),
            snapshots: HashMap::new(),
            ending: HashSet::new(),
            workspace: Default::default(),
            studio: Default::default(),
            hour: local_hour(),
            search: String::new(),
            settings_search: String::new(),
            settings_seek: (0, None),
            legacy_open: false,
            last_tool: Page::Skills,
            path_open: false,
            import_armed: false,
            wipe_keep: true,
            wipe_armed: false,
            git: HashMap::new(),
            homes: HashMap::new(),
            providers: vec![],
            agents_asked: Instant::now(),
            bwrap: polaris_core::sandbox::bwrap_available(),
            started: HashMap::new(),
            running: HashMap::new(),
            resting: HashMap::new(),
            work: HashMap::new(),
            closing: false,
            turns: Default::default(),
            md: HashMap::new(),
            streams: Default::default(),
            pill_at: HashMap::new(),
            usage: None,
            usage_error: None,
            usage_loading: false,
            antigravity: None,
            opencode: None,
            codex_limits: None,
            quota_pending: 0,
            quota_at: 0,
            meter_moves: 0,
            full_history: HashMap::new(),
            sources: vec![],
            importing: false,
            fresh_open: false,
            crew_tab: HashMap::new(),
            gone: HashMap::new(),
            adding_agent: false,
            font_families: vec![],
            live: HashMap::new(),
            reported_model: HashMap::new(),
            quota_low: Default::default(),
            shared_turns: HashSet::new(),
            panel_before: HashMap::new(),
            presence: polaris_core::discord::Presence::start(&client_id),
            started_at: now_secs(),
            ticks: 0,
        };
        app.refresh_matugen();
        app.refresh_keyword_offers();
        // Tests say times one way on every computer.
        if cfg!(not(test)) {
            app.settings().hours.set();
        }
        crate::uifont::set(ui_family(app.settings()).as_deref());
        crate::uifont::set_own(app.settings());
        app.blocks.straight = app.settings().code_straight;
        // Before the first glyph is drawn: the glyph cache keeps whatever it rasterized first.
        cosmic_text::set_smoothing(app.settings().font_smoothing);
        let layout = app.store.state.layout.clone();
        app.restore_layout(&layout);
        app.sync_acp_models();
        if let Some(e) = unread {
            app.warn_for_good("Could not read the saved state", format!("Polaris started empty and leaves the file as it is. {}. {e:#}", e.root_cause()));
        }
        if crate::driver::failed() {
            app.warn_for_good("The graphics driver failed", "Polaris started again without it. It draws on the processor now, which has more to do. Restart Polaris to try the driver again.");
        }
        if let Some(what) = app.store.left_out() {
            app.warn_for_good("Some of what is saved is left out", format!("This version cannot read it: {what}. It stays in the file for the newer Polaris that wrote it."));
        }
        // `polaris /path/to/repo` opens that folder as a project.
        if let Some(id) = std::env::args().nth(1).and_then(|arg| app.thread_in(&PathBuf::from(arg))) {
            app.page = Page::Chat;
            app.active_thread = Some(id);
        }
        match std::env::var("POLARIS_SHOT_PAGE").as_deref() {
            Ok("chat") => app.page = Page::Chat,
            // A thread with nothing in it yet.
            Ok("draft") => {
                app.page = Page::Chat;
                app.active_thread = app.store.state.threads.iter().find(|t| t.messages.is_empty()).map(|t| t.id.clone()).or(app.active_thread.take());
            }
            // The right panel: its list of surfaces, or one of them ("files", "git", ...).
            Ok(page @ ("panel" | "files" | "git" | "agents" | "context" | "activity")) => {
                app.page = Page::Chat;
                app.store.state.settings.show_right_panel = true;
                if let Some(s) = crate::panel::Surface::from_key(page) {
                    app.panel.tabs = vec![crate::panel::Surface::Files, crate::panel::Surface::Git];
                    if !app.panel.tabs.contains(&s) {
                        app.panel.tabs.push(s);
                    }
                    app.panel.active = Some(s);
                }
            }
            Ok("dashboard") => app.page = Page::Dashboard,
            Ok("combined") => drop(app.combined_update(CombinedMsg::Open(None))),
            Ok("workspace") => app.page = Page::Workspace,
            // The document written in last.
            Ok("doc") => {
                if let Some(id) = app.store.state.docs.iter().max_by_key(|doc| doc.updated_at).map(|doc| doc.id.clone()) {
                    app.open_doc(&id);
                }
            }
            Ok("keybindings") => app.page = Page::Settings(Section::Keybindings),
            Ok("integrations") => app.page = Page::Settings(Section::Integrations),
            Ok("storage") => app.page = Page::Settings(Section::Storage),
            Ok("archive") => app.page = Page::Settings(Section::Archive),
            Ok("updates") => app.page = Page::Settings(Section::Updates),
            Ok("source") => app.page = Page::Settings(Section::SourceControl),
            Ok("diagnostics") => app.page = Page::Settings(Section::Diagnostics),
            Ok("licenses") => app.page = Page::Settings(Section::Licenses),
            Ok("acp") => app.page = Page::Settings(Section::AcpAgents),
            Ok("project") => app.page = Page::Settings(Section::Project),
            Ok("filter") => {
                app.page = Page::Chat;
                app.filter_open = true;
            }
            Ok("projmenu") => {
                app.page = Page::Chat;
                app.menu = app.store.state.projects.first().map(|p| ProjectMenu { project_id: p.id.clone(), at: Point::new(60.0, 120.0), mode: Menu::Main });
            }
            Ok("add") => {
                app.page = Page::Chat;
                app.path_open = true;
            }
            Ok("diff") => {
                app.page = Page::Chat;
                app.store.state.settings.show_right_panel = true;
                app.panel.open(crate::panel::Surface::Diff);
            }
            Ok("usage") => app.page = Page::Usage,
            Ok("appearance") => app.page = Page::Settings(Section::Appearance),
            Ok("general") => app.page = Page::Settings(Section::General),
            Ok("tools") => {
                app.page = Page::Usage;
                app.popup = Some(Popup { kind: PopupKind::Tools, hover: false });
                app.pill_at.insert(PopupKind::Tools, iced::Rectangle::new(Point::new(326.0, 6.0), iced::Size::new(80.0, 28.0)));
            }
            Ok("setsearch") => {
                app.page = Page::Settings(Section::General);
                app.settings_search = "font".into();
            }
            Ok("menu") => {
                // The oldest thread settled, the newest with its snooze menu open.
                if let Some(old) = app.store.state.threads.iter_mut().min_by_key(|t| t.updated_at) {
                    old.settled = Some(true);
                }
                app.show_settled = true;
                app.thread_menu = app.store.state.threads.iter().max_by_key(|t| t.updated_at).map(|t| ThreadMenu::new(t.id.clone(), Point::new(140.0, 120.0), MenuPage::Snooze));
                app.page = Page::Chat;
            }
            Ok(page @ ("cost" | "tokens")) => {
                app.page = Page::Usage;
                app.usage_tab = if page == "cost" { crate::pages::UsageTab::Cost } else { crate::pages::UsageTab::Tokens };
            }
            Ok("tasks") => {
                if let Some(p) = app.store.state.projects.first() {
                    let task = |title: &str, schedule| polaris_core::schedule::Task {
                        id: new_id("task"), title: title.into(), prompt: "Summarize what changed.".into(), enabled: true, schedule,
                        project_id: p.id.clone(), provider: ProviderKind::Claude, model: None, access: Access::Auto, same_thread: false,
                        thread_id: None, next_run_at: Some(now_secs() + 5000), last_run_at: None, last_status: Default::default(), last_error: None, run_count: 0,
                    };
                    app.store.state.tasks = vec![
                        task("Morning summary", polaris_core::schedule::Schedule::FixedTime { minutes: 540, weekdays: vec![1, 2, 3, 4, 5] }),
                        task("Check the build", polaris_core::schedule::Schedule::Interval { every_secs: 7200 }),
                    ];
                }
                app.page = Page::Settings(Section::ScheduledTasks);
            }
            Ok("taskform") => {
                app.page = Page::Settings(Section::ScheduledTasks);
                let _ = app.task_update(crate::tasks::TaskMsg::New);
            }
            Ok("pulls" | "prdiff") => {
                app.page = Page::PullRequests;
            }
            Ok("palette") => {
                app.palette = Some(Default::default());
            }
            Ok("newthread") => app.palette = Some(crate::palette::Palette { view: crate::palette::View::NewThreadIn, ..Default::default() }),
            Ok("custom") => {
                app.page = Page::Settings(Section::Appearance);
                let _ = app.look_update(crate::looks::LookMsg::Customize);
            }
            Ok("snapshots") => {
                app.store.state.settings.snapshots = true;
                app.page = Page::Settings(Section::SnapShots);
            }
            Ok("connections") => app.page = Page::Settings(Section::Connections),
            Ok("providers") => app.page = Page::Settings(Section::Providers),
            Ok("providersask") => {
                app.page = Page::Settings(Section::Providers);
                let ask = crate::providers_view::SetupMsg::Ask(polaris_core::model::ProviderKind::Claude, polaris_core::setup::Action::Install);
                let _ = app.setup_update(ask);
            }
            Ok("skills") => app.page = Page::Skills,
            Ok("import") => {
                app.page = Page::Import;
                app.sources = polaris_core::import::discover();
                app.folders = Some(polaris_core::import::scan_sessions());
            }
            _ => {}
        }
        let start_page = app.settings().start_page;
        if app.active_thread.is_none()
            && app.store.state.settings.open_last_thread
            && start_page != StartPage::NewThread
            && let Some(split) = &layout.split
        {
            app.split_restore(split);
        }
        app.bring_held();
        if app.active_thread.is_none() && app.store.state.settings.open_last_thread {
            app.active_thread = app
                .store
                .state
                .threads
                .iter()
                .filter(|t| app.in_a_list(t) && (!app.unsent(t) || app.draft_says(t).is_some()))
                .max_by_key(|t| t.updated_at)
                .map(|t| t.id.clone());
        }
        app.drop_empty_threads();
        // What was asked for on the command line, or by a scripted run, goes before the setting.
        if app.page == Page::Dashboard && std::env::var_os("POLARIS_SHOT_PAGE").is_none() {
            app.open_start_page(start_page);
        }
        let all_git = Task::batch([app.git_all(), app.refresh_git()]);
        let first_run = app.store.state.projects.is_empty() && polaris_core::import::default_db().exists();
        let import = if first_run {
            let found = polaris_core::import::discover().into_iter().filter(|s| s.path == polaris_core::import::default_db()).collect();
            vec![app.import_task(found)]
        } else {
            vec![]
        };
        if let Some(id) = app.active_thread.clone() {
            app.markdown_for(&id);
        }
        // Messages still queued from the last run wait for "Resume": no turn runs now.
        if polaris_core::queue::hold_all(&mut app.store.state.threads) {
            app.save_soon = true;
        }
        // A turn that ran then is over, too. With a setting for that on it goes on in a moment.
        app.save_soon |= app.store.state.threads.iter().any(|t| t.at_work);
        app.by_itself = crate::by_itself::ByItself::new(&mut app.store.state.threads);
        // Nor does a subagent: one the last run left at work is over.
        if polaris_core::subagent::stop_all(&mut app.store.state.threads) {
            app.save_soon = true;
        }
        let custom = app.settings().custom_font.as_ref().and_then(polaris_core::font::load).map(|b| iced::font::load(b).map(|r| Msg::FontLoaded(r.map_err(|e| format!("{e:?}")))));
        let open = app.load_pulls(Default::default(), Default::default());
        let signed = match app.page {
            Page::Settings(Section::Providers) => app.setup_update(crate::providers_view::SetupMsg::Check),
            Page::Settings(Section::SourceControl) => app.source_update(crate::source_control::SourceMsg::Look),
            Page::Settings(Section::Diagnostics) => app.diag_update(crate::diagnostics::DiagMsg::Look),
            Page::Skills => app.go_skills(),
            _ => Task::none(),
        };
        let usage = Task::batch([app.fetch_usage(), app.fetch_quota(false), app.load_history(), open, signed, app.load_backdrop()]);
        // What a question had put by is the draft again: the answer to it was never given, or
        // the question still waits, and puts it by anew.
        for t in app.store.state.threads.iter_mut().filter(|t| !t.put_by.is_empty()) {
            t.draft = polaris_core::questions::carry(&std::mem::take(&mut t.put_by), &t.draft);
        }
        if let Some(t) = app.active_thread.as_deref().and_then(|id| app.thread(id)) {
            let (id, words) = (t.id.clone(), to_go_on(&t.draft));
            app.editor = words;
            app.attachments = app.attachments_of.remove(&id).unwrap_or_default();
            app.quotes = app.quotes_of.remove(&id).unwrap_or_default();
        }
        for id in app.store.state.threads.iter().filter(|t| !t.open_questions.is_empty()).map(|t| t.id.clone()).collect::<Vec<_>>() {
            app.reopen_questions(&id);
            app.notes.asked_before(&id);
        }
        app.sync_presence();
        // What the system made of the size asked for (a smaller screen, tiled windows).
        let size = iced::window::latest().and_then(iced::window::size).map(Msg::WindowResized);
        let probe = Task::perform(async { tokio::time::sleep(std::time::Duration::from_millis(2500)).await }, |_| Msg::FrogProbe);
        let scale = iced::window::latest().and_then(iced::window::scale_factor).map(|s| { crate::bot::set_scale(s); Msg::Nothing });
        let boot = Task::batch([all_git, scale, size, probe, load_providers(), crate::open_in::look(), usage, iced::system::theme().map(Msg::SystemTheme), started_again()].into_iter().chain(custom).chain(import).chain(crate::shot::boot()));
        let boot = Task::batch([boot, app.link_boot(), app.read_pictures()]);
        app.bind_keys();
        crate::frame::follow(app.tokens().s(crate::view::BAR));
        app.split_words();
        app.drafts_opened(&[]);
        app.sight().iter().for_each(|id| app.mark_read(id));
        app.note_place();
        (app, boot)
    }

    /// Turns from the dashboard to the page that Polaris is to open on, where there is something to
    /// show there.
    fn open_start_page(&mut self, page: StartPage) {
        match page {
            StartPage::Dashboard => return,
            StartPage::LastThread if self.active_thread.is_none() => return,
            StartPage::LastThread => {}
            StartPage::NewThread => {
                let Some(project) = self.latest_project() else { return };
                let Ok(id) = self.fresh_thread(&project, None) else { return };
                self.active_thread = Some(id);
            }
        }
        self.page = Page::Chat;
    }

    /// The project of the thread in which something happened last, else the one added last.
    fn latest_project(&self) -> Option<String> {
        let shown: Vec<&Project> = self.store.state.projects.iter().filter(|p| !p.hidden).collect();
        let of = |t: &Thread| shown.iter().find(|p| p.id == t.project_id).map(|p| p.id.clone());
        let latest = self.store.state.threads.iter().filter(|t| of(t).is_some()).max_by_key(|t| t.updated_at).and_then(of);
        latest.or_else(|| shown.last().map(|p| p.id.clone()))
    }

    /// Puts a saved arrangement back (at startup).
    pub(super) fn restore_layout(&mut self, l: &Layout) {
        use crate::pages::{ImportTab, UsageTab};
        use crate::panel::Surface;
        self.bench = crate::dashboard::Bench::new(l.board.as_ref());
        let files = self.files.restore(&l.panel_files);
        let tab = |key: &String| match key.strip_prefix("file:") {
            Some(at) => at.parse::<usize>().ok().and_then(|at| *files.get(at)?).map(Surface::File),
            None => Surface::from_key(key),
        };
        self.panel.tabs = l.panel_tabs.iter().filter_map(tab).collect();
        self.panel.tabs.dedup();
        self.files.restored(&self.panel.tabs);
        self.panel.active = tab(&l.panel_tab).filter(|s| self.panel.tabs.contains(s)).or(self.panel.tabs.first().copied());
        self.panel.stack = l.panel_stack.iter().filter_map(tab).filter(|s| self.panel.tabs.contains(s)).collect();
        self.panel.width = l.panel_width;
        self.terms.height = l.drawer_height;
        self.panel.open_dirs = l.open_dirs.iter().filter(|d| d.is_dir()).cloned().collect();
        self.show_settled |= l.show_settled;
        self.show_snoozed |= l.show_snoozed;
        (self.sidebar_closed, self.hide_working) = (l.sidebar_closed, l.hide_working);
        match l.usage_tab.as_str() {
            "cost" => self.usage_tab = UsageTab::Cost,
            "tokens" => self.usage_tab = UsageTab::Tokens,
            "limits" => self.usage_tab = UsageTab::Limits,
            _ => {}
        }
        if l.usage_days > 0 {
            self.usage_days = l.usage_days;
        }
        match l.import_tab.as_str() {
            "sessions" => self.import_tab = ImportTab::Sessions,
            "apps" => self.import_tab = ImportTab::Apps,
            _ => {}
        }
        if let Some((w, h)) = l.window {
            self.window = iced::Size::new(w, h);
        }
        if let Some(tool) = crate::view::TOOLS.iter().find(|x| x.1 == l.tool) {
            self.last_tool = tool.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_opens_at_the_size_it_had() {
        let size = |forced, saved| {
            let s = opening_size(forced, saved);
            (s.width, s.height)
        };
        assert_eq!(size(None, None), (1280.0, 820.0));
        assert_eq!(size(None, Some((1600.0, 900.0))), (1600.0, 900.0));
        assert_eq!(size(None, Some((200.0, 900.0))), (1280.0, 820.0), "too small to be right");
        assert_eq!(size(Some("1366x768"), Some((1600.0, 900.0))), (1366.0, 768.0));
        assert_eq!(size(Some("wide"), Some((1600.0, 900.0))), (1600.0, 900.0));
    }

    #[test]
    fn a_window_larger_than_its_screen_takes_the_room_there_is() {
        let room = |wide, high, corner| Some(Room { size: (wide, high), corner });
        let made = |room| {
            let (size, place) = within(iced::Size::new(1280.0, 820.0), room);
            let place = if let iced::window::Position::Specific(at) = place { Some((at.x, at.y)) } else { None };
            ((size.width, size.height), place)
        };
        // A laptop of 1920 by 1080 at 150 percent, and one with its taskbar at the left.
        assert_eq!(made(room(1280.0, 672.0, Some((0.0, 0.0)))), ((1280.0, 672.0), Some((0.0, 0.0))));
        assert_eq!(made(room(1300.0, 768.0, Some((66.0, 0.0)))), ((1280.0, 768.0), Some((76.0, 0.0))));
        // Room for the window, but not for it further down; and room enough for both.
        assert_eq!(made(room(1707.0, 912.0, Some((0.0, 0.0)))), ((1280.0, 820.0), Some((213.5, 46.0))));
        assert_eq!(made(room(2560.0, 1392.0, Some((0.0, 0.0)))), ((1280.0, 820.0), None));
        // A Mac puts it into the middle itself; elsewhere the desktop sees to all of it.
        assert_eq!(made(room(1440.0, 795.0, None)), ((1280.0, 795.0), None));
        assert_eq!(made(None), ((1280.0, 820.0), None));
    }

    #[test]
    fn it_opens_on_the_page_that_was_picked() {
        crate::alone::run("app::start::tests::the_first_page");
    }

    #[ignore = "`it_opens_on_the_page_that_was_picked` runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn the_first_page() {
        let Some(dir) = crate::alone::folder() else { return };
        // The app as it starts with a page, and with what the state is changed to before.
        let opened = |page: StartPage, change: &dyn Fn(&mut Store)| {
            let mut store = Store::open_default().unwrap();
            store.state.settings.start_page = page;
            change(&mut store);
            store.save_now().unwrap();
            App::new().0
        };
        let nothing = |_: &mut Store| {};
        for page in StartPage::ALL {
            assert!(opened(page, &nothing).page == Page::Dashboard, "{page}: there is nothing to show yet");
        }

        let project = |store: &mut Store, name: &str| {
            let at = dir.join(name);
            std::fs::create_dir_all(&at).unwrap();
            store.add_project(&at).unwrap()
        };
        let app = opened(StartPage::Dashboard, &|store| {
            for (name, title, minutes) in [("harbor", "Count the piers", 5), ("tides", "Sketch the tide table", 90)] {
                let project = project(store, name);
                let id = store.add_thread(&project, ProviderKind::Claude).unwrap();
                let t = store.thread_mut(&id).unwrap();
                t.title = title.into();
                t.messages.push(Message::User { text: title.into(), attachments: vec![], at: None, steer: false });
                t.updated_at = now_secs() - minutes * 60;
            }
        });
        let title = |app: &App| app.active_thread.as_deref().and_then(|id| app.thread(id)).map(|t| t.title.clone());
        let of = |app: &App| app.active_thread.as_deref().and_then(|id| app.thread(id)).and_then(|t| app.project(&t.project_id)).map(|p| p.name.clone());
        // The thread that was used last stands behind the dashboard.
        assert_eq!((app.page == Page::Dashboard, title(&app).as_deref()), (true, Some("Count the piers")));
        let app = opened(StartPage::LastThread, &nothing);
        assert_eq!((app.page == Page::Chat, title(&app).as_deref()), (true, Some("Count the piers")));

        // A new thread is in the project that was used last. Those of earlier starts, in which
        // nothing was written, do not pile up.
        for _ in 0..2 {
            let app = opened(StartPage::NewThread, &nothing);
            assert_eq!((app.page == Page::Chat, of(&app).as_deref(), app.store.state.threads.len()), (true, Some("harbor"), 3));
            assert!(app.thread(app.active_thread.as_deref().unwrap()).is_some_and(|t| app.unsent(t)));
        }
        // Not in a project that is out of the sidebar.
        let app = opened(StartPage::NewThread, &|store| {
            for p in store.state.projects.iter_mut().filter(|p| p.name == "harbor") {
                p.hidden = true;
            }
        });
        assert_eq!((app.page == Page::Chat, of(&app).as_deref()), (true, Some("tides")));
    }
}
