//! Threads that go on by themselves (`polaris_core::go_on`): after a usage limit once it is
//! reset, and after Polaris was closed in the middle of a turn. Both are off until the settings
//! say so; for a limit there is also a button over the thread's composer. One thread at a time,
//! with every tick of the clock.

use crate::app::*;
use crate::theme::Tokens;
use crate::ui;
use crate::view::El;
use iced::Task;
use iced::widget::row;
use polaris_core::go_on::{self, WORDS};
use polaris_core::model::{Message, ProviderKind, Thread, now_secs};

/// What there is to do about a thread that ran into a usage limit.
#[derive(Clone, Debug)]
pub enum LimitMsg {
    /// It goes on at this time, or waits for the user.
    Resume(String, Option<u64>),
    /// It goes on now.
    Now(String),
}

/// What waits to go on by itself.
#[derive(Default)]
pub struct ByItself {
    /// The turns that were cut off with the last run of Polaris.
    cut: Vec<String>,
    /// Threads that ran into a limit whose end is being asked for.
    spent: Vec<String>,
}

impl ByItself {
    pub fn new(threads: &mut [Thread]) -> ByItself {
        ByItself { cut: go_on::cut_off(threads), spent: vec![] }
    }
}

impl App {
    /// The thread's last turn ended at the usage limit.
    pub(crate) fn ran_dry(&self, thread: &Thread) -> bool {
        matches!(thread.ended_on(), Some(Message::Error { text }) if is_limit_error(text))
    }

    /// When the limit that the thread ran into is reset, where that is known.
    fn reset_of(&self, thread: &Thread) -> Option<u64> {
        let now = now_secs();
        let said = match thread.ended_on() {
            Some(Message::Error { text }) => go_on::said(text, now),
            _ => None,
        };
        said.or_else(|| go_on::reset(&self.limits_for(thread.provider, thread.model.as_deref()), now))
    }

    pub(crate) fn limit_update(&mut self, msg: LimitMsg) -> Task<Msg> {
        match msg {
            LimitMsg::Resume(id, at) => {
                if let Some(t) = self.store.thread_mut(&id) {
                    t.resume_at = at;
                    self.persist();
                }
                Task::none()
            }
            LimitMsg::Now(id) => self.start_turn(id, WORDS.to_owned(), vec![]),
        }
    }

    /// A turn of the thread ended at the usage limit. With a setting for that on, the thread goes
    /// on, or is out of the way, until the limit is reset; when that is may have to be asked for.
    pub(crate) fn ran_out(&mut self, thread_id: &str) -> Task<Msg> {
        let s = self.settings();
        if !s.auto_resume && !s.snooze_limited {
            return Task::none();
        }
        if self.wait_for_reset(thread_id) {
            return Task::none();
        }
        self.by_itself.spent.push(thread_id.to_owned());
        Task::batch([self.fetch_usage(), self.fetch_quota(true)])
    }

    /// An agent's limits were read. Where even they do not say when there is more, the thread
    /// waits for the user.
    pub(crate) fn limits_read(&mut self, of: ProviderKind) {
        let threads = &self.store.state.threads;
        let (known, others): (Vec<_>, Vec<_>) = std::mem::take(&mut self.by_itself.spent).into_iter().partition(|id| threads.iter().any(|t| t.id == *id && t.provider == of));
        self.by_itself.spent = others;
        for id in known {
            self.wait_for_reset(&id);
        }
    }

    /// `false`: it is not known when the limit is reset.
    fn wait_for_reset(&mut self, thread_id: &str) -> bool {
        let Some(thread) = self.thread(thread_id).filter(|t| self.ran_dry(t) && !self.running.contains_key(&t.id)) else { return true };
        let Some(at) = self.reset_of(thread) else { return false };
        let (resume, snooze) = (self.settings().auto_resume, self.settings().snooze_limited);
        let lead = self.store.state.lead_of(thread_id).to_owned();
        let at_work = self.store.state.crew(&lead).iter().any(|t| self.running.contains_key(&t.id));
        if let Some(t) = self.store.thread_mut(thread_id).filter(|_| resume) {
            t.resume_at = Some(at);
        }
        if let Some(t) = self.store.thread_mut(&lead).filter(|_| snooze && !at_work) {
            (t.snoozed_at, t.snoozed_until) = (Some(now_secs().max(t.updated_at)), Some(at));
        }
        self.save_soon = true;
        true
    }

    /// Sends the next thread on that is to go on by itself.
    pub(crate) fn sends_on(&mut self) -> Task<Msg> {
        // First it has to be known which agents there are.
        if self.providers.is_empty() {
            return Task::none();
        }
        if !self.settings().continue_after_restart {
            self.by_itself.cut.clear();
        }
        let now = now_secs();
        let due = |t: &&Thread| t.due(now) && !self.running.contains_key(&t.id);
        let Some(id) = self.by_itself.cut.pop().or_else(|| self.store.state.threads.iter().find(due).map(|t| t.id.clone())) else { return Task::none() };
        // It has this one try: whatever keeps it from going on now is for the user to see.
        if let Some(t) = self.store.thread_mut(&id) {
            t.resume_at = None;
            self.save_soon = true;
        }
        self.start_turn(id, WORDS.to_owned(), vec![])
    }

    /// A turn begins in the thread: nothing is left for it to go on with by itself.
    pub(crate) fn under_way(&mut self, thread_id: &str) {
        self.by_itself.cut.retain(|id| id != thread_id);
        self.by_itself.spent.retain(|id| id != thread_id);
        if let Some(t) = self.store.thread_mut(thread_id) {
            (t.at_work, t.resume_at) = (true, None);
            // Kept at once: it says what was cut off, should Polaris end in the middle of it.
            self.save_soon = true;
        }
    }

    /// Over the composer once the thread's usage ran out: when it is reset, and what to do until
    /// then (`UsageLimitRecoveryBanner.tsx`). `width`: the chat column's.
    pub(crate) fn limit_bar<'a>(&'a self, t: Tokens, thread: &'a Thread, width: f32) -> El<'a> {
        let now = now_secs();
        let (id, action) = (thread.id.clone(), |label: &'static str| ui::btn(label).ghost().small());
        let set = |at: Option<u64>| Msg::Limit(LimitMsg::Resume(id.clone(), at));
        let reset = self.reset_of(thread);
        let mut actions = row![].spacing(2);
        let note = match (thread.resume_at.filter(|at| *at > now), reset) {
            (Some(at), _) => {
                actions = actions.push(action("Cancel auto-resume").on(set(None)).el(t));
                format!("Goes on by itself in {}", crate::popups::ago_long(at - now))
            }
            (None, Some(at)) => {
                // Only a turn that was cut short has something to go on with.
                if self.ran_dry(thread) {
                    actions = actions.push(action("Resume at reset").on(set(Some(at))).el(t));
                }
                format!("Resets in {}", crate::popups::ago_long(at - now))
            }
            (None, None) => "Continue once it has reset".to_owned(),
        };
        let lead = self.store.state.lead_of(&thread.id);
        let snoozed = self.thread(lead).is_some_and(|t| t.snoozed_until.is_some_and(|until| until > now));
        if let Some(at) = reset.filter(|_| !snoozed && width >= t.s(ROOMY)) {
            actions = actions.push(action("Snooze until reset").on(Msg::Snooze(lead.to_owned(), at)).el(t));
        }
        let now = action("Continue").icon("play").on(Msg::Limit(LimitMsg::Now(thread.id.clone())));
        self.banner(t, "gauge", t.warning, "Usage limit reached".into(), note, Some(actions.push(now.el(t)).into()))
    }
}

/// From this width of the chat on all three buttons fit beside the words.
const ROOMY: f32 = 640.0;

#[cfg(test)]
mod tests {
    use super::*;
    use polaris_core::provider::AgentEvent;
    use polaris_core::usage::{Usage, Window};

    #[test]
    fn a_thread_goes_on_after_a_limit_and_after_a_restart() {
        crate::alone::run("by_itself::tests::in_the_app");
    }

    fn agents() -> ProviderInfo {
        vec![(ProviderKind::Claude, Some((std::path::PathBuf::from("claude"), "2.0".into())))]
    }

    fn tell(app: &mut App, msg: Msg) {
        drop(app.update(msg));
    }

    /// A turn that ends with these words of the agent's about an error.
    fn fails(app: &mut App, id: &str, words: &str) {
        drop(app.start_turn(id.into(), "Count the piers".into(), vec![]));
        for event in [AgentEvent::Session("s".into()), AgentEvent::Error(words.into()), AgentEvent::Done] {
            let turn = (1..99).find(|turn| app.turns.current(id, *turn)).expect("it runs");
            tell(app, Msg::Agent(id.into(), turn, event));
        }
    }

    fn spent(at: u64) -> Usage {
        Usage { plan: None, windows: vec![Window { label: "Session".into(), used: 100.0, resets_at: Some(at), minutes: Some(300) }], fetched_at: now_secs() }
    }

    fn last_prompt(app: &App, id: &str) -> String {
        app.thread(id).unwrap().messages.iter().rev().find_map(|m| if let Message::User { text, .. } = m { Some(text.clone()) } else { None }).unwrap()
    }

    #[ignore = "a_thread_goes_on_after_a_limit_and_after_a_restart runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        app.providers = agents();
        let project = app.store.add_project(&work).unwrap();
        let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        let limit = "You've hit your usage limit.";
        let soon = now_secs() + 3600;

        // Nothing goes on by itself unless that is wanted; the button wants it for one thread.
        app.usage = Some(spent(soon));
        fails(&mut app, &id, limit);
        let t = app.thread(&id).unwrap();
        assert!(app.ran_dry(t) && app.reset_of(t) == Some(soon));
        assert_eq!((t.resume_at, t.snoozed_until, t.at_work), (None, None, false));
        tell(&mut app, Msg::Limit(LimitMsg::Resume(id.clone(), Some(soon))));
        tell(&mut app, Msg::Tick);
        assert!(app.thread(&id).unwrap().resume_at == Some(soon) && !app.running.contains_key(&id), "not yet");
        tell(&mut app, Msg::Limit(LimitMsg::Resume(id.clone(), None)));
        assert_eq!(app.thread(&id).unwrap().resume_at, None);

        // With the settings on it does so by itself, once it is known when there is more.
        tell(&mut app, Msg::Toggle(Flag::AutoResume));
        tell(&mut app, Msg::Toggle(Flag::SnoozeLimited));
        app.usage = None;
        fails(&mut app, &id, limit);
        assert_eq!(app.thread(&id).unwrap().resume_at, None);
        tell(&mut app, Msg::CodexLimitsLoaded(Ok(vec![])));
        assert_eq!(app.by_itself.spent, [id.as_str()], "that was another agent's");
        tell(&mut app, Msg::UsageLoaded(Ok(spent(soon))));
        let t = app.thread(&id).unwrap();
        assert_eq!((t.resume_at, t.snoozed_until), (Some(soon), Some(soon)));
        assert!(app.by_itself.spent.is_empty());

        // Its time has come: it goes on, once.
        let past = Some(now_secs() - 1);
        let t = app.store.thread_mut(&id).unwrap();
        (t.resume_at, t.snoozed_until) = (past, past);
        tell(&mut app, Msg::Tick);
        assert!(app.running.contains_key(&id) && last_prompt(&app, &id) == WORDS);
        let t = app.thread(&id).unwrap();
        assert_eq!((t.resume_at, t.snoozed_until, t.at_work), (None, None, true));

        // Polaris goes down in the middle of that turn, and comes back: it waits for the user,
        // unless he wants it to go on.
        for wanted in [false, true] {
            let messages = &mut app.store.thread_mut(&id).unwrap().messages;
            messages.push(Message::Assistant { text: "Three so far.".into(), at: None });
            let many = messages.len();
            app.store.state.settings.continue_after_restart = wanted;
            app.store.save().unwrap();
            app = App::new().0;
            assert!(!app.thread(&id).unwrap().at_work && !app.running.contains_key(&id));
            tell(&mut app, Msg::Tick);
            assert!(!app.running.contains_key(&id), "the agents are not known yet");
            app.providers = agents();
            tell(&mut app, Msg::Tick);
            assert_eq!(app.running.contains_key(&id), wanted);
            assert_eq!(app.thread(&id).unwrap().messages.len() > many, wanted);
            if !wanted {
                drop(app.start_turn(id.clone(), "Go on".into(), vec![]));
            }
        }
        assert_eq!(last_prompt(&app, &id), WORDS);
    }
}
