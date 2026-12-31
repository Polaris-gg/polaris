use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

mod settings;
mod thread;

pub use settings::*;
pub use thread::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    Claude,
    Codex,
    #[serde(rename = "opencode")]
    OpenCode,
    /// Google's Antigravity CLI (`agy`), driven over ACP.
    Antigravity,
    /// The Cursor CLI (`cursor-agent`), driven over ACP.
    Cursor,
    /// Grok Build (`grok`), driven over ACP.
    Grok,
    /// The Pi coding agent (`pi`), driven over its own RPC mode.
    Pi,
    /// Any other agent that speaks ACP, added in Settings (`State::acp_agents`). The thread's
    /// model is `acp:<agent id>`. Not in [`ProviderKind::ALL`]: it has no CLI of its own to find.
    Acp,
}

impl ProviderKind {
    pub const ALL: [ProviderKind; 7] = [ProviderKind::Claude, ProviderKind::Codex, ProviderKind::OpenCode, ProviderKind::Antigravity, ProviderKind::Cursor, ProviderKind::Grok, ProviderKind::Pi];

    pub fn label(self) -> &'static str {
        match self {
            ProviderKind::Claude => "Claude Code",
            ProviderKind::Codex => "Codex",
            ProviderKind::OpenCode => "OpenCode",
            ProviderKind::Antigravity => "Antigravity",
            ProviderKind::Cursor => "Cursor",
            ProviderKind::Grok => "Grok Build",
            ProviderKind::Pi => "Pi",
            ProviderKind::Acp => "ACP agent",
        }
    }

    /// Models offered in the picker (first entry is the default).
    pub fn models(self) -> &'static [&'static str] {
        match self {
            ProviderKind::Claude => &["Default", "opus", "sonnet", "haiku"],
            _ => &["Default"],
        }
    }

    pub fn binary(self) -> &'static str {
        match self {
            ProviderKind::Claude => "claude",
            ProviderKind::Codex => "codex",
            ProviderKind::OpenCode => "opencode",
            ProviderKind::Antigravity => "agy",
            ProviderKind::Cursor => "cursor-agent",
            ProviderKind::Grok => "grok",
            ProviderKind::Pi => "pi",
            ProviderKind::Acp => "acp",
        }
    }
}

impl std::fmt::Display for ProviderKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    /// Hidden projects are kept (with their threads) but not listed in the sidebar.
    #[serde(default)]
    pub hidden: bool,
    /// Run agents for this project inside the bubblewrap sandbox. Opt-in:
    /// the `sandbox` flag older state files carry never did anything.
    #[serde(default)]
    pub isolated: bool,
    #[serde(default)]
    pub created_at: u64,
    /// Set when the folder is on another machine. `path` then points nowhere,
    /// so nothing that works on local files can touch the wrong folder.
    #[serde(default)]
    pub remote: Option<RemoteDir>,
    /// The built-in "Computer" project: threads that work in your home folder, not in a project.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub computer: bool,
    /// Its agents edit what is open in Roblox Studio ([`crate::roblox`]), not files in `path`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub roblox: bool,
    /// Commands that run in its folder with a click ([`crate::scripts`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<crate::scripts::Script>,
    /// The one that ran last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_script: Option<String>,
    /// The one the user picked for it, in place of its star.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<crate::own_icon::OwnIcon>,
    /// Or a picture: where its file is, from the project's folder on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
    /// The pages that were open beside its chats, the newest first ([`crate::browser::remember`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<crate::browser::Visit>,
}

fn yes() -> bool {
    true
}

/// What one turn cost, per model (Claude reports this; Codex records zero).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UsageRecord {
    pub at: u64,
    pub project_id: String,
    pub provider: ProviderKind,
    pub model: String,
    #[serde(default)]
    pub cost_usd: f64,
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    /// The thread it was for; records from before this was kept have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
}

/// An agent run over ACP: the program, its arguments and the variables it needs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AcpAgent {
    /// Lower-case letters, digits, `.`, `_`, `-`: it names the model id `acp:<id>`.
    pub id: String,
    pub name: String,
    /// A program name (found on `PATH`) or an absolute path. Never a shell line.
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: Vec<(String, String)>,
    #[serde(default)]
    pub version: String,
    /// "registry" or "custom".
    #[serde(default)]
    pub source: String,
}

impl AcpAgent {
    /// The model id a thread uses to pick this agent.
    pub fn model_id(&self) -> String {
        format!("acp:{}", self.id)
    }
}

/// A Workspace document (plain text).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Doc {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub updated_at: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub docs: Vec<Doc>,
    #[serde(default)]
    pub projects: Vec<Project>,
    #[serde(default)]
    pub threads: Vec<Thread>,
    #[serde(default)]
    pub usage_log: Vec<UsageRecord>,
    #[serde(default)]
    pub tasks: Vec<crate::schedule::Task>,
    #[serde(default)]
    pub themes: Vec<crate::themes::CustomTheme>,
    #[serde(default)]
    pub hosts: Vec<SshHost>,
    /// Agents that speak ACP, from the registry or added by hand (Settings → ACP Agents).
    #[serde(default)]
    pub acp_agents: Vec<AcpAgent>,
    #[serde(default)]
    pub layout: Layout,
    /// Clone URLs used last, newest first, offered again in Add project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_clones: Vec<String>,
    /// Prompts put aside from the composer (`stash.rs`), newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stash: Vec<crate::stash::Stashed>,
    /// The threads pinned to the top of the sidebar, in the user's order (`pins.rs`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<String>,
    /// The active threads the user gave places among each other, in that order. They stand below
    /// those that go by time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub placed: Vec<String>,
}

/// How many clone URLs `recent_clones` keeps.
pub const RECENT_CLONES: usize = 8;

impl State {
    /// Puts a clone URL first in `recent_clones`, once, keeping at most `RECENT_CLONES`.
    pub fn note_clone(&mut self, url: &str) {
        let url = url.trim().trim_end_matches('/');
        if url.is_empty() {
            return;
        }
        self.recent_clones.retain(|u| u != url);
        self.recent_clones.insert(0, url.to_owned());
        self.recent_clones.truncate(RECENT_CLONES);
    }

    /// The thread an agent belongs to: its lead's id, or its own when it leads.
    pub fn lead_of<'a>(&'a self, id: &'a str) -> &'a str {
        self.threads.iter().find(|t| t.id == id).and_then(|t| t.lead.as_deref()).unwrap_or(id)
    }

    /// A checkout or another agent binds the draft to its original project.
    pub fn movable_draft(&self, id: &str) -> bool {
        let crew = self.crew(id);
        matches!(crew.as_slice(), [t] if t.id == id && t.lead.is_none() && t.messages.is_empty()
            && t.session_id.is_none() && t.worktree.is_none() && t.seed.is_none())
    }

    /// Every agent of a thread, the lead first, then the others in the order they joined.
    pub fn crew(&self, id: &str) -> Vec<&Thread> {
        let lead = self.lead_of(id);
        let first = self.threads.iter().filter(|t| t.id == lead);
        first.chain(self.threads.iter().filter(|t| t.lead.as_deref() == Some(lead))).collect()
    }
}

/// How the window was arranged when Polaris was last used, restored at the next start.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    /// Window size in logical pixels.
    #[serde(default)]
    pub window: Option<(f32, f32)>,
    /// The right panel's open surfaces in the order of their tabs ("files", "git", ...), the
    /// one in view, and the width the panel was dragged to (0: its usual width).
    #[serde(default)]
    pub panel_tabs: Vec<String>,
    #[serde(default)]
    pub panel_tab: String,
    /// The surfaces shown under each other, from the top; empty while one tab is in view.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panel_stack: Vec<String>,
    /// The files that are open there. A tab names one by its number in this list: "file:0".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panel_files: Vec<PanelFile>,
    #[serde(default)]
    pub panel_width: f32,
    /// The height the terminals under the chat were dragged to (0: their usual height).
    #[serde(default)]
    pub drawer_height: f32,
    /// Folders open in the panel's file tree.
    #[serde(default)]
    pub open_dirs: Vec<PathBuf>,
    #[serde(default)]
    pub show_settled: bool,
    #[serde(default)]
    pub show_snoozed: bool,
    /// The sidebar is folded away.
    #[serde(default)]
    pub sidebar_closed: bool,
    /// The Working shelf is folded.
    #[serde(default)]
    pub hide_working: bool,
    /// Tools → Usage: the tab ("cost", "tokens", "limits") and the range in days.
    #[serde(default)]
    pub usage_tab: String,
    #[serde(default)]
    pub usage_days: u32,
    /// Tools → Import: "sessions" or "apps".
    #[serde(default)]
    pub import_tab: String,
    /// The tool opened last ("skills", "import", "usage" or "pulls"): the sidebar's Tools button
    /// opens it again.
    #[serde(default)]
    pub tool: String,
    /// Two threads side by side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<SplitView>,
    /// The dashboard, where somebody arranged it themselves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<crate::board::Board>,
}

/// Two threads side by side, each by its first agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SplitView {
    /// The one with the focus.
    pub thread: String,
    /// The other one, and whether it stands at the left.
    pub beside: String,
    #[serde(default)]
    pub left: bool,
}

/// A file that is open in the right panel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelFile {
    /// The folder it was opened from: its tab is there while a thread works in it.
    pub dir: PathBuf,
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SshHost {
    pub id: String,
    pub name: String,
    pub target: String,
    #[serde(default)]
    pub port: Option<u16>,
}

impl SshHost {
    pub fn remote(&self) -> crate::remote::Remote {
        crate::remote::Remote { target: self.target.clone(), port: self.port }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoteDir {
    pub host_id: String,
    pub dir: String,
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Milliseconds since 1970.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn new_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{prefix}-{nanos:x}-{:x}", N.fetch_add(1, Ordering::Relaxed))
}

/// A random name in the form of a UUID (version 4), for a program that takes no other.
pub fn new_uuid() -> String {
    use std::hash::{BuildHasher, Hasher, RandomState};
    // Each hasher starts from keys of its own, which the standard library takes from chance.
    let half = || RandomState::new().build_hasher().finish();
    let (a, b) = (half(), half());
    format!("{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}", a >> 32, a >> 16 & 0xffff, a & 0xfff, 0x8000 | b >> 48 & 0x3fff, b & 0xffff_ffff_ffff)
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn enter_sends_or_begins_a_new_line() {
        let breaks = |key: SendKey| [1, 2].map(|lines| key.breaks(lines));
        assert_eq!(SendKey::ALL.map(breaks), [[false, false], [false, true], [true, true]]);
        // By the names that the Electron app has for them.
        let kept = |key: SendKey| serde_json::to_string(&key).unwrap();
        assert_eq!(SendKey::ALL.map(kept), [r#""enter""#, r#""mod-enter-multiline""#, r#""mod-enter""#]);
    }

    #[test]
    fn a_uuid_is_one_and_never_the_same() {
        let all: std::collections::HashSet<String> = (0..500).map(|_| new_uuid()).collect();
        assert_eq!(all.len(), 500);
        for id in all {
            let parts: Vec<&str> = id.split('-').collect();
            assert_eq!(parts.iter().map(|p| p.len()).collect::<Vec<_>>(), [8, 4, 4, 4, 12], "{id}");
            assert!(parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_hexdigit())), "{id}");
            assert!(parts[2].starts_with('4') && matches!(parts[3].as_bytes()[0], b'8' | b'9' | b'a' | b'b'), "{id}");
        }
    }

    #[test]
    fn project_picker_only_moves_independent_drafts() {
        let mut state: State = serde_json::from_str("{}").unwrap();
        let mut th = Thread::new("t".into(), "p".into(), ProviderKind::Claude, "draft".into(), 0);
        th.draft = "unsent".into();
        state.threads.push(th.clone());
        assert!(state.movable_draft("t"));
        state.threads[0].session_id = Some("session".into());
        assert!(!state.movable_draft("t"));
        state.threads[0].session_id = None;
        state.threads[0].worktree = Some(WorktreeRef { path: "checkout".into(), branch: "test".into(), base: None });
        assert!(!state.movable_draft("t"));
        state.threads[0].worktree = None;
        th.id = "agent".into();
        th.lead = Some("t".into());
        state.threads.push(th);
        assert!(!state.movable_draft("t") && !state.movable_draft("agent"));
    }

    #[test]
    fn recent_clones_dedupe_cap_and_round_trip() {
        let mut state: State = serde_json::from_str("{}").unwrap();
        assert!(state.recent_clones.is_empty(), "old state files load");
        for i in 0..10 {
            state.note_clone(&format!("https://github.com/o/r{i}.git"));
        }
        state.note_clone("https://github.com/o/r5.git/");
        assert_eq!(state.recent_clones.len(), RECENT_CLONES);
        assert_eq!(state.recent_clones[0], "https://github.com/o/r5.git");
        assert_eq!(state.recent_clones.iter().filter(|u| u.ends_with("r5.git")).count(), 1);
        let back: State = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert_eq!(back.recent_clones, state.recent_clones);
    }

    #[test]
    fn layout_and_drafts_round_trip() {
        let l = Layout { panel_tabs: vec!["files".into(), "git".into()], panel_tab: "git".into(), panel_width: 480.0, show_settled: true, usage_tab: "limits".into(), usage_days: 7, tool: "usage".into(), import_tab: "apps".into(), window: Some((900.0, 700.0)), ..Default::default() };
        let back: Layout = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        assert_eq!(back, l);
        let old: State = serde_json::from_str("{}").unwrap();
        assert_eq!(old.layout, Layout::default(), "state files from before keep working");
        let l = Layout { panel_files: vec![PanelFile { dir: "p".into(), path: "p/a.rs".into() }], panel_tabs: vec!["file:0".into()], ..Default::default() };
        assert_eq!(serde_json::from_str::<Layout>(&serde_json::to_string(&l).unwrap()).unwrap(), l);
        // A layout from before the panel had tabs: what it does not know is left out.
        let older: Layout = serde_json::from_str(r#"{"panel_closed":["files"],"show_settled":true}"#).unwrap();
        assert!(older.show_settled && older.panel_tabs.is_empty() && older.panel_width == 0.0);
        let mut th = Thread::new("t".into(), "p".into(), ProviderKind::Claude, "x".into(), 0);
        assert!(!serde_json::to_string(&th).unwrap().contains("draft"), "no draft, no field");
        th.draft = "half a thought".into();
        let back: Thread = serde_json::from_str(&serde_json::to_string(&th).unwrap()).unwrap();
        assert_eq!(back.draft, "half a thought");
    }

    #[test]
    fn messages_keep_the_time_they_were_sent() {
        // From before times were kept: no field, and none is written back.
        let old: Message = serde_json::from_str(r#"{"kind":"user","text":"hi"}"#).unwrap();
        assert!(matches!(&old, Message::User { at: None, .. }));
        assert_eq!(serde_json::to_string(&old).unwrap(), r#"{"kind":"user","text":"hi"}"#);
        let reply = Message::Assistant { text: "ok".into(), at: Some(1_796_493_000) };
        let json = serde_json::to_string(&reply).unwrap();
        assert_eq!(json, r#"{"kind":"assistant","text":"ok","at":1796493000}"#);
        assert!(matches!(serde_json::from_str::<Message>(&json).unwrap(), Message::Assistant { at: Some(1_796_493_000), .. }));
    }

    #[test]
    fn a_steer_is_marked_and_older_messages_read_as_prompts() {
        // From before steering: no field, a prompt that starts a turn, and none is written back.
        let old: Message = serde_json::from_str(r#"{"kind":"user","text":"hi"}"#).unwrap();
        assert!(old.starts_turn());
        assert_eq!(serde_json::to_string(&old).unwrap(), r#"{"kind":"user","text":"hi"}"#);
        let steer = Message::User { text: "the other file".into(), attachments: vec![], at: None, steer: true };
        let json = serde_json::to_string(&steer).unwrap();
        assert_eq!(json, r#"{"kind":"user","text":"the other file","steer":true}"#);
        let back: Message = serde_json::from_str(&json).unwrap();
        assert!(matches!(&back, Message::User { steer: true, .. }) && !back.starts_turn());
        // Only a prompt starts a turn.
        assert!(!Message::Assistant { text: "ok".into(), at: None }.starts_turn());
    }

    #[test]
    fn a_nickname_is_tidied_kept_and_taken_away() {
        let mut st = Settings::default();
        assert_eq!(st.nickname("claude-opus-5-6"), None);
        assert!(st.set_nickname("claude-opus-5-6", "  Big \n  O  "));
        assert_eq!(st.nickname("claude-opus-5-6"), Some("Big O"), "one line, single spaces");
        assert!(!st.set_nickname("claude-opus-5-6", "Big O"), "the same name again changes nothing");
        // No longer than the limit, counted in characters and not in bytes.
        assert!(st.set_nickname("claude-opus-5-6", &"é".repeat(NICKNAME_MAX + 9)));
        assert_eq!(st.nickname("claude-opus-5-6").unwrap().chars().count(), NICKNAME_MAX);
        // A name with no words takes the nickname away, once.
        assert!(st.set_nickname("claude-opus-5-6", "   "));
        assert_eq!(st.nickname("claude-opus-5-6"), None);
        assert!(!st.set_nickname("claude-opus-5-6", ""));
        assert!(st.model_nicknames.is_empty());
    }

    #[test]
    fn a_model_goes_by_its_nickname() {
        let mut st = Settings::default();
        let c = ProviderKind::Claude;
        assert_eq!(st.model_label(c, Some("claude-opus-5-6")), "Claude Opus 5.6");
        st.set_nickname("claude-opus-5-6", "Big O");
        assert_eq!(st.model_label(c, Some("claude-opus-5-6")), "Big O");
        // What a CLI reports for it (a context tag, a snapshot date) is the same model.
        assert_eq!(st.model_label(c, Some("claude-opus-5-6[1m]")), "Big O");
        assert_eq!(st.model_label(c, Some("claude-opus-5-6-20261001")), "Big O");
        // Other models keep their names; one that is not listed is named after its id.
        assert_eq!(st.model_label(c, Some("claude-haiku-5-5")), "Claude Haiku 5.5");
        assert_eq!(st.model_label(c, Some("claude-mystery-9")), "Claude Mystery 9");
        // Nothing picked: the model named then is the one whose nickname shows.
        assert_eq!(st.model_label(c, None), crate::catalog::model_name(c, None));
        st.set_nickname("claude-sonnet-5-6", "Sonny");
        assert_eq!(st.model_label(c, None), "Sonny");
        // OpenCode's own choice is no listed model: it has no nickname to show.
        st.set_nickname("default", "Mine");
        assert_eq!(st.model_label(ProviderKind::OpenCode, Some("default")), "OpenCode");
        assert_eq!(st.model_label(ProviderKind::OpenCode, None), "OpenCode");
    }

    #[test]
    fn notifications_are_an_optional_part_of_the_settings() {
        use crate::notify::Mode;
        // A state file from before notifications reads: they are off, and stay unwritten.
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.notification_mode == Mode::Off && !old.in_app_notifications);
        let written = serde_json::to_string(&old).unwrap();
        assert!(!written.contains("notification_mode") && !written.contains("in_app_notifications"));
        let mut st = old;
        (st.notification_mode, st.in_app_notifications) = (Mode::NotificationsAndSound, true);
        let written = serde_json::to_string(&st).unwrap();
        assert!(written.contains("\"notification_mode\":\"notifications-and-sound\"") && written.contains("\"in_app_notifications\":true"));
        let back: Settings = serde_json::from_str(&written).unwrap();
        assert!(back.notification_mode == Mode::NotificationsAndSound && back.in_app_notifications);
    }

    #[test]
    fn wrapping_is_one_switch_for_all_that_can_wrap() {
        let mut s = Settings::default();
        assert!(s.wraps());
        s.diff.straight = true;
        assert!(!s.wraps(), "one that does not is enough");
        s.set_wraps(true);
        assert!(s.wraps() && !s.diff.straight);
        s.set_wraps(false);
        assert!(s.code_straight && s.file.straight && s.diff.straight);
    }

    #[test]
    fn changed_shortcuts_are_an_optional_part_of_the_settings() {
        use crate::keywords::Combo;
        let mut st: Settings = serde_json::from_str("{}").unwrap();
        assert!(st.shortcuts.is_empty() && !serde_json::to_string(&st).unwrap().contains("shortcuts"));
        st.shortcuts = [("sidebar.toggle".to_owned(), Some(Combo::of("e", true, false, false))), ("usage.open".to_owned(), None)].into();
        let written = serde_json::to_string(&st).unwrap();
        assert!(written.contains(r#""shortcuts":{"sidebar.toggle":{"key":"e","command":true},"usage.open":null}"#), "{written}");
        assert_eq!(serde_json::from_str::<Settings>(&written).unwrap().shortcuts, st.shortcuts);
    }

    #[test]
    fn keywords_are_an_optional_part_of_the_settings() {
        // A state file from before keywords reads: they are off, with nothing in the list.
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(!old.keywords_on && old.keywords.is_empty() && old.keyword_offers && old.keywords_dismissed.is_empty());
        let written = serde_json::to_string(&old).unwrap();
        assert!(!written.contains("keywords_on") && !written.contains("\"keywords\"") && !written.contains("keywords_dismissed"));
        // The editor used last is another such part.
        assert!(old.last_editor.is_none() && !written.contains("last_editor"));
        let mut st = old;
        st.keywords_on = true;
        crate::keywords::add(&mut st.keywords, "polaris-core").unwrap();
        st.keywords_dismissed.push("something".into());
        let back: Settings = serde_json::from_str(&serde_json::to_string(&st).unwrap()).unwrap();
        assert!(back.keywords_on);
        assert_eq!(back.keywords, st.keywords);
        assert_eq!(back.keywords_dismissed, ["something"]);
    }

    #[test]
    fn nicknames_are_an_optional_part_of_the_settings() {
        // A state file from before nicknames reads, and one without nicknames is written as before.
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.model_nicknames.is_empty());
        assert!(!serde_json::to_string(&old).unwrap().contains("model_nicknames"));
        let mut st = old;
        st.set_nickname("claude-opus-5-6", "Big O");
        let back: Settings = serde_json::from_str(&serde_json::to_string(&st).unwrap()).unwrap();
        assert_eq!(back.nickname("claude-opus-5-6"), Some("Big O"));
    }
}
