//! Which agents there are, their models, and how much of their limits is left.

use super::*;

/// How long the answers of the agents hold ([`App::look_for_agents`]).
pub(super) const ASK_AGAIN: std::time::Duration = std::time::Duration::from_secs(60);

pub(super) fn load_providers() -> Task<Msg> {
    Task::perform(
        async {
            let mut out: ProviderInfo = vec![];
            for p in ProviderKind::ALL {
                let found = match provider::locate(p) {
                    Some(path) => {
                        let v = polaris_core::platform::acmd(&path).arg("--version").output().await;
                        let v = v.ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default();
                        Some((path, v))
                    }
                    None => None,
                };
                if let (ProviderKind::Antigravity, Some((path, _))) = (p, &found)
                    && !catalog::antigravity_models_known()
                {
                    // Which models the signed-in account offers (the only call that asks Google).
                    if let Ok(o) = polaris_core::platform::acmd(path).arg("models").stdin(std::process::Stdio::null()).output().await {
                        catalog::set_antigravity_models(&String::from_utf8_lossy(&o.stdout));
                    }
                }
                if let (ProviderKind::Claude, Some(_)) = (p, &found) {
                    // The catalog Claude Code last fetched, read from its cache on disk.
                    catalog::load_claude_models();
                }
                if let (ProviderKind::OpenCode, Some((path, version))) = (p, &found) {
                    // OpenCode knows which models this machine can use.
                    if let Ok(o) = polaris_core::platform::acmd(path).arg("models").stdin(std::process::Stdio::null()).output().await {
                        catalog::set_opencode_models(&String::from_utf8_lossy(&o.stdout));
                    }
                    provider::opencode::refresh_variants(path, version).await;
                }
                if let (ProviderKind::Codex, Some((path, _))) = (p, &found)
                    && !catalog::codex_models_known()
                {
                    // The signed-in account's own list, from its app-server.
                    if let Ok(Ok((list, default, efforts))) = tokio::time::timeout(std::time::Duration::from_secs(20), provider::codex::fetch_models(path)).await {
                        catalog::set_codex_models(&list, default.as_deref(), efforts);
                    }
                }
                if let Some((path, _)) = &found
                    && !catalog::listed_known(p)
                {
                    let asked = async {
                        match p {
                            ProviderKind::Cursor => provider::cursor::fetch_models(path).await,
                            ProviderKind::Grok => provider::grok::fetch_models(path).await,
                            ProviderKind::Pi => provider::pi::fetch_models(path).await,
                            _ => Ok(vec![]),
                        }
                    };
                    if let Ok(Ok(list)) = tokio::time::timeout(std::time::Duration::from_secs(20), asked).await {
                        catalog::set_listed(p, &list);
                    }
                }
                out.push((p, found));
            }
            out
        },
        Msg::ProvidersLoaded,
    )
}

/// The model the Discord card names: what the running turn's agent reported, else the
/// thread's pick, else what its agent last reported, else the provider's default. Never the
/// usage log: a Claude turn logs its side models (Haiku) too, so its newest entry is often not
/// the model in use. A model with a nickname goes by it here too.
pub(super) fn card_model(st: &Settings, provider: ProviderKind, live: Option<&str>, picked: Option<&str>, reported: Option<&str>) -> String {
    st.model_label(provider, live.or(picked).or(reported))
}

/// Whether a Claude limit counts for `model`: one that names a model ("Weekly · Opus") only for
/// the models that go by that name.
pub(super) fn limit_applies(label: &str, model: &str) -> bool {
    label.split_once(" · ").is_none_or(|(_, of)| model.contains(&of.to_ascii_lowercase().replace([' ', '.'], "-")))
}

/// An agent's error that means the plan's usage ran out (Claude, Codex and OpenCode word it differently).
pub fn is_limit_error(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    ["usage limit", "rate limit", "limit reached", "hit your limit", "out of usage", "quota", "limit will reset"].iter().any(|k| t.contains(k))
}

impl App {
    /// What the agents offer and how much of their limits is left.
    pub(super) fn agents_msg(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::AntigravityLoaded(r) => {
                self.quota_pending = self.quota_pending.saturating_sub(1);
                self.antigravity = Some(r);
                self.limits_read(ProviderKind::Antigravity);
            }
            Msg::OpenCodeLoaded(r) => {
                self.quota_pending = self.quota_pending.saturating_sub(1);
                self.opencode = Some(r);
                self.limits_read(ProviderKind::OpenCode);
            }
            Msg::CodexLimitsLoaded(r) => {
                self.quota_pending = self.quota_pending.saturating_sub(1);
                self.codex_limits = Some(r);
                self.limits_read(ProviderKind::Codex);
            }
            Msg::ProvidersLoaded(p) => self.providers = p,
            Msg::RefreshUsage => return Task::batch([self.fetch_usage(), self.fetch_quota(true), self.load_history()]),
            Msg::UsageLoaded(r) => {
                self.usage_loading = false;
                match r {
                    Ok(u) => {
                        self.usage = Some(u);
                        self.usage_error = None;
                    }
                    Err(e) => self.usage_error = Some(e),
                }
                self.limits_read(ProviderKind::Claude);
            }
            _ => {}
        }
        Task::none()
    }

    /// False only when we know the provider's CLI is not on this machine (a model list still loading is not locked).
    pub fn provider_available(&self, p: ProviderKind) -> bool {
        if p == ProviderKind::Acp {
            return !self.store.state.acp_agents.is_empty();
        }
        self.providers.is_empty() || self.providers.iter().any(|(k, f)| *k == p && f.is_some())
    }

    /// Finds out which agents there are, and what models they have.
    pub(crate) fn look_for_agents(&mut self) -> Task<Msg> {
        self.agents_asked = Instant::now();
        load_providers()
    }

    /// The smallest percent left for the open thread's model (`None` while unknown or without limits).
    pub fn usage_left(&self) -> Option<f32> {
        let t = self.thread(self.active_thread.as_deref()?)?;
        self.usage_left_for(t.provider, t.model.as_deref())
    }

    pub fn usage_left_for(&self, p: ProviderKind, model: Option<&str>) -> Option<f32> {
        self.limits_for(p, model).iter().map(|w| 100.0 - w.used).reduce(f32::min)
    }

    /// The limits a model runs into: Claude's session and weekly (and the Opus or Sonnet weekly only
    /// for that model), Codex's, and OpenCode Go's for Go models. OpenCode's free models have none.
    pub fn limits_for(&self, p: ProviderKind, model: Option<&str>) -> Vec<&polaris_core::usage::Window> {
        let model = model.unwrap_or(catalog::default_model(p).id).to_ascii_lowercase();
        match p {
            ProviderKind::Claude => self.usage.iter().flat_map(|u| &u.windows).filter(|w| limit_applies(&w.label, &model)).collect(),
            ProviderKind::Codex => self.codex_limits.iter().flatten().flatten().collect(),
            ProviderKind::OpenCode if model.starts_with("opencode-go/") => self.opencode.iter().flatten().flat_map(|o| &o.go).collect(),
            ProviderKind::OpenCode => vec![],
            ProviderKind::Antigravity => self.antigravity.iter().flatten().flatten().collect(),
            // These CLIs do not report their limits.
            ProviderKind::Cursor | ProviderKind::Grok | ProviderKind::Pi | ProviderKind::Acp => vec![],
        }
    }

    /// A thread ran out of usage: its limit is at 0 %, or its last turn ended on a limit error.
    pub fn out_of_usage(&self, t: &Thread) -> bool {
        self.ran_dry(t) || self.usage_left_for(t.provider, t.model.as_deref()).is_some_and(|l| l <= 0.0)
    }

    pub fn fetch_usage(&mut self) -> Task<Msg> {
        if self.usage_loading {
            return Task::none();
        }
        self.usage_loading = true;
        Task::perform(async { polaris_core::usage::fetch().await.map_err(|e| format!("{e:#}")) }, Msg::UsageLoaded)
    }

    /// Antigravity and OpenCode, unless read within the last minute (or `force`).
    pub fn fetch_quota(&mut self, force: bool) -> Task<Msg> {
        if self.quota_pending > 0 || (!force && now_secs().saturating_sub(self.quota_at) < 60) {
            return Task::none();
        }
        self.quota_pending = 3;
        self.quota_at = now_secs();
        Task::batch([
            Task::perform(async { polaris_core::quota::antigravity().await.map_err(|e| format!("{e:#}")) }, Msg::AntigravityLoaded),
            Task::perform(async { polaris_core::quota::opencode().await.map_err(|e| format!("{e:#}")) }, Msg::OpenCodeLoaded),
            Task::perform(async { polaris_core::quota::codex().await.map_err(|e| format!("{e:#}")) }, Msg::CodexLimitsLoaded),
        ])
    }

    /// Re-reads the CLI transcripts and prices them.
    pub fn load_history(&mut self) -> Task<Msg> {
        if std::mem::replace(&mut self.history_loading, true) {
            return Task::none();
        }
        let projects = self.store.state.projects.iter().map(|p| (p.id.clone(), self.checkout_path(p).clone())).collect();
        Task::perform(polaris_core::history::load(projects), Msg::HistoryLoaded)
    }

    /// What charts and totals count: the CLIs' history, or this app's own log
    /// while that is still being read (or is empty).
    pub fn records(&self) -> &[UsageRecord] {
        match &self.history {
            Some(h) if !h.records.is_empty() => &h.records,
            _ => &self.store.state.usage_log,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_names_the_model_in_use() {
        let (c, st) = (ProviderKind::Claude, Settings::default());
        // A running turn: what the agent reported beats the pick.
        assert_eq!(card_model(&st, c, Some("claude-opus-5-6"), Some("claude-sonnet-5-6"), None), "Claude Opus 5.6");
        // Between turns: the pick, else what the agent last reported, else the default.
        assert_eq!(card_model(&st, c, None, Some("claude-fable-5-2"), Some("claude-opus-5-6")), "Claude Fable 5.2");
        assert_eq!(card_model(&st, c, None, None, Some("claude-opus-5-6")), "Claude Opus 5.6");
        assert_eq!(card_model(&st, c, None, None, None), catalog::model_name(c, None));
    }

    #[test]
    fn the_card_names_a_model_by_its_nickname() {
        use polaris_core::discord::{Snapshot, Status, render};
        let (c, mut st) = (ProviderKind::Claude, Settings::default());
        st.set_nickname("claude-opus-5-6", "Big O");
        // What the agent reports for the model (a context tag) is still the model with the nickname.
        assert_eq!(card_model(&st, c, Some("claude-opus-5-6[1m]"), None, None), "Big O");
        assert_eq!(card_model(&st, c, None, Some("claude-fable-5-2"), None), "Claude Fable 5.2");
        let card = render(&Snapshot { status: Some(Status::Working), model: card_model(&st, c, None, Some("claude-opus-5-6"), None), ..Default::default() });
        assert_eq!(card.details, "Working with Big O");
        // Taken away again, the card is back to the model's own name.
        st.set_nickname("claude-opus-5-6", "");
        assert_eq!(card_model(&st, c, None, Some("claude-opus-5-6"), None), "Claude Opus 5.6");
    }

    #[test]
    fn limits_follow_the_model() {
        assert!(limit_applies("Weekly", "claude-sonnet-5-6"));
        assert!(limit_applies("Weekly · Sonnet", "claude-sonnet-5-6"));
        assert!(!limit_applies("Weekly · Opus", "claude-sonnet-5-6"));
        assert!(limit_applies("Weekly · Opus", "claude-opus-5-6"));
        assert!(limit_applies("Weekly · Fable", "claude-fable-5-2") && !limit_applies("Weekly · Fable", "claude-opus-5-6"), "a name this build never heard of");
        assert!(limit_applies("Weekly · Opus 5.6", "claude-opus-5-6"));
        assert!(is_limit_error("Claude AI usage limit reached|1765000000"));
        assert!(is_limit_error("You've hit your usage limit. Try again later."));
        assert!(!is_limit_error("command not found"));
    }
}
