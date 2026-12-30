//! One turn of an agent, from its prompt to its end.

use super::*;

/// How the agent is busy right now, for the Discord card and the composer glow.
#[derive(Clone, Debug)]
pub struct Live {
    pub thinking: bool,
    pub tool: Option<String>,
    /// When the current tool (or thought) began, unix seconds.
    pub since: u64,
    /// Which of the thread's messages is the thought that it has not finished.
    pub(crate) thought: Option<usize>,
    pub model: Option<String>,
    /// The agent of the turn. The thread can be given to another one while it works.
    pub who: Who,
    /// What it runs with. The thread's settings can be changed meanwhile, and count from the next
    /// turn on.
    pub setup: Setting,
    pub place: Place,
    /// Takes the next prompt, where the program can stay after the turn (`resting.rs`).
    pub(crate) next: Option<UnboundedSender<provider::Prompt>>,
    /// The prompt tells of work that was lost, and the agent has not taken it in yet.
    pub(crate) lost: bool,
}

impl Live {
    /// From here on its program runs with other settings.
    pub(super) fn runs(&mut self, setup: Setting) {
        self.model = setup.model.clone().or(self.model.take());
        self.setup = setup;
    }
}

impl App {
    /// Sends a prompt in a thread, whether or not it is the one on screen.
    pub fn start_turn(&mut self, thread_id: String, prompt: String, attachments: Vec<polaris_core::attachment::Attachment>) -> Task<Msg> {
        self.start_turn_with(thread_id, prompt, attachments, false)
    }

    /// `steer`: the prompt goes on with the turn that was just stopped for it and starts none.
    pub(super) fn start_turn_with(&mut self, thread_id: String, prompt: String, attachments: Vec<polaris_core::attachment::Attachment>, steer: bool) -> Task<Msg> {
        if self.running.contains_key(&thread_id) || self.rewinding(&thread_id) {
            return Task::none();
        }
        let Some(mut thread) = self.thread(&thread_id).cloned() else { return Task::none() };
        let Some(mut project) = self.project(&thread.project_id).cloned() else { return Task::none() };
        if !steer && self.worktree_away(&thread) {
            // The folder is made again first. The prompt goes once that is done.
            if let Some(t) = self.store.thread_mut(&thread_id) {
                let (quotes, words) = polaris_core::context::split_quotes(&prompt);
                t.queued.insert(0, Queued { text: words.to_owned(), quotes, attachments });
                t.queue_held = false;
            }
            return if self.scripts.holds(&thread_id) { Task::none() } else { self.bring_back(&thread_id) };
        }
        if let Some(w) = &thread.worktree {
            if !w.path.join(".git").is_file() || project.remote.is_some() {
                self.say(Tone::Error, "Thread worktree unavailable", "Its folder is gone, or is no Git worktree any more.");
                return Task::none();
            }
            project.path = w.path.clone();
        }
        let remote = match self.remote_of(&project) {
            Ok(r) => r,
            Err(e) => {
                self.failed("Could not start the agent on the other machine", e);
                return Task::none();
            }
        };

        // Its program may still be there, for what it started in an earlier turn (`resting.rs`).
        let (setup, place) = (self.setup_of(&thread), Place::of(&project));
        let Ok(there) = self.stayed(&thread, &setup, &place) else { return Task::none() };

        // Another agent had the thread until now: this one is told what its session does not know.
        // (Steered in its first turn, it was told already, and `seed` still has it.)
        if !steer && takeover::given(&thread) && let Some(t) = self.store.thread_mut(&thread_id) {
            takeover::take_over(t);
            thread = t.clone();
        }

        self.markdown_for(&thread_id);
        // "/compact" goes as it is: with anything ahead of it, it would be a prompt like any other.
        let compacts = compaction::offered(thread.provider) && compaction::asked(&prompt, attachments.len());
        // Other agents in this folder: a briefing goes ahead of the prompt so they keep out of each other's way.
        let briefing = if self.settings().team_briefing && !compacts { polaris_core::team::briefing(&self.teammates(&thread)) } else { None };
        self.share_folder(&thread_id);
        self.note_panel(&thread_id);
        // What the agent's session does not know of the talk before it goes ahead of the prompt,
        // and again with the next one until the agent answered (`apply_event`): a turn that fails
        // before that never took it in. After "Edit from here" and in a fork, it goes on from an
        // earlier point, if it can.
        let next = marks::next(&thread);
        if next.from.is_none() && let Some(t) = self.store.thread_mut(&thread_id) {
            t.back = None;
        }
        // Steered before the agent said anything, it may not have taken in what was asked: that
        // goes along again (`turns::steered`).
        let (said, files) = if steer { crate::turns::steered(&thread.messages, &prompt, &attachments) } else { (prompt.clone(), attachments.clone()) };
        // Work that went with its last program would be waited for in vain.
        let lost = if there.is_none() { background::lost(&thread.background) } else { None };
        let ahead = |new: bool, talk: Option<&String>| {
            let mut ahead = String::new();
            if new && project.roblox {
                ahead += &format!("{}---\n", polaris_core::roblox::BRIEFING);
            }
            if let Some(b) = &briefing {
                ahead += &format!("{b}---\n");
            }
            for piece in lost.iter().chain(talk) {
                ahead += &format!("{piece}\n---\n");
            }
            ahead
        };
        let form = if compacts { polaris_core::commands::Form::First(said.clone()) } else { self.form_of(&said, &thread, &project, next.untold.is_some() || lost.is_some()) };
        // The session can turn out to be gone, and then a new one is told what was said.
        let anew = next.anew.as_ref().map(|talk| crate::own_commands::put_together(said.clone(), form.clone(), &ahead(true, Some(talk))));
        let anew = anew.filter(|sent| !sent.alone).map(|sent| sent.prompt);
        let new = thread.session_id.is_none() && next.from.is_none();
        let sent_as = crate::own_commands::put_together(said, form, &ahead(new, next.untold.as_ref()));
        if sent_as.alone && next.untold.is_some() {
            self.untold_turns.insert(thread_id.clone());
        } else {
            self.untold_turns.remove(&thread_id);
        }
        let sent = now_secs();
        // The folder as it is before the agent touches it, for "Edit from here" (`rewind.rs`):
        // recorded off this thread while the agent's program starts, with the prompt held back
        // until that is done. A prompt that steers a turn is part of that turn, and a folder on
        // another machine is not here to be recorded.
        let (key, hold) = (!steer && remote.is_none()).then(provider::Gate::closed).unzip();
        if let Some(there) = there {
            let other = self.resting.get(&thread_id).is_some_and(|rest| rest.live.setup != setup).then_some(setup);
            let said = provider::Prompt { text: sent_as.prompt, command: sent_as.command, attachments: files, hold, setting: other.clone() };
            if there.send(said).is_err() {
                // It left at this very moment.
                self.end_rest(&thread_id);
                return self.start_turn_with(thread_id, prompt, attachments, steer);
            }
            self.keep_files_place(&thread_id);
            self.keep_prompt(&thread_id, prompt, attachments, sent, steer);
            let Some(mut rest) = self.resting.remove(&thread_id) else { return Task::none() };
            if let Some(setup) = other {
                rest.live.runs(setup);
            }
            return self.goes_on(&thread_id, rest, sent, key);
        }
        // Claude Code takes the server from us; a sandbox would keep it from Studio anyway.
        let studio = project.roblox && thread.provider == ProviderKind::Claude && !project.isolated && remote.is_none();
        let mcp = match studio.then(polaris_core::roblox::server).flatten().map(|s| s.waiting().config()) {
            Some(Err(e)) => {
                self.failed("The agent has to do without Roblox Studio", e);
                None
            }
            other => other.and_then(Result::ok),
        };
        self.keep_files_place(&thread_id);
        self.keep_prompt(&thread_id, prompt, attachments, sent, steer);
        let named = self.name_soon(&thread_id);

        // What the agent asks before it acts is answered through here. An agent that was
        // stopped for a steer starts again: what it asked is gone with it.
        self.forget_asks(&thread_id);
        let (answer_tx, answers) = provider::Answers::channel();
        // Making room in its context is all it does in such a turn.
        let (steer_tx, steers) = (provider::hears(thread.provider) && !compacts).then(provider::Prompts::channel).unzip();
        // Where the program can stay for what it started, the next prompt goes to it.
        let (next_tx, prompts) = provider::stays(thread.provider).then(provider::Prompts::channel).unzip();
        self.work.remove(&thread_id);
        self.new_steps(&thread_id);
        self.answer_tx.insert(thread_id.clone(), answer_tx);
        self.steer_tx.extend(steer_tx.map(|tx| (thread_id.clone(), tx)));
        // An isolated agent and one on another machine cannot reach a screen here.
        let (seat, follow) = if project.isolated || remote.is_some() { (None, Task::none()) } else { self.test_seat(&thread_id) };
        let req = TurnRequest {
            provider: thread.provider,
            project_dir: remote.as_ref().map_or_else(|| project.path.clone(), |(_, dir)| dir.into()),
            prompt: sent_as.prompt,
            command: sent_as.command,
            attachments: files,
            session_id: thread.session_id.clone(),
            from: next.from,
            anew,
            model: setup.model.clone(),
            effort: setup.effort.clone(),
            service_tier: setup.service_tier.clone(),
            access: setup.access,
            sandbox: project.isolated && remote.is_none(),
            remote: remote.map(|(r, _)| r),
            acp: thread.model.as_deref().and_then(|m| m.strip_prefix("acp:")).and_then(|id| self.store.state.acp_agents.iter().find(|a| a.id == id)).cloned(),
            answers: Some(answers),
            steers,
            next: prompts,
            allowed: self.allowed.get(&thread_id).cloned().unwrap_or_default(),
            plan: setup.plan,
            planning: thread.planning.clone(),
            hold,
            seat,
            mcp,
            once: provider::Once::No,
        };
        let lost = lost.is_some() && !sent_as.alone;
        self.live.insert(thread_id.clone(), Live { thinking: true, tool: None, since: now_secs(), thought: None, model: thread.model.clone(), who: Who::of(&thread), setup, place, next: next_tx, lost });
        // A steered turn keeps its clock and its picture of the files from before it began.
        if !(steer && self.started.contains_key(&thread_id)) {
            self.started.insert(thread_id.clone(), Instant::now());
        }
        let recorded = if steer {
            Task::none()
        } else {
            self.snapshots.remove(&thread_id);
            self.record(&thread_id, sent, key)
        };
        let (id, turn) = (thread_id.clone(), self.turns.begin(&thread_id));
        let stream = iced::stream::channel(64, async move |mut out: iced::futures::channel::mpsc::Sender<Msg>| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let forward = async {
                while let Some(ev) = rx.recv().await {
                    let _ = out.send(Msg::Agent(id.clone(), turn, ev)).await;
                }
            };
            future::join(provider::run_turn(req, tx), forward).await;
        });
        let (task, handle) = Task::run(stream, |m| m).abortable();
        self.companion.start(&thread_id);
        self.under_way(&thread_id);
        self.running.insert(thread_id, handle);
        Task::batch([task, follow, recorded, named])
    }

    /// The list of steps over the composer is the running turn's own: the last turn's goes out of
    /// sight, folded.
    pub(crate) fn new_steps(&mut self, thread_id: &str) {
        if let Some(list) = self.todos.get_mut(thread_id) {
            list.begin();
        }
        self.fold_tasks(thread_id);
    }

    /// Keeps a thread with several agents in step with them: an agent's activity moves the
    /// thread up the sidebar, and a prompt to any of them brings it back to the inbox.
    pub fn touch_lead(&mut self, agent_id: &str, revive: bool) {
        let lead = self.store.state.lead_of(agent_id).to_owned();
        if lead == agent_id {
            return;
        }
        if let Some(t) = self.store.thread_mut(&lead) {
            t.updated_at = now_secs();
            if revive {
                t.revive();
            }
        }
    }

    /// The user's words stand in the thread, sent at `at`. `steer`: they are part of its turn.
    pub(super) fn keep_prompt(&mut self, thread_id: &str, prompt: String, attachments: Vec<polaris_core::attachment::Attachment>, at: u64, steer: bool) {
        self.markdown_for(thread_id);
        if let Some(t) = self.store.thread_mut(thread_id) {
            // One that was given a title before its first prompt keeps it. That of an added agent
            // is its lead's until then.
            if t.messages.is_empty() && (t.title == NEW_THREAD || t.lead.is_some()) {
                t.title = crate::naming::begun_with(&prompt, &attachments);
            }
            t.revive();
            t.messages.push(Message::User { text: prompt, attachments, at: Some(at), steer });
            t.updated_at = at;
        }
        self.touch_lead(thread_id, true);
        self.md.entry(thread_id.to_owned()).or_default().push(None);
        // One more prompt to read for the words typed often.
        self.refresh_keyword_offers();
        self.persist();
    }

    /// What a turn of the thread runs with as it is set now.
    pub(super) fn setup_of(&self, t: &Thread) -> Setting {
        let codex = t.provider == ProviderKind::Codex;
        Setting {
            model: t.model.clone().filter(|id| !codex || id != catalog::CODEX_FALLBACK.id),
            effort: (t.effort.is_some() || codex).then(|| t.level().to_owned()),
            service_tier: codex.then(|| t.fast_tier().filter(|_| t.fast).map_or("default", |tier| tier.id).to_owned()),
            access: t.access,
            plan: polaris_core::plan::on(self.settings().plan_mode, t),
        }
    }

    /// The thread's settings, if its turn runs with others.
    pub(super) fn reset(&self, thread_id: &str) -> Option<Setting> {
        let setup = self.setup_of(self.thread(thread_id)?);
        Some(setup).filter(|setup| self.live.get(thread_id).is_some_and(|l| l.setup != *setup))
    }

    /// Whether the turn that runs in a thread takes in what is said now, and goes on: its agent
    /// hears it, and it runs as the thread is set now, or takes that along. Any other turn is
    /// stopped for it, and started again (`decideSteeringExecution` in the Electron app).
    pub(super) fn hears_now(&self, thread_id: &str) -> bool {
        let Some(t) = self.thread(thread_id).filter(|t| self.running.contains_key(&t.id)) else { return false };
        self.steer_tx.get(thread_id).is_some_and(|tx| !tx.is_closed())
            && self.live.get(thread_id).is_some_and(|l| l.who.same(&Who::of(t)) && provider::resets(t.provider, &l.setup, &self.setup_of(t)))
    }

    /// The other agents in a thread's project: running now, or active in the last two hours.
    pub fn teammates<'a>(&'a self, me: &Thread) -> Vec<polaris_core::team::Mate<'a>> {
        let now = now_secs();
        let mut mates: Vec<polaris_core::team::Mate<'a>> = self
            .store
            .state
            .threads
            .iter()
            .filter(|t| t.project_id == me.project_id && t.id != me.id && !t.messages.is_empty())
            .filter_map(|t| {
                let running = self.running.contains_key(&t.id);
                let crew = self.store.state.lead_of(&t.id) == self.store.state.lead_of(&me.id);
                let recent = crew || now.saturating_sub(t.updated_at) <= polaris_core::team::RECENT_SECS;
                (running || recent).then(|| {
                    let doing = self.live.get(&t.id).map(|l| if l.thinking { "thinking".to_owned() } else { l.tool.clone().unwrap_or_else(|| "working".into()) });
                    polaris_core::team::Mate { thread: t, running, doing: if running { doing } else { None } }
                })
            })
            .collect();
        mates.sort_by_key(|m| (!m.running, std::cmp::Reverse(m.thread.updated_at)));
        mates
    }

    /// Opens a new chat in the same project with the old context dropped.
    pub(super) fn fresh_start(&mut self, mode: Fresh) -> Task<Msg> {
        self.fresh_open = false;
        let Some(old) = self.active_thread.as_deref().and_then(|id| self.thread(id)).cloned() else { return Task::none() };
        let id = match self.store.add_thread(&old.project_id, old.provider) {
            Ok(id) => id,
            Err(e) => {
                self.failed("Could not create thread", e);
                return Task::none();
            }
        };
        if let Some(t) = self.store.thread_mut(&id) {
            t.model = old.model.clone();
            t.effort = old.effort.clone();
            t.fast = old.fast;
            t.access = old.access;
            if mode == Fresh::Summary {
                t.seed = Some(polaris_core::context::compact(&old));
                t.base = t.seed.clone();
            }
        }
        self.persist();
        self.page = Page::Chat;
        self.active_thread = Some(id);
        self.editor = text_editor::Content::new();
        if mode == Fresh::Init {
            self.editor = text_editor::Content::with_text(polaris_core::context::INIT_PROMPT);
            // A thread just made: no turn runs in it, so how follow-ups go does not matter.
            return self.send(polaris_core::queue::Mode::Steer);
        }
        Task::none()
    }

    /// The turn is over. `stopped`: by the user. An agent that is at rest from here on keeps what
    /// belongs to its program.
    pub(crate) fn finish_turn(&mut self, thread_id: &str, stopped: bool) {
        // Its agent can have pushed, or made a pull request.
        if let Some(dir) = self.thread_dir(thread_id) {
            self.ship.stale(&dir);
        }
        if let Some(project) = self.thread(thread_id).map(|th| th.project_id.clone()) {
            self.row_pulls.stale(&project);
        }
        self.stream_end(thread_id);
        self.task_turn_ended(thread_id);
        // A turn that ends out of sight is news in the sidebar until its thread is opened.
        let lead = self.store.state.lead_of(thread_id).to_owned();
        let seen = self.in_sight(&lead);
        if !seen && let Some(t) = self.store.thread_mut(thread_id) {
            t.unread = true;
        }
        self.running.remove(thread_id);
        if let Some(t) = self.store.thread_mut(thread_id) {
            t.at_work = false;
        }
        let turn = self.live.remove(thread_id);
        if !self.resting.contains_key(thread_id) {
            self.turns.end(thread_id);
            self.forget_asks(thread_id);
            self.work.remove(thread_id);
        }
        let work = self.works(thread_id).to_vec();
        // A subagent still at work went with the turn, unless it goes on in the background, and so
        // did a compaction.
        let mut failed = false;
        let told = !self.untold_turns.contains(thread_id);
        if let Some(t) = self.store.thread_mut(thread_id) {
            t.subs_stop(now_secs(), &work);
            failed = matches!(t.messages.last(), Some(Message::Error { .. }));
            polaris_core::compaction::settle(t, !stopped && !failed, now_secs());
            // It may have come to its end without a word: room was made in the copy it was given.
            if !stopped && !failed {
                marks::copied(t, told);
            }
        }
        if let Some(start) = self.started.remove(thread_id) {
            let secs = start.elapsed().as_secs();
            if (secs >= 1 || stopped)
                && let Some(t) = self.store.thread_mut(thread_id)
            {
                t.messages.push(Message::Worked { secs, stopped });
                self.md.entry(thread_id.to_owned()).or_default().push(None);
            }
        }
        if let (Some(turn), Some(t)) = (turn, self.store.thread_mut(thread_id)) {
            takeover::turn_over(t, &turn.who, failed);
        }
        if seen {
            self.seen_so_far(thread_id);
        }
        self.persist();
    }

    /// The reply that is being written in the thread is all there: it shows whole.
    pub(super) fn stream_end(&mut self, thread_id: &str) {
        let Some(at) = self.streams.writing(thread_id) else { return };
        let text = self.store.state.threads.iter().find(|t| t.id == thread_id).and_then(|t| t.messages.get(at));
        let Some(Message::Assistant { text, .. }) = text else { return self.streams.forget(thread_id) };
        let reply = self.md.get_mut(thread_id).and_then(|cache| cache.get_mut(at)).and_then(Option::as_mut);
        self.streams.end(thread_id, text, reply);
    }

    /// Looks at the replies being written while no text comes: a paragraph that was finished
    /// during the wait shows, a writer that stopped shows what it has, and a turn that is over
    /// leaves nothing out of sight.
    pub(super) fn streams_look(&mut self) {
        let mode = self.settings().response_streaming;
        for id in self.streams.threads() {
            if !self.running.contains_key(&id) {
                self.stream_end(&id);
                continue;
            }
            let Some(at) = self.streams.writing(&id) else { continue };
            let text = self.store.state.threads.iter().find(|t| t.id == id).and_then(|t| t.messages.get(at));
            let Some(Message::Assistant { text, .. }) = text else {
                self.streams.forget(&id);
                continue;
            };
            let reply = self.md.get_mut(&id).and_then(|cache| cache.get_mut(at)).and_then(Option::as_mut);
            self.streams.look(&id, mode, text, reply, crate::streamed::now());
        }
    }

    /// Folds one agent event into the thread's messages and markdown cache.
    pub(super) fn apply_event(&mut self, thread_id: &str, ev: AgentEvent) {
        // The agent took its prompt in, and with it what that carried of the talk before. What it
        // says at rest, or in a turn that it began itself, answers no prompt.
        let told = !self.untold_turns.contains(thread_id);
        let rests = self.resting.contains_key(thread_id);
        if ev.heard()
            && !rests
            && let Some(t) = self.store.state.threads.iter_mut().find(|t| t.id == thread_id && !background::woke(&t.messages))
        {
            marks::copied(t, told);
            if told {
                t.seed = None;
                polaris_core::lineage::heard(t);
            }
            if self.live.get_mut(thread_id).is_some_and(|l| std::mem::take(&mut l.lost)) {
                t.background.clear();
            }
        }
        match &ev {
            // How far it came in its session is noted beside the conversation, for "Edit from here"
            // and for forks. Not where it was not told all: a copy that ends there would not know
            // it either.
            AgentEvent::Mark(point) => {
                let who = self.live.get(thread_id).map(|l| l.who.provider);
                if let Some(t) = self.store.thread_mut(thread_id) {
                    marks::copied(t, told);
                    if told {
                        marks::note(t, who.unwrap_or(t.provider), point.clone());
                    }
                }
                return;
            }
            // What the agent asks is not part of the conversation: it stands over the composer
            // until it is answered.
            AgentEvent::Ask(ask) => {
                self.stream_end(thread_id);
                let list = self.asks.entry(thread_id.to_owned()).or_default();
                if ask.later {
                    list.push(ask.clone());
                    if let Some(t) = self.store.thread_mut(thread_id) {
                        t.open_questions.push(polaris_core::questions::Open { id: ask.id.clone(), questions: ask.questions.clone() });
                        self.save_soon = true;
                    }
                } else {
                    // What the agent waits on comes before what it does not.
                    let at = list.iter().position(|a| a.later).unwrap_or(list.len());
                    list.insert(at, ask.clone());
                }
                self.sync_questions(thread_id);
                // What is asked takes the place of the list of steps, which comes back folded.
                self.fold_tasks(thread_id);
                return;
            }
            AgentEvent::Work(work) => return self.note_work(thread_id, work.clone()),
            // Neither is the agent's list of steps: the composer shows it while the turn runs.
            AgentEvent::Todo(op) => {
                self.stream_end(thread_id);
                self.todos.entry(thread_id.to_owned()).or_default().apply(op.clone(), now_ms());
                return;
            }
            // A task gets its number with the result of the call that made it. The result
            // itself goes on into the conversation.
            AgentEvent::ToolResult { id, output, is_error } => {
                if let Some(list) = self.todos.get_mut(thread_id) {
                    list.result(id, output, *is_error, now_ms());
                }
            }
            AgentEvent::AskGone(id) => {
                self.answered.retain(|(thread, ask)| thread != thread_id || ask != id);
                self.asks_kept(thread_id, |ask| ask.id != *id);
                self.sync_questions(thread_id);
                return;
            }
            AgentEvent::Allowed(rules) => {
                let list = self.allowed.entry(thread_id.to_owned()).or_default();
                for rule in rules {
                    if !list.contains(rule) {
                        list.push(rule.clone());
                    }
                }
                return;
            }
            AgentEvent::Model(m) => {
                if let Some(l) = self.live.get_mut(thread_id) {
                    l.model = Some(m.clone());
                }
                self.reported_model.insert(thread_id.to_owned(), m.clone());
                return;
            }
            AgentEvent::Commands(list) => {
                self.thread_told_commands(thread_id, list.clone());
                return;
            }
            AgentEvent::OpenCodeContext { used, window, cache_hit } => {
                self.note_context(thread_id, Some(*used), *window);
                self.panel.cache_hit.insert(thread_id.to_owned(), *cache_hit);
                return;
            }
            AgentEvent::Context { used, window } => {
                self.note_context(thread_id, *used, *window);
                return;
            }
            AgentEvent::Cost { model, cost_usd, input_tokens, output_tokens } => {
                if let Some((project_id, provider)) = self.thread(thread_id).map(|t| (t.project_id.clone(), self.live.get(thread_id).map_or(t.provider, |l| l.who.provider))) {
                    self.store.state.usage_log.push(UsageRecord {
                        at: now_secs(),
                        project_id,
                        provider,
                        model: model.clone(),
                        cost_usd: *cost_usd,
                        input_tokens: *input_tokens,
                        output_tokens: *output_tokens,
                        thread: Some(thread_id.to_owned()),
                    });
                    self.persist();
                }
                return;
            }
            _ => {}
        }
        // What a subagent does while its agent rests is no news of the thread.
        if !rests {
            self.touch_lead(thread_id, false);
        }
        self.track_live(thread_id, &ev);
        self.markdown_for(thread_id);
        // The agent thinks, does something, hands in a plan, fails or is done: whatever it was
        // writing is all there. (So is it when it asks or notes a step, above.) What a subagent
        // does, or a call's result, can come while it writes.
        let ends = matches!(ev, AgentEvent::Said | AgentEvent::ToolUse { .. } | AgentEvent::Plan { .. } | AgentEvent::PlanSoFar { .. } | AgentEvent::Compaction(_) | AgentEvent::Error(_) | AgentEvent::Done | AgentEvent::Rests);
        if ends || matches!(ev, AgentEvent::Thinking(_)) {
            self.stream_end(thread_id);
        }
        // So is what it was thinking, once it says something, too.
        if (ends || matches!(ev, AgentEvent::Text(_))) && let Some(l) = self.live.get_mut(thread_id) {
            l.thought = None;
        }
        let streaming = self.settings().response_streaming;
        let turn = self.live.get(thread_id).map(|l| l.who.clone());
        let Some(t) = self.store.state.threads.iter_mut().find(|t| t.id == thread_id) else { return };
        let cache = self.md.entry(thread_id.to_owned()).or_default();
        while cache.len() < t.messages.len() {
            cache.push(None);
        }
        if !rests {
            t.updated_at = now_secs();
        }
        match ev {
            AgentEvent::Session(id) => takeover::session(t, &turn.unwrap_or_else(|| Who::of(t)), id),
            AgentEvent::Text(s) => {
                let on = crate::turns::goes_on(&t.messages, self.streams.writing(thread_id), |m| matches!(m, Message::Assistant { .. }));
                // What sets a message apart from the one before it is nothing to begin one with.
                let s = if on.is_some() { &s } else { s.trim_start_matches('\n') };
                let at = on.unwrap_or(t.messages.len());
                if on.is_none() && !s.is_empty() {
                    t.messages.push(Message::Assistant { text: String::new(), at: Some(now_secs()) });
                    cache.push(Some(crate::chat::Reply::parse("")));
                }
                if let Some(Message::Assistant { text, .. }) = t.messages.get_mut(at) {
                    let before = text.len();
                    text.push_str(s);
                    // The thread has every word; how much of it is drawn is for `streams` to say.
                    self.streams.wrote(thread_id, at, before, streaming, text, cache.get_mut(at).and_then(Option::as_mut), crate::streamed::now());
                }
            }
            AgentEvent::Said => {}
            AgentEvent::Thinking(s) => {
                let live = self.live.get_mut(thread_id);
                let on = crate::turns::goes_on(&t.messages, live.as_ref().and_then(|l| l.thought), |m| matches!(m, Message::Thinking { .. }));
                let at = on.unwrap_or(t.messages.len());
                if let Some(live) = live {
                    live.thought = Some(at);
                }
                match t.messages.get_mut(at) {
                    Some(Message::Thinking { text }) => {
                        text.push_str(&s);
                        // It is open, or was.
                        if let Some(md) = cache.get_mut(at).and_then(Option::as_mut) {
                            md.push_str(&s, text);
                        }
                    }
                    _ => {
                        t.messages.push(Message::Thinking { text: s });
                        cache.push(None);
                    }
                }
            }
            // The step made for a question it asked, when it was answered.
            AgentEvent::ToolUse { id, .. } if polaris_core::questions::made(t, &id) => {}
            AgentEvent::ToolUse { id, name, summary } => {
                t.messages.push(Message::Tool { id, name, summary, output: None, is_error: false });
                cache.push(None);
            }
            AgentEvent::ToolAbout { id, summary: words } => {
                if let Some(Message::Tool { summary, .. }) = polaris_core::subagent::step(&mut t.messages, &id) {
                    *summary = words;
                }
            }
            AgentEvent::ToolResult { id, output, is_error } => {
                // A plan that was taken in is refused only so that the turn ends there: no failure.
                let is_error = is_error && t.plan(&id).is_none();
                if let Some(Message::Tool { output: o, is_error: e, .. }) = polaris_core::subagent::step(&mut t.messages, &id) {
                    (*o, *e) = (Some(output), is_error);
                }
                // The call that started a subagent: with its result a foreground agent is done.
                t.sub_result(&id, is_error, now_secs());
            }
            // What a subagent did is kept with the subagent (`subagent.rs`), not in the reply.
            AgentEvent::Sub { parent, event } => {
                t.sub_event(&parent, *event);
                let parent = t.sub_named(&parent).map(|s| s.id.as_str());
                if self.sub_open.as_ref().is_some_and(|(owner, id)| owner == thread_id && Some(id.as_str()) == parent) {
                    self.sub_md_refresh();
                }
            }
            AgentEvent::SubState { id, state } => t.sub_state(&id, state, now_secs()),
            // A plan stands at the step that handed it in (one is made for a plan without), and
            // from its first line on where it shows as it is written.
            AgentEvent::Plan { .. } | AgentEvent::PlanSoFar { .. } => {
                let whole = matches!(ev, AgentEvent::Plan { .. });
                let (AgentEvent::Plan { id, markdown } | AgentEvent::PlanSoFar { id, markdown }) = ev else { return };
                let id = if id.is_empty() { format!("plan-{}", t.plans.len() + 1) } else { id };
                // Every agent has a name of its own for it.
                let hands_in = "ExitPlanMode".to_owned();
                match t.messages.iter_mut().find(|m| matches!(m, Message::Tool { id: step, .. } if *step == id)) {
                    Some(Message::Tool { name, .. }) => *name = hands_in,
                    _ => {
                        t.messages.push(Message::Tool { id: id.clone(), name: hands_in, summary: String::new(), output: None, is_error: false });
                        cache.push(None);
                    }
                }
                if whole { t.propose(&id, markdown) } else { t.propose_so_far(&id, markdown) }
                // The other plans' words are as they were.
                let parsed = self.plan_md.entry(thread_id.to_owned()).or_default();
                parsed.truncate(t.plans.len());
                for (at, plan) in t.plans.iter().enumerate() {
                    match parsed.get_mut(at) {
                        Some(known) if plan.id == id => *known = crate::chat::PlanMd::parse(plan),
                        Some(_) => {}
                        None => parsed.push(crate::chat::PlanMd::parse(plan)),
                    }
                }
            }
            AgentEvent::Error(text) => {
                t.messages.push(Message::Error { text });
                cache.push(None);
            }
            AgentEvent::Compaction(news) => {
                if compaction::note(&mut t.messages, news) {
                    cache.push(None);
                }
                t.context = compaction::left(t.context, news, now_secs());
            }
            AgentEvent::Planning(planning) => t.planning = planning,
            AgentEvent::Done => self.finish_turn(thread_id, false),
            AgentEvent::Rests => self.rest(thread_id),
            AgentEvent::Work(_) | AgentEvent::Wakes(_) | AgentEvent::Model(_) | AgentEvent::Cost { .. } | AgentEvent::Context { .. } | AgentEvent::OpenCodeContext { .. } | AgentEvent::Ask(_) | AgentEvent::AskGone(_) | AgentEvent::Allowed(_) | AgentEvent::Todo(_) | AgentEvent::Commands(_) | AgentEvent::Mark(_) => {}
        }
    }

    /// What an agent said about its context window: how much is in it, or how large it is.
    pub(super) fn note_context(&mut self, thread_id: &str, used: Option<u64>, window: Option<u64>) {
        let turn = self.live.get(thread_id).map(|l| l.who.clone());
        let Some(t) = self.store.thread_mut(thread_id).filter(|t| turn.is_none_or(|who| who.same(&Who::of(t)))) else { return };
        let known = t.context;
        t.context = match used {
            Some(used) => Some(ContextUse { used, window: window.or(known.and_then(|c| c.window)), at: now_secs() }),
            None => known.map(|c| ContextUse { window: window.or(c.window), ..c }),
        };
        self.save_soon = true;
    }

    /// Notes what a running turn is doing now (read by the Discord card).
    pub(super) fn track_live(&mut self, thread_id: &str, ev: &AgentEvent) {
        let Some(l) = self.live.get_mut(thread_id) else { return };
        let tool = match ev {
            AgentEvent::ToolUse { name, .. } => Some(name.clone()),
            AgentEvent::Text(_) if l.tool.as_deref() != Some("Writing") => Some("Writing".into()),
            // The orb goes by the word "compact" (`orb_view::state_of`).
            AgentEvent::Compaction(polaris_core::compaction::Compaction::Running) => Some("Compacting context".into()),
            AgentEvent::Thinking(_) | AgentEvent::ToolResult { .. } | AgentEvent::Compaction(_) if !l.thinking => None,
            _ => return,
        };
        (l.thinking, l.tool, l.since) = (tool.is_none(), tool, now_secs());
    }
}
