//! The settings, and what each can be.

use super::*;
use crate::browser::Recording;

/// What sending does while a turn runs (the Electron app's `followUpBehavior`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FollowUp {
    /// The message waits, and goes when the turn has ended.
    #[default]
    Queue,
    /// The turn is stopped where it is and goes on with the message.
    Steer,
}

impl FollowUp {
    pub const ALL: [FollowUp; 2] = [FollowUp::Queue, FollowUp::Steer];
}

impl std::fmt::Display for FollowUp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            FollowUp::Queue => "Queue",
            FollowUp::Steer => "Steer",
        })
    }
}

/// Which keys send what is typed in the composer (the Electron app's `sendShortcut`). Shift+Enter
/// begins a new line with each of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SendKey {
    #[default]
    Enter,
    /// Enter sends one line. In a message of several it begins the next, and Ctrl+Enter sends.
    ModEnterMultiline,
    /// Enter begins a new line, Ctrl+Enter sends.
    ModEnter,
}

impl SendKey {
    pub const ALL: [SendKey; 3] = [SendKey::Enter, SendKey::ModEnterMultiline, SendKey::ModEnter];

    /// Enter alone begins a new line in a message that has so many.
    pub fn breaks(self, lines: usize) -> bool {
        match self {
            SendKey::Enter => false,
            SendKey::ModEnterMultiline => lines > 1,
            SendKey::ModEnter => true,
        }
    }
}

impl std::fmt::Display for SendKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let key = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl" };
        match self {
            SendKey::Enter => f.write_str("Enter"),
            SendKey::ModEnterMultiline => write!(f, "{key} + Enter for multiline prompts"),
            SendKey::ModEnter => write!(f, "{key} + Enter always"),
        }
    }
}

/// How wide the chat's column may get in a wide window (the Electron app's `chatWidth`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatWidth {
    #[default]
    Comfortable,
    Wide,
    Full,
}

impl ChatWidth {
    pub const ALL: [ChatWidth; 3] = [ChatWidth::Comfortable, ChatWidth::Wide, ChatWidth::Full];

    /// The most it gets, in pixels.
    pub fn most(self) -> f32 {
        match self {
            ChatWidth::Comfortable => 736.0,
            ChatWidth::Wide => 1152.0,
            ChatWidth::Full => f32::INFINITY,
        }
    }
}

impl std::fmt::Display for ChatWidth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ChatWidth::Comfortable => "Comfortable",
            ChatWidth::Wide => "Wide",
            ChatWidth::Full => "Full",
        })
    }
}

/// What the window opens on (the Electron app's `launchPage`, which knows no last thread).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StartPage {
    #[default]
    Dashboard,
    LastThread,
    /// In the project used last.
    NewThread,
}

impl StartPage {
    pub const ALL: [StartPage; 3] = [StartPage::Dashboard, StartPage::LastThread, StartPage::NewThread];
}

impl std::fmt::Display for StartPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            StartPage::Dashboard => "Dashboard",
            StartPage::LastThread => "Last thread",
            StartPage::NewThread => "New thread",
        })
    }
}

/// What tells lines that came from lines that went (`diffColorScheme`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DiffColors {
    #[default]
    RedGreen,
    /// For who cannot tell red from green.
    BlueOrange,
}

impl DiffColors {
    pub const ALL: [DiffColors; 2] = [DiffColors::RedGreen, DiffColors::BlueOrange];
}

impl std::fmt::Display for DiffColors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            DiffColors::RedGreen => "Red & green",
            DiffColors::BlueOrange => "Blue & orange",
        })
    }
}

/// What a new worktree gets of the repository's submodules (`worktreeSubmodules`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Submodules {
    #[default]
    Recursive,
    TopLevel,
    None,
}

impl Submodules {
    pub const ALL: [Submodules; 3] = [Submodules::Recursive, Submodules::TopLevel, Submodules::None];
}

impl std::fmt::Display for Submodules {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Submodules::Recursive => "Recursive",
            Submodules::TopLevel => "Top level only",
            Submodules::None => "Skip",
        })
    }
}

/// Where the windows go that agents open while they test an app ([`crate::screen`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TestWindows {
    /// Into Polaris, and the first one opens the panel's tab for them.
    #[default]
    Tab,
    /// Into Polaris, which opens nothing by itself.
    Background,
    /// On the user's screen, as from a terminal.
    Screen,
}

impl TestWindows {
    pub const ALL: [TestWindows; 3] = [TestWindows::Tab, TestWindows::Background, TestWindows::Screen];
}

impl std::fmt::Display for TestWindows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            TestWindows::Tab => "In a tab",
            TestWindows::Background => "In the background",
            TestWindows::Screen => "On my screen",
        })
    }
}

/// The app's mascot (Settings → Appearance → Mascot).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mascot {
    /// The Polaris star: a 3D pet that reacts to what the agent does and likes being petted.
    #[default]
    Star,
    /// The Electron app's bots, with the activity orb while a turn runs.
    Orbie,
    /// Frogurt, the 3D frog.
    Frog,
}

impl Mascot {
    pub const ALL: [Mascot; 3] = [Mascot::Star, Mascot::Orbie, Mascot::Frog];

    pub fn label(self) -> &'static str {
        match self {
            Mascot::Star => "Polaris star",
            Mascot::Orbie => "Orbie",
            Mascot::Frog => "Frogurt",
        }
    }
}

/// App-wide settings (Settings page).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "yes")]
    pub dark: bool,
    /// Multiplies every text size (0.8 to 1.4).
    #[serde(default = "one")]
    pub text_scale: f32,
    #[serde(default = "claude")]
    pub default_provider: ProviderKind,
    #[serde(default = "yes")]
    pub confirm_delete: bool,
    #[serde(default = "yes")]
    pub confirm_delete_thread: bool,
    /// The last thread is the one behind the dashboard at the start.
    #[serde(default = "yes")]
    pub open_last_thread: bool,
    #[serde(default)]
    pub start_page: StartPage,
    /// Ask before the pin is taken off a thread, and before one is archived.
    #[serde(default)]
    pub confirm_unpin: bool,
    #[serde(default)]
    pub confirm_archive: bool,
    /// The panel docked at the chat's right: closed until it is asked for, as in the Electron app.
    #[serde(default)]
    pub show_right_panel: bool,
    /// The thread details card at the chat's top right.
    #[serde(default = "yes")]
    pub show_details: bool,
    #[serde(default)]
    pub isolate_new_projects: bool,
    /// Where Polaris's projects folder is: `clone::IN_DOCUMENTS` or `clone::IN_HOME`;
    /// empty picks Documents when there is one (`clone::projects_root`).
    #[serde(default)]
    pub projects_in: String,
    /// Calm mode: no beams, orbs or hopping bots.
    #[serde(default)]
    pub calm: bool,
    #[serde(default = "yes")]
    pub composer_beam: bool,
    /// The subtle always-on beam around the composer (off by default, as in Electron).
    #[serde(default)]
    pub idle_beam: bool,
    /// Snow falls behind the pages and settles on cards, messages and the composer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub snow: bool,
    /// Frost on the edges of cards, menus and buttons, and cooler lines.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ice: bool,
    /// Starred model ids.
    #[serde(default)]
    pub favorites: Vec<String>,
    /// The user's own names for models, by the id a model is listed under
    /// ([`crate::catalog::listed_model`]). A nickname stands for the model's name in the chat
    /// window and on the Discord card.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub model_nicknames: std::collections::BTreeMap<String, String>,
    /// How threads tell of themselves while the window is out of sight ([`crate::notify`]).
    #[serde(default, skip_serializing_if = "crate::notify::Mode::is_off")]
    pub notification_mode: crate::notify::Mode,
    /// A note inside the window when another thread finishes, fails or needs the user.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_app_notifications: bool,
    /// When the text of a running turn shows ([`crate::streaming`]): by finished paragraphs
    /// unless another way is chosen.
    #[serde(default, skip_serializing_if = "crate::streaming::Mode::is_default")]
    pub response_streaming: crate::streaming::Mode,
    /// The keyboard shortcuts that the user changed, by the names the app has for them: other
    /// keys, or `None` where there are to be none.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub shortcuts: std::collections::BTreeMap<String, Option<crate::keywords::Combo>>,
    /// Keywords over the composer ([`crate::keywords`]): off until they are asked for.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keywords_on: bool,
    /// The words and sentences kept at hand, in the order of the strip.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<crate::keywords::Keyword>,
    /// Whether long words the user types often are offered as keywords.
    #[serde(default = "yes")]
    pub keyword_offers: bool,
    /// Offered words the user turned down: they are not offered again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords_dismissed: Vec<String>,
    /// The editor a project was last opened in from a thread's card ([`crate::editors`]):
    /// "Open in" names it while it is installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_editor: Option<String>,
    /// A font the user uploaded; replaces the interface font (not code or diffs).
    #[serde(default)]
    pub custom_font: Option<CustomFont>,
    /// An installed font family picked from the list (an uploaded font wins over it).
    #[serde(default)]
    pub font_family: Option<String>,
    /// An installed monospace family picked for code, tool output and diffs (`None` keeps the system monospace).
    #[serde(default)]
    pub code_font_family: Option<String>,
    /// An installed family for terminals (`None`: that of code), and how large their letters are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_font_family: Option<String>,
    #[serde(default = "twelve")]
    pub terminal_font_size: u32,
    /// The same for the text that is typed in the composer (`None`: the interface font).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_font_family: Option<String>,
    #[serde(default = "fourteen")]
    pub prompt_font_size: u32,
    /// Text drawn slightly heavier, as macOS font smoothing (and the Electron app) draws it.
    #[serde(default = "yes")]
    pub font_smoothing: bool,
    /// How strongly words and lines stand out, in percent: 50 to 200.
    #[serde(default = "hundred")]
    pub contrast: u32,
    /// How many milliseconds the sidebar, the right panel and the terminals take to slide in and
    /// out, up to 400. 0: they are there at once.
    #[serde(default)]
    pub panel_motion: u32,
    /// At or under this many percent left usage is low, of which the composer warns. 0: never.
    #[serde(default = "twenty")]
    pub usage_low: u32,
    /// Always show the percent left beside the composer's usage button, not just when it is low.
    #[serde(default)]
    pub usage_always_show: bool,
    /// The agent's usage limits as a gauge beside the send button.
    #[serde(default = "yes")]
    pub usage_meter: bool,
    /// How full the agent's context window is, as a ring beside the send button.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub context_meter: bool,
    /// Discord Rich Presence while Polaris is open.
    #[serde(default = "yes")]
    pub discord: bool,
    /// "In <project>" and the GitHub button on the Discord card. Off: "In a project", no button.
    /// Saved as `discord_project`: older files hold a `discord_show_project` that was on by default,
    /// from when it meant only the button, so it does not say that the user wants names shown.
    #[serde(default, rename = "discord_project")]
    pub discord_show_project: bool,
    /// The thread's title after the project on the Discord card.
    #[serde(default)]
    pub discord_show_names: bool,
    /// Color theme id ("polaris" or one of the built-ins).
    #[serde(default = "polaris_theme")]
    pub theme: String,
    /// Follow the desktop's light or dark scheme instead of `dark`.
    #[serde(default)]
    pub follow_system: bool,
    /// Quiet days after which a thread settles by itself; 0 never.
    #[serde(default = "three")]
    pub auto_settle_days: u32,
    /// A thread settles once its pull request is merged. A closed one always settles it.
    #[serde(default = "yes")]
    pub settle_merged: bool,
    /// The composer of a thread folds up while its messages are scrolled.
    #[serde(default = "yes")]
    pub fold_composer: bool,
    /// What goes into a prompt pops out of a "+" in the place of the composer's paperclip.
    #[serde(default)]
    pub liquid_menu: bool,
    /// Which keys send a message.
    #[serde(default)]
    pub send_key: SendKey,
    #[serde(default)]
    pub chat_width: ChatWidth,
    #[serde(default)]
    pub diff_colors: DiffColors,
    /// Long lines of code in the chat go on out of sight instead of breaking.
    #[serde(default)]
    pub code_straight: bool,
    /// How the time of day is said.
    #[serde(default)]
    pub hours: crate::clock::Hours,
    /// A thread that ran into its agent's usage limit goes on by itself once that is reset.
    #[serde(default)]
    pub auto_resume: bool,
    /// It is snoozed until then.
    #[serde(default)]
    pub snooze_limited: bool,
    /// Asks GitHub now and then whether a newer Polaris is ready, in a copy that came from there.
    #[serde(default = "yes")]
    pub look_for_updates: bool,
    /// Whether that copy takes every change or only numbered releases. Not chosen: as it came.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every_change: Option<bool>,
    /// Turns that were cut off because Polaris was closed, updated or died go on when it starts.
    #[serde(default)]
    pub continue_after_restart: bool,
    /// The blueprint artwork at the top of the sidebar.
    #[serde(default = "yes")]
    pub sidebar_artwork: bool,
    #[serde(default)]
    pub snapshots: bool,
    #[serde(default = "yes")]
    pub snapshot_sound: bool,
    /// Your own picture behind the window.
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub background_enabled: bool,
    /// How strongly the page color covers the picture, percent.
    #[serde(default = "sixty")]
    pub background_dim: u32,
    #[serde(default)]
    pub background_blur: u32,
    /// Transparent mode: the desktop and other windows show through this one.
    #[serde(default)]
    pub transparent: bool,
    /// How solid the window is in transparent mode, percent.
    #[serde(default = "sixty")]
    pub transparent_opacity: u32,
    /// Ask the desktop to blur what shows through (read when the window opens).
    #[serde(default = "yes")]
    pub transparent_blur: bool,
    /// The command palette has been opened once (a "First steps" item).
    #[serde(default)]
    pub palette_opened: bool,
    #[serde(default)]
    pub first_steps_hidden: bool,
    /// Discord application id for the card; empty uses the built-in one.
    #[serde(default)]
    pub discord_client_id: String,
    /// Tell each agent which other agents work in the same project (`team.rs`).
    #[serde(default = "yes")]
    pub team_briefing: bool,
    /// What sending does while a turn runs: queue the message, or steer the turn with it.
    #[serde(default)]
    pub follow_up: FollowUp,
    #[serde(default)]
    pub test_windows: TestWindows,
    /// Plan mode, a legacy feature that is off unless asked for (as in the Electron app):
    /// Build/Plan in the composer, `/plan`, `/default` and Shift+Tab.
    #[serde(default)]
    pub plan_mode: bool,
    /// The activity orb's look per state, as (state, variant); a state not listed uses its default.
    #[serde(default)]
    pub orb_looks: Vec<(String, String)>,
    /// Which mascot keeps you company: the pet on the composer, the avatars and the new-thread hero.
    #[serde(default)]
    pub mascot: Mascot,
    /// Your own picture at the top of the sidebar (a file in the data folder), instead of the artwork.
    #[serde(default)]
    pub banner: Option<String>,
    /// How the Diff tab shows changes.
    #[serde(default, skip_serializing_if = "DiffLook::is_default")]
    pub diff: DiffLook,
    /// How the right panel shows a file.
    #[serde(default, skip_serializing_if = "FileLook::is_default")]
    pub file: FileLook,
    /// Links in the chat and the terminals open beside the chat, not in the system's browser.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub links_inside: bool,
    #[serde(default, skip_serializing_if = "NewPage::is_default")]
    pub new_page: NewPage,
    /// How web pages are recorded.
    #[serde(default, skip_serializing_if = "Recording::is_default")]
    pub recording: Recording,
    /// The composer's list after `/` has the skills too. After `$` they always are.
    #[serde(default = "yes")]
    pub slash_skills: bool,
    /// A small model finds the titles of new threads. Off: the first words of the prompt are it.
    #[serde(default = "yes")]
    pub write_titles: bool,
    /// The model that writes commit messages, descriptions of pull requests and titles of threads.
    /// Nothing: one of the thread's agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_model: Option<String>,
    /// The changes of a turn that did much open beside the chat.
    #[serde(default)]
    pub proactive_panels: bool,
    /// A new worktree begins at what the remote has of the branch, not at what is here of it.
    #[serde(default = "yes")]
    pub worktree_from_remote: bool,
    #[serde(default)]
    pub worktree_submodules: Submodules,
    /// Speaking into the composer.
    #[serde(default, skip_serializing_if = "crate::voice::Voice::is_default")]
    pub voice: crate::voice::Voice,
    /// What Polaris puts away by itself.
    #[serde(default, skip_serializing_if = "crate::storage::Rules::is_default")]
    pub cleanup: crate::storage::Rules,
    #[serde(default, skip_serializing_if = "crate::source_control::SourceControl::is_default")]
    pub source_control: crate::source_control::SourceControl,
}

/// How the Diff tab shows changes. All off at first, as in the Electron app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiffLook {
    /// What was there and what is there now beside each other, not under each other.
    pub split: bool,
    /// Long lines go on out of sight instead of breaking.
    pub straight: bool,
    /// Changes of nothing but blanks are changes, too.
    pub blanks: bool,
    /// Files start open.
    pub open: bool,
    /// The files are listed beside the changes.
    pub tree: bool,
}

impl DiffLook {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// What a page that is opened beside the chat begins with.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewPage {
    /// The device it is as large as, by its name. Nothing: it fills the panel.
    pub device: Option<String>,
    /// In hundredths. Nothing: 100.
    pub zoom: Option<u16>,
    /// It is told to be dark, or light. Nothing: whatever Polaris is.
    pub dark: Option<bool>,
}

impl NewPage {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// How the right panel shows a file. All off at first, as in the Electron app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileLook {
    /// Long lines go on out of sight instead of breaking.
    pub straight: bool,
    /// Markdown as it reads, not as it is written.
    pub rendered: bool,
    /// Tables as they are written, not as tables.
    pub raw_tables: bool,
    /// Without the project's files beside it.
    pub alone: bool,
}

impl FileLook {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// An uploaded font, copied into `<home>/fonts/`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomFont {
    /// File name inside the fonts folder.
    pub file: String,
    /// Family name read from the font itself.
    pub family: String,
}

pub(super) fn polaris_theme() -> String {
    "polaris".into()
}

pub(super) fn hundred() -> u32 {
    100
}

pub(super) fn sixty() -> u32 {
    60
}

pub(super) fn twenty() -> u32 {
    20
}

pub(super) fn twelve() -> u32 {
    12
}

pub(super) fn fourteen() -> u32 {
    14
}

pub(super) fn three() -> u32 {
    3
}

pub(super) fn one() -> f32 {
    1.0
}

pub(super) fn claude() -> ProviderKind {
    ProviderKind::Claude
}

impl Default for Settings {
    fn default() -> Self {
        serde_json::from_str("{}").unwrap()
    }
}

/// The longest nickname a model can be given, in characters.
pub const NICKNAME_MAX: usize = 32;

impl Settings {
    /// Whether long lines break wherever that can be chosen: in the code of replies, in files and
    /// in diffs.
    pub fn wraps(&self) -> bool {
        !(self.code_straight || self.file.straight || self.diff.straight)
    }

    /// Has them break, or go on out of sight, in all of these.
    pub fn set_wraps(&mut self, on: bool) {
        (self.code_straight, self.file.straight, self.diff.straight) = (!on, !on, !on);
    }

    /// The nickname of the model listed under `id`, when it has one.
    pub fn nickname(&self, id: &str) -> Option<&str> {
        self.model_nicknames.get(id).map(String::as_str).filter(|n| !n.is_empty())
    }

    /// Gives the model listed under `id` a nickname, or takes its nickname away when `name` has
    /// no words in it. Line breaks and runs of spaces become one space, and what is past
    /// [`NICKNAME_MAX`] characters is cut. Says whether anything changed.
    pub fn set_nickname(&mut self, id: &str, name: &str) -> bool {
        let name: String = name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(NICKNAME_MAX).collect();
        let name = name.trim_end().to_owned();
        if name.is_empty() {
            return self.model_nicknames.remove(id).is_some();
        }
        self.model_nicknames.insert(id.to_owned(), name.clone()).as_ref() != Some(&name)
    }

    /// What a model goes by: its nickname, else its own name. `id` is a thread's pick or what an
    /// agent reported, and `None` when nothing is picked.
    pub fn model_label(&self, p: ProviderKind, id: Option<&str>) -> String {
        crate::catalog::listed_model(p, id).and_then(|m| self.nickname(m.id)).map(str::to_owned).unwrap_or_else(|| crate::catalog::model_name(p, id))
    }
}
